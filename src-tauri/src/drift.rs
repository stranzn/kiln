use serde::Serialize;

use crate::db::Reading;

pub const DAY: i64 = 86_400;
pub const BASELINE_DAYS: i64 = 14;
pub const RECENT_DAYS: i64 = 7;
// load boundaries in %, below IDLE_MAX is idle, above LIGHT_MAX is heavy
pub const IDLE_MAX: f64 = 15.0;
pub const LIGHT_MAX: f64 = 60.0;
// a bucket needs this many readings in both windows to be compared
const MIN_SAMPLES: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Bucket {
    Idle,
    Light,
    Heavy,
}

pub fn bucket(load: f64) -> Bucket {
    if load < IDLE_MAX {
        Bucket::Idle
    } else if load <= LIGHT_MAX {
        Bucket::Light
    } else {
        Bucket::Heavy
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Drift {
    pub bucket: Bucket,
    pub baseline: f64,
    pub recent: f64,
    pub abs: f64, // recent - baseline
    pub pct: f64, // abs as % of baseline, 0 when the baseline is 0
}

pub fn median(mut v: Vec<f64>) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    let mid = v.len() / 2;
    Some(if v.len() % 2 == 0 { (v[mid - 1] + v[mid]) / 2.0 } else { v[mid] })
}

// baseline and recent windows for a series spanning first..=last, none until there is enough history
// so the two windows do not overlap
pub fn windows(first: i64, last: i64) -> Option<((i64, i64), (i64, i64))> {
    if last - first < (BASELINE_DAYS + RECENT_DAYS) * DAY {
        return None;
    }
    Some(((first, first + BASELINE_DAYS * DAY), (last - RECENT_DAYS * DAY, last + 1)))
}

// median per load bucket in each window, compared. buckets without enough samples are skipped
pub fn by_load(baseline: &[Reading], recent: &[Reading]) -> Vec<Drift> {
    let values = |rs: &[Reading], b: Bucket| -> Vec<f64> {
        rs.iter().filter(|r| r.load.map(bucket) == Some(b)).map(|r| r.value).collect()
    };
    [Bucket::Idle, Bucket::Light, Bucket::Heavy]
        .into_iter()
        .filter_map(|b| {
            let (base, rec) = (values(baseline, b), values(recent, b));
            if base.len() < MIN_SAMPLES || rec.len() < MIN_SAMPLES {
                return None;
            }
            let (baseline, recent) = (median(base)?, median(rec)?);
            let abs = recent - baseline;
            let pct = if baseline != 0.0 { abs / baseline * 100.0 } else { 0.0 };
            Some(Drift { bucket: b, baseline, recent, abs, pct })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(value: f64, load: f64) -> Reading {
        Reading { ts: 0, component: "cpu".into(), metric: "temp_c".into(), value, load: Some(load) }
    }

    fn many(value: f64, load: f64) -> Vec<Reading> {
        (0..MIN_SAMPLES).map(|_| r(value, load)).collect()
    }

    #[test]
    fn buckets_by_load() {
        assert_eq!(bucket(5.0), Bucket::Idle);
        assert_eq!(bucket(15.0), Bucket::Light);
        assert_eq!(bucket(60.0), Bucket::Light);
        assert_eq!(bucket(61.0), Bucket::Heavy);
    }

    #[test]
    fn median_odd_even_empty() {
        assert_eq!(median(vec![3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(vec![4.0, 1.0, 2.0, 3.0]), Some(2.5));
        assert_eq!(median(vec![]), None);
    }

    #[test]
    fn needs_enough_history() {
        assert!(windows(0, 20 * DAY).is_none());
        let (base, rec) = windows(0, 30 * DAY).unwrap();
        assert_eq!(base, (0, 14 * DAY));
        assert_eq!(rec, (23 * DAY, 30 * DAY + 1));
    }

    #[test]
    fn obvious_drift_per_bucket() {
        // idle stays at 40, heavy goes from 70 to 80
        let base = [many(40.0, 5.0), many(70.0, 90.0)].concat();
        let rec = [many(40.0, 5.0), many(80.0, 90.0)].concat();
        let d = by_load(&base, &rec);

        assert_eq!(d.len(), 2); // light has no samples
        assert_eq!((d[0].bucket, d[0].abs), (Bucket::Idle, 0.0));
        assert_eq!((d[1].bucket, d[1].abs), (Bucket::Heavy, 10.0));
        assert!((d[1].pct - 14.2857).abs() < 0.001);
    }

    #[test]
    fn median_ignores_outliers() {
        let base = many(50.0, 30.0);
        let mut rec = many(50.0, 30.0);
        rec.push(r(99.0, 30.0));
        rec.push(r(98.0, 30.0));
        assert_eq!(by_load(&base, &rec)[0].abs, 0.0);
    }

    #[test]
    fn skips_thin_buckets() {
        let base = many(50.0, 90.0);
        let rec = vec![r(60.0, 90.0)];
        assert!(by_load(&base, &rec).is_empty());
    }
}
