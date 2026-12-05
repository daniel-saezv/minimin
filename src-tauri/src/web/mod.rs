//! Coma busca en internet. El código busca, descarga dos o tres páginas,
//! saca su texto y elige los trozos que responden; el modelo solo los
//! resume citando de dónde sale cada cosa. Qué se busca y cuándo, lo
//! decide `decidir`, nunca el modelo.
//!
//! Lo único que sale del equipo es la consulta (y la descarga de las
//! páginas que se leen). La inteligencia sigue siendo local.

pub mod buscador;
pub mod decidir;
pub mod extraer;
pub mod tiempo;

use chrono::{Datelike, NaiveDateTime, Timelike};
use futures_util::future::join_all;

use crate::brain::embed::Embedder;
use crate::text::{clip, words};
use buscador::{Engine, Hit};

/// Una fuente ya leída, lista para el modelo y para la tarjeta.
#[derive(Debug, Clone)]
pub struct Source {
    pub title: String,
    pub url: String,
    pub site: String,
    /// Los trozos que mejor responden, en el orden de la página.
    pub text: String,
}

/// Cuántas fuentes llegan al modelo y cuánto de cada una. Unos 700
/// tokens en total: menos que leer hace la respuesta más corta y rápida.
pub const SOURCES: usize = 3;
const PER_SOURCE: usize = 800;
const CHUNK: usize = 380;
/// Cuántas páginas se intentan leer a la vez (algunas fallan o son solo JS).
const TRY_PAGES: usize = 5;

/// Palabras vacías: no cuentan para elegir trozos.
const STOP: &[&str] = &[
    "el", "la", "los", "las", "un", "una", "unos", "unas", "de", "del", "al", "a", "en", "y", "o", "que", "es", "son", "por", "para", "con",
    "sin", "se", "su", "sus", "lo", "le", "les", "mi", "mis", "tu", "tus", "me", "te", "hay", "como", "cual", "cuales", "quien", "cuando",
    "donde", "cuanto", "cuanta", "cuantos", "cuantas", "este", "esta", "esto", "hoy", "ya", "mas", "muy", "pero", "si", "no", "the", "of",
];

fn key_terms(q: &str) -> Vec<String> {
    words(q).into_iter().filter(|w| w.chars().count() > 1 && !STOP.contains(&w.as_str())).map(|w| w.chars().take(5).collect()).collect()
}

/// Cuántas palabras de la pregunta salen en el trozo (por su principio).
pub fn overlap(terms: &[String], chunk: &str) -> f32 {
    if terms.is_empty() {
        return 0.0;
    }
    let cw: Vec<String> = words(chunk).into_iter().map(|w| w.chars().take(5).collect()).collect();
    let hits = terms.iter().filter(|t| cw.contains(t)).count() as f32;
    // Los números ayudan: precios, horas, fechas, resultados.
    let digits = chunk.chars().filter(char::is_ascii_digit).count().min(12) as f32 / 60.0;
    hits / terms.len() as f32 + digits
}

/// Cuántas palabras importantes de la pregunta salen en el texto.
fn overlap_words(terms: &[String], text: &str) -> usize {
    let cw: Vec<String> = words(text).into_iter().map(|w| w.chars().take(5).collect()).collect();
    terms.iter().filter(|t| cw.contains(t)).count()
}

