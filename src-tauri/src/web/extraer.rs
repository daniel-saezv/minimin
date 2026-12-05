//! De HTML a texto legible, sin dependencias: se quitan scripts, estilos,
//! menús, cabeceras y pies; se queda lo que parece escrito para leerse
//! (párrafos con frases), y se parte en trozos para elegir los que
//! responden a la pregunta.

/// Etiquetas cuyo contenido nunca es el texto de la página. `<form>` no:
/// muchas webs (las de la Administración, por ejemplo) van enteras dentro de uno.
const SKIP: &[&str] = &[
    "script", "style", "noscript", "svg", "nav", "header", "footer", "aside", "template", "iframe", "button", "select", "figure", "dialog",
    "menu", "textarea",
];
/// Etiquetas que separan bloques de texto.
const BLOCK: &[&str] = &[
    "p", "div", "li", "ul", "ol", "h1", "h2", "h3", "h4", "h5", "h6", "td", "tr", "th", "dd", "dt", "blockquote", "pre", "article", "section",
    "main", "br", "table", "hr", "summary", "details",
];

/// Una página ya leída.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Page {
    pub title: String,
    /// Bloques de texto en orden, ya limpios.
    pub blocks: Vec<String>,
}

/// Nombre de la etiqueta en minúsculas y si es de cierre.
fn tag_name(tag: &str) -> (String, bool) {
    let t = tag.trim_start();
    let (close, t) = match t.strip_prefix('/') {
        Some(rest) => (true, rest),
        None => (false, t),
    };
    let name: String = t.chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
    (name, close)
}

/// Valor de un atributo dentro de una etiqueta (`href`, `class`…).
pub fn attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find(name) {
        let at = from + i;
        from = at + name.len();
        // Que sea el nombre entero (` href=`, no `data-href=`).
        let before = lower[..at].chars().last();
        if !before.is_some_and(|c| c.is_whitespace()) {
            continue;
        }
        let rest = tag[from..].trim_start();
        let Some(rest) = rest.strip_prefix('=') else { continue };
        let rest = rest.trim_start();
        let value = match rest.chars().next() {
            Some(q @ ('"' | '\'')) => rest[1..].split(q).next().unwrap_or_default(),
            _ => rest.split(|c: char| c.is_whitespace() || c == '>').next().unwrap_or_default(),
        };
        return Some(decode_entities(value));
    }
    None
}

