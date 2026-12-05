//! Buscar sin cuentas ni claves: DuckDuckGo en su versión HTML (y la
//! «lite» si la primera falla) y, como último recurso, el buscador de
//! Wikipedia. Solo sale la consulta; nada de lo copiado ni de tu pantalla.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::extraer::{attr, inline_text};

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub title: String,
    pub url: String,
    pub snippet: String,
}

/// Navegador corriente: las versiones HTML de los buscadores devuelven
/// otra cosa (o nada) a clientes que no lo parecen.
pub const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:133.0) Gecko/20100101 Firefox/133.0";

pub fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(8))
        .build()
        .unwrap_or_default()
}

/// Codifica para una URL o un formulario.
pub fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => match ((b[i + 1] as char).to_digit(16), (b[i + 2] as char).to_digit(16)) {
                (Some(h), Some(l)) => {
                    out.push((h * 16 + l) as u8);
                    i += 3;
                    continue;
                }
                _ => out.push(b'%'),
            },
            b'+' => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Los enlaces de DuckDuckGo pasan por su redirección `/l/?uddg=<url>`.
fn real_url(href: &str) -> Option<String> {
    let url = match href.find("uddg=") {
        Some(i) => decode(href[i + 5..].split('&').next().unwrap_or_default()),
        None if href.starts_with("//") => format!("https:{href}"),
        None => href.to_string(),
    };
    // Anuncios y enlaces internos del buscador.
    let internal = url.contains("duckduckgo.com/y.js") || url.contains("ad_domain=") || url.contains("bing.com/aclick");
    (url.starts_with("http") && !internal).then_some(url)
}

/// Resultados de html.duckduckgo.com: `a.result__a` y `.result__snippet`.
pub fn parse_ddg_html(html: &str) -> Vec<Hit> {
    parse_anchors(html, "result__a", "result__snippet")
}

/// Resultados de lite.duckduckgo.com: `a.result-link` y `td.result-snippet`.
pub fn parse_ddg_lite(html: &str) -> Vec<Hit> {
    parse_anchors(html, "result-link", "result-snippet")
}

/// Recorre las etiquetas y empareja cada enlace de resultado con el
/// fragmento que le sigue (antes del siguiente enlace).
fn parse_anchors(html: &str, link_class: &str, snippet_class: &str) -> Vec<Hit> {
    let mut hits: Vec<Hit> = Vec::new();
    let mut rest = html;
    while let Some(i) = rest.find('<') {
        rest = &rest[i + 1..];
        let Some(end) = rest.find('>') else { break };
        let tag = &rest[..end];
        let body_start = &rest[end + 1..];
        let Some(class) = attr(tag, "class") else { continue };
        let classes: Vec<&str> = class.split_whitespace().collect();
        let name: String = tag.chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
        if classes.contains(&link_class) && name == "a" {
            let inner = body_start.split("</a>").next().unwrap_or_default();
            let title = inline_text(inner);
            if let Some(url) = attr(tag, "href").and_then(|h| real_url(&h)) {
                if !title.is_empty() && !hits.iter().any(|h| h.url == url) {
                    hits.push(Hit { title, url, snippet: String::new() });
                }
            }
        } else if classes.contains(&snippet_class) {
            let close = format!("</{name}>");
            let inner = body_start.split(close.as_str()).next().unwrap_or_default();
            if let Some(last) = hits.last_mut().filter(|h| h.snippet.is_empty()) {
                last.snippet = inline_text(inner);
            }
        }
    }
    hits
}

