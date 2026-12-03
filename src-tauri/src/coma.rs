//! Lo que hace Coma: bienvenida, descarga del modelo, conversación y reglas.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_autostart::ManagerExt;

use crate::behavior::{self, Action, Behavior, Rules};
use crate::brain::{Brain, BrainError, Role, Turn};
use crate::bubble::{self, Button, Content};
use crate::model::{self, ModelSpec};
use crate::context::{self, Extra};
use crate::sensors::{ForegroundSensor, ScreenReader};
use crate::{sensors, settings, tray, PET};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ModelStatus {
    Missing,
    Downloading(u8),
    Ready,
    Failed,
}

pub struct Coma {
    pub paused: AtomicBool,
    pub model: Mutex<ModelStatus>,
    pub brain: Arc<dyn Brain>,
    history: Mutex<(Vec<Turn>, Instant)>,
    model_dir: std::path::PathBuf,
    spec: &'static ModelSpec,
    pub foreground: Box<dyn ForegroundSensor>,
    screen: Option<Arc<dyn ScreenReader>>,
    /// Lo copiado o leído de pantalla en esta conversación: las preguntas
    /// siguientes ("¿y el segundo punto?") lo siguen teniendo delante.
    extra: Mutex<Extra>,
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
        let ready = model::is_ready(&model_dir, spec);
        Self {
            paused: AtomicBool::new(false),
            model: Mutex::new(if ready { ModelStatus::Ready } else { ModelStatus::Missing }),
            brain,
            history: Mutex::new((Vec::new(), Instant::now())),
            model_dir,
            spec,
            foreground,
            screen: sensors::screen_reader().map(Arc::from),
            extra: Mutex::new(Extra::default()),
        }
    }

    fn status(&self) -> ModelStatus {
        *self.model.lock().unwrap()
    }
}

pub fn pet_state(app: &AppHandle, state: &str) {
    let _ = app.emit_to(PET, "coma://state", state);
}

/// Arranque: bienvenida la primera vez; si no, retoma la descarga pendiente.
pub fn start(app: &AppHandle) {
    let s = settings::load(app);
    let coma = app.state::<Coma>();
    if !s.onboarded {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            bubble::show(
                &app,
                Content {
                    text: "¡Hola! Soy Coma, la pausa que te acompaña. ¿Me quedo contigo? Me despertaré cuando enciendas el ordenador.".into(),
                    buttons: vec![
                        Button { id: "stay", label: "Sí, quédate" },
                        Button { id: "today", label: "Solo hoy" },
                    ],
                    ..Default::default()
                },
            );
        });
    } else if coma.status() != ModelStatus::Ready {
        start_download(app);
    }
    spawn_behavior(app);
}

// Los comandos que pueden crear la ventana del bocadillo son async: en
// Windows, crear una ventana desde un comando síncrono (hilo principal)
// bloquea la app entera (wry#583).
#[tauri::command]
pub async fn bubble_choice(app: AppHandle, id: String) {
    let mut s = settings::load(&app);
    match id.as_str() {
        "stay" => {
            if let Err(e) = app.autolaunch().enable() {
                eprintln!("no se pudo activar el arranque automático: {e}");
            }
            bubble::say(&app, "¡Bien! Mientras aprendo a hablar, que tardo unos minutos, te avisaré para hacer pausas.");
        }
        _ => bubble::say(&app, "Vale, hoy me quedo. Mientras aprendo a hablar, te avisaré para hacer pausas."),
    }
    s.onboarded = true;
    settings::save(&app, &s);
    pet_state(&app, "happy");
    start_download(&app);
}

pub fn start_download(app: &AppHandle) {
    let coma = app.state::<Coma>();
    {
        let mut st = coma.model.lock().unwrap();
        if matches!(*st, ModelStatus::Downloading(_) | ModelStatus::Ready) {
            return;
        }
        *st = ModelStatus::Downloading(0);
    }
    let dir = coma.model_dir.clone();
    let spec = coma.spec;
    let url = settings::load(app).model_url;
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
                tray::set_tooltip(&app, "Coma · sin conexión para aprender a hablar");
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

/// Clic en Coma: abrir el campo para preguntarle, si ya sabe hablar.
#[tauri::command]
pub async fn open_ask(app: AppHandle) {
    let coma = app.state::<Coma>();
    if coma.paused.load(Ordering::Relaxed) {
        return;
    }
    match coma.status() {
        ModelStatus::Ready => {
            let clip = read_clipboard();
            let app_name = coma.foreground.active().map(|a| a.name);
            bubble::show(
                &app,
                Content {
                    input: true,
                    clipboard: clip.as_deref().map(context::preview),
                    can_look: coma.screen.is_some(),
                    app: app_name,
                    ..Default::default()
                },
            )
        }
        ModelStatus::Downloading(p) => {
            bubble::say(&app, format!("Todavía estoy aprendiendo a hablar ({p}%). Te aviso cuando acabe."))
        }
        ModelStatus::Missing | ModelStatus::Failed => {
            if settings::load(&app).onboarded {
                bubble::say(&app, "Aún no sé hablar. Voy a intentar aprender ahora mismo.");
                start_download(&app);
            }
        }
    }
}

fn read_clipboard() -> Option<String> {
    let text = arboard::Clipboard::new().ok()?.get_text().ok()?;
    context::tidy(&text)
}

#[tauri::command]
pub async fn ask(
    app: AppHandle,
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
    let active = coma.foreground.active();

    // Primero lo que pide la persona: lo copiado y, si quiere, la pantalla.
    let mut fresh = Extra::default();
    if use_clipboard {
        fresh.clipboard = read_clipboard();
    }
    if look {
        if let Some(reader) = coma.screen.clone() {
            pet_state(&app, "looking");
            let read = tauri::async_runtime::spawn_blocking(move || reader.read()).await;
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
            if coma.paused.load(Ordering::Relaxed) {
                continue;
            }
            let Some(idle) = sensor.idle_seconds() else { continue };
            let now = t0.elapsed().as_secs();
            for action in rules.tick(now, idle) {
                match action {
                    Action::Sleep => {
                        if !bubble::is_busy(&app) {
                            bubble::hide(&app);
                        }
                        pet_state(&app, "sleeping");
                    }
                    Action::Wake => {
                        pet_state(&app, "awake");
                        bubble::say(&app, behavior::wake_line(now));
                    }
                    Action::SuggestBreak => {
                        if !bubble::is_busy(&app) {
                            pet_state(&app, "happy");
                            bubble::say(&app, behavior::break_line(now));
                        }
                    }
                }
            }
        }
    });
}
