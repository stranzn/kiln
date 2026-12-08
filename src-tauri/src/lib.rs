mod battery;
mod collector;
mod commands;
mod db;
mod drift;
mod score;
mod sim;
mod smart;
mod tray;

use std::sync::Mutex;

use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // autostart launches with this flag: collect in the tray without opening the window
    let minimized = std::env::args().any(|a| a == "--minimized");

    tauri::Builder::default()
        // must be registered first. a second launch opens the running copy instead of starting
        // another collector that would write duplicate readings
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Err(e) = tray::open_window(app) {
                eprintln!("could not open the window: {e}");
            }
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_autostart::Builder::new().args(["--minimized"]).build())
        .setup(move |app| {
            // KILN_DB overrides the default path, handy for testing against a scratch db
            let path = match std::env::var_os("KILN_DB") {
                Some(p) => p.into(),
                None => {
                    let dir = app.path().app_data_dir()?;
                    std::fs::create_dir_all(&dir)?;
                    dir.join("kiln.db")
                }
            };
            let conn = db::open(&path)?;
            app.manage(db::Db(Mutex::new(conn)));
            app.manage(collector::Collector::default());
            collector::start(app.handle(), collector::DEFAULT_INTERVAL);

            tray::setup(app.handle())?;
            if !minimized {
                tray::open_window(app.handle())?;
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_latest,
            commands::get_report,
            commands::get_history,
            commands::get_status,
            commands::start_collector,
            commands::stop_collector,
            commands::generate_simulated_data,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|_app, event| {
            // closing the last window would end the app, keep collecting in the tray instead.
            // "quit kiln" calls app.exit(0), which passes a code and is let through
            if let tauri::RunEvent::ExitRequested { code: None, api, .. } = event {
                api.prevent_exit();
            }
        });
}