/// Las palabras importantes, tal cual (para buscadores sin lenguaje
/// natural, como Wikipedia): «¿Quién es Pedro Duque?» → «Pedro Duque».
pub fn keywords(q: &str) -> String {
    q.split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|w| !w.is_empty() && !STOP.contains(&crate::text::fold(w).as_str()))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Elige los mejores trozos de cada página (con el buscador de significado
/// si está, si no por palabras) y los deja en el orden de la página.
async fn pick(query: &str, pages: Vec<(Hit, Option<extraer::Page>)>, emb: Option<&Embedder>) -> Vec<Source> {
    let terms = key_terms(query);
    let mut all: Vec<(usize, usize, String)> = Vec::new();
    for (p, (_, page)) in pages.iter().enumerate() {
        if let Some(page) = page {
            for (i, c) in extraer::chunks(&page.blocks, CHUNK).into_iter().take(40).enumerate() {
                all.push((p, i, c));
            }
        }
    }
    let mut scores: Vec<f32> = all.iter().map(|(_, _, c)| overlap(&terms, c)).collect();
    if let Some(emb) = emb.filter(|_| !all.is_empty()) {
        let mut texts = vec![query.to_string()];
        texts.extend(all.iter().map(|(_, _, c)| c.clone()));
        if let Ok(v) = emb.embed(&texts).await {
            for (i, s) in scores.iter_mut().enumerate() {
                *s = crate::brain::embed::cosine(&v[0], &v[i + 1]) + *s * 0.15;
            }
        }
    }
    let mut out = Vec::new();
    for (p, (hit, _)) in pages.iter().enumerate() {
        let mut mine: Vec<(usize, f32, &String)> = all.iter().zip(&scores).filter(|((pp, _, _), _)| *pp == p).map(|((_, i, c), s)| (*i, *s, c)).collect();
        mine.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut chosen: Vec<(usize, &String)> = Vec::new();
        let mut len = 0;
        for (i, _, c) in &mine {
            if len + c.chars().count() > PER_SOURCE && !chosen.is_empty() {
                break;
            }
            len += c.chars().count();
            chosen.push((*i, c));
        }
        chosen.sort_by_key(|(i, _)| *i);
        let mut text = chosen.into_iter().map(|(_, c)| c.as_str()).collect::<Vec<_>>().join(" … ");
        // Sin texto legible (solo JS, muro de pago…): al menos el fragmento.
        if text.is_empty() {
            text = hit.snippet.clone();
        } else if !hit.snippet.is_empty() && !text.contains(&hit.snippet) {
            text = format!("{} {}", hit.snippet, text);
        }
        if text.chars().count() < 40 {
            continue;
        }
        // Que hable de lo que preguntas: al menos un tercio de las palabras
        // importantes (por su principio) en el título o en lo elegido.
        if terms.len() >= 2 && overlap_words(&terms, &format!("{} {text}", hit.title)) * 3 < terms.len() {
            continue;
        }
        out.push(Source { title: hit.title.clone(), url: hit.url.clone(), site: buscador::site(&hit.url), text: clip(&text, PER_SOURCE + 200) });
        if out.len() == SOURCES {
            break;
        }
    }
    out
}

/// Lee las páginas a la vez. Cada resultado se queda con la dirección a la
/// que llevó de verdad (Brave pasa por su redirección).
async fn read_pages(client: &reqwest::Client, hits: Vec<Hit>) -> Vec<(Hit, Option<extraer::Page>)> {
    join_all(hits.into_iter().map(|mut h| async move {
        let page = buscador::fetch(client, &h.url).await.map(|(url, html)| {
            h.url = url;
            extraer::page(&html)
        });
        (h, page)
    }))
    .await
}

/// Busca, lee y elige. `Err` si no hay red o ningún buscador responde.
pub async fn gather(client: &reqwest::Client, query: &str, emb: Option<&Embedder>) -> Result<(Engine, Vec<Source>), String> {
    let (engine, hits) = buscador::search(client, query, 8).await?;
    let try_hits: Vec<Hit> = hits.into_iter().filter(|h| !skip_site(&h.url)).take(TRY_PAGES).collect();
    let pages = read_pages(client, try_hits).await;
    // Sin página (no se pudo leer) y aún con la redirección del buscador: fuera.
    let pages: Vec<_> = pages.into_iter().filter(|(h, p)| (p.is_some() || !h.url.contains("search.brave.com")) && !skip_site(&h.url)).collect();
    let sources = pick(query, pages, emb).await;
    if sources.is_empty() {
        return Err("no he encontrado nada legible".into());
    }
    Ok((engine, sources))
}

/// Webs que no se dejan leer sin sesión o sin JavaScript.
fn skip_site(url: &str) -> bool {
    let s = buscador::site(url);
    ["youtube.com", "facebook.com", "instagram.com", "x.com", "twitter.com", "tiktok.com", "linkedin.com", "pinterest.", "reddit.com"]
        .iter()
        .any(|b| s == *b || s.ends_with(&format!(".{b}")) || s.starts_with(b))
}

/// Lee una dirección concreta (la que pegas o copias).
pub async fn read_url(client: &reqwest::Client, url: &str, question: &str, emb: Option<&Embedder>) -> Result<Source, String> {
    let (url, html) = buscador::fetch(client, url).await.ok_or("no he podido abrir esa página")?;
    let url = url.as_str();
    let page = extraer::page(&html);
    let title = if page.title.is_empty() { buscador::site(url) } else { page.title.clone() };
    let hit = Hit { title, url: url.to_string(), snippet: String::new() };
    // Para «resúmela» interesa el principio; para una pregunta, lo que responde.
    let q = if words(question).len() <= 3 { page.title.clone() } else { question.to_string() };
    let mut s = pick(&q, vec![(hit, Some(page))], emb).await;
    s.pop().ok_or_else(|| "esa página no tiene texto que pueda leer".into())
}

const WEEKDAYS: [&str; 7] = ["lunes", "martes", "miércoles", "jueves", "viernes", "sábado", "domingo"];
const MONTHS: [&str; 12] = ["enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre", "octubre", "noviembre", "diciembre"];

/// «sábado, 5 de diciembre de 2026, 21:04».
pub fn today_es(now: NaiveDateTime) -> String {
    format!(
        "{}, {} de {} de {}, {}:{:02}",
        WEEKDAYS[now.weekday().num_days_from_monday() as usize],
        now.day(),
        MONTHS[now.month0() as usize],
        now.year(),
        now.hour(),
        now.minute()
    )
}

/// El mensaje para el modelo: la fecha, lo encontrado numerado y la
/// pregunta. La tarea (resumir citando) va con los datos, no en el
/// propósito de Coma.
pub fn compose(sources: &[Source], question: &str, now: NaiveDateTime) -> String {
    let mut s = format!("Esto es lo que he encontrado en internet (hoy es {}):\n\n", today_es(now));
    for (i, src) in sources.iter().enumerate() {
        s.push_str(&format!("[{}] {} — {}\n{}\n\n", i + 1, src.title, src.site, src.text));
    }
    s.push_str("Con eso, contesta a mi pregunta. Cita de dónde sale cada dato así: [1]. Si ahí no está la respuesta, dímelo.\n\n");
    s.push_str("Mi pregunta: ");
    s.push_str(question.trim());
    s
}

/// Línea de la tarjeta para cada fuente: «1 · elpais.com · Título».
pub fn source_line(i: usize, s: &Source) -> String {
    format!("{} · {} · {}", i + 1, s.site, clip(&s.title, 70))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlap_prefers_the_answer() {
        let t = key_terms("¿A qué hora abre el Museo del Prado?");
        let good = overlap(&t, "El Museo del Prado abre de lunes a sábado de 10:00 a 20:00.");
        let bad = overlap(&t, "Suscríbete a nuestro boletín para recibir novedades.");
        assert!(good > bad);
    }

    #[tokio::test]
    async fn picks_best_chunks_per_page_in_order() {
        let page = extraer::Page {
            title: "Prado".into(),
            blocks: vec![
                "Bienvenido a la web oficial del museo, con toda la información para tu visita.".into(),
                "Horario: el Museo del Prado abre de lunes a sábado de 10:00 a 20:00 y domingos de 10:00 a 19:00.".into(),
                "La entrada general cuesta 15 euros y es gratuita las dos últimas horas del día.".into(),
            ],
        };
        let hit = Hit { title: "Museo del Prado".into(), url: "https://www.museodelprado.es/visita".into(), snippet: String::new() };
        let empty = Hit { title: "Horario del Prado".into(), url: "https://x.com/a".into(), snippet: "Solo un fragmento corto del buscador, que sirve igual.".into() };
        let other = Hit { title: "Arroyo de la Luz".into(), url: "https://y.es".into(), snippet: "Un municipio de Cáceres que no tiene nada que ver con esto.".into() };
        let out = pick("horario museo del prado", vec![(hit, Some(page)), (empty, None), (other, None)], None).await;
        // La que no habla de lo preguntado se queda fuera.
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].site, "museodelprado.es");
        assert!(out[0].text.contains("10:00 a 20:00"));
        assert_eq!(out[1].text, "Solo un fragmento corto del buscador, que sirve igual.");
    }

    #[test]
    fn composes_with_date_and_numbers() {
        let now = NaiveDateTime::parse_from_str("2026-12-05T21:04", "%Y-%m-%dT%H:%M").unwrap();
        assert_eq!(today_es(now), "sábado, 5 de diciembre de 2026, 21:04");
        let s = Source { title: "T".into(), url: "https://a.es".into(), site: "a.es".into(), text: "dato".into() };
        let m = compose(&[s.clone()], "¿pregunta?", now);
        assert!(m.starts_with("Esto es lo que he encontrado en internet (hoy es sábado"));
        assert!(m.contains("[1] T — a.es\ndato"));
        assert!(m.ends_with("Mi pregunta: ¿pregunta?"));
        assert_eq!(keywords("¿Quién es Pedro Duque?"), "Pedro Duque");
        assert_eq!(source_line(0, &s), "1 · a.es · T");
        assert!(skip_site("https://www.youtube.com/watch?v=1"));
        assert!(!skip_site("https://elpais.com"));
    }

    /// Busca y lee de verdad (lo ejecuta la CI).
    #[tokio::test]
    #[ignore]
    async fn real_gather() {
        let c = buscador::client();
        for q in ["horario del Museo del Prado", "precio de la luz hoy", "quién es Pedro Duque"] {
            let t0 = std::time::Instant::now();
            match gather(&c, q, None).await {
                Ok((e, s)) => {
                    println!("LEER «{q}» · {} · {} fuentes · {:.1}s", e.name(), s.len(), t0.elapsed().as_secs_f32());
                    for (i, src) in s.iter().enumerate() {
                        println!("  {} :: {}", source_line(i, src), clip(&src.text, 160));
                    }
                }
                Err(e) => println!("LEER «{q}» falló: {e}"),
            }
        }
    }

    /// De la pregunta a la respuesta con fuentes, con los modelos de
    /// verdad (lo ejecuta la CI): cuánto tarda cada paso.
    #[tokio::test]
    #[ignore]
    async fn real_answer() {
        use crate::brain::{Turn, SYSTEM_PROMPT};
        let c = buscador::client();
        let now = chrono::Local::now().naive_local();
        for q in ["¿A qué hora abre el Museo del Prado los domingos?", "¿Quién es Pedro Duque?", "¿Cuál es el salario mínimo en España?"] {
            let t0 = std::time::Instant::now();
            let query = decidir::query(q);
            let sources = match gather(&c, &query, None).await {
                Ok((_, s)) => s,
                Err(e) => {
                    println!("RESPUESTA «{q}»: no se pudo buscar ({e})");
                    continue;
                }
            };
            let read = t0.elapsed().as_secs_f32();
            for spec in crate::model::TEXT_MODELS {
                let Some(llm) = crate::brain::tests::llm_for(spec) else { continue };
                let t1 = std::time::Instant::now();
                let msgs = [Turn::system(SYSTEM_PROMPT), Turn::user(compose(&sources, q, now))];
                let a = llm.write(&msgs).await.expect("respuesta");
                println!(
                    "RESPUESTA {} «{q}» · buscar y leer {read:.1}s · escribir {:.1}s\n    {}\n    fuentes: {}",
                    spec.short,
                    t1.elapsed().as_secs_f32(),
                    a.replace('\n', " ⏎ "),
                    sources.iter().map(|s| s.site.as_str()).collect::<Vec<_>>().join(", ")
                );
                llm.server.stop();
            }
        }
    }
}
