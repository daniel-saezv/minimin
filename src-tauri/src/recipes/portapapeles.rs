//! Lo que copias. Windows numera cada copia: Coma mira ese número cada
//! segundo y medio (no cuesta nada) y solo lee el texto cuando cambia, y
//! nunca si estabas en una app privada. Reglas deciden si es algo con lo
//! que puede ayudar; el modelo solo pone un título donde hace falta.
//!
//! - Una cita con día y hora → evento listo para tu calendario.
//! - Una dirección → abierta en el mapa.
//! - Un número de seguimiento → la web que dice dónde está el paquete.
//! - Un IBAN que no cuadra → aviso antes de que hagas la transferencia.
//! - Un texto en inglés → traducido si lo pides (tarjeta discreta).

use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use chrono::{Duration as Span, NaiveDateTime};
use regex_lite::Regex;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use super::{Outcome, Recipe};
use crate::brain::{BoxFuture, Turn, SYSTEM_PROMPT};
use crate::cards::{self, Action, Card};
use crate::coma::{pet_state, Coma};
use crate::fechas::{self, When};
use crate::text::{clip, fold, words};
use crate::{files, sensors};

pub struct Portapapeles;

pub const ID: &str = "portapapeles";
const EVERY: Duration = Duration::from_millis(1500);
const MAX_CHARS: usize = 2000;

impl Recipe for Portapapeles {
    fn id(&self) -> &'static str {
        ID
    }

    fn label(&self) -> Option<&'static str> {
        Some("Lo que copias")
    }

    fn hint(&self) -> &'static str {
        "Citas a tu calendario, envíos, direcciones en el mapa, IBAN que no cuadran y traducciones."
    }

    fn act<'a>(&'a self, app: &'a AppHandle, card: &'a Card, action: &'a str) -> BoxFuture<'a, Outcome> {
        Box::pin(async move {
            let d = &card.data;
            match action {
                "ics" => calendar(app, d),
                "open" => {
                    let url = d["url"].as_str().unwrap_or_default();
                    match files::open(url) {
                        Ok(()) => Outcome::Close,
                        Err(e) => Outcome::Fail(e),
                    }
                }
                "translate" => translate(app, card).await,
                "remind" => match d["at"].as_str().and_then(|s| NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").ok()) {
                    Some(at) => super::recordatorios::before_event(app, d["title"].as_str().unwrap_or("Cita"), at),
                    None => Outcome::Close,
                },
                "speak" => match crate::voz::speak(&card.body) {
                    Ok(()) => Outcome::Keep,
                    Err(e) => Outcome::Fail(e),
                },
                "copy" => match copy(&card.body) {
                    Ok(()) => Outcome::Toast("Copiado".into()),
                    Err(e) => Outcome::Fail(e),
                },
                _ => Outcome::Close,
            }
        })
    }
}

// ---------------------------------------------------------------------------
// Copiar sin que Coma se lo ofrezca a sí misma

static OWN: Mutex<Option<u64>> = Mutex::new(None);

fn hash(s: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.trim().hash(&mut h);
    h.finish()
}

/// Copia un texto para la persona. Coma no reacciona a lo que copia ella.
pub fn copy(text: &str) -> Result<(), String> {
    *OWN.lock().unwrap() = Some(hash(text));
    arboard::Clipboard::new().and_then(|mut c| c.set_text(text.to_string())).map_err(|_| "No he podido copiarlo.".to_string())
}

// ---------------------------------------------------------------------------
// Qué es lo copiado (reglas puras, con pruebas)

#[derive(Debug, PartialEq)]
pub enum Found {
    Event(When),
    Address(String),
    Tracking { code: String, url: String },
    BadIban(String),
    English,
}

static ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(calle|c/|avda\.?|avenida|av\.|plaza|pza\.?|paseo|p\.º|camino|carretera|ctra\.?|carrer|rúa|ronda|travesía|glorieta|ronda|pasaje)\s+[^\n]{2,50}?\d{1,4}").unwrap()
});
static POSTAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(0[1-9]|[1-4]\d|5[0-2])\d{3}\b").unwrap());
static UPS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b1Z[0-9A-Z]{16}\b").unwrap());
static AMAZON: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bTBA\d{12}\b").unwrap());
static UPU: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b[A-Z]{2}\d{9}[A-Z]{2}\b").unwrap());
static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b[A-Z0-9]{10,30}\b").unwrap());
static IBAN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b[A-Z]{2}\d{2}(?: ?[A-Z0-9]{4}){2,7}(?: ?[A-Z0-9]{1,4})?\b").unwrap());

