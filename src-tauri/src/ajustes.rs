//! La ventana de Ajustes: todo lo que se puede cambiar de Coma, en un sitio
//! y en palabras normales. Cada cambio se guarda al momento; no hay botón
//! «Guardar». Se crea al abrirla y se destruye al cerrarla.

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_autostart::ManagerExt;

use crate::coma::Coma;
use crate::{memory, recipes, settings, web};

pub const AJUSTES: &str = "ajustes";

pub fn open(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(AJUSTES) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    // El Hilo es como un menú: se cierra al perder el foco. Ajustes no.
    crate::hilo::close(app);
    match WebviewWindowBuilder::new(app, AJUSTES, WebviewUrl::App("ajustes.html".into()))
        .title("Ajustes de Coma")
        .inner_size(460.0, 640.0)
        .min_inner_size(400.0, 480.0)
        .resizable(true)
        .maximizable(false)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .center()
        .focused(true)
        .build()
    {
        Ok(w) => {
            let _ = w.set_focus();
        }
        Err(e) => eprintln!("no se pudo abrir Ajustes: {e}"),
    }
}

#[derive(Serialize, Clone)]
pub struct RecipeView {
    pub id: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub on: bool,
}

#[derive(Serialize, Clone)]
pub struct FactView {
    pub id: u64,
    pub text: String,
}

#[derive(Serialize, Clone)]
pub struct CalendarView {
    pub url: String,
    /// «Google Calendar», «iCloud», «Outlook» o el dominio.
    pub name: String,
}

/// Lo que pinta la ventana.
#[derive(Serialize, Clone)]
pub struct View {
    pub name: String,
    pub day_start: u8,
    pub city: String,
    pub web: bool,
    pub recipes: Vec<RecipeView>,
    pub calendars: Vec<CalendarView>,
    pub excluded_apps: Vec<String>,
    pub facts: Vec<FactView>,
    pub autostart: bool,
    /// «Redacta con Qwen3.5 2B», o el porcentaje si aún se descarga.
    pub brain: String,
    pub version: String,
}

/// Descargas y capturas dependen además de «ordenar» (la bienvenida).
fn recipe_on(s: &settings::Settings, id: &str) -> bool {
    let organize = matches!(id, "descargas" | "capturas");
    !s.muted.iter().any(|m| m == id) && (!organize || s.organize)
}

pub fn calendar_name(url: &str) -> String {
    let host = web::buscador::site(url);
    if host.contains("google.com") {
        "Google Calendar".into()
    } else if host.contains("icloud.com") {
        "iCloud".into()
    } else if host.contains("outlook") || host.contains("office365") || host.contains("live.com") {
        "Outlook".into()
    } else {
        host
    }
}

fn view(app: &AppHandle) -> View {
    let s = settings::load(app);
    let coma = app.state::<Coma>();
    let brain = match (coma.brains.writer(), coma.learning()) {
        (_, Some(p)) => format!("Aprendiendo a escribir · {p}%"),
        (Some(w), None) => format!("Escribe con Qwen3.5 {} en tu equipo", w.label),
        (None, None) => "Aún sin cerebro: se descargará en cuanto haya conexión".into(),
    };
    View {
        name: s.name.clone().unwrap_or_default(),
        day_start: s.day_start,
        city: s.city.clone().unwrap_or_default(),
        web: s.web,
        recipes: recipes::mutable().map(|r| RecipeView { id: r.id(), label: r.label().unwrap_or_default(), hint: r.hint(), on: recipe_on(&s, r.id()) }).collect(),
        calendars: s.calendars.iter().map(|u| CalendarView { url: u.clone(), name: calendar_name(u) }).collect(),
        excluded_apps: s.excluded_apps.clone(),
        facts: memory::facts(app).into_iter().rev().map(|f| FactView { id: f.id, text: f.text }).collect(),
        autostart: app.autolaunch().is_enabled().unwrap_or(false),
        brain,
        version: app.package_info().version.to_string(),
    }
}

/// Avisa a la ventana (si está abierta) de que algo cambió por otro lado:
/// un «Ahora no» que silencia, «No mirar esta app» en la bandeja…
pub fn refresh(app: &AppHandle) {
    if app.get_webview_window(AJUSTES).is_some() {
        let _ = app.emit_to(AJUSTES, "ajustes://view", view(app));
    }
}

/// Un cambio. Cada uno, una cosa.
#[derive(Deserialize)]
#[serde(tag = "k", content = "v", rename_all = "snake_case")]
pub enum Change {
    Name(String),
    DayStart(u8),
    Web(bool),
    Recipe { id: String, on: bool },
    Autostart(bool),
    Unexclude(String),
    Forget(u64),
    Disconnect(String),
}

