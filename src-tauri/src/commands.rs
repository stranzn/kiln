use std::time::{SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, State};

use crate::collector::{self, Status};
use crate::db::{self, Db, Point, Reading};
use crate::score::{self, Report};
use crate::sim;
use crate::tray;

// every data command takes the source, "live" or "sim", so the backend keeps no toggle state
fn check(source: &str) -> Result<(), String> {
    match source {
        "live" | "sim" => Ok(()),
        _ => Err(format!("unknown source {source}")),
    }
}

#[tauri::command]
pub fn get_latest(db: State<Db>, source: String) -> Result<Vec<Reading>, String> {
    check(&source)?;
    let conn = db.0.lock().unwrap();
    db::latest(&conn, &source).map_err(|e| e.to_string())
}

// scores and advice together, they come from the same drift pass
#[tauri::command]
pub fn get_report(db: State<Db>, source: String) -> Result<Report, String> {
    check(&source)?;
    let conn = db.0.lock().unwrap();
    score::evaluate(&conn, &source).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_history(db: State<Db>, source: String, component: String, metric: String) -> Result<Vec<Point>, String> {
    check(&source)?;
    let conn = db.0.lock().unwrap();
    db::history(&conn, &source, &component, &metric, 200).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_status(app: AppHandle) -> Status {
    collector::status(&app)
}

#[tauri::command]
pub fn start_collector(app: AppHandle) -> Status {
    collector::start(&app, collector::DEFAULT_INTERVAL);
    tray::refresh(&app);
    collector::status(&app)
}

#[tauri::command]
pub fn stop_collector(app: AppHandle) -> Status {
    collector::stop(&app);
    tray::refresh(&app);
    collector::status(&app)
}

// replaces any previous simulated data, returns how many readings were written
#[tauri::command]
pub fn generate_simulated_data(db: State<Db>) -> Result<usize, String> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
    let readings = sim::generate(now);
    let mut conn = db.0.lock().unwrap();
    db::clear(&conn, "sim").map_err(|e| e.to_string())?;
    db::insert(&mut conn, "sim", &readings).map_err(|e| e.to_string())?;
    Ok(readings.len())
}