/// Parece código, un registro o datos, no algo escrito por una persona.
fn looks_technical(t: &str) -> bool {
    let sym = t.chars().filter(|c| matches!(c, '{' | '}' | ';' | '=' | '<' | '>' | '[' | ']' | '_' | '\\' | '|')).count();
    sym * 25 > t.chars().count() || t.contains("://") && t.split_whitespace().count() < 3
}

/// IBAN válido según el dígito de control (ISO 13616, módulo 97).
pub fn iban_ok(iban: &str) -> bool {
    let s: String = iban.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_uppercase();
    if s.len() < 15 || s.len() > 34 || (s.starts_with("ES") && s.len() != 24) {
        return false;
    }
    let moved = format!("{}{}", &s[4..], &s[..4]);
    let mut rem: u32 = 0;
    for c in moved.chars() {
        let v = match c {
            '0'..='9' => c as u32 - '0' as u32,
            'A'..='Z' => c as u32 - 'A' as u32 + 10,
            _ => return false,
        };
        for d in v.to_string().chars() {
            rem = (rem * 10 + d.to_digit(10).unwrap()) % 97;
        }
    }
    rem == 1
}

const EN: &[&str] = &["the", "and", "is", "are", "you", "to", "of", "for", "with", "this", "that", "it", "be", "have", "will", "your", "we", "on", "in", "not", "can", "if"];
const ES: &[&str] = &["el", "la", "de", "que", "y", "en", "los", "las", "un", "una", "por", "para", "con", "es", "no", "se", "lo", "del", "al"];

pub fn is_english(t: &str) -> bool {
    let w = words(t);
    if w.len() < 15 {
        return false;
    }
    let en = w.iter().filter(|x| EN.contains(&x.as_str())).count();
    let es = w.iter().filter(|x| ES.contains(&x.as_str())).count();
    en * 5 >= w.len() && es * 3 < en
}

pub fn detect(text: &str, now: NaiveDateTime) -> Option<Found> {
    let t = text.trim();
    let n = t.chars().count();
    if !(4..=MAX_CHARS).contains(&n) || looks_technical(t) {
        return None;
    }
    let short = n <= 300 && t.lines().count() <= 6;

    // IBAN: solo si lo copiado es casi solo eso.
    if n <= 60 {
        if let Some(m) = IBAN.find(t) {
            if m.as_str().len() * 10 >= n * 7 {
                return (!iban_ok(m.as_str())).then(|| Found::BadIban(m.as_str().to_string()));
            }
        }
    }
    if short {
        let f = fold(t);
        for re in [&*UPS, &*AMAZON, &*UPU] {
            if let Some(m) = re.find(t) {
                return Some(tracking(m.as_str()));
            }
        }
        if ["seguimiento", "tracking", "envio", "paquete", "localizador"].iter().any(|k| f.contains(k)) {
            if let Some(m) = CODE.find_iter(t).find(|m| m.as_str().chars().filter(|c| c.is_ascii_digit()).count() >= 6) {
                return Some(tracking(m.as_str()));
            }
        }
        if let Some(w) = fechas::find(t, now) {
            if w.has_day && w.has_time && w.repeat.is_none() && w.at > now {
                return Some(Found::Event(w));
            }
        }
        if n <= 160 && t.lines().count() <= 4 {
            if let Some(m) = ADDRESS.find(t) {
                let whole = m.as_str().len() * 2 >= t.len() || POSTAL.is_match(t);
                if whole {
                    return Some(Found::Address(t.lines().map(str::trim).collect::<Vec<_>>().join(", ")));
                }
            }
        }
    }
    is_english(t).then_some(Found::English)
}

fn tracking(code: &str) -> Found {
    Found::Tracking { code: code.into(), url: format!("https://t.17track.net/es#nums={}", files::url_encode(code)) }
}

// ---------------------------------------------------------------------------
// El vigilante

