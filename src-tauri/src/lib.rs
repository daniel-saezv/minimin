mod ajustes;
mod behavior;
mod brain;
mod bubble;
mod cards;
mod coma;
mod context;
mod hardware;
mod hilo;
mod historial;
mod memory;
mod model;
mod placement;
mod privacy;
mod recipes;
mod router;
mod sensors;
mod settings;
mod shortcut;
mod text;
mod fechas;
mod files;
mod facturas;
mod ical;
mod tray;
mod voz;
mod web;

use tauri::Manager;
use tauri_plugin_autostart::MacosLauncher;

use brain::{BrainSetup, Brains};

/// Etiqueta de la ventana donde vive Coma.
pub const PET: &str = "pet";

pub fn run() {
    let app = tauri::Builder::default()
        // Si se abre Minimin dos veces, no aparece una segunda Coma:
        // despertamos a la que ya existe.
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            tray::set_paused(app, false);
            // «minimin --ajustes» o «--hilo» (accesos directos): abre esa ventana.
            let app = app.clone();
            if args.iter().any(|a| a == "--ajustes") {
                tauri::async_runtime::spawn(async move { ajustes::open(&app) });
            } else if args.iter().any(|a| a == "--hilo") {
                tauri::async_runtime::spawn(async move { hilo::open(&app, true) });
            }
        }))
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, None))
        .plugin(shortcut::plugin())
        .manage(bubble::BubbleState::default())
        .invoke_handler(tauri::generate_handler![
            bubble::bubble_pull,
            bubble::bubble_close,
            bubble::bubble_open_hilo,
            coma::bubble_choice,
            coma::pet_click,
            hilo::hilo_pull,
            hilo::hilo_close,
            hilo::hilo_ask,
            hilo::card_action,
            hilo::journal_undo,
            recipes::bienvenida::welcome_save,
            voz::voice_start,
            voz::voice_stop,
            ajustes::ajustes_pull,
            ajustes::ajustes_open,
            ajustes::ajustes_close,
            ajustes::ajustes_set,
            ajustes::ajustes_city,
            ajustes::ajustes_calendar,
        ])
        .setup(|app| {
            // En macOS, sin icono en el Dock: Coma vive en la barra de menús.
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            let data = app.path().app_local_data_dir()?;
            let model_dir = data.join("models");
            let s = settings::load(app.handle());
            let profile = hardware::Profile::detect(!s.cpu_only);
            let (filler, writer) = model::plan(profile.tier);
            let server_exe = brain::server::server_exe_in(&app.path().resource_dir()?);
            let brains = Brains::new(BrainSetup {
                server_exe: &server_exe,
                model_dir: &model_dir,
                filler,
                writer,
                embed: &model::EMBED,
                backup: Some(&model::MEDIUM),
                context: profile.context(),
                gpu: !s.cpu_only,
            });
            app.manage(cards::Cards(std::sync::Mutex::new(cards::Store::load(data.join("coma.json")))));
            let foreground = sensors::foreground_sensor();
            app.manage(coma::Coma::new(brains, model_dir, model::needed(profile.tier), foreground));

            let pet = app.get_webview_window(PET).expect("falta la ventana de Coma en tauri.conf.json");
            placement::bottom_right(&pet)?;
            pet.show()?;

            tray::create(app.handle())?;
            tray::refresh_privacy_item(app.handle());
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
            app.state::<coma::Coma>().brains.shutdown();
        }
    });
}
