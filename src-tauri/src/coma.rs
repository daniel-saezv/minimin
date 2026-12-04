//! Lo que hace Coma: bienvenida, descarga del modelo, conversación y reglas.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_autostart::ManagerExt;

use crate::behavior::{self, Action, Behavior, Inputs, Rules};
use crate::brain::{Brain, BrainError, Role, Turn};
use crate::bubble::{self, Button, Content};
use crate::model::{self, ModelSpec};
use crate::context::{self, Extra};
use crate::sensors::{ActiveApp, ForegroundSensor, ScreenReader};
use crate::{privacy, sensors, settings, tray, PET};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ModelStatus {
    Checking,
    Missing,
    Downloading(u8),
    Ready,
    Failed,
}

pub struct Coma {
    pub paused: AtomicBool,
    pub model: Mutex<ModelStatus>,
    pub brain: Arc<dyn Brain>,
    answering: tokio::sync::Mutex<()>,
    history: Mutex<(Vec<Turn>, Instant)>,
    model_dir: std::path::PathBuf,
    spec: &'static ModelSpec,
    pub foreground: Box<dyn ForegroundSensor>,
    screen: Option<Arc<dyn ScreenReader>>,
    /// Lo copiado o leído de pantalla en esta conversación: las preguntas
    /// siguientes ("¿y el segundo punto?") lo siguen teniendo delante.
    extra: Mutex<Extra>,
    /// "No molestar" activo hasta este momento.
    pub dnd_until: Mutex<Option<Instant>>,
    /// Escondida porque hay una app a pantalla completa.
    pub hidden_for_fullscreen: AtomicBool,
}

/// La conversación se olvida tras un rato sin hablar.
const FORGET_AFTER: Duration = Duration::from_secs(10 * 60);
const MAX_TURNS: usize = 6;

impl Coma {
    pub fn new(
        brain: Arc<dyn Brain>,
        model_dir: std::path::PathBuf,
        spec: &'static ModelSpec,
        foreground: Box<dyn ForegroundSensor>,
    ) -> Self {
        Self {
            paused: AtomicBool::new(false),
            model: Mutex::new(ModelStatus::Checking),
            brain,
            answering: tokio::sync::Mutex::new(()),
            history: Mutex::new((Vec::new(), Instant::now())),
            model_dir,
            spec,
            foreground,
            screen: sensors::screen_reader().map(Arc::from),
            extra: Mutex::new(Extra::default()),
            dnd_until: Mutex::new(None),
            hidden_for_fullscreen: AtomicBool::new(false),
        }
    }

    fn status(&self) -> ModelStatus {
        *self.model.lock().unwrap()
    }

    /// La app activa, salvo que sea privada: entonces Coma no sabe nada de ella.
    pub fn visible_app(&self, app: &AppHandle) -> Option<ActiveApp> {
        let settings = settings::load(app)?;
        let active = self.foreground.active()?;
        (!privacy::is_private(&active, &settings.excluded_apps)).then_some(active)
    }

    pub fn dnd(&self) -> bool {
        let mut until = self.dnd_until.lock().unwrap();
        if until.is_some_and(|t| Instant::now() >= t) {
            *until = None;
        }
        until.is_some()
    }
}

pub fn pet_state(app: &AppHandle, state: &str) {
    let _ = app.emit_to(PET, "coma://state", state);
}

/// Arranque: bienvenida la primera vez; si no, retoma la descarga pendiente.
pub fn start(app: &AppHandle) {
    spawn_behavior(app);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let coma = app.state::<Coma>();
        let status = match model::verify_installed(&coma.model_dir, coma.spec).await {
            Ok(true) => ModelStatus::Ready,
            Ok(false) => ModelStatus::Missing,
            Err(e) => {
                eprintln!("no se pudo comprobar el modelo local: {e}");
                ModelStatus::Failed
            }
        };
        *coma.model.lock().unwrap() = status;
        let s = settings::load(&app);
        if !s.as_ref().is_some_and(|s| s.onboarded) {
            if !bubble::is_busy(&app) { welcome(&app); }
        } else if s.is_some_and(|s| s.download_allowed) && status != ModelStatus::Ready {
            start_download(&app);
        }
    });
}