static RUNNING: AtomicBool = AtomicBool::new(false);

pub fn start(app: &AppHandle) {
    let Some(mut last) = sensors::clipboard_sequence() else { return };
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut tick = tokio::time::interval(EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let Some(seq) = sensors::clipboard_sequence() else { continue };
            if seq == last {
                continue;
            }
            last = seq;
            let coma = app.state::<Coma>();
            if coma.paused.load(Ordering::Relaxed) || crate::settings::load(&app).muted.iter().any(|m| m == ID) {
                continue;
            }
            // Copiado en una app privada (gestor de contraseñas, ventana de incógnito…): ni se lee.
            if coma.foreground.active().is_some() && coma.visible_app(&app).is_none() {
                continue;
            }
            let Ok(text) = arboard::Clipboard::new().and_then(|mut c| c.get_text()) else { continue };
            if OWN.lock().unwrap().take_if(|h| *h == hash(&text)).is_some() {
                continue;
            }
            let now = chrono::Local::now().naive_local();
            if let Some(found) = detect(&text, now) {
                offer(&app, text.trim(), found, now).await;
            }
        }
    });
}

async fn offer(app: &AppHandle, text: &str, found: Found, now: NaiveDateTime) {
    let key = format!("copiado:{}", hash(text));
    if cards::seen(app, &key) {
        return;
    }
    let kind = match &found {
        Found::Event(_) => "evento",
        Found::Address(_) => "direccion",
        Found::Tracking { .. } => "envio",
        Found::BadIban(_) => "iban",
        Found::English => "ingles",
    };
    // Una tarjeta de cada tipo como mucho: la nueva sustituye a la vieja.
    cards::remove_where(app, |c| c.recipe == ID && c.data["kind"] == kind && !c.busy);
    let base = Card { recipe: ID.into(), source: "Lo que copiaste".into(), brain: "reglas".into(), key, expires: Some(cards::now() + 3 * 3600), ..Default::default() };
    let card = match found {
        Found::Event(w) => {
            let (title, place, brain) = event_title(app, text, &w).await;
            let mut lines = vec![fechas::describe(w.at, true, now)];
            if let Some(p) = &place {
                lines.push(p.clone());
            }
            Card {
                brain,
                title: format!("Evento listo: {title}"),
                body: "Lo tienes preparado para tu calendario, con su hora.".into(),
                lines,
                actions: vec![Action::main("ics", "Añadir al calendario"), Action::other("remind", "Avísame antes"), Action::not_now()],
                data: json!({ "kind": kind, "title": title, "place": place, "at": w.at.format("%Y-%m-%dT%H:%M").to_string() }),
                ..base
            }
        }
        Found::Address(a) => Card {
            title: "Dirección copiada".into(),
            lines: vec![a.clone()],
            actions: vec![Action::main("open", "Verla en el mapa"), Action::not_now()],
            data: json!({ "kind": kind, "url": format!("https://www.google.com/maps/search/?api=1&query={}", files::url_encode(&a)) }),
            quiet: true,
            ..base
        },
        Found::Tracking { code, url } => Card {
            title: "Número de seguimiento copiado".into(),
            lines: vec![code],
            body: "Te digo dónde está el paquete, sea de la empresa que sea.".into(),
            actions: vec![Action::main("open", "Ver dónde está"), Action::not_now()],
            data: json!({ "kind": kind, "url": url }),
            ..base
        },
        Found::BadIban(iban) => Card {
            title: "Ojo: ese IBAN no cuadra".into(),
            lines: vec![iban],
            body: "Su número de control no sale. Antes de transferir, revisa que no falte o sobre una cifra.".into(),
            actions: vec![Action::main("ok", "Gracias")],
            data: json!({ "kind": kind }),
            ..base
        },
        Found::English => Card {
            title: format!("Texto en inglés: «{}»", clip(text, 50)),
            actions: vec![Action::main("translate", "Traducir"), Action::not_now()],
            data: json!({ "kind": kind, "text": text }),
            quiet: true,
            expires: Some(cards::now() + 3600),
            ..base
        },
    };
    cards::push(app, card);
}

