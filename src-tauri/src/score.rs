use std::collections::HashMap;

use rusqlite::{Connection, Result};
use serde::Serialize;

use crate::db;
use crate::drift::{self, Bucket, Drift, BASELINE_DAYS, DAY, RECENT_DAYS};

// penalty weights
const TEMP_TOL_C: f64 = 1.0;
const TEMP_PER_C: f64 = 5.0;
const HOT_C: f64 = 85.0;
const HOT_PER_C: f64 = 3.0;
const GAP_TOL_C: f64 = 1.0;
const GAP_PER_C: f64 = 5.0;
const FAN_TOL_PCT: f64 = 2.0;
const FAN_PER_PCT: f64 = 2.5;
const BATTERY_PER_PCT: f64 = 2.5;

#[derive(Debug, Serialize)]
pub struct Score {
    pub component: &'static str,
    pub value: Option<f64>, // none while learning or without data
    pub status: &'static str, // good, watch, act, learning, nodata
    pub detail: String,
}

#[derive(Debug, Serialize)]
pub struct Advice {
    pub component: &'static str,
    pub severity: &'static str, // watch or act
    pub message: String,
}

#[derive(Serialize)]
pub struct Report {
    pub scores: Vec<Score>,
    pub advice: Vec<Advice>,
}

// what the drift step knows about one series
#[derive(Debug)]
pub enum History {
    NoData,
    Learning(f64), // days collected so far
    Ready(Vec<Drift>),
}

impl History {
    fn drifts(&self) -> &[Drift] {
        match self {
            History::Ready(d) => d,
            _ => &[],
        }
    }
}

fn find(d: &[Drift], b: Bucket) -> Option<&Drift> {
    d.iter().find(|x| x.bucket == b)
}

fn status(value: f64) -> &'static str {
    if value >= 80.0 {
        "good"
    } else if value >= 50.0 {
        "watch"
    } else {
        "act"
    }
}

fn scored(component: &'static str, penalty: f64, detail: String) -> Score {
    let value = (100.0 - penalty).clamp(0.0, 100.0).round();
    Score { component, value: Some(value), status: status(value), detail }
}

fn unscored(component: &'static str, h: &History) -> Score {
    match h {
        History::Learning(days) => Score {
            component,
            value: None,
            status: "learning",
            detail: format!(
                "building a baseline, {days:.1} of {} days collected",
                BASELINE_DAYS + RECENT_DAYS
            ),
        },
        _ => Score { component, value: None, status: "nodata", detail: "no readings yet".into() },
    }
}

fn bucket_name(b: Bucket) -> &'static str {
    match b {
        Bucket::Idle => "idle",
        Bucket::Light => "light",
        Bucket::Heavy => "heavy",
    }
}

// heavy-load temp minus idle temp, as (baseline, recent)
fn gap(cpu: &[Drift]) -> Option<(f64, f64)> {
    let (idle, heavy) = (find(cpu, Bucket::Idle)?, find(cpu, Bucket::Heavy)?);
    Some((heavy.baseline - idle.baseline, heavy.recent - idle.recent))
}

// largest fan slowdown over the buckets, in %
fn fan_drop(fan: &[Drift]) -> Option<f64> {
    fan.iter().map(|d| -d.pct).reduce(f64::max)
}

// cpu: -5 per °C of rise beyond 1 °C in the worst bucket, -3 per °C the heavy median is above 85 °C
pub fn cpu_score(cpu: &History) -> Score {
    let d = cpu.drifts();
    let Some(worst) = d.iter().max_by(|a, b| a.abs.total_cmp(&b.abs)) else {
        return unscored("cpu", cpu);
    };
    let hot = find(d, Bucket::Heavy).map_or(0.0, |h| (h.recent - HOT_C).max(0.0));
    let penalty = TEMP_PER_C * (worst.abs - TEMP_TOL_C).max(0.0) + HOT_PER_C * hot;
    let detail = format!("{} load {:+.1} °C vs baseline", bucket_name(worst.bucket), worst.abs);
    scored("cpu", penalty, detail)
}

