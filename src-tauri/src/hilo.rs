//! El Hilo de Coma: una ventanita anclada a ella con las tarjetas del día,
//! un campo para pedirle algo y «Lo que hice hoy». Se crea al abrirla y se
//! destruye al cerrarla, así no ocupa memoria mientras no se mira.

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder};

use crate::cards::{self, Snapshot};
use crate::coma::Coma;
use crate::context::{self, Extra};
use crate::recipes::{self, Outcome};
use crate::{bubble, PET};

pub const HILO: &str = "hilo";
const WIDTH: f64 = 380.0;
const HEIGHT: f64 = 560.0;

/// Lo que el Hilo pide al abrirse.
#[derive(Clone, Serialize)]
pub struct Init {
    pub state: Snapshot,
    /// Vista previa de lo copiado, para ofrecer «Usar lo copiado».
    pub clipboard: Option<String>,
    /// Se puede pedir a Coma que mire la pantalla.
    pub can_look: bool,
    /// App que la persona estaba usando.
    pub app: Option<String>,
    /// Porcentaje si aún está aprendiendo (descargando el modelo).
    pub learning: Option<u8>,
    /// Abrir con el campo de texto enfocado.
    pub focus_input: bool,
    /// Se le puede hablar (hay micrófono y whisper en este equipo).
    pub can_talk: bool,
}

pub fn is_open(app: &AppHandle) -> bool {
    app.get_webview_window(HILO).is_some()
}

pub fn toggle(app: &AppHandle) {
    if is_open(app) {
        close(app);
    } else {
        open(app, false);
    }
}

pub fn open(app: &AppHandle, focus_input: bool) {
    bubble::hide(app);
    FOCUS_INPUT.store(focus_input, std::sync::atomic::Ordering::Relaxed);
    if let Some(w) = app.get_webview_window(HILO) {
        let _ = w.show();
        let _ = w.set_focus();
        let _ = app.emit_to(HILO, "hilo://init", init(app));
        return;
    }
    let win = match WebviewWindowBuilder::new(app, HILO, WebviewUrl::App("hilo.html".into()))
        .title("Hilo de Coma")
        .inner_size(WIDTH, HEIGHT)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible(false)
        .focused(true)
        .build()
    {
        Ok(w) => w,
        Err(e) => {
            eprintln!("no se pudo crear el Hilo: {e}");
            return;
        }
    };
    place(app, &win);
    let _ = win.show();
    let _ = win.set_focus();
}

static FOCUS_INPUT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn close(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(HILO) {
        let _ = w.destroy();
    }
}

/// Encima de Coma, alineado a su derecha; dentro de la pantalla siempre.
fn place(app: &AppHandle, win: &tauri::WebviewWindow) {
    let Some(pet) = app.get_webview_window(PET) else { return };
    let (Ok(p), Ok(ps), Ok(ws)) = (pet.outer_position(), pet.outer_size(), win.outer_size()) else {
        return;
    };
    let scale = pet.scale_factor().unwrap_or(1.0);
    let mut x = p.x + ps.width as i32 - ws.width as i32;
    let mut y = p.y - ws.height as i32 + (60.0 * scale) as i32;
    if let Ok(Some(m)) = pet.current_monitor() {
        let a = m.work_area();
        let (ax, ay) = (a.position.x, a.position.y);
        let (aw, ah) = (a.size.width as i32, a.size.height as i32);
        // Si no cabe encima, al lado de Coma.
        if y < ay {
            y = ay;
            x = p.x - ws.width as i32;
            if x < ax {
                x = p.x + ps.width as i32;
            }
        }
        x = x.clamp(ax, (ax + aw - ws.width as i32).max(ax));
        y = y.clamp(ay, (ay + ah - ws.height as i32).max(ay));
    }
    let _ = win.set_position(PhysicalPosition::new(x, y));
}