/// La API de búsqueda de Wikipedia en español.
pub fn parse_wikipedia(json: &str) -> Vec<Hit> {
    let v: Value = serde_json::from_str(json).unwrap_or_default();
    v["query"]["search"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|r| {
                    let title = r["title"].as_str()?.to_string();
                    let url = format!("https://es.wikipedia.org/wiki/{}", encode(&title.replace(' ', "_")).replace("%2F", "/"));
                    Some(Hit { snippet: inline_text(r["snippet"].as_str().unwrap_or_default()), title, url })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Como mucho una consulta cada segundo y medio a DuckDuckGo: si notan
/// ráfagas, dejan de contestar un rato.
static LAST: Mutex<Option<Instant>> = Mutex::new(None);
const GAP: Duration = Duration::from_millis(1500);

async fn polite() {
    let wait = {
        let mut last = LAST.lock().unwrap();
        let now = Instant::now();
        let wait = last.map(|t| (t + GAP).saturating_duration_since(now)).unwrap_or_default();
        *last = Some(now + wait);
        wait
    };
    if !wait.is_zero() {
        tokio::time::sleep(wait).await;
    }
}

/// Qué buscador respondió (para la tarjeta y las pruebas).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Engine {
    DuckDuckGo,
    DuckDuckGoLite,
    Wikipedia,
}

impl Engine {
    pub fn name(self) -> &'static str {
        match self {
            Engine::DuckDuckGo | Engine::DuckDuckGoLite => "DuckDuckGo",
            Engine::Wikipedia => "Wikipedia",
        }
    }
}

async fn ddg(client: &reqwest::Client, url: &str, query: &str) -> Result<String, String> {
    polite().await;
    let resp = client
        .post(url)
        .header("content-type", "application/x-www-form-urlencoded")
        .header("accept-language", "es-ES,es;q=0.9")
        .header("referer", url)
        .body(format!("q={}&kl=es-es", encode(query)))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let status = resp.status();
    // 202: «demasiadas consultas», un bloqueo suave que se pasa solo.
    if status.as_u16() != 200 {
        return Err(format!("DuckDuckGo respondió {status}"));
    }
    resp.text().await.map_err(|e| e.to_string())
}

/// Busca y devuelve hasta `max` resultados, con el buscador que respondió.
pub async fn search(client: &reqwest::Client, query: &str, max: usize) -> Result<(Engine, Vec<Hit>), String> {
    let mut errors = Vec::new();
    match ddg(client, "https://html.duckduckgo.com/html/", query).await {
        Ok(html) => {
            let hits = parse_ddg_html(&html);
            if !hits.is_empty() {
                return Ok((Engine::DuckDuckGo, hits.into_iter().take(max).collect()));
            }
            errors.push("DuckDuckGo sin resultados".to_string());
        }
        Err(e) => errors.push(e),
    }
    match ddg(client, "https://lite.duckduckgo.com/lite/", query).await {
        Ok(html) => {
            let hits = parse_ddg_lite(&html);
            if !hits.is_empty() {
                return Ok((Engine::DuckDuckGoLite, hits.into_iter().take(max).collect()));
            }
            errors.push("DuckDuckGo lite sin resultados".to_string());
        }
        Err(e) => errors.push(e),
    }
    // Wikipedia no entiende preguntas: solo las palabras importantes.
    let url = format!("https://es.wikipedia.org/w/api.php?action=query&list=search&format=json&utf8=1&srlimit={max}&srsearch={}", encode(&super::keywords(query)));
    match client.get(url).send().await {
        Ok(r) if r.status().is_success() => {
            let hits = parse_wikipedia(&r.text().await.unwrap_or_default());
            if !hits.is_empty() {
                return Ok((Engine::Wikipedia, hits));
            }
            errors.push("Wikipedia sin resultados".into());
        }
        Ok(r) => errors.push(format!("Wikipedia respondió {}", r.status())),
        Err(e) => errors.push(e.to_string()),
    }
    Err(errors.join("; "))
}

/// Tope de lo que se descarga de una página: las noticias caben de sobra.
const MAX_PAGE: usize = 1_500_000;

/// Descarga una página HTML (o texto). `None` si no es texto o no llega.
pub async fn fetch(client: &reqwest::Client, url: &str) -> Option<String> {
    use futures_util::StreamExt;
    let resp = client.get(url).header("accept-language", "es-ES,es;q=0.9").header("accept", "text/html,text/plain;q=0.9").send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let ct = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("text/html").to_ascii_lowercase();
    if !(ct.contains("html") || ct.contains("text/plain")) {
        return None;
    }
    let latin1 = ct.contains("iso-8859-1") || ct.contains("windows-1252");
    let mut body = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.ok()?;
        body.extend_from_slice(&chunk);
        if body.len() > MAX_PAGE {
            break;
        }
    }
    Some(if latin1 { body.iter().map(|&b| b as char).collect() } else { String::from_utf8_lossy(&body).into_owned() })
}

