use std::sync::Mutex;

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, Wry};

use crate::{bubble, coma::Coma, PET};

/// Guardamos la entrada "Pausar" para poder cambiar su texto.
struct PauseItem(Mutex<MenuItem<Wry>>);

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let pause = MenuItem::with_id(app, "pause", "Pausar a Coma", true, None::<&str>)?;
    // Los ajustes llegarán en un hito posterior; de momento se ven desactivados.
    let settings = MenuItem::with_id(app, "settings", "Ajustes (pronto)", false, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Salir", true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;
    let menu = Menu::with_items(app, &[&pause, &settings, &separator, &quit])?;

    app.manage(PauseItem(Mutex::new(pause)));

    let mut builder = TrayIconBuilder::with_id("coma")
        .tooltip("Coma")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "pause" => toggle(app),
            "quit" => app.exit(0),
            _ => {}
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
    if let Some(item) = app.try_state::<PauseItem>() {
        if let Ok(item) = item.0.lock() {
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
