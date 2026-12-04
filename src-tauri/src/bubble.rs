//! El bocadillo vive en su propia ventana pequeña. Se crea cuando Coma tiene
//! algo que decir y se destruye al cerrarse, así no ocupa memoria en reposo.

use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder};

use crate::PET;

pub const BUBBLE: &str = "bubble";
const WIDTH: f64 = 290.0;
const HEIGHT: f64 = 190.0;

#[derive(Clone, Serialize)]
pub struct Button {
    pub id: &'static str,
    pub label: &'static str,
}

#[derive(Clone, Default, Serialize)]
pub struct Content {
    pub seq: u64,
    pub text: String,
    pub buttons: Vec<Button>,
    /// Muestra un campo para escribir a Coma.
    pub input: bool,
    /// Vista previa de lo copiado, para ofrecer "Usar lo copiado".
    pub clipboard: Option<String>,
    #[serde(skip)]
    pub clipboard_text: Option<String>,
    /// Se puede pedir a Coma que mire la pantalla.
    pub can_look: bool,
    #[serde(skip)]
    pub ocr_target: Option<crate::sensors::ActiveApp>,
    /// App que la persona estaba usando, para el texto del campo.
    pub app: Option<String>,
    /// Se cierra solo tras este tiempo (sin botones ni campo de texto).
    pub ttl_ms: Option<u64>,
}

#[derive(Default)]
pub struct BubbleState(pub Mutex<Content>);

impl Content {
    pub fn say(text: impl Into<String>, ttl_ms: u64) -> Self {
        Self { text: text.into(), ttl_ms: Some(ttl_ms), ..Default::default() }
    }
}

/// Tiempo de lectura razonable para un texto: mínimo 5 s.
pub fn reading_time_ms(text: &str) -> u64 {
    (2500 + text.chars().count() as u64 * 70).max(5000)
}

pub fn say(app: &AppHandle, text: impl Into<String>) {
    let text = text.into();
    let ttl = reading_time_ms(&text);
    show(app, Content::say(text, ttl));
}

pub fn is_busy(app: &AppHandle) -> bool {
    let state = app.state::<BubbleState>();
    let c = state.0.lock().unwrap();
    app.get_webview_window(BUBBLE).is_some() && (c.input || !c.buttons.is_empty())
}

pub fn show(app: &AppHandle, mut content: Content) {
    {
        let state = app.state::<BubbleState>();
        let mut current = state.0.lock().unwrap();
        content.seq = current.seq + 1;
        *current = content.clone();
    }
    let win = match app.get_webview_window(BUBBLE) {
        Some(w) => w,
        None => match WebviewWindowBuilder::new(app, BUBBLE, WebviewUrl::App("bubble.html".into()))
            .title("Coma")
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
            .focused(content.input)
            .build()
        {
            Ok(w) => w,
            Err(e) => {
                eprintln!("no se pudo crear el bocadillo: {e}");
                return;
            }
        },
    };
    place(app, &win);
    let _ = win.show();
    if content.input {
        let _ = win.set_focus();
    }
    // Si la ventana acaba de crearse, la página pedirá el contenido al cargar.
    let _ = app.emit_to(BUBBLE, "bubble://update", content);
}

pub fn hide(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(BUBBLE) {
        let _ = w.destroy();
    }
    let state = app.state::<BubbleState>();
    let mut c = state.0.lock().unwrap();
    *c = Content { seq: c.seq, ..Default::default() };
}

/// Encima de Coma, alineado a su derecha; dentro de la pantalla siempre.
fn place(app: &AppHandle, bubble: &tauri::WebviewWindow) {
    let Some(pet) = app.get_webview_window(PET) else { return };
    let (Ok(p), Ok(ps), Ok(bs)) = (pet.outer_position(), pet.outer_size(), bubble.outer_size()) else {
        return;
    };
    let scale = pet.scale_factor().unwrap_or(1.0);
    let mut x = p.x + ps.width as i32 - bs.width as i32;
    let mut y = p.y - bs.height as i32 + (40.0 * scale) as i32;
    if let Ok(Some(m)) = pet.current_monitor() {
        let a = m.work_area();
        let (ax, ay) = (a.position.x, a.position.y);
        let (aw, ah) = (a.size.width as i32, a.size.height as i32);
        x = x.clamp(ax, (ax + aw - bs.width as i32).max(ax));
        y = y.clamp(ay, (ay + ah - bs.height as i32).max(ay));
    }
    let _ = bubble.set_position(PhysicalPosition::new(x, y));
}

#[tauri::command]
pub fn bubble_pull(state: tauri::State<'_, BubbleState>) -> Content {
    state.0.lock().unwrap().clone()
}

pub fn input_content(app: &AppHandle, seq: u64) -> Result<Content, String> {
    let state = app.state::<BubbleState>();
    let content = state.0.lock().unwrap();
    if content.input && content.seq == seq {
        Ok(content.clone())
    } else {
        Err("Esta conversación ya se cerró. Vuelve a abrirla para preguntar.".into())
    }
}

pub fn accept_choice(app: &AppHandle, seq: u64, id: &str) -> bool {
    let state = app.state::<BubbleState>();
    let mut c = state.0.lock().unwrap();
    if c.seq != seq || !c.buttons.iter().any(|b| b.id == id) {
        return false;
    }
    c.buttons.clear();
    true
}

#[tauri::command]
pub async fn bubble_close(app: AppHandle, seq: u64) {
    // Solo cerramos si nadie ha puesto otro mensaje mientras tanto.
    let current = app.state::<BubbleState>().0.lock().unwrap().seq;
    if current == seq {
        hide(&app);
    }
}
