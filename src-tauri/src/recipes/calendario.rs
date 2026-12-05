//! Tu calendario, solo lectura, por su dirección iCal secreta (Google
//! Calendar, Outlook, iCloud…): sin cuentas ni claves. Coma lo descarga
//! cada 15 minutos, guarda una copia para cuando no haya red, y diez
//! minutos antes de cada evento te deja una tarjeta con «Unirme» si tiene
//! enlace de videollamada.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use chrono::{Duration as Span, NaiveDateTime};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::AppHandle;

use super::{Outcome, Recipe};
use crate::brain::BoxFuture;
use crate::cards::{self, Action, Card};
use crate::ical::{self, Event};
use crate::{files, settings};

pub struct Calendario;

pub const ID: &str = "calendario";
const REFRESH: Duration = Duration::from_secs(15 * 60);
const HEADS_UP: i64 = 10;

#[derive(Default, Serialize, Deserialize)]
struct Cache {
    events: Vec<Event>,
    /// Cuándo se leyó bien por última vez (unix).
    fetched: i64,
}

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);
static FETCH_NOW: AtomicBool = AtomicBool::new(false);

impl Recipe for Calendario {
    fn id(&self) -> &'static str {
        ID
    }

    fn label(&self) -> Option<&'static str> {
        Some("Antes de cada evento")
    }

    fn hint(&self) -> &'static str {
        "Aviso unos minutos antes, con «Unirme» si es una videollamada y los archivos que encajan."
    }

    fn act<'a>(&'a self, app: &'a AppHandle, card: &'a Card, action: &'a str) -> BoxFuture<'a, Outcome> {
        Box::pin(async move {
            match action {
                "join" => match files::open(card.data["link"].as_str().unwrap_or_default()) {
                    Ok(()) => Outcome::done(format!("Te uní a «{}».", card.data["title"].as_str().unwrap_or_default())),
                    Err(e) => Outcome::Fail(e),
                },
                "map" => {
                    let q = card.data["location"].as_str().unwrap_or_default();
                    match files::open(&format!("https://www.google.com/maps/search/?api=1&query={}", files::url_encode(q))) {
                        Ok(()) => Outcome::Keep,
                        Err(e) => Outcome::Fail(e),
                    }
                }
                a if a.starts_with("file:") => {
                    let i: usize = a[5..].parse().unwrap_or(0);
                    match card.data["files"].get(i).and_then(|f| f.as_str()) {
                        Some(f) => match files::open(f) {
                            Ok(()) => Outcome::Keep,
                            Err(e) => Outcome::Fail(e),
                        },
                        None => Outcome::Keep,
                    }
                }
                "disconnect" => {
                    let mut s = settings::load(app);
                    s.calendars.clear();
                    settings::save(app, &s);
                    *CACHE.lock().unwrap() = Some(Cache::default());
                    files::save_json(files::data_file(app, "calendario.json").as_deref(), &Cache::default());
                    Outcome::done("Desconecté tu calendario.")
                }
                _ => Outcome::Close,
            }
        })
    }
}

fn cache_path(app: &AppHandle) -> Option<std::path::PathBuf> {
    files::data_file(app, "calendario.json")
}

/// Eventos entre dos momentos (de la copia guardada).
pub fn events(app: &AppHandle, from: NaiveDateTime, to: NaiveDateTime) -> Vec<Event> {
    let mut g = CACHE.lock().unwrap();
    let c = g.get_or_insert_with(|| files::load_json(cache_path(app).as_deref()));
    c.events.iter().filter(|e| e.end > from && e.start < to).cloned().collect()
}

pub fn connected(app: &AppHandle) -> bool {
    !settings::load(app).calendars.is_empty()
}

async fn fetch(url: &str, from: NaiveDateTime, to: NaiveDateTime) -> Result<Vec<Event>, String> {
    let client = reqwest::Client::builder().timeout(Duration::from_secs(25)).build().map_err(|e| e.to_string())?;
    let resp = client.get(url).send().await.map_err(|_| "no he podido conectar".to_string())?;
    if !resp.status().is_success() {
        return Err(format!("el servidor dice {}", resp.status().as_u16()));
    }
    let text = resp.text().await.map_err(|e| e.to_string())?;
    if !text.contains("BEGIN:VCALENDAR") {
        return Err("eso no es un calendario iCal".into());
    }
    Ok(ical::parse(&text, from, to))
}

async fn refresh(app: &AppHandle) -> Result<usize, String> {
    let urls = settings::load(app).calendars;
    let now = chrono::Local::now().naive_local();
    let (from, to) = (now - Span::days(1), now + Span::days(8));
    let mut all = Vec::new();
    for u in &urls {
        all.extend(fetch(u, from, to).await?);
    }
    all.sort_by_key(|e| e.start);
    let n = all.len();
    let cache = Cache { events: all, fetched: cards::now() };
    files::save_json(cache_path(app).as_deref(), &cache);
    *CACHE.lock().unwrap() = Some(cache);
    Ok(n)
}

