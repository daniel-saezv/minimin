//! Lo que Coma sabe de lo que estás haciendo cuando le preguntas: la app
//! activa siempre, y lo copiado o lo que se ve en pantalla solo si lo pides.

use crate::sensors::ActiveApp;

/// Tope de texto copiado o leído de pantalla que entra en la pregunta.
/// Unos 1000 tokens: suficiente para un correo o una página de código, y
/// el modelo pequeño sigue respondiendo rápido en CPU.
pub const MAX_CHARS: usize = 3500;

#[derive(Clone, Default)]
pub struct Extra {
    pub clipboard: Option<String>,
    pub screen: Option<String>,
}

impl Extra {
    pub fn is_empty(&self) -> bool {
        self.clipboard.is_none() && self.screen.is_none()
    }
}

/// Recorta por caracteres (no por bytes) y quita líneas en blanco de sobra.
pub fn tidy(text: &str) -> Option<String> {
    let mut out = String::new();
    let mut blank = false;
    let mut remaining = MAX_CHARS;
    for line in text.lines().map(str::trim_end) {
        if line.is_empty() {
            blank = true;
            continue;
        }
        let (separator, line) = if out.is_empty() {
            ("", line.trim_start())
        } else {
            (if blank { "\n\n" } else { "\n" }, line)
        };
        for ch in separator.chars().chain(line.chars()) {
            if remaining == 0 {
                out.push_str(" […]");
                return Some(out);
            }
            out.push(ch);
            remaining -= 1;
        }
        blank = false;
    }
    (!out.is_empty()).then_some(out)
}

/// El mensaje que recibe el modelo: el contexto primero y la pregunta al final.
pub fn compose(app: Option<&ActiveApp>, extra: &Extra, question: &str) -> String {
    let mut s = String::new();
    if let Some(app) = app {
        if app.title.is_empty() || app.title == app.name {
            s.push_str(&format!("[Estoy usando {}]\n", app.name));
        } else {
            s.push_str(&format!("[Estoy usando {}: «{}»]\n", app.name, app.title));
        }
    }
    if let Some(clip) = &extra.clipboard {
        s.push_str(&format!("[Texto que he copiado]\n{clip}\n[Fin del texto copiado]\n"));
    }
    if let Some(screen) = &extra.screen {
        s.push_str(&format!("[Texto que se ve en mi pantalla]\n{screen}\n[Fin del texto de la pantalla]\n"));
    }
    if !s.is_empty() {
        s.push('\n');
    }
    s.push_str(question);
    s
}

/// Vista previa corta para el botón "Usar lo copiado".
pub fn preview(text: &str) -> String {
    let mut chars = text.split_whitespace().enumerate().flat_map(|(i, word)| {
        (i != 0).then_some(' ').into_iter().chain(word.chars())
    });
    let mut p: String = chars.by_ref().take(40).collect();
    if chars.next().is_some() {
        p.push('…');
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> ActiveApp {
        ActiveApp { name: "Word".into(), process: "winword.exe".into(), title: "Informe.docx".into(), ..Default::default() }
    }

    #[test]
    fn question_alone_stays_untouched() {
        assert_eq!(compose(None, &Extra::default(), "Hola"), "Hola");
    }

    #[test]
    fn context_goes_before_the_question() {
        let extra = Extra { clipboard: Some("uno dos".into()), screen: None };
        let msg = compose(Some(&app()), &extra, "¿Lo resumes?");
        assert!(msg.starts_with("[Estoy usando Word: «Informe.docx»]"));
        assert!(msg.contains("uno dos"));
        assert!(msg.ends_with("\n\n¿Lo resumes?"));
    }

    #[test]
    fn tidy_trims_and_limits_by_chars() {
        assert_eq!(tidy("  \n\n "), None);
        assert_eq!(tidy("a\n\n\n\nb").unwrap(), "a\n\nb");
        let long = "ñ".repeat(MAX_CHARS + 10);
        let t = tidy(&long).unwrap();
        assert!(t.ends_with(" […]"));
        assert_eq!(t.chars().count(), MAX_CHARS + 4);
    }

    #[test]
    fn preview_is_one_short_line() {
        assert_eq!(preview("hola\n  mundo"), "hola mundo");
        assert_eq!(preview(&"x".repeat(50)).chars().count(), 41);
    }
}
