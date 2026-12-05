use std::sync::Mutex;

use tauri::menu::{CheckMenuItem, IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, Wry};

use crate::{bubble, coma::Coma, hilo, recipes, settings, PET};

/// Entradas del menú que cambian de texto o de marca.
struct Items {
    pause: Mutex<MenuItem<Wry>>,
    dnd: Mutex<CheckMenuItem<Wry>>,
    privacy: Mutex<MenuItem<Wry>>,
    notices: Mutex<Vec<CheckMenuItem<Wry>>>,
}

const DND_FOR: std::time::Duration = std::time::Duration::from_secs(60 * 60);

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Abrir el Hilo", true, None::<&str>)?;
    let pause = MenuItem::with_id(app, "pause", "Pausar a Coma", true, None::<&str>)?;
    let dnd = CheckMenuItem::with_id(app, "dnd", "No molestar durante 1 hora", true, false, None::<&str>)?;
    let privacy = MenuItem::with_id(app, "privacy", "No mirar esta app", false, None::<&str>)?;
    // Avisos: una casilla por receta, para silenciar las que no quieras.
    let muted = settings::load(app).muted;
    let mut notices = Vec::new();
    for r in recipes::mutable() {
        let on = !muted.iter().any(|m| m == r.id());
        notices.push(CheckMenuItem::with_id(app, format!("notice:{}", r.id()), r.label().unwrap_or_default(), true, on, None::<&str>)?);
    }
    let notice_refs: Vec<&dyn IsMenuItem<Wry>> = notices.iter().map(|n| n as &dyn IsMenuItem<Wry>).collect();
    let notices_menu = Submenu::with_items(app, "Avisos", true, &notice_refs)?;
    let web = CheckMenuItem::with_id(app, "web", "Buscar en internet cuando haga falta", true, settings::load(app).web, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Salir", true, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let sep3 = PredefinedMenuItem::separator(app)?;
    let menu = Menu::with_items(app, &[&open, &sep1, &pause, &dnd, &sep2, &privacy, &notices_menu, &web, &sep3, &quit])?;

    app.manage(Items {
        pause: Mutex::new(pause),
        dnd: Mutex::new(dnd),
        privacy: Mutex::new(privacy),
        notices: Mutex::new(notices),
    });

    let mut builder = TrayIconBuilder::with_id("coma")
        .tooltip("Coma")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => {
                let app = app.clone();
                tauri::async_runtime::spawn(async move { hilo::open(&app, false) });
            }
            "pause" => toggle(app),
            "dnd" => toggle_dnd(app),
            "privacy" => toggle_privacy(app),
            "web" => {
                let mut s = settings::load(app);
                s.web = !s.web;
                settings::save(app, &s);
            }
            "quit" => app.exit(0),
            id => {
                if let Some(r) = id.strip_prefix("notice:") {
                    toggle_notice(app, r);
                }
            }
        })
        .on_tray_icon_event(|tray, event| {
            // Clic izquierdo en el icono: abrir el Hilo (o despertar a Coma).
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                let app = tray.app_handle().clone();
                let paused = app.state::<Coma>().paused.load(std::sync::atomic::Ordering::Relaxed);
                if paused {
                    set_paused(&app, false);
                } else {
                    tauri::async_runtime::spawn(async move { hilo::toggle(&app) });
                }
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

fn toggle(app: &AppHandle) {
    let visible = app.get_webview_window(PET).and_then(|w| w.is_visible().ok()).unwrap_or(true);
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
        hilo::close(app);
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

fn toggle_notice(app: &AppHandle, recipe: &str) {
    let mut s = settings::load(app);
    if s.muted.iter().any(|m| m == recipe) {
        s.muted.retain(|m| m != recipe);
    } else {
        s.muted.push(recipe.to_string());
    }
    settings::save(app, &s);
    refresh_muted(app);
}

/// Pone las casillas de «Avisos» como dicen los ajustes.
pub fn refresh_muted(app: &AppHandle) {
    let Some(items) = app.try_state::<Items>() else { return };
    let muted = settings::load(app).muted;
    for item in items.notices.lock().unwrap().iter() {
        let id = item.id().as_ref().trim_start_matches("notice:").to_string();
        let _ = item.set_checked(!muted.contains(&id));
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
    let mut s = settings::load(app);
    let was = s.excluded_apps.iter().any(|e| e.eq_ignore_ascii_case(&active.process));
    if was {
        s.excluded_apps.retain(|e| !e.eq_ignore_ascii_case(&active.process));
    } else {
        s.excluded_apps.push(active.process.clone());
    }
    settings::save(app, &s);
    refresh_privacy_item(app);
    bubble::say(
        app,
        if was {
            format!("Vale, vuelvo a poder ayudarte con {}.", active.name)
        } else {
            format!("Hecho: no miraré {} ni lo que copies en ella.", active.name)
        },
    );
}

pub fn refresh_privacy_item(app: &AppHandle) {
    let Some(items) = app.try_state::<Items>() else { return };
    let coma = app.state::<Coma>();
    let active = coma.foreground.active();
    let Ok(item) = items.privacy.lock() else { return };
    match active {
        Some(a) if !a.name.is_empty() => {
            let s = settings::load(app);
            let excluded = s.excluded_apps.iter().any(|e| e.eq_ignore_ascii_case(&a.process));
            let fixed = !excluded && crate::privacy::is_private(&a, &s.excluded_apps);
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
