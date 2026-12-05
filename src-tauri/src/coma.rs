//! El estado de Coma y su vida: bienvenida, descarga de los modelos, sueño,
//! paseos y esconderse con pantalla completa. Lo que hace por ti vive en
//! las recetas (`recipes/`) y se ve en el Hilo.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_autostart::ManagerExt;

use crate::behavior::{Action, Behavior, Inputs, Rules};
use crate::brain::Brains;
use crate::bubble::{self, Button, Content};
use crate::model::{self, ModelSpec};
use crate::sensors::{ActiveApp, ForegroundSensor, ScreenReader};
use crate::{cards, hilo, privacy, recipes, sensors, settings, tray, PET};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ModelStatus {
    Missing,
    Downloading(u8),
    Ready,
    Failed,
}

pub struct Coma {
    pub paused: AtomicBool,
    models: Mutex<HashMap<&'static str, ModelStatus>>,
    needed: Vec<&'static ModelSpec>,
    downloading: AtomicBool,
    pub brains: Brains,
    pub model_dir: PathBuf,
    pub foreground: Box<dyn ForegroundSensor>,
    pub screen: Option<Arc<dyn ScreenReader>>,
    /// "No molestar" activo hasta este momento.
    pub dnd_until: Mutex<Option<Instant>>,
    /// Escondida porque hay una app a pantalla completa.
    pub hidden_for_fullscreen: AtomicBool,
    /// Segundos sin tocar teclado ni ratón (último tick).
    pub idle_s: AtomicU64,
}

impl Coma {
    pub fn new(brains: Brains, model_dir: PathBuf, needed: Vec<&'static ModelSpec>, foreground: Box<dyn ForegroundSensor>) -> Self {
        let models = needed
            .iter()
            .map(|m| (m.id, if model::is_ready(&model_dir, m) { ModelStatus::Ready } else { ModelStatus::Missing }))
            .collect();
        Self {
            paused: AtomicBool::new(false),
            models: Mutex::new(models),
            needed,
            downloading: AtomicBool::new(false),
            brains,
            model_dir,
            foreground,
            screen: sensors::screen_reader().map(Arc::from),
            dnd_until: Mutex::new(None),
            hidden_for_fullscreen: AtomicBool::new(false),
            idle_s: AtomicU64::new(0),
        }
    }

    fn status(&self, m: &ModelSpec) -> ModelStatus {
        self.models.lock().unwrap().get(m.id).copied().unwrap_or(ModelStatus::Missing)
    }

    fn set_status(&self, m: &ModelSpec, s: ModelStatus) {
        self.models.lock().unwrap().insert(m.id, s);
    }

    fn all_ready(&self) -> bool {
        self.needed.iter().all(|m| self.status(m) == ModelStatus::Ready)
    }

    /// Porcentaje de descarga si aún no sabe escribir (ningún modelo listo).
    pub fn learning(&self) -> Option<u8> {
        if self.needed.iter().any(|m| m.id != model::EMBED.id && self.status(m) == ModelStatus::Ready) {
            return None;
        }
        self.needed.iter().find_map(|m| match self.status(m) {
            ModelStatus::Downloading(p) => Some(p),
            _ => None,
        })
    }

    /// La app activa, salvo que sea privada: entonces Coma no sabe nada de ella.
    pub fn visible_app(&self, app: &AppHandle) -> Option<ActiveApp> {
        let active = self.foreground.active()?;
        (!privacy::is_private(&active, &settings::load(app).excluded_apps)).then_some(active)
    }

    pub fn dnd(&self) -> bool {
        let mut until = self.dnd_until.lock().unwrap();
        if until.is_some_and(|t| Instant::now() >= t) {
            *until = None;
        }
        until.is_some()
    }

    /// No es momento de hablar: en pausa, no molestar o pantalla completa.
    pub fn quiet(&self) -> bool {
        self.paused.load(Ordering::Relaxed) || self.dnd() || self.hidden_for_fullscreen.load(Ordering::Relaxed)
    }
}

pub fn pet_state(app: &AppHandle, state: &str) {
    let _ = app.emit_to(PET, "coma://state", state);
}

/// Arranque: bienvenida la primera vez; si no, retoma lo pendiente.
pub fn start(app: &AppHandle) {
    let s = settings::load(app);
    if !s.onboarded {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            bubble::show(
                &app,
                Content {
                    text: "¡Hola! Soy Coma. Te dejo hechas las cosas pequeñas del ordenador: ordenar Descargas, apuntar citas, recordarte cosas. ¿Me quedo contigo?".into(),
                    buttons: vec![Button { id: "stay", label: "Sí, quédate" }, Button { id: "today", label: "Solo hoy" }],
                    ..Default::default()
                },
            );
        });
    } else {
        start_downloads(app);
        if !s.welcomed {
            recipes::bienvenida::show(app);
        } else {
            after_welcome(app);
        }
    }
    cards::refresh(app);
    spawn_life(app);
}