/// «elpais.com» de «https://www.elpais.com/x».
pub fn site(url: &str) -> String {
    let host = url.split("://").nth(1).unwrap_or(url).split(['/', '?', '#']).next().unwrap_or_default();
    host.trim_start_matches("www.").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const DDG: &str = r#"<div class="result results_links results_links_deep result--ad"><div class="links_main links_deep result__body">
<h2 class="result__title"><a rel="nofollow" class="result__a" href="https://duckduckgo.com/y.js?ad_domain=tienda.com&amp;u3=x">Compra luz barata</a></h2>
<a class="result__snippet" href="x">Anuncio</a></div></div>
<div class="result results_links results_links_deep web-result "><div class="links_main links_deep result__body">
<h2 class="result__title"><a rel="nofollow" class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Ftarifaluzhora.es%2F%3Fdia%3Dhoy&amp;rut=abc">Precio de la <b>luz</b> hoy</a></h2>
<div class="result__extras"><a class="result__url" href="x">tarifaluzhora.es</a></div>
<a class="result__snippet" href="//duckduckgo.com/l/?uddg=x">El <b>precio</b> medio de hoy es 0,12&nbsp;€/kWh.</a></div></div>
<div class="result results_links web-result "><h2 class="result__title"><a rel="nofollow" class="result__a" href="https://www.ree.es/es/datos">REE · Datos</a></h2></div>"#;

    #[test]
    fn reads_duckduckgo_and_skips_ads() {
        let hits = parse_ddg_html(DDG);
        assert_eq!(hits.len(), 2, "{hits:?}");
        assert_eq!(hits[0].url, "https://tarifaluzhora.es/?dia=hoy");
        assert_eq!(hits[0].title, "Precio de la luz hoy");
        assert_eq!(hits[0].snippet, "El precio medio de hoy es 0,12 €/kWh.");
        assert_eq!(hits[1].url, "https://www.ree.es/es/datos");
        assert_eq!(hits[1].snippet, "");
    }

    #[test]
    fn reads_duckduckgo_lite() {
        let html = r#"<table><tr><td>1.&nbsp;</td><td><a rel="nofollow" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fes.wikipedia.org%2Fwiki%2FRust&amp;rut=x" class='result-link'>Rust - Wikipedia</a></td></tr>
<tr><td></td><td class='result-snippet'>Rust es un lenguaje de <b>programación</b>.</td></tr></table>"#;
        let hits = parse_ddg_lite(html);
        assert_eq!(hits, vec![Hit { title: "Rust - Wikipedia".into(), url: "https://es.wikipedia.org/wiki/Rust".into(), snippet: "Rust es un lenguaje de programación.".into() }]);
    }

    #[test]
    fn reads_wikipedia() {
        let json = r#"{"query":{"search":[{"title":"Ada Lovelace","snippet":"<span class=\"searchmatch\">Ada</span> fue una matemática"}]}}"#;
        let hits = parse_wikipedia(json);
        assert_eq!(hits[0].url, "https://es.wikipedia.org/wiki/Ada_Lovelace");
        assert_eq!(hits[0].snippet, "Ada fue una matemática");
    }

    #[test]
    fn encodes_and_sites() {
        assert_eq!(encode("precio luz €"), "precio+luz+%E2%82%AC");
        assert_eq!(decode("https%3A%2F%2Fa.es%2F%C3%B1"), "https://a.es/ñ");
        assert_eq!(decode("100%"), "100%");
        assert_eq!(site("https://www.elpais.com/economia/x.html?a=1"), "elpais.com");
    }

    /// Contra los buscadores de verdad (lo ejecuta la CI).
    #[tokio::test]
    #[ignore]
    async fn real_search() {
        let c = client();
        for q in ["precio de la luz hoy", "quién es Ada Lovelace", "horario Museo del Prado"] {
            let t0 = Instant::now();
            match search(&c, q, 5).await {
                Ok((engine, hits)) => {
                    println!("WEB «{q}» · {} · {} resultados · {:.1}s", engine.name(), hits.len(), t0.elapsed().as_secs_f32());
                    for h in hits.iter().take(3) {
                        println!("  - {} · {}", h.title, site(&h.url));
                    }
                }
                Err(e) => println!("WEB «{q}» falló: {e}"),
            }
        }
    }
}
