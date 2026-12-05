//! Enrutador de lo que escribes en el Hilo. Reglas, no modelo: «acuérdate
//! de que…» va a la memoria; lo demás, de momento, es una pregunta.

use tauri::AppHandle;

use crate::text::fold;

/// Si `text` empieza por alguna de las frases (sin mirar mayúsculas ni
/// tildes), devuelve el resto.
pub fn after<'a>(text: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    let t = text.trim_start();
    for p in prefixes {
        let n = p.chars().count();
        let head: String = t.chars().take(n).collect();
        if head.chars().count() == n && fold(&head) == fold(p) {
            let rest: String = t.chars().skip(n).collect();
            let start = t.len() - rest.len();
            return Some(t[start..].trim_start_matches([' ', ',', ':']).trim());
        }
    }
    None
}

const REMEMBER: &[&str] = &["acuérdate de que", "acuerdate de que", "recuerda que", "apunta que", "ten en cuenta que", "que sepas que"];
const FORGET: &[&str] = &["olvida que", "olvídate de que", "olvidate de que", "olvida lo de", "olvídate de", "olvida"];

/// `true` si alguna receta se ha hecho cargo.
pub async fn route(app: &AppHandle, text: &str) -> bool {
    let f = fold(text);
    if f.contains("que sabes de mi") || f.contains("que recuerdas de mi") || f.contains("que tienes apuntado") {
        crate::recipes::memoria::list(app);
        return true;
    }
    if let Some(fact) = after(text, REMEMBER).filter(|f| f.chars().count() > 2) {
        crate::recipes::memoria::remembered(app, fact);
        return true;
    }
    if let Some(what) = after(text, FORGET).filter(|f| f.chars().count() > 2) {
        crate::recipes::memoria::forgot(app, what);
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_prefixes_ignoring_case_and_accents() {
        assert_eq!(after("Acuérdate de que mi gestor es Luis", REMEMBER), Some("mi gestor es Luis"));
        assert_eq!(after("acuerdate de que   Ana come sin gluten", REMEMBER), Some("Ana come sin gluten"));
        assert_eq!(after("¿Qué hora es?", REMEMBER), None);
        assert_eq!(after("Olvida lo de Luis", FORGET), Some("Luis"));
    }
}
