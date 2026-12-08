use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, WebviewWindowBuilder, Wry};
use tauri_plugin_autostart::ManagerExt;

use crate::collector;

// menu items whose text or check mark changes after startup
pub struct TrayItems {
    collect: MenuItem<Wry>,
    autostart: CheckMenuItem<Wry>,
}

fn collect_label(app: &AppHandle) -> &'static str {
    if collector::status(app).running {
        "pause collecting"
    } else {
        "resume collecting"
    }
}

pub fn setup(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "open kiln", true, None::<&str>)?;
    let collect = MenuItem::with_id(app, "collect", collect_label(app), true, None::<&str>)?;
    let on = app.autolaunch().is_enabled().unwrap_or(false);
    let autostart = CheckMenuItem::with_id(app, "autostart", "start at login", true, on, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "quit kiln", true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;
    let menu = Menu::with_items(app, &[&open, &collect, &autostart, &separator, &quit])?;

    TrayIconBuilder::with_id("main")
        .icon(app.default_window_icon().cloned().expect("the bundle always has an icon"))
        .tooltip("kiln")
        .menu(&menu)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => {
                if let Err(e) = open_window(app) {
                    eprintln!("tray: could not open the window: {e}");
                }
            }
            "collect" => {
                if collector::status(app).running {
                    collector::stop(app);
                } else {
                    collector::start(app, collector::DEFAULT_INTERVAL);
                }
                refresh(app);
                // lets an open dashboard pick up the new state
                let _ = app.emit("readings", ());
            }
            "autostart" => toggle_autostart(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .build(app)?;

    app.manage(TrayItems { collect, autostart });
    Ok(())
}

// keeps the pause/resume text in step when the dashboard toggles the collector
pub fn refresh(app: &AppHandle) {
    if let Some(items) = app.try_state::<TrayItems>() {
        let _ = items.collect.set_text(collect_label(app));
    }
}

fn toggle_autostart(app: &AppHandle) {
    let auto = app.autolaunch();
    let res = if auto.is_enabled().unwrap_or(false) { auto.disable() } else { auto.enable() };
    if let Err(e) = res {
        eprintln!("tray: could not change autostart: {e}");
    }
    // the check mark flips on click, so set it to what actually happened
    if let Some(items) = app.try_state::<TrayItems>() {
        let _ = items.autostart.set_checked(auto.is_enabled().unwrap_or(false));
    }
}

// shows the window, or rebuilds it from tauri.conf.json if it was closed
pub fn open_window(app: &AppHandle) -> tauri::Result<()> {
    if let Some(w) = app.get_webview_window("main") {
        w.show()?;
        w.unminimize()?;
        return w.set_focus();
    }
    let config = app.config().app.windows.first().cloned().unwrap_or_default();
    WebviewWindowBuilder::from_config(app, &config)?.build()?;
    Ok(())
}
