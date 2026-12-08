use std::fs;
use std::path::Path;

use crate::smart::Metrics;

// first battery under /sys/class/power_supply, none on desktops
pub fn read() -> Option<Metrics> {
    let dir = fs::read_dir("/sys/class/power_supply")
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| read_str(p, "type").as_deref() == Some("Battery"))?;

    // drivers expose either energy_* (µWh) or charge_* (µAh), the ratio is the same
    let (full, design) = ["energy", "charge"].iter().find_map(|k| {
        Some((read_num(&dir, &format!("{k}_full"))?, read_num(&dir, &format!("{k}_full_design"))?))
    })?;
    if design <= 0.0 {
        return None;
    }

    let mut m = vec![("health_pct", full / design * 100.0)];
    // many laptops report 0 cycles when the firmware does not track it
    if let Some(c) = read_num(&dir, "cycle_count").filter(|c| *c > 0.0) {
        m.push(("cycle_count", c));
    }
    Some(m)
}

fn read_str(dir: &Path, file: &str) -> Option<String> {
    fs::read_to_string(dir.join(file)).ok().map(|s| s.trim().to_string())
}

fn read_num(dir: &Path, file: &str) -> Option<f64> {
    read_str(dir, file)?.parse().ok()
}
