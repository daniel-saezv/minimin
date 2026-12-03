mod placement;
mod tray;

use tauri::Manager;

/// Etiqueta de la ventana donde vive Coma.
pub const PET: &str = "pet";

pub fn run() {
    tauri::Builder::default()
        // Si se abre Minimin dos veces, no aparece una segunda Coma:
        // despertamos a la que ya existe.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            tray::set_paused(app, false);
        }))
        .setup(|app| {
            // En macOS, sin icono en el Dock: Coma vive en la barra de menús.
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            let pet = app
                .get_webview_window(PET)
                .expect("falta la ventana de Coma en tauri.conf.json");
            placement::bottom_right(&pet)?;
            pet.show()?;

            tray::create(app.handle())?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("no se pudo arrancar Minimin");
}
