//! Utilidades de texto en español: quitar tildes para comparar, recortar
//! sin romper caracteres.

/// Minúsculas y sin tildes ni diéresis (la ñ se queda), para comparar.
pub fn fold(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            c => c,
        })
        .collect()
}

/// Los primeros `n` caracteres, con «…» si había más.
pub fn clip(s: &str, n: usize) -> String {
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = one.chars().take(n).collect();
    if out.chars().count() < one.chars().count() {
        out = out.trim_end().to_string();
        out.push('…');
    }
    out
}

/// Palabras (letras y números) en minúsculas sin tildes.
pub fn words(s: &str) -> Vec<String> {
    fold(s)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_accents_but_keeps_enye() {
        assert_eq!(fold("Mañana Él PAGÓ"), "mañana el pago");
    }

    #[test]
    fn clips_by_chars() {
        assert_eq!(clip("hola   mundo", 20), "hola mundo");
        assert_eq!(clip("áéíóú áéíóú", 5), "áéíóú…");
    }

    #[test]
    fn splits_words() {
        assert_eq!(words("¿Dónde está el PDF?"), vec!["donde", "esta", "el", "pdf"]);
    }
}