/// Título y lugar de la cita. El modelo pequeño con esquema; si no está,
/// lo que queda del texto al quitar la fecha.
async fn event_title(app: &AppHandle, text: &str, w: &When) -> (String, Option<String>, String) {
    let rest = w.rest(text);
    let fallback = clip(rest.lines().next().unwrap_or("Cita"), 50);
    let Some(llm) = app.state::<Coma>().brains.filler().cloned() else {
        return (fallback, None, "reglas".into());
    };
    let turns = [
        Turn::system("Sacas datos de mensajes. Respondes solo con el JSON pedido."),
        Turn::user(format!(
            "Mensaje copiado que habla de una cita o plan. Dame el título del plan en 2 a 6 palabras (sin la fecha ni la hora, por ejemplo «Cena con Laura» o «Dentista») y el lugar si lo dice (si no, cadena vacía).\n\n<<<\n{text}\n>>>"
        )),
    ];
    let schema = json!({
        "type": "object",
        "properties": { "titulo": { "type": "string", "minLength": 2, "maxLength": 50 }, "lugar": { "type": "string", "maxLength": 80 } },
        "required": ["titulo", "lugar"]
    });
    match llm.json(&turns, &schema).await {
        Ok(v) => {
            let t = v["titulo"].as_str().unwrap_or_default().trim().to_string();
            let place = v["lugar"].as_str().map(str::trim).filter(|p| p.chars().count() > 2).map(str::to_string);
            let title = if t.chars().filter(|c| c.is_alphabetic()).count() >= 2 { t } else { fallback };
            (title, place, llm.label.into())
        }
        Err(_) => (fallback, None, "reglas".into()),
    }
}

/// Escribe un .ics y lo abre: Windows lo pasa a tu app de calendario.
fn calendar(app: &AppHandle, d: &Value) -> Outcome {
    let Some(at) = d["at"].as_str().and_then(|s| NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").ok()) else {
        return Outcome::Close;
    };
    let title = d["title"].as_str().unwrap_or("Cita");
    let ics = ics(title, d["place"].as_str(), at, at + Span::hours(1));
    let Ok(dir) = app.path().app_cache_dir() else { return Outcome::Fail("No tengo dónde preparar el evento.".into()) };
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join(format!("{}.ics", files::safe_name(title)));
    if let Err(e) = std::fs::write(&file, ics) {
        return Outcome::Fail(e.to_string());
    }
    match files::open(&file.to_string_lossy()) {
        Ok(()) => Outcome::done(format!("Preparé «{title}» para tu calendario.")),
        Err(e) => Outcome::Fail(e),
    }
}

fn ics_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace(';', "\\;").replace(',', "\\,").replace('\n', "\\n")
}

pub fn ics(title: &str, place: Option<&str>, start: NaiveDateTime, end: NaiveDateTime) -> String {
    let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%SZ");
    let mut s = String::from("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Minimin//Coma//ES\r\nBEGIN:VEVENT\r\n");
    s += &format!("UID:{}-{}@minimin\r\nDTSTAMP:{stamp}\r\n", start.format("%Y%m%dT%H%M"), hash(title));
    s += &format!("DTSTART:{}\r\nDTEND:{}\r\n", start.format("%Y%m%dT%H%M%S"), end.format("%Y%m%dT%H%M%S"));
    s += &format!("SUMMARY:{}\r\n", ics_escape(title));
    if let Some(p) = place.filter(|p| !p.is_empty()) {
        s += &format!("LOCATION:{}\r\n", ics_escape(p));
    }
    s += "BEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:Recordatorio\r\nTRIGGER:-PT30M\r\nEND:VALARM\r\n";
    s += "END:VEVENT\r\nEND:VCALENDAR\r\n";
    s
}