/// Entidades HTML: numéricas y las con nombre que salen en textos en español.
pub fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest[1..].find(|c: char| c == ';' || c == '&' || c.is_whitespace()).map(|e| e + 1);
        let Some(end) = end.filter(|e| rest.as_bytes().get(*e) == Some(&b';') && *e <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..end];
        let ch = if let Some(num) = ent.strip_prefix('#') {
            let n = match num.strip_prefix(['x', 'X']) {
                Some(h) => u32::from_str_radix(h, 16).ok(),
                None => num.parse().ok(),
            };
            n.and_then(char::from_u32).map(String::from)
        } else {
            named(ent).map(String::from)
        };
        match ch {
            Some(c) => {
                out.push_str(&c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn named(e: &str) -> Option<&'static str> {
    Some(match e {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        "nbsp" => " ",
        "aacute" => "á",
        "eacute" => "é",
        "iacute" => "í",
        "oacute" => "ó",
        "uacute" => "ú",
        "Aacute" => "Á",
        "Eacute" => "É",
        "Iacute" => "Í",
        "Oacute" => "Ó",
        "Uacute" => "Ú",
        "ntilde" => "ñ",
        "Ntilde" => "Ñ",
        "uuml" => "ü",
        "iexcl" => "¡",
        "iquest" => "¿",
        "laquo" => "«",
        "raquo" => "»",
        "ldquo" => "“",
        "rdquo" => "”",
        "lsquo" => "‘",
        "rsquo" => "’",
        "hellip" => "…",
        "mdash" => "—",
        "ndash" => "–",
        "middot" => "·",
        "euro" => "€",
        "deg" => "°",
        "ordm" => "º",
        "ordf" => "ª",
        "copy" => "©",
        "reg" => "®",
        "times" => "×",
        _ => return None,
    })
}

/// Espacios en uno y sin bordes.
pub fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Texto de un trozo de HTML sin etiquetas (títulos y fragmentos de resultados).
pub fn inline_text(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        match rest[i..].find('>') {
            Some(j) => rest = &rest[i + j + 1..],
            None => {
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    squash(&decode_entities(&out))
}

/// Lee una página entera.
pub fn page(html: &str) -> Page {
    let mut title = String::new();
    let mut blocks: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut skip: Vec<String> = Vec::new();
    let mut in_title = false;
    let mut rest = html;

    let flush = |cur: &mut String, blocks: &mut Vec<String>| {
        let t = squash(&decode_entities(cur));
        if !t.is_empty() {
            blocks.push(t);
        }
        cur.clear();
    };

    while !rest.is_empty() {
        let Some(i) = rest.find('<') else {
            if skip.is_empty() {
                cur.push_str(rest);
            }
            break;
        };
        let text = &rest[..i];
        if in_title {
            title.push_str(text);
        } else if skip.is_empty() {
            cur.push_str(text);
        }
        rest = &rest[i..];
        // Comentarios y <!DOCTYPE>.
        if rest.starts_with("<!--") {
            rest = rest.find("-->").map(|e| &rest[e + 3..]).unwrap_or("");
            continue;
        }
        let Some(end) = rest.find('>') else { break };
        let tag = &rest[1..end];
        rest = &rest[end + 1..];
        if tag.starts_with('!') || tag.starts_with('?') {
            continue;
        }
        let (name, close) = tag_name(tag);
        if name == "title" {
            in_title = !close && title.is_empty();
            continue;
        }
        if SKIP.contains(&name.as_str()) {
            if close {
                if let Some(p) = skip.iter().rposition(|s| *s == name) {
                    skip.truncate(p);
                }
            } else if !tag.trim_end().ends_with('/') {
                skip.push(name.clone());
            }
            continue;
        }
        // El contenido de <script> y <style> puede tener «<»: se salta entero.
        if !close && (name == "script" || name == "style") {
            continue;
        }
        if BLOCK.contains(&name.as_str()) && skip.is_empty() {
            flush(&mut cur, &mut blocks);
        } else if skip.is_empty() {
            // Las etiquetas en línea (<a>, <b>, <span>) no separan palabras
            // en el original, pero a veces sí (<td>, <span> seguidos).
            if name == "span" || name == "a" || name == "img" {
                cur.push(' ');
            }
        }
    }
    flush(&mut cur, &mut blocks);
    Page { title: squash(&decode_entities(&title)), blocks: blocks.into_iter().filter(|b| readable(b)).collect() }
}

/// Parece texto para leer, no un menú, un botón o un pie de foto.
fn readable(b: &str) -> bool {
    let words = b.split_whitespace().count();
    if words < 6 {
        return false;
    }
    // Referencias y notas al pie (Wikipedia y similares).
    if b.starts_with('↑') || b.starts_with('^') || b.contains("Consultado el") || b.contains("Archivado desde") || b.contains("Retrieved ") {
        return false;
    }
    let letters = b.chars().filter(|c| c.is_alphabetic()).count();
    // Listas de enlaces, tablas de números sueltos…
    letters * 2 > b.chars().count()
}

/// Trozos de unos `size` caracteres, juntando bloques seguidos sin partir
/// ninguno (salvo los enormes, que se parten por frases).
pub fn chunks(blocks: &[String], size: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for b in blocks {
        let pieces: Vec<String> = if b.chars().count() > size * 2 { split_sentences(b, size) } else { vec![b.clone()] };
        for p in pieces {
            if !cur.is_empty() && cur.chars().count() + p.chars().count() > size {
                out.push(std::mem::take(&mut cur));
            }
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(&p);
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn split_sentences(b: &str, size: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for s in b.split_inclusive(['.', '!', '?']) {
        if !cur.is_empty() && cur.chars().count() + s.chars().count() > size {
            out.push(std::mem::take(&mut cur).trim().to_string());
        }
        cur.push_str(s);
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const HTML: &str = r#"<!doctype html><html><head><title>Precio de la luz hoy &ndash; El Diario</title>
<style>p{color:red}</style><script>var a = "<p>no</p>";</script></head>
<body><header><nav><a href="/">Inicio</a> <a href="/x">Economía</a></nav></header>
<article><h1>El precio de la luz baja un 12&nbsp;% este viernes</h1>
<p>El precio medio de la electricidad en el mercado mayorista será de 84,3&nbsp;&euro;/MWh este viernes, un 12&#160;% menos que ayer.</p>
<!-- anuncio <p>tampoco</p> -->
<p>La hora más barata será de <b>3:00</b> a <b>4:00</b>, y la más cara, de 20:00 a 21:00, según el operador del mercado.</p>
<p>Compartir</p></article>
<footer><p>© 2026 El Diario. Todos los derechos reservados y más texto legal aquí.</p></footer></body></html>"#;

    #[test]
    fn keeps_the_article_and_drops_the_rest() {
        let p = page(HTML);
        assert_eq!(p.title, "Precio de la luz hoy – El Diario");
        assert_eq!(p.blocks.len(), 3, "{:?}", p.blocks);
        assert_eq!(p.blocks[0], "El precio de la luz baja un 12 % este viernes");
        assert!(p.blocks[1].contains("84,3 €/MWh"));
        assert!(p.blocks[2].contains("de 3:00 a 4:00"));
        assert!(!p.blocks.iter().any(|b| b.contains("no</p>") || b.contains("tampoco") || b.contains("Inicio") || b.contains("derechos")));
    }

    #[test]
    fn entities_and_attributes() {
        assert_eq!(decode_entities("a &amp; b &#241; &#xF1; &aacute; &foo; & c"), "a & b ñ ñ á &foo; & c");
        assert_eq!(attr(r#"a class="result__a" href="//x.com/l/?a=1&amp;b=2""#, "href").as_deref(), Some("//x.com/l/?a=1&b=2"));
        assert_eq!(attr(r#"a data-href="no" href='si'"#, "href").as_deref(), Some("si"));
        assert_eq!(attr("td class=result-snippet", "class").as_deref(), Some("result-snippet"));
        assert_eq!(inline_text("El <b>precio</b> de&nbsp;la luz"), "El precio de la luz");
    }

    #[test]
    fn chunks_join_short_blocks_and_split_long_ones() {
        let blocks = vec!["a".repeat(100), "b".repeat(100), "c".repeat(100)];
        let c = chunks(&blocks, 250);
        assert_eq!(c.len(), 2);
        let long = "Una frase corta. ".repeat(80);
        let c = chunks(&[long], 200);
        assert!(c.len() > 4 && c.iter().all(|x| x.chars().count() <= 220));
    }
}