// cooling: -5 per °C the heavy-idle gap grew beyond 1 °C, -2.5 per % of fan slowdown beyond 2%
pub fn cooling_score(cpu: &History, fan: &History) -> Score {
    let gap = gap(cpu.drifts()).map(|(base, rec)| rec - base);
    let drop = fan_drop(fan.drifts());
    if gap.is_none() && drop.is_none() {
        // learning if either series is still learning, otherwise there is nothing to go on
        let h = if matches!(fan, History::Learning(_)) { fan } else { cpu };
        return match h {
            History::Ready(_) => Score {
                component: "cooling",
                value: None,
                status: "learning",
                detail: "needs readings at both idle and heavy load".into(),
            },
            _ => unscored("cooling", h),
        };
    }

    let mut penalty = 0.0;
    let mut detail = Vec::new();
    if let Some(g) = gap {
        penalty += GAP_PER_C * (g - GAP_TOL_C).max(0.0);
        detail.push(format!("load heats the cpu {g:+.1} °C more"));
    }
    if let Some(d) = drop {
        penalty += FAN_PER_PCT * (d - FAN_TOL_PCT).max(0.0);
        detail.push(format!("fan {:+.0}% rpm", -d));
    }
    scored("cooling", penalty, detail.join(", "))
}

// disk: reallocated 20 + 1 per sector (max 60), pending 25 + 1 per sector (max 50),
// media errors 30, wear 0.5 per %, 10 at 60 °C or hotter
pub fn disk_score(latest: &HashMap<String, f64>) -> Score {
    let get = |m: &str| latest.get(&format!("disk.{m}")).copied();
    if !latest.keys().any(|k| k.starts_with("disk.")) {
        return unscored("disk", &History::NoData);
    }
    let mut penalty = 0.0;
    let mut detail = Vec::new();
    if let Some(n) = get("realloc").filter(|n| *n > 0.0) {
        penalty += (20.0 + n).min(60.0);
        detail.push(format!("{n:.0} reallocated sectors"));
    }
    if let Some(n) = get("pending").filter(|n| *n > 0.0) {
        penalty += (25.0 + n).min(50.0);
        detail.push(format!("{n:.0} pending sectors"));
    }
    if let Some(n) = get("media_errors").filter(|n| *n > 0.0) {
        penalty += 30.0;
        detail.push(format!("{n:.0} media errors"));
    }
    if let Some(w) = get("wear_pct") {
        penalty += 0.5 * w;
        detail.push(format!("{w:.0}% worn"));
    }
    if get("temp_c").is_some_and(|t| t >= 60.0) {
        penalty += 10.0;
        detail.push("running hot".into());
    }
    if detail.is_empty() {
        detail.push("no problems reported".into());
    }
    scored("disk", penalty, detail.join(", "))
}

// battery: -2.5 per % of design capacity lost. none on machines without a battery
pub fn battery_score(latest: &HashMap<String, f64>) -> Option<Score> {
    // some batteries report a little over 100%
    let h = latest.get("battery.health_pct")?.min(100.0);
    Some(scored("battery", BATTERY_PER_PCT * (100.0 - h), format!("{h:.0}% of design capacity")))
}

fn advise(out: &mut Vec<Advice>, component: &'static str, act: bool, message: String) {
    let severity = if act { "act" } else { "watch" };
    out.push(Advice { component, severity, message });
}

pub fn advice(cpu: &History, fan: &History, latest: &HashMap<String, f64>) -> Vec<Advice> {
    let mut out = Vec::new();
    let cpu = cpu.drifts();
    let get = |k: &str| latest.get(k).copied();

    if let Some(w) = cpu.iter().max_by(|a, b| a.abs.total_cmp(&b.abs)).filter(|w| w.abs >= 3.0) {
        advise(&mut out, "cpu", w.abs >= 6.0, format!(
            "at {} load the cpu runs {:.1} °C hotter than when tracking started. clean dust from the vents and fan, and if that does not help, the thermal paste may need replacing.",
            bucket_name(w.bucket), w.abs
        ));
    }
    if let Some(h) = find(cpu, Bucket::Heavy).filter(|h| h.recent >= 90.0) {
        advise(&mut out, "cpu", true, format!(
            "the cpu reaches {:.0} °C under heavy load, close to where it starts throttling. improve airflow and check that the fan spins up.",
            h.recent
        ));
    }
    if let Some(d) = fan_drop(fan.drifts()).filter(|d| *d >= 8.0) {
        advise(&mut out, "cooling", d >= 15.0, format!(
            "the fan spins {d:.0}% slower than it used to at the same load. clean it, and if it stays slow, a worn fan is cheap to replace."
        ));
    }
    if let Some(g) = gap(cpu).map(|(b, r)| r - b).filter(|g| *g >= 3.0) {
        advise(&mut out, "cooling", false, format!(
            "heavy load now heats the cpu {g:.1} °C more above idle than it used to, so heat leaves the case less easily. check for dust and blocked vents."
        ));
    }
    if let Some(n) = get("disk.realloc").filter(|n| *n > 0.0) {
        advise(&mut out, "disk", true, format!(
            "the disk has remapped {n:.0} bad sectors. back up important files now and plan to replace the disk."
        ));
    }
    if let Some(n) = get("disk.pending").filter(|n| *n > 0.0) {
        advise(&mut out, "disk", true, format!(
            "{n:.0} sectors are waiting to be remapped, which can mean unreadable data. back up now and run a long SMART self-test."
        ));
    }
    if let Some(n) = get("disk.media_errors").filter(|n| *n > 0.0) {
        advise(&mut out, "disk", true, format!(
            "the ssd has reported {n:.0} media errors. back up now and plan to replace it."
        ));
    }
    if let Some(w) = get("disk.wear_pct").filter(|w| *w >= 70.0) {
        advise(&mut out, "disk", w >= 90.0, format!(
            "the ssd has used {w:.0}% of its rated write endurance. plan a replacement before it runs out."
        ));
    }
    if let Some(t) = get("disk.temp_c").filter(|t| *t >= 60.0) {
        advise(&mut out, "disk", false, format!(
            "the disk runs at {t:.0} °C. give it more airflow, sustained heat shortens its life."
        ));
    }
    if let Some(h) = get("battery.health_pct").filter(|h| *h < 90.0) {
        let tip = if h < 80.0 { "consider replacing it" } else { "avoid keeping it at 100% charge for long stretches" };
        advise(&mut out, "battery", h < 80.0, format!(
            "the battery holds {h:.0}% of its original capacity. {tip}."
        ));
    }

    // act before watch
    out.sort_by_key(|a| a.severity != "act");
    out
}