#[tauri::command]
pub fn ajustes_pull(app: AppHandle) -> View {
    view(&app)
}

#[tauri::command]
pub async fn ajustes_open(app: AppHandle) {
    open(&app);
}

#[tauri::command]
pub async fn ajustes_close(app: AppHandle) {
    if let Some(w) = app.get_webview_window(AJUSTES) {
        let _ = w.destroy();
    }
}

#[tauri::command]
pub fn ajustes_set(app: AppHandle, change: Change) -> Result<View, String> {
    let mut s = settings::load(&app);
    match change {
        Change::Name(n) => {
            let n = n.trim();
            s.name = (!n.is_empty()).then(|| n.chars().take(40).collect());
        }
        Change::DayStart(h) => s.day_start = h.clamp(5, 13),
        Change::Web(on) => s.web = on,
        Change::Recipe { id, on } => {
            s.muted.retain(|m| *m != id);
            if !on {
                s.muted.push(id.clone());
            } else if matches!(id.as_str(), "descargas" | "capturas") && !s.organize {
                // Ordenar se activó en la bienvenida (o no): encenderlo aquí
                // también lo enciende.
                s.organize = true;
            }
        }
        Change::Autostart(on) => {
            let a = app.autolaunch();
            let r = if on { a.enable() } else { a.disable() };
            r.map_err(|e| format!("No he podido cambiarlo: {e}"))?;
        }
        Change::Unexclude(p) => s.excluded_apps.retain(|e| !e.eq_ignore_ascii_case(&p)),
        Change::Forget(id) => {
            memory::forget(&app, id);
        }
        Change::Disconnect(url) => s.calendars.retain(|u| *u != url),
    }
    settings::save(&app, &s);
    crate::tray::refresh_privacy_item(&app);
    Ok(view(&app))
}

/// La ciudad se comprueba en el mapa antes de guardarla: así el tiempo
/// funciona a la primera y se guarda con su nombre bien escrito.
#[tauri::command]
pub async fn ajustes_city(app: AppHandle, city: String) -> Result<View, String> {
    let city = city.trim().to_string();
    let mut s = settings::load(&app);
    if city.is_empty() {
        s.city = None;
    } else {
        let url = web::tiempo::geocode_url(&city);
        let found = match web::buscador::client().get(url).send().await {
            Ok(r) => r.text().await.ok().and_then(|t| web::tiempo::parse_place(&t)),
            // Sin conexión: se guarda tal cual y se comprobará al usarla.
            Err(_) => Some(web::tiempo::Place { name: city.clone(), region: String::new(), lat: 0.0, lon: 0.0 }),
        };
        let place = found.ok_or_else(|| format!("No encuentro «{city}» en el mapa. ¿Está bien escrita?"))?;
        s.city = Some(place.name);
    }
    settings::save(&app, &s);
    Ok(view(&app))
}

#[tauri::command]
pub async fn ajustes_calendar(app: AppHandle, url: String) -> Result<View, String> {
    let note = recipes::calendario::connect(&app, &url).await?;
    crate::cards::note(&app, "calendario", note, None);
    Ok(view(&app))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_calendars() {
        assert_eq!(calendar_name("https://calendar.google.com/calendar/ical/x/private-a/basic.ics"), "Google Calendar");
        assert_eq!(calendar_name("https://p01-caldav.icloud.com/published/2/x"), "iCloud");
        assert_eq!(calendar_name("https://outlook.office365.com/owa/calendar/x/calendar.ics"), "Outlook");
        assert_eq!(calendar_name("https://cal.example.org/a.ics"), "cal.example.org");
    }

    #[test]
    fn organize_gates_files_recipes() {
        let mut s = settings::Settings::default();
        assert!(recipe_on(&s, "descargas"));
        s.organize = false;
        assert!(!recipe_on(&s, "capturas"));
        assert!(recipe_on(&s, "portapapeles"));
        s.muted.push("portapapeles".into());
        assert!(!recipe_on(&s, "portapapeles"));
    }

    #[test]
    fn changes_parse_from_the_window() {
        let c: Change = serde_json::from_str(r#"{"k":"recipe","v":{"id":"dia","on":false}}"#).unwrap();
        assert!(matches!(c, Change::Recipe { on: false, .. }));
        let c: Change = serde_json::from_str(r#"{"k":"day_start","v":8}"#).unwrap();
        assert!(matches!(c, Change::DayStart(8)));
    }
}