fn welcome(app: &AppHandle) {
    let (text, buttons) = if settings::load(app).is_none() {
        ("No puedo leer tus ajustes. No miraré tus ventanas. Si restableces los ajustes, tendrás que volver a excluir tus apps.",
         vec![Button { id: "restore", label: "Restablecer ajustes" }, Button { id: "later", label: "Ahora no" }])
    } else {
        ("¡Hola! Soy Coma. ¿Quieres que te acompañe cada vez que enciendas el ordenador?",
         vec![Button { id: "stay", label: "Sí, quédate" }, Button { id: "today", label: "Solo hoy" }])
    };
    bubble::show(app, Content { text: text.into(), buttons, ..Default::default() });
}

fn offer_chat(app: &AppHandle) {
    let spec = app.state::<Coma>().spec;
    bubble::show(app, Content {
        text: format!("Ya he elegido el chat para tu equipo. Solo necesita una descarga de {} MB. Después funciona sin internet.", spec.bytes.div_ceil(1_000_000)),
        buttons: vec![Button { id: "download", label: "Descargar" }, Button { id: "later", label: "Seguir sin chat" }],
        ..Default::default()
    });
}

// Los comandos que pueden crear la ventana del bocadillo son async: en
// Windows, crear una ventana desde un comando síncrono (hilo principal)
// bloquea la app entera (wry#583).
#[tauri::command]
pub async fn bubble_choice(app: AppHandle, seq: u64, id: String) {
    if !bubble::accept_choice(&app, seq, &id) {
        return;
    }
    match id.as_str() {
        "stay" | "today" => {
            let enable_startup = id == "stay" && match app.autolaunch().is_enabled() {
                Ok(enabled) => !enabled,
                Err(e) => {
                    eprintln!("comprobar arranque automático: {e}");
                    bubble::say(&app, "No he podido comprobar el inicio automático. Haz clic en mí para volver a elegir.");
                    return;
                }
            };
            if enable_startup {
                if let Err(e) = app.autolaunch().enable() {
                    eprintln!("arranque automático: {e}");
                    bubble::say(&app, "No he podido activar el inicio automático. Haz clic en mí para volver a elegir.");
                    return;
                }
            }
            if let Err(e) = settings::update(&app, |s| s.onboarded = true) {
                if enable_startup {
                    if let Err(rollback) = app.autolaunch().disable() {
                        eprintln!("guardar bienvenida: {e}; deshacer inicio automático: {rollback}");
                        bubble::say(&app, "No he podido guardar tus ajustes. El inicio automático puede haber quedado activado.");
                        return;
                    }
                }
                settings::report_error(&app, e);
                return;
            }
            pet_state(&app, "happy");
            if app.state::<Coma>().status() == ModelStatus::Ready {
                bubble::say(&app, "¡Ya podemos charlar! Haz clic en mí cuando quieras.");
            } else {
                offer_chat(&app);
            }
        }
        "download" => {
            if let Err(e) = settings::update(&app, |s| s.download_allowed = true) {
                settings::report_error(&app, e);
                return;
            }
            bubble::say(&app, "Te avisaré cuando podamos charlar. Mientras tanto, sigo contigo.");
            start_download(&app);
        }
        "later" => bubble::say(&app, "Sigo aquí para acompañarte. Haz clic en mí si cambias de idea."),
        "restore" => match app.state::<settings::Store>().restore() {
            Ok(()) => app.restart(),
            Err(e) => settings::report_error(&app, e),
        },
        _ => {
            eprintln!("acción de bienvenida no reconocida: {id}");
            bubble::say(&app, "No he podido aplicar esa opción. Haz clic en mí para volver a elegir.");
        }
    }
}