fn init(app: &AppHandle) -> Init {
    let coma = app.state::<Coma>();
    let visible = coma.visible_app(app);
    Init {
        state: cards::snapshot(app),
        clipboard: read_clipboard().as_deref().map(context::preview),
        can_look: coma.screen.is_some() && visible.is_some(),
        app: visible.map(|a| a.name),
        learning: coma.learning(),
        focus_input: FOCUS_INPUT.load(std::sync::atomic::Ordering::Relaxed),
        can_talk: crate::voz::available(app),
    }
}

pub fn read_clipboard() -> Option<String> {
    let text = arboard::Clipboard::new().ok()?.get_text().ok()?;
    context::tidy(&text)
}

#[tauri::command]
pub fn hilo_pull(app: AppHandle) -> Init {
    init(&app)
}

#[tauri::command]
pub async fn hilo_close(app: AppHandle) {
    close(&app);
}

#[tauri::command]
pub async fn card_action(app: AppHandle, id: u64, action: String) -> Result<Option<String>, String> {
    let Some(card) = app.state::<cards::Cards>().0.lock().unwrap().find(id) else {
        return Ok(None);
    };
    if card.busy {
        return Ok(None);
    }
    if action == "dismiss" {
        cards::dismiss(&app, id);
        return Ok(None);
    }
    let Some(recipe) = recipes::get(&card.recipe) else {
        cards::remove(&app, id);
        return Ok(None);
    };
    cards::update(&app, id, |c| {
        c.busy = true;
        c.error = None;
    });
    let outcome = recipe.act(&app, &card, &action).await;
    match outcome {
        Outcome::Done { note, undo } => cards::finish(&app, id, note, undo),
        Outcome::Close => cards::finish(&app, id, None, None),
        Outcome::Keep => cards::update_saved(&app, id, |c| c.busy = false),
        Outcome::Toast(t) => {
            cards::update_saved(&app, id, |c| c.busy = false);
            return Ok(Some(t));
        }
        Outcome::Fail(e) => cards::update_saved(&app, id, |c| {
            c.busy = false;
            c.error = Some(e);
        }),
    }
    Ok(None)
}

#[tauri::command]
pub async fn journal_undo(app: AppHandle, id: u64) -> Result<String, String> {
    cards::undo(&app, id).map(|_| "Deshecho".to_string())
}

#[derive(Deserialize)]
pub struct Ask {
    pub text: String,
    #[serde(default)]
    pub use_clipboard: bool,
    #[serde(default)]
    pub look: bool,
}

/// Lo que se escribe en el Hilo. Un enrutador de reglas decide qué receta
/// lo atiende; si ninguna, es una pregunta para el modelo.
#[tauri::command]
pub async fn hilo_ask(app: AppHandle, ask: Ask) -> Result<(), String> {
    let text = ask.text.trim().to_string();
    if text.is_empty() {
        return Ok(());
    }
    if crate::router::route(&app, &text).await {
        return Ok(());
    }
    let coma = app.state::<Coma>();
    let active = coma.visible_app(&app);
    let mut fresh = Extra::default();
    if ask.use_clipboard {
        fresh.clipboard = read_clipboard();
    }
    if ask.look {
        if active.is_none() {
            return Err("Esa ventana es privada: no la miro.".into());
        }
        if let Some(reader) = coma.screen.clone() {
            crate::coma::pet_state(&app, "looking");
            let read = tauri::async_runtime::spawn_blocking(move || reader.read()).await;
            crate::coma::pet_state(&app, "idle");
            match read {
                Ok(Ok(t)) => match context::tidy(&t) {
                    Some(t) => fresh.screen = Some(t),
                    None => return Err("He mirado, pero no veo texto en esa ventana.".into()),
                },
                Ok(Err(e)) => return Err(format!("No he podido mirar tu pantalla: {e}.")),
                Err(_) => return Err("No he podido mirar tu pantalla.".into()),
            }
        }
    }
    let app2 = app.clone();
    tauri::async_runtime::spawn(async move {
        recipes::pregunta::ask(app2, text, fresh, active).await;
    });
    Ok(())
}
