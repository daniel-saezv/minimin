//! Buenos días y cierre del día. Por la mañana, la primera vez que tocas
//! el ordenador a partir de tu hora: lo que tienes hoy (calendario y
//! recordatorios) y lo que Coma te dejó preparado. Por la tarde: cuánto
//! llevas, en qué, y cómo empieza mañana. Todo con reglas: es un resumen
//! de datos, no hace falta modelo.
//!
//! Para el cierre, Coma suma cada minuto activo a la app que tenías
//! delante (nunca las privadas). Se queda en este equipo y se borra al día
//! siguiente.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use chrono::{Duration as Span, NaiveDate, NaiveDateTime, Timelike};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::{AppHandle, Manager};

use super::{calendario, recordatorios, Outcome, Recipe};
use crate::brain::BoxFuture;
use crate::cards::{self, Action, Card};
use crate::coma::Coma;
use crate::{files, settings};

pub struct Dia;

pub const ID: &str = "dia";
const TICK: u64 = 60;

#[derive(Default, Serialize, Deserialize)]
struct Today {
    date: Option<NaiveDate>,
    /// Segundos activos por app.
    apps: HashMap<String, u64>,
    active: u64,
    morning: bool,
    evening: bool,
}

impl Recipe for Dia {
    fn id(&self) -> &'static str {
        ID
    }

    fn label(&self) -> Option<&'static str> {
        Some("Buenos días y cierre del día")
    }

    fn hint(&self) -> &'static str {
        "Lo que tienes hoy al empezar y cómo ha ido al acabar."
    }

    fn act<'a>(&'a self, _app: &'a AppHandle, _card: &'a Card, _action: &'a str) -> BoxFuture<'a, Outcome> {
        Box::pin(async { Outcome::Close })
    }
}

/// «2 h 10 min», «45 min».
pub fn span(secs: u64) -> String {
    let m = secs / 60;
    match (m / 60, m % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

fn now() -> NaiveDateTime {
    chrono::Local::now().naive_local()
}

fn day_bounds(d: NaiveDate) -> (NaiveDateTime, NaiveDateTime) {
    (d.and_hms_opt(0, 0, 0).unwrap(), (d + Span::days(1)).and_hms_opt(0, 0, 0).unwrap())
}

/// Lo que hay un día: eventos y recordatorios, por hora.
fn agenda(app: &AppHandle, d: NaiveDate, from: Option<NaiveDateTime>) -> Vec<(NaiveDateTime, String, bool)> {
    let (a, b) = day_bounds(d);
    let a = from.unwrap_or(a).max(a);
    let mut out: Vec<(NaiveDateTime, String, bool)> = calendario::events(app, a, b).iter().map(|e| (e.start, calendario::line(e), e.all_day)).collect();
    out.extend(recordatorios::upcoming(app).into_iter().filter(|r| r.at >= a && r.at < b).map(|r| (r.at, format!("{} · Recordatorio: {}", r.at.format("%-H:%M"), r.text), false)));
    // Los de todo el día, primero.
    out.sort_by_key(|(t, _, all_day)| (!*all_day, *t));
    out
}

/// Buenos días. `asked`: lo pidió la persona («¿qué tengo hoy?»).
pub fn morning(app: &AppHandle, asked: bool) {
    let s = settings::load(app);
    let n = now();
    let items = agenda(app, n.date(), asked.then_some(n));
    let pending = cards::snapshot(app).cards.iter().filter(|c| c.form.is_none() && c.recipe != ID).count();
    if !asked && items.is_empty() && pending == 0 && !calendario::connected(app) {
        return;
    }
    let hello = if n.hour() < 13 { "Buenos días" } else if n.hour() < 21 { "Buenas tardes" } else { "Buenas noches" };
    let title = match (&s.name, asked) {
        (_, true) => "Tu día".to_string(),
        (Some(name), false) => format!("{hello}, {name}"),
        (None, false) => hello.to_string(),
    };
    let timed: Vec<_> = items.iter().filter(|(_, _, all)| !all).collect();
    let mut body = match timed.first() {
        None if items.is_empty() => "Hoy no tienes nada apuntado. Día libre para lo tuyo.".to_string(),
        None => "Hoy no tienes nada a una hora concreta.".to_string(),
        Some((t, _, _)) if timed.len() == 1 => format!("Hoy tienes una cosa, a las {}.", t.format("%-H:%M")),
        Some((t, _, _)) => format!("Hoy tienes {} cosas; la primera, a las {}.", timed.len(), t.format("%-H:%M")),
    };
    if pending > 0 {
        body.push_str(&format!(" En el Hilo te esperan {} que te dejé preparadas.", if pending == 1 { "una".to_string() } else { pending.to_string() }));
    }
    if !calendario::connected(app) {
        body.push_str(" Si escribes «conecta mi calendario» y su dirección iCal secreta, aquí verás también tus citas.");
    }
    cards::remove_where(app, |c| c.recipe == ID);
    let id = cards::push(
        app,
        Card {
            recipe: ID.into(),
            source: "Tu día".into(),
            brain: "reglas".into(),
            title,
            body,
            lines: items.into_iter().map(|(_, l, _)| l).collect(),
            actions: vec![Action::main("ok", "Vale")],
            data: json!({ "kind": "manana" }),
            expires: Some(cards::now() + 6 * 3600),
            quiet: asked,
            ..Default::default()
        },
    );
    // Con ciudad apuntada, el tiempo de hoy se añade en cuanto llega.
    if let (Some(id), true) = (id, s.web && s.city.is_some()) {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            if let Some(line) = super::internet::today_line(&app).await {
                cards::update_saved(&app, id, |c| c.body = format!("{line}\n\n{}", c.body));
            }
        });
    }
}