pub fn start_download(app: &AppHandle) {
    let Some(s) = settings::load(app).filter(|s| s.download_allowed) else { return };
    let coma = app.state::<Coma>();
    {
        let mut st = coma.model.lock().unwrap();
        if matches!(*st, ModelStatus::Checking | ModelStatus::Downloading(_) | ModelStatus::Ready) {
            return;
        }
        *st = ModelStatus::Downloading(0);
    }
    let dir = coma.model_dir.clone();
    let spec = coma.spec;
    let url = s.model_url;
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut last_pct = u8::MAX;
        let progress_app = app.clone();
        let result = model::download(&dir, spec, url.as_deref(), |p| {
            let pct = p.percent();
            if pct == last_pct {
                return;
            }
            last_pct = pct;
            *progress_app.state::<Coma>().model.lock().unwrap() = ModelStatus::Downloading(pct);
            let _ = progress_app.emit_to(PET, "coma://download", pct);
            tray::set_tooltip(&progress_app, &format!("Coma · aprendiendo a hablar {pct}%"));
        })
        .await;
        let coma = app.state::<Coma>();
        match result {
            Ok(_) => {
                *coma.model.lock().unwrap() = ModelStatus::Ready;
                let _ = app.emit_to(PET, "coma://download", 100);
                tray::set_tooltip(&app, "Coma");
                pet_state(&app, "happy");
                if !bubble::is_busy(&app) {
                    bubble::say(&app, "¡Ya sé hablar! Haz clic en mí cuando quieras preguntarme algo.");
                }
            }
            Err(e) => {
                eprintln!("descarga del modelo: {e}");
                *coma.model.lock().unwrap() = ModelStatus::Failed;
                tray::set_tooltip(&app, "Coma · descarga pendiente");
                bubble::say(&app, "No he podido terminar de aprender a hablar. Lo vuelvo a intentar en un rato.");
                let retry = app.clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(10 * 60)).await;
                    if retry.state::<Coma>().status() == ModelStatus::Failed {
                        start_download(&retry);
                    }
                });
            }
        }
    });
}

/// Atajo de teclado: Coma se despierta y abre el campo para preguntarle.
pub async fn summon(app: AppHandle) {
    pet_state(&app, "awake");
    open_ask(app).await;
}

/// Clic en Coma: abrir el campo para preguntarle, si ya sabe hablar.
#[tauri::command]
pub async fn open_ask(app: AppHandle) {
    let coma = app.state::<Coma>();
    if coma.paused.load(Ordering::Relaxed) {
        return;
    }
    let settings = settings::load(&app).filter(|s| s.onboarded);
    match (coma.status(), settings) {
        (ModelStatus::Checking, _) => bubble::say(&app, "Estoy comprobando el chat. Vuelve a probar en un momento."),
        (_, None) => welcome(&app),
        (ModelStatus::Ready, Some(_)) => {
            let clip = read_clipboard().unwrap_or_else(|e| {
                eprintln!("vista previa del portapapeles: {e}");
                None
            });
            let visible = coma.visible_app(&app);
            bubble::show(
                &app,
                Content {
                    input: true,
                    clipboard: clip.as_deref().map(context::preview),
                    clipboard_text: clip,
                    can_look: coma.screen.is_some() && visible.as_ref().is_some_and(|a| a.window.is_some()),
                    app: visible.as_ref().map(|a| a.name.clone()),
                    ocr_target: visible,
                    ..Default::default()
                },
            )
        }
        (ModelStatus::Downloading(p), Some(_)) => {
            bubble::say(&app, format!("Todavía estoy aprendiendo a hablar ({p}%). Te aviso cuando acabe."))
        }
        (ModelStatus::Missing | ModelStatus::Failed, Some(s)) => {
            if s.download_allowed {
                bubble::say(&app, "Aún no sé hablar. Voy a intentar aprender ahora mismo.");
                start_download(&app);
            } else {
                offer_chat(&app);
            }
        }
    }
}

fn read_clipboard() -> Result<Option<String>, arboard::Error> {
    match arboard::Clipboard::new()?.get_text() {
        Ok(text) => Ok(context::tidy(&text)),
        Err(arboard::Error::ContentNotAvailable) => Ok(None),
        Err(e) => Err(e),
    }
}

#[tauri::command]
pub async fn refresh_clipboard(app: AppHandle, seq: u64) -> Result<Option<String>, String> {
    bubble::input_content(&app, seq)?;
    let text = read_clipboard().map_err(|e| {
        eprintln!("actualizar el portapapeles: {e}");
        "No he podido leer lo copiado. La vista previa anterior no ha cambiado."
    })?;
    let state = app.state::<bubble::BubbleState>();
    let mut c = state.0.lock().unwrap();
    if !c.input || c.seq != seq {
        return Err("El bocadillo ha cambiado. Vuelve a abrirlo para actualizar lo copiado.".into());
    }
    c.clipboard = text.as_deref().map(context::preview);
    c.clipboard_text = text;
    Ok(c.clipboard.clone())
}

