//! Lectura del streaming de llama-server (formato Server-Sent Events de la API
//! compatible con OpenAI) y filtro de bloques de razonamiento.

/// Acumula bytes y devuelve los fragmentos de texto completos que van llegando.
#[derive(Default)]
pub struct SseParser {
    buf: String,
    pub done: bool,
}

impl SseParser {
    pub fn push(&mut self, chunk: &str) -> Vec<String> {
        self.buf.push_str(chunk);
        let mut out = Vec::new();
        while let Some(nl) = self.buf.find('\n') {
            let line: String = self.buf.drain(..=nl).collect();
            let line = line.trim();
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            let data = data.trim();
            if data == "[DONE]" {
                self.done = true;
                continue;
            }
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(data) {
                if let Some(text) = v["choices"][0]["delta"]["content"].as_str() {
                    if !text.is_empty() {
                        out.push(text.to_string());
                    }
                }
                if v["choices"][0]["finish_reason"].is_string() {
                    self.done = true;
                }
            }
        }
        out
    }
}

/// Algunos modelos piensan en voz alta entre `<think>` y `</think>`.
/// Coma no enseña eso: solo la respuesta.
#[derive(Default)]
pub struct ThinkFilter {
    inside: bool,
    pending: String,
}

impl ThinkFilter {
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
        .find(|&n| s.len() >= n && s.is_char_boundary(s.len() - n) && tag.starts_with(&s[s.len() - n..]))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fragments_split_across_chunks() {
        let mut p = SseParser::default();
        let a = p.push("data: {\"choices\":[{\"delta\":{\"content\":\"Ho\"}}]}\n\ndata: {\"choi");
        let b = p.push("ces\":[{\"delta\":{\"content\":\"la\"}}]}\n\ndata: [DONE]\n\n");
        assert_eq!(a, vec!["Ho"]);
        assert_eq!(b, vec!["la"]);
        assert!(p.done);
    }

    #[test]
    fn ignores_role_only_and_keepalive_lines() {
        let mut p = SseParser::default();
        let out = p.push(": ping\n\ndata: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}\n\n");
        assert!(out.is_empty());
        assert!(!p.done);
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
}