fn evening(app: &AppHandle, day: &Today, asked: bool) {
    let n = now();
    let mut lines = Vec::new();
    if day.active >= 60 {
        lines.push(format!("Hoy, {} delante del ordenador", span(day.active)));
    }
    let mut apps: Vec<(&String, &u64)> = day.apps.iter().filter(|(_, s)| **s >= 5 * 60).collect();
    apps.sort_by(|a, b| b.1.cmp(a.1));
    for (name, secs) in apps.into_iter().take(3) {
        lines.push(format!("{name} · {}", span(*secs)));
    }
    let done = cards::snapshot(app).journal.iter().filter(|e| !e.undone && e.recipe != "bienvenida").count();
    if done > 0 {
        lines.push(format!("Te dejé hechas {done} {}", if done == 1 { "cosa" } else { "cosas" }));
    }
    let tomorrow = agenda(app, n.date() + Span::days(1), None);
    let body = match tomorrow.iter().find(|(_, _, all)| !all) {
        Some((t, l, _)) => {
            let what = l.split_once(" · ").map(|(_, w)| w).unwrap_or(l);
            format!("Mañana empiezas con «{what}» a las {}.", t.format("%-H:%M"))
        }
        None if tomorrow.is_empty() => "Mañana no tienes nada apuntado.".into(),
        None => format!("Mañana: {}.", tomorrow[0].1),
    };
    let pending = cards::snapshot(app).cards.iter().filter(|c| c.form.is_none() && c.recipe != ID).count();
    let body = if pending > 0 { format!("{body} Quedan {pending} tarjetas sin mirar en el Hilo; mañana siguen ahí.") } else { body };
    cards::remove_where(app, |c| c.recipe == ID);
    cards::push(
        app,
        Card {
            recipe: ID.into(),
            source: "Cierre del día".into(),
            brain: "reglas".into(),
            title: "Por hoy, esto es lo que hay".into(),
            body,
            lines,
            actions: vec![Action::main("ok", "Buenas noches")],
            data: json!({ "kind": "cierre" }),
            expires: Some(cards::now() + 5 * 3600),
            quiet: asked,
            ..Default::default()
        },
    );
}

static RUNNING: AtomicBool = AtomicBool::new(false);
static TODAY: std::sync::Mutex<Option<Today>> = std::sync::Mutex::new(None);

/// «Resumen del día» pedido desde el Hilo.
pub fn evening_now(app: &AppHandle) {
    let g = TODAY.lock().unwrap();
    let empty = Today::default();
    evening(app, g.as_ref().unwrap_or(&empty), true);
}

pub fn start(app: &AppHandle) {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let path = files::data_file(&app, "hoy.json");
        *TODAY.lock().unwrap() = Some(files::load_json(path.as_deref()));
        let mut i = 0u64;
        loop {
            tokio::time::sleep(Duration::from_secs(TICK)).await;
            i += 1;
            let coma = app.state::<Coma>();
            if coma.paused.load(Ordering::Relaxed) {
                continue;
            }
            let n = now();
            let idle = coma.idle_s.load(Ordering::Relaxed);
            let active = idle < 120;
            let visible = coma.visible_app(&app).map(|a| a.name);
            let (do_morning, do_evening) = {
                let mut g = TODAY.lock().unwrap();
                let day = g.get_or_insert_with(Today::default);
                if day.date != Some(n.date()) {
                    *day = Today { date: Some(n.date()), ..Default::default() };
                }
                if active {
                    day.active += TICK;
                    if let Some(name) = visible.filter(|v| !v.is_empty()) {
                        *day.apps.entry(name).or_default() += TICK;
                    }
                }
                let s = settings::load(&app);
                let hidden = coma.hidden_for_fullscreen.load(Ordering::Relaxed);
                let fresh = idle < 60 && !hidden;
                let muted = s.muted.iter().any(|m| m == ID);
                let m = !muted && fresh && !day.morning && n.hour() >= s.day_start.into() && n.hour() < 13;
                // Pasadas las 13 sin buenos días, ya no tocan.
                if n.hour() >= 13 {
                    day.morning = true;
                }
                let e = !muted && fresh && !day.evening && (18..23).contains(&n.hour()) && day.active >= 2 * 3600;
                day.morning |= m;
                day.evening |= e;
                if i % 5 == 0 || m || e {
                    files::save_json(path.as_deref(), &*day);
                }
                (m, e.then(|| Today { apps: day.apps.clone(), active: day.active, ..Default::default() }))
            };
            if do_morning {
                morning(&app, false);
            }
            if let Some(day) = do_evening {
                evening(&app, &day, false);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans() {
        assert_eq!(span(45 * 60), "45 min");
        assert_eq!(span(2 * 3600), "2 h");
        assert_eq!(span(2 * 3600 + 600), "2 h 10 min");
    }
}
