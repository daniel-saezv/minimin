//! Atajo de teclado global para llamar a Coma sin buscarla con el ratón:
//! Ctrl+Alt+Espacio en Windows y Linux, Control+Opción+C en Mac (allí
//! Control+Opción+Espacio cambia el idioma del teclado).

use tauri::AppHandle;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

#[cfg(target_os = "macos")]
pub const KEYS: &str = "Ctrl+Alt+C";
#[cfg(not(target_os = "macos"))]
pub const KEYS: &str = "Ctrl+Alt+Space";

pub fn plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri_plugin_global_shortcut::Builder::new()
        .with_handler(|app, _shortcut, event| {
            if event.state == ShortcutState::Pressed {
                let app = app.clone();
                // Igual que un clic: async, porque puede crear la burbuja.
                tauri::async_runtime::spawn(async move {
                    crate::coma::summon(app).await;
                });
            }
        })
        .build()
}

pub fn register(app: &AppHandle) {
    if let Err(e) = app.global_shortcut().register(KEYS) {
        // Otra app ya lo usa: Coma sigue funcionando con el clic.
        eprintln!("no se pudo registrar el atajo {KEYS}: {e}");
    }
}