/// Traduce con el modelo que escribe; la traducción llega a la tarjeta.
async fn translate(app: &AppHandle, card: &Card) -> Outcome {
    let Some(llm) = app.state::<Coma>().brains.writer().cloned() else {
        return Outcome::Fail("Todavía estoy aprendiendo a escribir.".into());
    };
    let text = card.data["text"].as_str().unwrap_or_default();
    let turns = [
        Turn::system(format!("{SYSTEM_PROMPT} Ahora traduces al español de España, natural y fiel, sin añadir nada.")),
        Turn::user(format!("Tradúcelo al español:\n\n{text}")),
    ];
    let id = card.id;
    cards::update(app, id, |c| {
        c.body.clear();
        c.brain = llm.label.into();
    });
    pet_state(app, "thinking");
    let a = app.clone();
    let result = llm.stream(&turns, Box::new(move |t: &str| {
        let t = t.to_string();
        cards::update(&a, id, |c| c.body.push_str(&t));
    }));
    let result = result.await;
    pet_state(app, "idle");
    match result {
        Ok(out) => {
            cards::update_saved(app, id, |c| {
                c.title = "Traducido del inglés".into();
                c.body = out.trim().to_string();
                c.actions = vec![Action::main("copy", "Copiar"), Action::other("speak", "Leer en voz alta"), Action::other("ok", "Vale")];
                c.expires = Some(cards::now() + 3 * 3600);
            });
            Outcome::Keep
        }
        Err(_) => Outcome::Fail("Uy, me he liado traduciendo. ¿Lo intento otra vez?".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn now() -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, 5).unwrap().and_hms_opt(13, 18, 0).unwrap()
    }

    fn kind(t: &str) -> &'static str {
        match detect(t, now()) {
            Some(Found::Event(_)) => "evento",
            Some(Found::Address(_)) => "direccion",
            Some(Found::Tracking { .. }) => "envio",
            Some(Found::BadIban(_)) => "iban",
            Some(Found::English) => "ingles",
            None => "nada",
        }
    }

    #[test]
    fn events() {
        assert_eq!(kind("¿Cenamos el jueves 10 a las 21:00 en La Tagliatella de Princesa?"), "evento");
        assert_eq!(kind("Te confirmamos tu cita con el dentista el 14/12 a las 10:30"), "evento");
        assert_eq!(kind("el jueves"), "nada");
        assert_eq!(kind("a las 18:00"), "nada");
        assert_eq!(kind("ayer a las 10 fue la reunión"), "nada");
    }

    #[test]
    fn addresses() {
        assert_eq!(kind("Calle del Pez 4, 28004 Madrid"), "direccion");
        assert_eq!(kind("C/ Alcalá 245"), "direccion");
        assert_eq!(kind("Avda. de América 12, 3ºB"), "direccion");
        assert_eq!(kind("La calle estaba llena de gente"), "nada");
    }

    #[test]
    fn tracking_numbers() {
        assert_eq!(kind("1Z999AA10123456784"), "envio");
        assert_eq!(kind("Tu envío RR123456785ES ya está en camino"), "envio");
        assert_eq!(kind("TBA123456789012"), "envio");
        assert_eq!(kind("Número de seguimiento: 0082736451209"), "envio");
        assert_eq!(kind("Pedido 4051234567"), "nada");
    }

    #[test]
    fn ibans() {
        assert!(iban_ok("ES91 2100 0418 4502 0005 1332"));
        assert!(!iban_ok("ES91 2100 0418 4502 0005 1333"));
        assert_eq!(kind("ES91 2100 0418 4502 0005 1332"), "nada");
        assert_eq!(kind("ES91 2100 0418 4502 0005 1333"), "iban");
        assert_eq!(kind("IBAN: ES9121000418450200051333"), "iban");
    }

    #[test]
    fn english_prose_but_not_code() {
        assert_eq!(kind("Thank you for your order. We will let you know when your package is on the way and you can track it in the app."), "ingles");
        assert_eq!(kind("Gracias por tu pedido. Te avisaremos cuando el paquete esté en camino y podrás seguirlo desde la app de la tienda."), "nada");
        assert_eq!(kind("fn main() { let x = vec![1, 2, 3]; for i in x { println!(\"{i}\"); } } // the end is near and it is here"), "nada");
    }

    #[test]
    fn the_ics_is_valid() {
        let at = now() + Span::days(5);
        let s = ics("Cena, con Laura", Some("Casa"), at, at + Span::hours(1));
        assert!(s.contains("SUMMARY:Cena\\, con Laura\r\n"));
        assert!(s.contains("DTSTART:20261210T131800\r\n"));
        assert!(s.starts_with("BEGIN:VCALENDAR") && s.ends_with("END:VCALENDAR\r\n"));
    }
}