fn history(conn: &Connection, source: &str, component: &str, metric: &str) -> Result<History> {
    let Some((first, last)) = db::span(conn, source, component, metric)? else {
        return Ok(History::NoData);
    };
    let Some(((b0, b1), (r0, r1))) = drift::windows(first, last) else {
        return Ok(History::Learning((last - first) as f64 / DAY as f64));
    };
    let base = db::query(conn, source, component, metric, b0, b1)?;
    let rec = db::query(conn, source, component, metric, r0, r1)?;
    Ok(History::Ready(drift::by_load(&base, &rec)))
}

pub fn evaluate(conn: &Connection, source: &str) -> Result<Report> {
    let cpu = history(conn, source, "cpu", "temp_c")?;
    let fan = history(conn, source, "cooling", "fan_rpm")?;
    let latest: HashMap<String, f64> = db::latest(conn, source)?
        .into_iter()
        .map(|r| (format!("{}.{}", r.component, r.metric), r.value))
        .collect();

    let mut scores = vec![cpu_score(&cpu), cooling_score(&cpu, &fan), disk_score(&latest)];
    scores.extend(battery_score(&latest));
    Ok(Report { scores, advice: advice(&cpu, &fan, &latest) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(bucket: Bucket, baseline: f64, recent: f64) -> Drift {
        let abs = recent - baseline;
        Drift { bucket, baseline, recent, abs, pct: abs / baseline * 100.0 }
    }

    fn latest(pairs: &[(&str, f64)]) -> HashMap<String, f64> {
        pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect()
    }

    fn ready(v: Vec<Drift>) -> History {
        History::Ready(v)
    }

    #[test]
    fn status_boundaries() {
        assert_eq!(status(80.0), "good");
        assert_eq!(status(79.0), "watch");
        assert_eq!(status(50.0), "watch");
        assert_eq!(status(49.0), "act");
    }

    #[test]
    fn scores_clamp_to_range() {
        assert_eq!(scored("x", -10.0, String::new()).value, Some(100.0));
        assert_eq!(scored("x", 500.0, String::new()).value, Some(0.0));
    }

    #[test]
    fn cpu_score_from_worst_bucket() {
        // within tolerance
        assert_eq!(cpu_score(&ready(vec![d(Bucket::Idle, 40.0, 41.0)])).value, Some(100.0));
        // heavy +5 °C: 5 * (5 - 1) = 20
        let s = cpu_score(&ready(vec![d(Bucket::Idle, 40.0, 41.0), d(Bucket::Heavy, 70.0, 75.0)]));
        assert_eq!((s.value, s.status), (Some(80.0), "good"));
        // heavy at 90 °C adds 3 * 5 = 15
        assert_eq!(cpu_score(&ready(vec![d(Bucket::Heavy, 85.0, 90.0)])).value, Some(65.0));
    }

    #[test]
    fn cpu_learning_and_nodata() {
        assert_eq!(cpu_score(&History::Learning(3.0)).status, "learning");
        assert_eq!(cpu_score(&History::NoData).status, "nodata");
    }

    #[test]
    fn cooling_from_gap_and_fan() {
        // gap 30 -> 36: 5 * (6 - 1) = 25
        let cpu = ready(vec![d(Bucket::Idle, 40.0, 40.0), d(Bucket::Heavy, 70.0, 76.0)]);
        assert_eq!(cooling_score(&cpu, &History::NoData).value, Some(75.0));
        // fan -12%: 2.5 * (12 - 2) = 25 more
        let fan = ready(vec![d(Bucket::Heavy, 4000.0, 3520.0)]);
        assert_eq!(cooling_score(&cpu, &fan).value, Some(50.0));
        // only idle readings, no fan: nothing to judge
        let idle_only = ready(vec![d(Bucket::Idle, 40.0, 40.0)]);
        assert_eq!(cooling_score(&idle_only, &History::NoData).status, "learning");
    }

    #[test]
    fn disk_and_battery_scores() {
        assert_eq!(disk_score(&latest(&[("disk.temp_c", 31.0), ("disk.wear_pct", 2.0)])).value, Some(99.0));
        // 20 + 5 realloc, 0.5 * 10 wear
        let s = disk_score(&latest(&[("disk.realloc", 5.0), ("disk.wear_pct", 10.0)]));
        assert_eq!((s.value, s.status), (Some(70.0), "watch"));
        assert_eq!(disk_score(&latest(&[])).status, "nodata");

        assert_eq!(battery_score(&latest(&[("battery.health_pct", 103.0)])).unwrap().value, Some(100.0));
        assert_eq!(battery_score(&latest(&[("battery.health_pct", 80.0)])).unwrap().value, Some(50.0));
        assert!(battery_score(&latest(&[])).is_none());
    }

    // fires each rule on its own and checks only that rule's advice comes out
    fn fires(cpu: Vec<Drift>, fan: Vec<Drift>, l: &[(&str, f64)]) -> Vec<(&'static str, &'static str)> {
        advice(&ready(cpu), &ready(fan), &latest(l)).iter().map(|a| (a.component, a.severity)).collect()
    }

    #[test]
    fn each_advice_rule() {
        let none: Vec<(&str, &str)> = vec![];
        assert_eq!(fires(vec![d(Bucket::Light, 50.0, 52.0)], vec![], &[]), none);
        assert_eq!(fires(vec![d(Bucket::Light, 50.0, 54.0)], vec![], &[]), vec![("cpu", "watch")]);
        assert_eq!(fires(vec![d(Bucket::Light, 50.0, 57.0)], vec![], &[]), vec![("cpu", "act")]);
        assert_eq!(fires(vec![d(Bucket::Heavy, 90.0, 91.0)], vec![], &[]), vec![("cpu", "act")]);
        assert_eq!(fires(vec![], vec![d(Bucket::Heavy, 4000.0, 3600.0)], &[]), vec![("cooling", "watch")]);
        assert_eq!(fires(vec![], vec![d(Bucket::Heavy, 4000.0, 3200.0)], &[]), vec![("cooling", "act")]);
        // gap 30 -> 33.5 fires cooling, but the heavy rise is under 3 °C so cpu stays quiet
        let gap = vec![d(Bucket::Idle, 40.0, 38.0), d(Bucket::Heavy, 70.0, 71.5)];
        assert_eq!(fires(gap, vec![], &[]), vec![("cooling", "watch")]);
        assert_eq!(fires(vec![], vec![], &[("disk.realloc", 1.0)]), vec![("disk", "act")]);
        assert_eq!(fires(vec![], vec![], &[("disk.pending", 2.0)]), vec![("disk", "act")]);
        assert_eq!(fires(vec![], vec![], &[("disk.media_errors", 1.0)]), vec![("disk", "act")]);
        assert_eq!(fires(vec![], vec![], &[("disk.wear_pct", 75.0)]), vec![("disk", "watch")]);
        assert_eq!(fires(vec![], vec![], &[("disk.wear_pct", 95.0)]), vec![("disk", "act")]);
        assert_eq!(fires(vec![], vec![], &[("disk.temp_c", 65.0)]), vec![("disk", "watch")]);
        assert_eq!(fires(vec![], vec![], &[("battery.health_pct", 85.0)]), vec![("battery", "watch")]);
        assert_eq!(fires(vec![], vec![], &[("battery.health_pct", 75.0)]), vec![("battery", "act")]);
    }

    #[test]
    fn act_sorted_first() {
        let a = fires(vec![], vec![], &[("disk.temp_c", 65.0), ("battery.health_pct", 70.0)]);
        assert_eq!(a, vec![("battery", "act"), ("disk", "watch")]);
    }
}
