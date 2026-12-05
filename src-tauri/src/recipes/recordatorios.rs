//! Recordatorios: «recuérdame llamar al taller el martes por la mañana».
//! La fecha la entienden las reglas (`fechas`); si no hay fecha, la
//! tarjeta ofrece tres momentos con un toque. Llegada la hora, una tarjeta
//! urgente con «Hecho», «En 10 min» y «Mañana».

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use chrono::{Duration as Span, NaiveDateTime, NaiveTime, Timelike};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::AppHandle;

use super::{Outcome, Recipe};
use crate::brain::BoxFuture;
use crate::cards::{self, Action, Card};
use crate::fechas::{self, Repeat};
use crate::{files, settings};

pub struct Recordatorios;

pub const ID: &str = "recordatorios";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Reminder {
    pub id: u64,
    pub text: String,
    pub at: NaiveDateTime,
    #[serde(default)]
    pub repeat: Option<Repeat>,
}

#[derive(Default, Serialize, Deserialize)]
struct Store {
    next: u64,
    items: Vec<Reminder>,
}

static STORE: Mutex<Option<Store>> = Mutex::new(None);

/// Cambia los recordatorios y los guarda.
fn with<R>(app: &AppHandle, f: impl FnOnce(&mut Store) -> R) -> R {
    let path = files::data_file(app, "recordatorios.json");
    let mut guard = STORE.lock().unwrap();
    let store = guard.get_or_insert_with(|| files::load_json(path.as_deref()));
    let r = f(store);
    files::save_json(path.as_deref(), store);
    r
}

/// Solo mira (no escribe en el disco).
fn read<R>(app: &AppHandle, f: impl FnOnce(&Store) -> R) -> R {
    let mut guard = STORE.lock().unwrap();
    let store = guard.get_or_insert_with(|| files::load_json(files::data_file(app, "recordatorios.json").as_deref()));
    f(store)
}

fn now() -> NaiveDateTime {
    chrono::Local::now().naive_local().with_nanosecond(0).unwrap_or_default()
}

/// Los pendientes, por orden de hora.
pub fn upcoming(app: &AppHandle) -> Vec<Reminder> {
    let mut v = read(app, |s| s.items.clone());
    v.sort_by_key(|r| r.at);
    v
}

pub fn add(app: &AppHandle, text: &str, at: NaiveDateTime, repeat: Option<Repeat>) -> Reminder {
    with(app, |s| {
        s.next += 1;
        let r = Reminder { id: s.next, text: text.trim().to_string(), at, repeat };
        s.items.push(r.clone());
        r
    })
}

fn cancel(app: &AppHandle, id: u64) -> bool {
    with(app, |s| {
        let before = s.items.len();
        s.items.retain(|r| r.id != id);
        before != s.items.len()
    })
}

fn confirm(app: &AppHandle, r: &Reminder) {
    let when = fechas::describe(r.at, true, now());
    let every = match &r.repeat {
        Some(Repeat::Daily) => " (cada día)",
        Some(Repeat::Weekly(_)) => " (cada semana)",
        None => "",
    };
    cards::note(app, ID, format!("Te avisaré {when}{every}: {}.", r.text), Some(json!({ "cancel": r.id })));
}

impl Recipe for Recordatorios {
    fn id(&self) -> &'static str {
        ID
    }

    fn act<'a>(&'a self, app: &'a AppHandle, card: &'a Card, action: &'a str) -> BoxFuture<'a, Outcome> {
        Box::pin(async move {
            let text = card.data["text"].as_str().unwrap_or_default().to_string();
            let n = now();
            let day_start = NaiveTime::from_hms_opt(settings::load(app).day_start.into(), 0, 0).unwrap_or_default();
            let at = match action {
                "done" => return Outcome::done(format!("Hecho: {text}.")),
                "snooze" => n + Span::minutes(10),
                "hour" => n + Span::hours(1),
                "evening" => n.date().and_hms_opt(18, 0, 0).unwrap_or(n),
                "tomorrow" => {
                    let t = card.data["at"].as_str().and_then(|s| NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").ok()).map(|a| a.time()).unwrap_or(day_start);
                    (n.date() + Span::days(1)).and_time(t)
                }
                "morning" => (n.date() + Span::days(1)).and_time(day_start),
                _ => return Outcome::Close,
            };
            let r = add(app, &text, at, None);
            let when = fechas::describe(at, true, n);
            Outcome::undoable(format!("Te avisaré {when}: {text}."), json!({ "cancel": r.id }))
        })
    }

    fn undo(&self, app: &AppHandle, data: &Value) -> Result<(), String> {
        let id = data["cancel"].as_u64().ok_or("No sé deshacer eso.")?;
        if cancel(app, id) { Ok(()) } else { Err("Ese aviso ya pasó.".into()) }
    }
}

