use std::sync::Mutex;

use tauri::menu::{CheckMenuItem, IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, Wry};

use crate::{bubble, coma::Coma, hardware, model, settings, PET};

/// Entradas del menú que cambian de texto o de marca.
struct Items {
    pause: Mutex<MenuItem<Wry>>,
    dnd: Mutex<CheckMenuItem<Wry>>,
    privacy: Mutex<MenuItem<Wry>>,
    brains: Mutex<Vec<CheckMenuItem<Wry>>>,
    gpu: CheckMenuItem<Wry>,
}

const DND_FOR: std::time::Duration = std::time::Duration::from_secs(60 * 60);

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let pause = MenuItem::with_id(app, "pause", "Pausar a Coma", true, None::<&str>)?;
    // Cerebro: automático según la RAM, o uno fijo para probar.
    let s = settings::load(app);
    let current = s.as_ref().and_then(|s| s.model.as_deref()).filter(|id| *id != "auto");
    let profile = hardware::Profile::detect();
    let auto_label = format!(
        "Cerebro automático ({}, {:.0} GB de RAM)",
        if model::for_tier(profile.tier).id == model::SMALL.id { "pequeño" } else { "mediano" },
        profile.ram_gb
    );
    let mut brains = vec![CheckMenuItem::with_id(app, "model:auto", auto_label, true, current.is_none(), None::<&str>)?];
    for m in model::MODELS {
        brains.push(CheckMenuItem::with_id(app, format!("model:{}", m.id), m.label, true, current == Some(m.id), None::<&str>)?);
    }
    let gpu = CheckMenuItem::with_id(app, "gpu", "Usar la tarjeta gráfica si hay", true, !s.as_ref().is_some_and(|s| s.cpu_only), None::<&str>)?;
    let dnd = CheckMenuItem::with_id(app, "dnd", "No molestar durante 1 hora", true, false, None::<&str>)?;
    let privacy = MenuItem::with_id(app, "privacy", "No mirar esta app", false, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Salir", true, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let sep3 = PredefinedMenuItem::separator(app)?;
    let mut advanced: Vec<&dyn IsMenuItem<Wry>> = brains.iter().map(|b| b as &dyn IsMenuItem<Wry>).collect();
    advanced.extend([&sep3 as &dyn IsMenuItem<Wry>, &gpu]);
    let advanced = Submenu::with_items(app, "Ajustes avanzados", s.is_some(), &advanced)?;
    let menu = Menu::with_items(app, &[&pause, &dnd, &sep1, &privacy, &advanced, &sep2, &quit])?;

    app.manage(Items {
        pause: Mutex::new(pause),
        dnd: Mutex::new(dnd),
        privacy: Mutex::new(privacy),
        brains: Mutex::new(brains.clone()),
        gpu,
    });

    let mut builder = TrayIconBuilder::with_id("coma")
        .tooltip("Coma")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "pause" => toggle(app),
            "dnd" => toggle_dnd(app),
            "privacy" => toggle_privacy(app),
            "gpu" => {
                match settings::update(app, |s| s.cpu_only = !s.cpu_only) {
                    Ok(()) => app.restart(),
                    Err(e) => {
                        if let Some(s) = settings::load(app) {
                            let _ = app.state::<Items>().gpu.set_checked(!s.cpu_only);
                        }
                        settings::report_error(app, e);
                    }
                }
            }
            "quit" => app.exit(0),
            id => {
                if let Some(m) = id.strip_prefix("model:") {
                    switch_model(app, m);
                }
            }
        })
        .on_tray_icon_event(|tray, event| {
            // Clic izquierdo en el icono: pausar o despertar a Coma.
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                toggle(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

fn toggle(app: &AppHandle) {
    let visible = app
        .get_webview_window(PET)
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(true);
    set_paused(app, visible);
}

/// Pausar oculta la ventana: sin ventana visible, el webview no pinta nada.
pub fn set_paused(app: &AppHandle, paused: bool) {
    let Some(win) = app.get_webview_window(PET) else {
        return;
    };
    let _ = if paused { win.hide() } else { win.show() };
    if let Some(items) = app.try_state::<Items>() {
        if let Ok(item) = items.pause.lock() {
            let _ = item.set_text(if paused { "Despertar a Coma" } else { "Pausar a Coma" });
        }
    }
    if paused {
        bubble::hide(app);
    }
    if let Some(coma) = app.try_state::<Coma>() {
        coma.paused.store(paused, std::sync::atomic::Ordering::Relaxed);
    }
    let _ = app.emit("coma://paused", paused);
}

pub fn set_tooltip(app: &AppHandle, text: &str) {
    if let Some(tray) = app.tray_by_id("coma") {
        let _ = tray.set_tooltip(Some(text));
    }
}

/// Cambia de cerebro y reinicia Coma para cargarlo. Si no está descargado,
/// al arrancar lo descarga con su barrita de progreso.
fn switch_model(app: &AppHandle, id: &str) {
    let Some(s) = settings::load(app) else { return };
    let new = (id != "auto").then(|| id.to_string());
    if s.model.as_deref().filter(|m| *m != "auto") == new.as_deref() {
        // Pulsar el ya elegido lo desmarcaría: se vuelve a marcar.
        if let Some(items) = app.try_state::<Items>() {
            for b in items.brains.lock().unwrap().iter() {
                if b.id().as_ref() == format!("model:{id}") {
                    let _ = b.set_checked(true);
                }
            }
        }
        return;
    }
    match settings::update(app, |s| s.model = new) {
        Ok(()) => app.restart(),
        Err(e) => {
            let selected = format!("model:{}", s.model.as_deref().unwrap_or("auto"));
            for b in app.state::<Items>().brains.lock().unwrap().iter() {
                let _ = b.set_checked(b.id().as_ref() == selected);
            }
            settings::report_error(app, e);
        }
    }
}

fn toggle_dnd(app: &AppHandle) {
    let coma = app.state::<Coma>();
    let on = !coma.dnd();
    *coma.dnd_until.lock().unwrap() = on.then(|| std::time::Instant::now() + DND_FOR);
    set_dnd_checked(app, on);
    if on {
        bubble::hide(app);
    }
    let _ = app.emit_to(PET, "coma://state", if on { "dnd" } else { "dnd-off" });
}

pub fn set_dnd_checked(app: &AppHandle, on: bool) {
    if let Some(items) = app.try_state::<Items>() {
        if let Ok(item) = items.dnd.lock() {
            if item.is_checked().ok() != Some(on) {
                let _ = item.set_checked(on);
                if !on {
                    let _ = app.emit_to(PET, "coma://state", "dnd-off");
                }
            }
        }
    }
}

/// Excluye la app activa (o la vuelve a permitir). El texto del menú dice
/// cuál es, y se actualiza cada vez que cambias de app.
fn toggle_privacy(app: &AppHandle) {
    let coma = app.state::<Coma>();
    let Some(active) = coma.foreground.active() else { return };
    let mut was = false;
    if let Err(e) = settings::update(app, |s| {
        was = s.excluded_apps.iter().any(|e| e.eq_ignore_ascii_case(&active.process));
        if was {
            s.excluded_apps.retain(|e| !e.eq_ignore_ascii_case(&active.process));
        } else {
            s.excluded_apps.push(active.process.clone());
        }
    }) {
        settings::report_error(app, e);
        return;
    }
    crate::coma::on_foreground_change(app);
    bubble::say(
        app,
        if was {
            format!("Vale, vuelvo a poder ayudarte con {}.", active.name)
        } else {
            format!("Hecho: no miraré {} ni sabré que la usas.", active.name)
        },
    );
}

pub fn refresh_privacy_item(app: &AppHandle, active: Option<&crate::sensors::ActiveApp>, settings: Option<&settings::Settings>) {
    let Some(items) = app.try_state::<Items>() else { return };
    let Ok(item) = items.privacy.lock() else { return };
    let Some(s) = settings else {
        let _ = item.set_text("Lectura de ventanas desactivada");
        let _ = item.set_enabled(false);
        return;
    };
    match active {
        Some(a) if !a.name.is_empty() => {
            let excluded = s.excluded_apps.iter().any(|e| e.eq_ignore_ascii_case(&a.process));
            let fixed = !excluded && crate::privacy::is_private(a, &s.excluded_apps);
            let text = if fixed {
                format!("{} es privada: no la miro", a.name)
            } else if excluded {
                format!("Volver a mirar {}", a.name)
            } else {
                format!("No mirar {}", a.name)
            };
            let _ = item.set_text(text);
            let _ = item.set_enabled(!fixed);
        }
        _ => {
            let _ = item.set_text("No mirar esta app");
            let _ = item.set_enabled(false);
        }
    }
}