#[tauri::command]
pub async fn ask(
    app: AppHandle,
    seq: u64,
    question: String,
    use_clipboard: bool,
    look: bool,
    on_token: Channel<String>,
) -> Result<(), String> {
    let question = question.trim().to_string();
    if question.is_empty() {
        return Ok(());
    }
    let coma = app.state::<Coma>();
    let content = bubble::input_content(&app, seq)?;
    let _answering = coma.answering.try_lock().map_err(|_| "Todavía estoy terminando la respuesta anterior.")?;
    let active = coma.visible_app(&app);

    // Primero lo que pide la persona: lo copiado y, si quiere, la pantalla.
    let mut fresh = Extra::default();
    if use_clipboard {
        fresh.clipboard = content.clipboard_text;
    }
    if look {
        let target = content.ocr_target
            .filter(|target| content.can_look && active.as_ref().is_some_and(|now| target.same_document(now)))
            .ok_or("Esa ventana ha cambiado, es privada o ya no está disponible.")?;
        let reader = coma.screen.clone().ok_or("No puedo leer la pantalla en este equipo.")?;
        pet_state(&app, "looking");
        let capture_app = app.clone();
        let read = tauri::async_runtime::spawn_blocking(move || {
            reader.read(&target, &|now| {
                settings::load(&capture_app).is_some_and(|s| !privacy::is_private(now, &s.excluded_apps))
            })
        }).await;
        pet_state(&app, "idle");
        match read {
            Ok(Ok(text)) => match context::tidy(&text) {
                Some(t) => fresh.screen = Some(t),
                None => return Err("He mirado, pero no veo texto en esa ventana.".into()),
            },
            Ok(Err(e)) => return Err(format!("No he podido mirar tu pantalla: {e}.")),
            Err(_) => return Err("No he podido mirar tu pantalla.".into()),
        }
    }

    let (turns, extra) = {
        let mut h = coma.history.lock().unwrap();
        let mut extra = coma.extra.lock().unwrap();
        if h.1.elapsed() > FORGET_AFTER {
            h.0.clear();
            *extra = Extra::default();
        }
        if !fresh.is_empty() {
            *extra = fresh;
        }
        h.0.push(Turn { role: Role::User, content: question.clone() });
        let skip = h.0.len().saturating_sub(MAX_TURNS);
        h.0.drain(..skip);
        (h.0.clone(), extra.clone())
    };
    // El historial guarda la pregunta tal cual; el contexto solo va en la
    // última, para no repetir el mismo texto largo en cada turno.
    let mut turns = turns;
    if let Some(last) = turns.last_mut() {
        last.content = context::compose(active.as_ref(), &extra, &question);
    }

    pet_state(&app, "thinking");
    let mut answer = String::new();
    let mut first = true;
    let result = coma
        .brain
        .reply(
            turns,
            Box::new(|t: &str| {
                if first {
                    first = false;
                    pet_state(&app, "talking");
                }
                answer.push_str(t);
                let _ = on_token.send(t.to_string());
            }),
        )
        .await;
    pet_state(&app, "idle");

    let mut h = coma.history.lock().unwrap();
    h.1 = Instant::now();
    match result {
        Ok(()) => {
            h.0.push(Turn { role: Role::Assistant, content: answer });
            Ok(())
        }
        Err(e) => {
            h.0.pop();
            eprintln!("cerebro: {e}");
            Err(match e {
                BrainError::NotReady => "Todavía estoy aprendiendo a hablar.".into(),
                BrainError::Engine(_) if !answer.is_empty() => "Mi respuesta se ha interrumpido. Puedes volver a enviarme la pregunta.".into(),
                BrainError::Engine(_) => "Uy, me he liado. ¿Me lo preguntas otra vez?".into(),
            })
        }
    }
}