/// «recuérdame…» escrito en el Hilo (ya sin el «recuérdame»).
pub fn from_text(app: &AppHandle, what: &str) {
    let what = what.trim().trim_start_matches("que ").trim_start_matches("de ").trim();
    let n = now();
    let s = settings::load(app);
    match fechas::find(what, n) {
        Some(w) => {
            let mut text = w.rest(what);
            if text.chars().filter(|c| c.is_alphabetic()).count() < 2 {
                text = "lo que me pediste".into();
            }
            let mut at = w.at;
            // Sin hora: a la hora a la que empiezas el día.
            if !w.has_time {
                at = at.date().and_hms_opt(s.day_start.into(), 0, 0).unwrap_or(at);
                if at <= n {
                    at += Span::days(1);
                }
            }
            let r = add(app, &capitalize(&text), at, w.repeat);
            confirm(app, &r);
        }
        None => {
            let mut actions = vec![Action::main("hour", "En 1 hora")];
            if n.hour() < 17 {
                actions.push(Action::other("evening", "Esta tarde, 18:00"));
            }
            actions.push(Action::other("morning", format!("Mañana, {}:00", s.day_start)));
            cards::push(
                app,
                Card {
                    recipe: ID.into(),
                    source: "Recordatorio".into(),
                    brain: "reglas".into(),
                    title: capitalize(what),
                    body: "¿Cuándo te aviso? También me lo puedes decir: «recuérdame … el jueves a las 5».".into(),
                    actions,
                    data: json!({ "text": capitalize(what) }),
                    quiet: true,
                    ..Default::default()
                },
            );
        }
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.trim().chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// «Avísame antes» desde una tarjeta de evento: media hora antes.
pub fn before_event(app: &AppHandle, title: &str, at: NaiveDateTime) -> Outcome {
    let n = now();
    let when = if at - Span::minutes(30) > n { at - Span::minutes(30) } else { at };
    if when <= n {
        return Outcome::Fail("Eso ya ha empezado.".into());
    }
    let r = add(app, &format!("{title} a las {}", at.format("%-H:%M")), when, None);
    Outcome::undoable(format!("Te avisaré {} de «{title}».", fechas::describe(when, true, n)), json!({ "cancel": r.id }))
}

/// «¿Qué recordatorios tengo?»
pub fn list(app: &AppHandle) {
    let n = now();
    let items = upcoming(app);
    cards::remove_where(app, |c| c.recipe == ID && c.data["kind"] == "lista");
    cards::push(
        app,
        Card {
            recipe: ID.into(),
            source: "Recordatorios".into(),
            brain: "reglas".into(),
            title: if items.is_empty() { "No tienes recordatorios pendientes".into() } else { format!("Tienes {} pendientes", items.len()) },
            lines: items.iter().map(|r| format!("{} · {}", fechas::describe(r.at, true, n), r.text)).collect(),
            actions: vec![Action::main("ok", "Vale")],
            data: json!({ "kind": "lista" }),
            quiet: true,
            ..Default::default()
        },
    );
}

static RUNNING: AtomicBool = AtomicBool::new(false);

/// Mira cada 15 s si toca avisar de algo. Si el ordenador estuvo apagado,
/// avisa al volver de lo que se pasó (sin repetir los diarios atrasados).
pub fn start(app: &AppHandle) {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(15));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let n = now();
            if !read(&app, |s| s.items.iter().any(|r| r.at <= n)) {
                continue;
            }
            let due: Vec<Reminder> = with(&app, |s| {
                let due: Vec<Reminder> = s.items.iter().filter(|r| r.at <= n).cloned().collect();
                s.items.retain(|r| r.at > n);
                for r in &due {
                    if let Some(rep) = &r.repeat {
                        let next = fechas::next_occurrence(rep, r.at.time(), n);
                        s.items.push(Reminder { at: next, ..r.clone() });
                    }
                }
                due
            });
            for r in due {
                fire(&app, &r, n);
            }
        }
    });
}

fn fire(app: &AppHandle, r: &Reminder, n: NaiveDateTime) {
    let late = n - r.at > Span::minutes(5);
    let mut actions = vec![Action::main("done", "Hecho"), Action::other("snooze", "En 10 min")];
    if r.repeat.is_none() {
        actions.push(Action::other("tomorrow", "Mañana"));
    }
    cards::push(
        app,
        Card {
            recipe: ID.into(),
            source: "Recordatorio".into(),
            brain: "reglas".into(),
            title: r.text.clone(),
            body: if late { format!("Era para {}; el ordenador estaba apagado.", fechas::describe(r.at, true, n)) } else { String::new() },
            actions,
            key: format!("aviso:{}:{}", r.id, r.at),
            data: json!({ "text": r.text, "at": r.at.format("%Y-%m-%dT%H:%M").to_string() }),
            urgent: true,
            ..Default::default()
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capitalizes() {
        assert_eq!(capitalize("llamar al taller"), "Llamar al taller");
        assert_eq!(capitalize("ñu"), "Ñu");
    }
}
