//! Lo que hace Coma: bienvenida, descarga del modelo, conversación y reglas.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_autostart::ManagerExt;

use crate::behavior::{self, Action, Behavior, Inputs, Rules};
use crate::brain::{Brain, BrainError, Role, Style, Turn};
use crate::bubble::{self, Button, Content};
use crate::model::{self, ModelSpec};
use crate::context::{self, Extra};
use crate::initiative::{self, Initiative};
use crate::sensors::{ActiveApp, ForegroundSensor, ScreenReader};
use crate::{privacy, sensors, settings, tray, PET};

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
    /// "No molestar" activo hasta este momento.
    pub dnd_until: Mutex<Option<Instant>>,
    /// Escondida porque hay una app a pantalla completa.
    pub hidden_for_fullscreen: AtomicBool,
    /// Cuándo mirar por su cuenta y qué ha ofrecido.
    pub initiative: Mutex<Initiative>,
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
            dnd_until: Mutex::new(None),
            hidden_for_fullscreen: AtomicBool::new(false),
            initiative: Mutex::new(Initiative::default()),
        }
    }

    fn status(&self) -> ModelStatus {
        *self.model.lock().unwrap()
    }

    /// La app activa, salvo que sea privada o que la persona haya pedido que
    /// Coma no vea lo que hace: entonces Coma no sabe nada de ella.
    pub fn visible_app(&self, app: &AppHandle) -> Option<ActiveApp> {
        let s = settings::load(app);
        if s.blind {
            return None;
        }
        let active = self.foreground.active()?;
        (!privacy::is_private(&active, &s.excluded_apps)).then_some(active)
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
    match id.as_str() {
        "help" => return accept_offer(&app),
        "later" => {
            app.state::<Coma>().initiative.lock().unwrap().declined();
            bubble::hide(&app);
            return;
        }
        _ => {}
    }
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
    match coma.status() {
        ModelStatus::Ready => {
            // Si Coma ve lo que haces, mira la pantalla y lo copiado por su
            // cuenta; si no, puedes darle lo copiado tú.
            let watching = !settings::load(&app).blind;
            let clip = if watching { None } else { read_clipboard() };
            let visible = coma.visible_app(&app);
            bubble::show(
                &app,
                Content {
                    input: true,
                    clipboard: clip.as_deref().map(context::preview),
                    app: visible.map(|a| a.name),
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
    let active = coma.visible_app(&app);
    // Si Coma ve lo que haces, mira la ventana y lo que acabas de copiar
    // sin que se lo pidas. Si algo falla al mirar, contesta igual.
    let watching = !settings::load(&app).blind;
    let auto = watching && active.is_some();
    let use_clipboard =
        use_clipboard || (watching && coma.initiative.lock().unwrap().clipboard_is_fresh(Instant::now()));

    let mut fresh = Extra::default();
    if use_clipboard {
        fresh.clipboard = read_clipboard();
    }
    if look && active.is_none() {
        return Err("Esa ventana es privada: no la miro.".into());
    }
    if look || auto {
        if let Some(reader) = coma.screen.clone() {
            pet_state(&app, "looking");
            let read = tauri::async_runtime::spawn_blocking(move || reader.read()).await;
            pet_state(&app, "idle");
            match read {
                Ok(Ok(text)) => match context::tidy(&text) {
                    Some(t) => fresh.screen = Some(t),
                    None if look => return Err("He mirado, pero no veo texto en esa ventana.".into()),
                    None => {}
                },
                Ok(Err(e)) if look => return Err(format!("No he podido mirar tu pantalla: {e}.")),
                Err(_) if look => return Err("No he podido mirar tu pantalla.".into()),
                _ => {}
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
            Style::Chat,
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
            consider_offer(&app, idle, quiet);
        }
    });
}

/// Si Coma ve lo que haces y llevas un rato en la misma ventana, la mira y
/// le pregunta al modelo si hay algo en lo que echarte una mano. Solo habla
/// si lo hay; si no, se calla y espera a que cambies de ventana.
fn consider_offer(app: &AppHandle, idle: u64, quiet: bool) {
    let coma = app.state::<Coma>();
    if settings::load(app).blind {
        return;
    }
    let now = Instant::now();
    coma.initiative.lock().unwrap().note_clipboard(read_clipboard().as_deref(), now);
    if quiet || idle >= initiative::AWAY_AFTER_S || coma.status() != ModelStatus::Ready {
        return;
    }
    let Some(reader) = coma.screen.clone() else { return };
    let Some(active) = coma.visible_app(app) else { return };
    let window = initiative::window_key(&active.process, &active.title);
    {
        let mut ini = coma.initiative.lock().unwrap();
        if !ini.should_consider(&window, now) {
            return;
        }
        ini.busy = true;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let coma = app.state::<Coma>();
        eprintln!("iniciativa: mirando {window}");
        let screen = match tauri::async_runtime::spawn_blocking(move || reader.read()).await {
            Ok(Ok(t)) => context::tidy(&t),
            Ok(Err(e)) => {
                eprintln!("iniciativa: no pude leer la pantalla: {e}");
                None
            }
            Err(_) => None,
        };
        eprintln!("iniciativa: {} caracteres de pantalla", screen.as_ref().map_or(0, |t| t.chars().count()));
        let fresh_clip = coma.initiative.lock().unwrap().clipboard_is_fresh(Instant::now());
        let extra = Extra { screen, clipboard: if fresh_clip { read_clipboard() } else { None } };
        let msg = context::compose(Some(&active), &extra, initiative::ASK_FOR_OFFER);
        let mut out = String::new();
        let result = coma
            .brain
            .reply(vec![Turn { role: Role::User, content: msg }], Style::Offer, Box::new(|t: &str| out.push_str(t)))
            .await;
        coma.initiative.lock().unwrap().busy = false;
        if let Err(e) = result {
            eprintln!("iniciativa: {e}");
            return;
        }
        eprintln!("iniciativa [{window}]: {out}");
        let Some(offer) = initiative::clean_offer(&out) else {
            eprintln!("iniciativa: nada que ofrecer");
            return;
        };
        // Mientras pensaba, puede que ya estés en otra cosa.
        let still_here = coma.visible_app(&app).is_some_and(|a| initiative::window_key(&a.process, &a.title) == window);
        if !still_here || bubble::is_busy(&app) || coma.dnd() || coma.paused.load(Ordering::Relaxed) {
            eprintln!("iniciativa: no la enseño (sigue aquí: {still_here}, bocadillo ocupado: {})", bubble::is_busy(&app));
            return;
        }
        coma.initiative.lock().unwrap().offered(offer.clone(), Instant::now());
        pet_state(&app, "happy");
        bubble::show(
            &app,
            Content {
                text: offer,
                buttons: vec![Button { id: "help", label: "Sí, ayúdame" }, Button { id: "later", label: "Ahora no" }],
                ttl_ms: Some(initiative::OFFER_TTL_MS),
                ..Default::default()
            },
        );
    });
}

/// Aceptas la propuesta: la conversación sigue desde ella, mirando otra vez
/// la ventana, como si hubieras contestado «Sí».
fn accept_offer(app: &AppHandle) {
    let coma = app.state::<Coma>();
    let offer = {
        let mut ini = coma.initiative.lock().unwrap();
        ini.accepted();
        ini.offer.take()
    };
    let Some(offer) = offer else { return bubble::hide(app) };
    {
        let mut h = coma.history.lock().unwrap();
        if h.1.elapsed() > FORGET_AFTER {
            h.0.clear();
        }
        h.0.push(Turn { role: Role::User, content: initiative::ASK_FOR_OFFER.into() });
        h.0.push(Turn { role: Role::Assistant, content: offer });
        h.1 = Instant::now();
    }
    bubble::show(
        app,
        Content {
            input: true,
            auto_ask: Some("Sí, por favor.".into()),
            app: coma.visible_app(app).map(|a| a.name),
            ..Default::default()
        },
    );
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
    let full = coma.foreground.active().is_some_and(|a| a.fullscreen);
    tray::refresh_privacy_item(app);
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