// Los comandos que pueden crear ventanas son async: en Windows, crear una
// ventana desde un comando síncrono (hilo principal) bloquea la app (wry#583).
#[tauri::command]
pub async fn bubble_choice(app: AppHandle, id: String) {
    let mut s = settings::load(&app);
    if id == "stay" {
        if let Err(e) = app.autolaunch().enable() {
            eprintln!("no se pudo activar el arranque automático: {e}");
        }
    }
    s.onboarded = true;
    settings::save(&app, &s);
    bubble::hide(&app);
    pet_state(&app, "happy");
    start_downloads(&app);
    recipes::bienvenida::show(&app);
    hilo::open(&app, false);
}

/// Tras las tres preguntas (o al arrancar si ya se hicieron): cada receta
/// empieza a mirar lo suyo.
pub fn after_welcome(app: &AppHandle) {
    recipes::start_watchers(app);
}

/// Descarga en orden lo que falta: primero el modelo pequeño, que da
/// servicio antes; luego el que redacta, sin barra ni avisos.
pub fn start_downloads(app: &AppHandle) {
    let coma = app.state::<Coma>();
    if coma.all_ready() || coma.downloading.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let coma = app.state::<Coma>();
        let url = settings::load(&app).model_url;
        let mut failed = false;
        for (i, spec) in coma.needed.clone().into_iter().enumerate() {
            if coma.status(spec) == ModelStatus::Ready {
                continue;
            }
            let first = i == 0;
            coma.set_status(spec, ModelStatus::Downloading(0));
            let mut last = u8::MAX;
            let progress_app = app.clone();
            let result = model::download(&coma.model_dir, spec, if first { url.as_deref() } else { None }, |p| {
                let pct = p.percent();
                if pct == last {
                    return;
                }
                last = pct;
                progress_app.state::<Coma>().set_status(spec, ModelStatus::Downloading(pct));
                if first {
                    let _ = progress_app.emit_to(PET, "coma://download", pct);
                    let _ = progress_app.emit_to(hilo::HILO, "hilo://learning", pct);
                    tray::set_tooltip(&progress_app, &format!("Coma · aprendiendo a escribir {pct}%"));
                }
            })
            .await;
            match result {
                Ok(_) => {
                    coma.set_status(spec, ModelStatus::Ready);
                    if first {
                        let _ = app.emit_to(PET, "coma://download", 100);
                        let _ = app.emit_to(hilo::HILO, "hilo://learning", 100);
                        tray::set_tooltip(&app, "Coma");
                        pet_state(&app, "happy");
                        cards::note(&app, "bienvenida", "He aprendido a escribir: ya puedes pedirme cosas en el Hilo.".into(), None);
                    }
                }
                Err(e) => {
                    eprintln!("descarga de {}: {e}", spec.file);
                    coma.set_status(spec, ModelStatus::Failed);
                    if first {
                        tray::set_tooltip(&app, "Coma · sin conexión para aprender a escribir");
                    }
                    failed = true;
                    break;
                }
            }
        }
        coma.downloading.store(false, Ordering::SeqCst);
        if failed {
            tokio::time::sleep(Duration::from_secs(10 * 60)).await;
            start_downloads(&app);
        }
    });
}

/// Atajo de teclado: abre el Hilo con el campo para escribir.
pub async fn summon(app: AppHandle) {
    pet_state(&app, "awake");
    hilo::open(&app, true);
}

/// Clic en Coma: abre o cierra su Hilo.
#[tauri::command]
pub async fn pet_click(app: AppHandle) {
    if app.state::<Coma>().paused.load(Ordering::Relaxed) {
        return;
    }
    hilo::toggle(&app);
}

/// Cada 20 s: consulta la inactividad, duerme o despierta a Coma, libera los
/// motores que llevan rato sin usarse y avisa a las recetas con horario.
fn spawn_life(app: &AppHandle) {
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
            coma.brains.idle_tick();
            cards::tick(&app);
            let dnd = coma.dnd();
            tray::set_dnd_checked(&app, dnd);
            if coma.paused.load(Ordering::Relaxed) {
                continue;
            }
            let Some(idle) = sensor.idle_seconds() else { continue };
            coma.idle_s.store(idle, Ordering::Relaxed);
            let now = t0.elapsed().as_secs();
            let quiet = coma.quiet() || hilo::is_open(&app) || bubble::is_busy(&app);
            for action in rules.tick(Inputs { now, idle, quiet }) {
                match action {
                    Action::Sleep => {
                        if !bubble::is_busy(&app) {
                            bubble::hide(&app);
                        }
                        pet_state(&app, "sleeping");
                    }
                    Action::Wake { away: _ } => pet_state(&app, "awake"),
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
    if app.get_webview_window(bubble::BUBBLE).is_some() || hilo::is_open(app) {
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
            hilo::close(app);
            let _ = pet.hide();
        } else {
            let _ = pet.show();
        }
    }
}
