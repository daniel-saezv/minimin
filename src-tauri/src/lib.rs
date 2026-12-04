mod behavior;
mod brain;
mod bubble;
mod coma;
mod hardware;
mod context;
mod model;
mod placement;
mod privacy;
mod sensors;
mod settings;
mod shortcut;
mod tray;

use std::sync::Arc;

use tauri::Manager;
use tauri_plugin_autostart::MacosLauncher;

use brain::llamacpp::{server_exe_in, LlamaCppBrain, LlamaCppConfig};

/// Etiqueta de la ventana donde vive Coma.
pub const PET: &str = "pet";

pub fn run() {
    let app = tauri::Builder::default()
        // Si se abre Minimin dos veces, no aparece una segunda Coma:
        // despertamos a la que ya existe.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            tray::set_paused(app, false);
        }))
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, None))
        .plugin(shortcut::plugin())
        .manage(bubble::BubbleState::default())
        .invoke_handler(tauri::generate_handler![
            bubble::bubble_pull,
            bubble::bubble_close,
            coma::bubble_choice,
            coma::open_ask,
            coma::refresh_clipboard,
            coma::ask,
        ])
        .setup(|app| {
            // En macOS, sin icono en el Dock: Coma vive en la barra de menús.
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            let model_dir = app.path().app_local_data_dir()?.join("models");
            app.manage(settings::Store::open(app.path().app_config_dir()?));
            // Los valores de hardware siguen siendo seguros en modo sin captura.
            let s = settings::load(app.handle()).unwrap_or_default();
            let profile = hardware::Profile::detect();
            let spec = model::choose(s.model.as_deref(), profile.tier);
            let brain = LlamaCppBrain::new(LlamaCppConfig {
                server_exe: server_exe_in(&app.path().resource_dir()?),
                model: model::model_path(&model_dir, spec),
                context: profile.context(),
                threads: None,
                gpu: !s.cpu_only,
            });
            let foreground = sensors::foreground_sensor();
            app.manage(coma::Coma::new(Arc::new(brain), model_dir, spec, foreground));

            let pet = app
                .get_webview_window(PET)
                .expect("falta la ventana de Coma en tauri.conf.json");
            placement::bottom_right(&pet)?;
            pet.show()?;

            tray::create(app.handle())?;
            coma::on_foreground_change(app.handle());
            let handle = app.handle().clone();
            app.state::<coma::Coma>()
                .foreground
                .on_change(Box::new(move || coma::on_foreground_change(&handle)));
            shortcut::register(app.handle());
            coma::start(app.handle());
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("no se pudo arrancar Minimin");

    app.run(|app, event| {
        if let tauri::RunEvent::Exit = event {
            app.state::<coma::Coma>().brain.shutdown();
        }
    });
}
