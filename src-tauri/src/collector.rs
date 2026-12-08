use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use sysinfo::{Components, System};
use tauri::{AppHandle, Emitter, Manager};

use crate::db::{self, Db, Reading};
use crate::smart::Metrics;
use crate::{battery, smart};

pub const DEFAULT_INTERVAL: Duration = Duration::from_secs(30);
// disk and battery change slowly, and smartctl is not free to run
const SLOW_INTERVAL: Duration = Duration::from_secs(600);

// tauri state. holding the sender means the thread is running, dropping it stops the thread
#[derive(Default)]
pub struct Collector {
    stop: Mutex<Option<Sender<()>>>,
    smart_ok: AtomicBool,
}

#[derive(Serialize)]
pub struct Status {
    pub running: bool,
    smart: bool, // false when smartctl could not read the disk, usually no root
}

pub fn start(app: &AppHandle, interval: Duration) {
    let state = app.state::<Collector>();
    let mut stop = state.stop.lock().unwrap();
    if stop.is_some() {
        return;
    }
    let (tx, rx) = mpsc::channel();
    *stop = Some(tx);
    let app = app.clone();
    thread::spawn(move || run(app, interval, rx));
}

pub fn stop(app: &AppHandle) {
    app.state::<Collector>().stop.lock().unwrap().take();
}

pub fn status(app: &AppHandle) -> Status {
    let c = app.state::<Collector>();
    Status {
        running: c.stop.lock().unwrap().is_some(),
        smart: c.smart_ok.load(Ordering::Relaxed),
    }
}

fn run(app: AppHandle, interval: Duration, rx: Receiver<()>) {
    let (Ok(mut sys), Ok(mut comps)) = (System::new(), Components::new_with_refreshed_list())
    else {
        eprintln!("collector: sysinfo unavailable, not collecting");
        stop(&app);
        return;
    };
    let disk = smart::scan();
    // cpu usage needs two samples, the first one only primes it
    sys.refresh_cpu_usage();
    let mut last_slow: Option<Instant> = None;

    // the wait doubles as the sleep: it times out each interval and errors once stop() drops the sender
    while let Err(RecvTimeoutError::Timeout) = rx.recv_timeout(interval) {
        sys.refresh_cpu_usage();
        comps.refresh(false);

        let ts = now();
        let load = sys.global_cpu_usage() as f64;
        let mut out = Vec::new();

        if let Some(t) = cpu_temp(&comps) {
            out.push(reading(ts, "cpu", "temp_c", t, load));
        }
        if let Some(rpm) = fan_rpm() {
            out.push(reading(ts, "cooling", "fan_rpm", rpm, load));
        }
        if last_slow.is_none_or(|t| t.elapsed() >= SLOW_INTERVAL) {
            last_slow = Some(Instant::now());
            let m = disk_metrics(&app, disk.as_deref(), &comps);
            out.extend(m.into_iter().map(|(k, v)| reading(ts, "disk", k, v, load)));
            let m = battery::read().unwrap_or_default();
            out.extend(m.into_iter().map(|(k, v)| reading(ts, "battery", k, v, load)));
        }

        let db = app.state::<Db>();
        let res = db::insert(&mut db.0.lock().unwrap(), "live", &out);
        match res {
            // tell the frontend there is something new to fetch
            Ok(()) => {
                let _ = app.emit("readings", ());
            }
            Err(e) => eprintln!("collector: insert failed: {e}"),
        }
    }
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64
}

fn reading(ts: i64, component: &str, metric: &str, value: f64, load: f64) -> Reading {
    Reading {
        ts,
        component: component.into(),
        metric: metric.into(),
        value,
        load: Some(load),
    }
}

// prefer the package sensor (intel "Package id", amd "Tctl"/"Tdie"), else the hottest cpu sensor
fn cpu_temp(comps: &Components) -> Option<f64> {
    let temps = |pred: &dyn Fn(&str) -> bool| {
        comps
            .iter()
            .filter(|c| pred(c.label()))
            .filter_map(|c| c.temperature())
            .fold(None, |m: Option<f32>, t| Some(m.map_or(t, |m| m.max(t))))
    };
    temps(&|l| l.contains("Package id") || l.contains("Tctl") || l.contains("Tdie"))
        .or_else(|| {
            temps(&|l| {
                l.starts_with("coretemp") || l.starts_with("k10temp") || l.starts_with("zenpower")
            })
        })
        .map(|t| t as f64)
}

// highest fan speed reported by any hwmon device, none if the machine exposes no fans
fn fan_rpm() -> Option<f64> {
    let mut max = None;
    for dev in fs::read_dir("/sys/class/hwmon").ok()?.flatten() {
        for f in fs::read_dir(dev.path()).into_iter().flatten().flatten() {
            let name = f.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("fan") && name.ends_with("_input") {
                if let Some(rpm) = fs::read_to_string(f.path())
                    .ok()
                    .and_then(|s| s.trim().parse::<f64>().ok())
                {
                    max = Some(max.map_or(rpm, |m: f64| m.max(rpm)));
                }
            }
        }
    }
    max
}

fn disk_metrics(app: &AppHandle, dev: Option<&str>, comps: &Components) -> Metrics {
    let m = dev.and_then(smart::read);
    app.state::<Collector>().smart_ok.store(m.is_some(), Ordering::Relaxed);
    if let Some(m) = m {
        return m;
    }
    // without root smartctl fails, so fall back to the nvme temp sensor from sysinfo
    comps
        .iter()
        .find(|c| c.label().starts_with("nvme") && c.label().contains("Composite"))
        .and_then(|c| c.temperature())
        .map(|t| vec![("temp_c", t as f64)])
        .unwrap_or_default()
}