/// Cada 20 s: consulta la inactividad, aplica las reglas y libera el motor
/// si lleva tiempo sin usarse. No hace nada más entre medias.
fn spawn_behavior(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let sensor = sensors::idle_sensor();
        let mut rules = Behavior::new(Rules::default());
        let t0 = Instant::now();
        let mut tick = tokio::time::interval(Duration::from_secs(20));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let coma = app.state::<Coma>();
            coma.brain.idle_tick();
            let dnd = coma.dnd();
            tray::set_dnd_checked(&app, dnd);
            if coma.paused.load(Ordering::Relaxed) {
                continue;
            }
            let Some(idle) = sensor.idle_seconds() else { continue };
            let now = t0.elapsed().as_secs();
            let local = chrono::Local::now();
            let quiet = dnd || coma.hidden_for_fullscreen.load(Ordering::Relaxed) || bubble::is_busy(&app);
            let inputs = Inputs {
                now,
                idle,
                hour: chrono::Timelike::hour(&local) as u8,
                day: local.date_naive().to_epoch_days() as i64,
                quiet,
            };
            for action in rules.tick(inputs) {
                match action {
                    Action::Sleep => {
                        if !bubble::is_busy(&app) {
                            bubble::hide(&app);
                        }
                        pet_state(&app, "sleeping");
                    }
                    Action::Wake(greeting) => {
                        pet_state(&app, "awake");
                        if let Some(g) = greeting {
                            bubble::say(&app, behavior::greeting_line(g, now));
                        }
                    }
                    Action::SuggestBreak => {
                        pet_state(&app, "happy");
                        bubble::say(&app, behavior::break_line(now));
                    }
                    Action::LateNight => {
                        pet_state(&app, "yawn");
                        bubble::say(&app, behavior::late_line(now));
                    }
                    Action::Walk => walk(&app, now).await,
                }
            }
        }
    });
}

/// Paseíto por el borde de abajo: unos pasos a un lado, sin salirse del
/// área de trabajo. Mueve la ventana ~1,5 s a 30 fps y vuelve a estar quieta.
async fn walk(app: &AppHandle, seed: u64) {
    let Some(pet) = app.get_webview_window(PET) else { return };
    if app.get_webview_window(bubble::BUBBLE).is_some() {
        return;
    }
    let (Ok(pos), Ok(size), Ok(Some(monitor))) = (pet.outer_position(), pet.outer_size(), pet.current_monitor()) else {
        return;
    };
    let scale = pet.scale_factor().unwrap_or(1.0);
    let area = monitor.work_area();
    let min_x = area.position.x;
    let max_x = area.position.x + area.size.width as i32 - size.width as i32;
    let step = ((60 + seed % 90) as f64 * scale) as i32;
    // Hacia el lado con más sitio, alternando.
    let right = if seed % 2 == 0 { pos.x + step <= max_x } else { pos.x - step < min_x };
    let target = (if right { pos.x + step } else { pos.x - step }).clamp(min_x, max_x.max(min_x));
    if target == pos.x {
        return;
    }
    pet_state(app, if right { "walk-right" } else { "walk-left" });
    const FRAMES: i32 = 45;
    let mut frame = tokio::time::interval(Duration::from_millis(33));
    for i in 1..=FRAMES {
        frame.tick().await;
        // Suave al arrancar y al parar.
        let t = i as f64 / FRAMES as f64;
        let ease = t * t * (3.0 - 2.0 * t);
        let x = pos.x + ((target - pos.x) as f64 * ease) as i32;
        let _ = pet.set_position(tauri::PhysicalPosition::new(x, pos.y));
    }
    pet_state(app, "idle");
}

/// Con una app a pantalla completa (presentación, vídeo, juego), Coma se
/// esconde; al salir, vuelve. Lo llama el aviso de cambio de app activa.
pub fn on_foreground_change(app: &AppHandle) {
    let coma = app.state::<Coma>();
    let settings = settings::load(app);
    let active = settings.as_ref().and_then(|_| coma.foreground.active());
    tray::refresh_privacy_item(app, active.as_ref(), settings.as_ref());
    let full = active.is_some_and(|a| a.fullscreen);
    if coma.hidden_for_fullscreen.swap(full, Ordering::Relaxed) == full || coma.paused.load(Ordering::Relaxed) {
        return;
    }
    if let Some(pet) = app.get_webview_window(PET) {
        if full {
            bubble::hide(app);
            let _ = pet.hide();
        } else {
            let _ = pet.show();
        }
    }
}
