//! Lectura del streaming de llama-server (formato Server-Sent Events de la API
//! compatible con OpenAI) y filtro de bloques de razonamiento.

/// Los límites de los paquetes HTTP no coinciden necesariamente con los de UTF-8.
#[derive(Default)]
pub struct SseParser {
    buf: Vec<u8>,
    done: bool,
}

impl SseParser {
    pub fn push(&mut self, chunk: &[u8], mut emit: impl FnMut(&str)) -> Result<bool, String> {
        for part in chunk.split_inclusive(|&b| b == b'\n') {
            if self.done {
                break;
            }
            self.buf.extend_from_slice(part);
            if part.ends_with(b"\n") {
                self.done = parse_line(&self.buf, &mut emit)?;
                self.buf.clear();
            }
        }
        Ok(self.done)
    }

    pub fn finish(&mut self, emit: impl FnMut(&str)) -> Result<(), String> {
        if !self.buf.is_empty() {
            self.done = parse_line(&self.buf, emit)?;
            self.buf.clear();
        }
        if self.done {
            Ok(())
        } else {
            Err("llama-server cerró el stream sin [DONE] ni finish_reason".into())
        }
    }
}

fn parse_line(bytes: &[u8], mut emit: impl FnMut(&str)) -> Result<bool, String> {
    let line = std::str::from_utf8(bytes).map_err(|e| format!("UTF-8 inválido en SSE: {e}"))?;
    let Some(data) = line.trim().strip_prefix("data:") else {
        return Ok(false);
    };
    let data = data.trim();
    if data == "[DONE]" {
        return Ok(true);
    }
    let v: serde_json::Value = serde_json::from_str(data)
        .map_err(|e| format!("JSON inválido en SSE de llama-server: {e}"))?;
    if let Some(error) = v.get("error").filter(|e| !e.is_null()) {
        return Err(format!("llama-server devolvió un error: {error}"));
    }
    let choice = &v["choices"][0];
    if let Some(text) = choice["delta"]["content"]
        .as_str()
        .filter(|s| !s.is_empty())
    {
        emit(text);
    }
    Ok(choice["finish_reason"].is_string())
}

/// Algunos modelos piensan en voz alta entre `<think>` y `</think>`.
/// Coma no enseña eso: solo la respuesta.
#[derive(Default)]
pub struct ThinkFilter {
    inside: bool,
    pending: String,
}

impl ThinkFilter {
    pub fn finish(self) -> String {
        if self.inside {
            String::new()
        } else {
            self.pending
        }
    }

    pub fn push(&mut self, text: &str) -> String {
        self.pending.push_str(text);
        let mut out = String::new();
        loop {
            let tag = if self.inside { "</think>" } else { "<think>" };
            if let Some(i) = self.pending.find(tag) {
                if !self.inside {
                    out.push_str(&self.pending[..i]);
                }
                self.pending.drain(..i + tag.len());
                self.inside = !self.inside;
                continue;
            }
            // Guarda un posible trozo de etiqueta partido entre dos fragmentos.
            let keep = partial_suffix(&self.pending, tag);
            let cut = self.pending.len() - keep;
            if !self.inside {
                out.push_str(&self.pending[..cut]);
            }
            self.pending.drain(..cut);
            return out;
        }
    }
}

fn partial_suffix(s: &str, tag: &str) -> usize {
    (1..tag.len())
        .rev()
        .find(|&n| {
            s.len() >= n && s.is_char_boundary(s.len() - n) && tag.starts_with(&s[s.len() - n..])
        })
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_unicode_split_at_every_byte_and_stops_at_done() {
        let mut p = SseParser::default();
        let mut text = String::new();
        for byte in "data: {\"choices\":[{\"delta\":{\"content\":\"¡Sí 🦀!\"}}]}\r\n".as_bytes()
        {
            assert!(!p.push(&[*byte], |s| text.push_str(s)).unwrap());
        }
        assert!(
            p.push(b"data: [DONE]\n\ndata: garbage\n", |_| panic!())
                .unwrap()
        );
        assert_eq!(text, "¡Sí 🦀!");
        p.finish(|_| panic!()).unwrap();
    }

    #[test]
    fn ignores_role_only_and_keepalive_lines() {
        let mut p = SseParser::default();
        assert!(
            !p.push(
                b": ping\n\ndata: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}\n\n",
                |_| panic!()
            )
            .unwrap()
        );
    }

    #[test]
    fn accepts_final_content_and_finish_reason_without_trailing_newline() {
        let mut p = SseParser::default();
        let mut out = String::new();
        p.push(
            br#"data: {"choices":[{"delta":{"content":"fin"},"finish_reason":"stop"}]}"#,
            |_| panic!(),
        )
        .unwrap();
        p.finish(|s| out.push_str(s)).unwrap();
        assert_eq!(out, "fin");
    }

    #[test]
    fn distinguishes_truncation_invalid_data_and_engine_errors() {
        let mut p = SseParser::default();
        p.push(
            b"data: {\"choices\":[{\"delta\":{\"content\":\"hola\"}}]}\n",
            |s| assert_eq!(s, "hola"),
        )
        .unwrap();
        assert!(p.finish(|_| panic!()).unwrap_err().contains("sin [DONE]"));
        for (line, expected) in [
            (&b"data: \xff\n"[..], "UTF-8"),
            (&b"data: {\n"[..], "JSON"),
            (
                &b"data: {\"error\":{\"message\":\"modelo ocupado\"}}\n"[..],
                "modelo ocupado",
            ),
        ] {
            assert!(
                SseParser::default()
                    .push(line, |_| panic!())
                    .unwrap_err()
                    .contains(expected)
            );
        }
    }

    #[test]
    fn hides_think_blocks_even_when_split() {
        let mut f = ThinkFilter::default();
        let mut s = String::new();
        for part in ["<thi", "nk>hmm", " vale</th", "ink>¡Hola", "! Qué tal"] {
            s.push_str(&f.push(part));
        }
        assert_eq!(s, "¡Hola! Qué tal");
    }

    #[test]
    fn passes_plain_text_through() {
        let mut f = ThinkFilter::default();
        assert_eq!(f.push("Respira <3, y seguimos."), "Respira <3, y seguimos.");
    }

    #[test]
    fn flushes_partial_tag_only_outside_hidden_text() {
        let mut f = ThinkFilter::default();
        assert_eq!(f.push("literal <thi"), "literal ");
        assert_eq!(f.finish(), "<thi");
        let mut f = ThinkFilter::default();
        assert!(f.push("<think>oculto</thi").is_empty());
        assert!(f.finish().is_empty());
    }
}