/// Conecta un calendario por su dirección (desde la bienvenida o el Hilo).
/// Lo prueba antes de guardarlo y dice qué ha visto.
pub async fn connect(app: &AppHandle, raw: &str) -> Result<String, String> {
    let url = ical::normalize_url(raw).ok_or("Esa dirección no parece de un calendario (debe empezar por https:// o webcal://).")?;
    let now = chrono::Local::now().naive_local();
    let week = fetch(&url, now, now + Span::days(7)).await.map_err(|e| format!("No he podido leer ese calendario: {e}."))?;
    let mut s = settings::load(app);
    if !s.calendars.contains(&url) {
        s.calendars.push(url);
        settings::save(app, &s);
    }
    FETCH_NOW.store(true, Ordering::SeqCst);
    start(app);
    Ok(match week.len() {
        0 => "Calendario conectado. Esta semana no veo nada en él.".into(),
        1 => format!("Calendario conectado. Esta semana veo «{}».", week[0].title),
        n => format!("Calendario conectado. Esta semana veo {n} eventos; el primero, «{}».", week[0].title),
    })
}

/// Desde el Hilo: «conecta mi calendario https://…».
pub async fn connect_from_hilo(app: AppHandle, raw: String) {
    let (title, error) = match connect(&app, &raw).await {
        Ok(msg) => (msg, None),
        Err(e) => ("No he conectado tu calendario".into(), Some(e)),
    };
    cards::push(
        &app,
        Card {
            recipe: ID.into(),
            source: "Calendario".into(),
            brain: "reglas".into(),
            title,
            error,
            body: "Solo lo leo: no puedo cambiar nada de él. Para quitarlo, «desconecta mi calendario».".into(),
            actions: vec![Action::main("ok", "Vale")],
            quiet: true,
            ..Default::default()
        },
    );
}

static RUNNING: AtomicBool = AtomicBool::new(false);

pub fn start(app: &AppHandle) {
    if !connected(app) || RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut last: Option<Instant> = None;
        let mut tick = tokio::time::interval(Duration::from_secs(30));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            if !connected(&app) {
                continue;
            }
            if FETCH_NOW.swap(false, Ordering::SeqCst) || last.is_none_or(|t| t.elapsed() >= REFRESH) {
                last = Some(Instant::now());
                if let Err(e) = refresh(&app).await {
                    eprintln!("calendario: {e}");
                }
            }
            heads_up(&app);
        }
    });
}

/// Diez minutos antes de cada evento con hora.
fn heads_up(app: &AppHandle) {
    let now = chrono::Local::now().naive_local();
    for e in events(app, now, now + Span::minutes(HEADS_UP)) {
        let left = (e.start - now).num_minutes();
        if e.all_day || e.start < now || left > HEADS_UP {
            continue;
        }
        let key = format!("evento:{}:{}", e.start, e.title);
        let mut actions = Vec::new();
        if e.link.is_some() {
            actions.push(Action::main("join", "Unirme"));
        } else if e.location.is_some() {
            actions.push(Action::other("map", "Ver en el mapa"));
        }
        actions.push(Action::other("ok", "Vale"));
        let mut lines = vec![format!("{}–{}", e.start.format("%-H:%M"), e.end.format("%-H:%M"))];
        lines.extend(e.location.clone());
        // Archivos que parecen de esta reunión, a un toque.
        let related: Vec<String> = super::buscar::index().map(|ix| ix.related(&e.title).into_iter().map(|d| d.target.clone()).collect()).unwrap_or_default();
        let mut line_actions = vec![String::new(); lines.len()];
        for (i, path) in related.iter().enumerate() {
            let name = std::path::Path::new(path).file_name().unwrap_or_default().to_string_lossy().into_owned();
            lines.push(format!("Para la reunión: {name}"));
            line_actions.push(format!("file:{i}"));
        }
        cards::push(
            app,
            Card {
                recipe: ID.into(),
                source: "Calendario".into(),
                brain: "reglas".into(),
                title: if left <= 1 { format!("Ya empieza: {}", e.title) } else { format!("En {left} min: {}", e.title) },
                lines,
                line_actions,
                actions,
                key,
                data: json!({ "title": e.title, "link": e.link, "location": e.location, "files": related }),
                expires: Some(cards::now() + (e.end - now).num_seconds().max(600)),
                urgent: true,
                ..Default::default()
            },
        );
    }
}

/// «10:00 Dentista», «Todo el día · Cumpleaños de Ana».
pub fn line(e: &Event) -> String {
    if e.all_day { format!("Todo el día · {}", e.title) } else { format!("{} · {}", e.start.format("%-H:%M"), e.title) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lee un calendario público de verdad (festivos de España en Google).
    /// Necesita red: lo ejecuta la CI.
    #[tokio::test]
    #[ignore]
    async fn reads_a_real_calendar() {
        let url = "https://calendar.google.com/calendar/ical/es.spain%23holiday%40group.v.calendar.google.com/public/basic.ics";
        let now = chrono::Local::now().naive_local();
        let t0 = std::time::Instant::now();
        let ev = fetch(url, now, now + Span::days(400)).await.expect("calendario público");
        println!("CAL {} festivos en un año, leídos en {:.1}s; el próximo: {:?}", ev.len(), t0.elapsed().as_secs_f32(), ev.first().map(|e| (&e.title, e.start.date())));
        assert!(ev.len() >= 5);
    }
}
