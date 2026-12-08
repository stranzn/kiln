use crate::db::Reading;
use crate::smart;

// tune the demo here. "by the end" means the total change across the whole period
const DAYS: i64 = 270;
const FAST_STEP: i64 = 600; // cpu and fan, seconds
const SLOW_STEP: i64 = 3600; // disk and battery, seconds
const SEED: u64 = 7;

// cpu temp = ambient + idle offset + gain * load, plus noise
const AMBIENT_C: f64 = 24.0;
const IDLE_OFFSET_C: f64 = 14.0;
const LOAD_GAIN: f64 = 0.45; // °C per % load at the start
const TEMP_CREEP_C: f64 = 4.0; // added at every load by the end (drying paste, dust)
const GAIN_CREEP: f64 = 0.25; // the gain grows 25% by the end, so heavy load heats up more than idle
const TEMP_NOISE_C: f64 = 1.2;

const FAN_IDLE_RPM: f64 = 1800.0;
const FAN_MAX_RPM: f64 = 4800.0;
const FAN_DECAY: f64 = 0.18; // the fan reaches 18% fewer rpm by the end
const FAN_NOISE_RPM: f64 = 60.0;

const DISK_WEAR_PCT: f64 = 6.0; // wear added by the end
const REALLOC_START: f64 = 0.7; // reallocated sectors start appearing at 70% of the period
const REALLOC_MAX: f64 = 40.0;

const BATTERY_FADE_PCT: f64 = 9.0; // health lost by the end
const BATTERY_CYCLES_PER_DAY: f64 = 0.8;

// small deterministic rng so the demo looks the same every time, no extra crate needed
struct Rng(u64);

impl Rng {
    // xorshift64, uniform in [0, 1)
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }

    // roughly normal, sum of uniforms
    fn noise(&mut self, sd: f64) -> f64 {
        let s: f64 = (0..6).map(|_| self.next()).sum();
        (s - 3.0) * sd / 0.707
    }

    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.next()
    }
}

// cpu load for a time of day: idle at night, light during the day, heavy bursts now and then
fn load_at(ts: i64, rng: &mut Rng) -> f64 {
    let hour = (ts % 86_400) / 3600;
    if (1..8).contains(&hour) {
        rng.range(1.0, 8.0)
    } else if rng.next() < 0.1 {
        rng.range(65.0, 100.0)
    } else {
        rng.range(10.0, 35.0)
    }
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

// all simulated readings for the DAYS before `end`, oldest first
pub fn generate(end: i64) -> Vec<Reading> {
    // the disk starts where the real fixture drive is today
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("../fixtures/smartctl_nvme.json")).unwrap();
    let seed = smart::parse(&fixture).unwrap_or_default();
    let start_of = |k: &str, default: f64| seed.iter().find(|(m, _)| *m == k).map_or(default, |(_, v)| *v);
    let start_hours = start_of("power_on_hours", 0.0);
    let start_wear = start_of("wear_pct", 0.0);

    let mut rng = Rng(SEED);
    let start = end - DAYS * 86_400;
    let mut out = Vec::new();

    for ts in (start..end).step_by(FAST_STEP as usize) {
        // p is how far through the period we are, 0 at the start and 1 at the end
        let p = (ts - start) as f64 / (end - start) as f64;
        let load = load_at(ts, &mut rng);

        let gain = LOAD_GAIN * (1.0 + GAIN_CREEP * p);
        let temp = AMBIENT_C + IDLE_OFFSET_C + TEMP_CREEP_C * p + gain * load + rng.noise(TEMP_NOISE_C);
        out.push(reading(ts, "cpu", "temp_c", temp, load));

        let rpm = (FAN_IDLE_RPM + (FAN_MAX_RPM - FAN_IDLE_RPM) * load / 100.0) * (1.0 - FAN_DECAY * p);
        out.push(reading(ts, "cooling", "fan_rpm", rpm + rng.noise(FAN_NOISE_RPM), load));

        if (ts - start) % SLOW_STEP == 0 {
            let days = (ts - start) as f64 / 86_400.0;
            let realloc = if p < REALLOC_START {
                0.0
            } else {
                // grows faster the later it gets
                (REALLOC_MAX * ((p - REALLOC_START) / (1.0 - REALLOC_START)).powi(2)).floor()
            };
            out.push(reading(ts, "disk", "temp_c", 28.0 + 0.08 * load + rng.noise(0.8), load));
            out.push(reading(ts, "disk", "power_on_hours", start_hours + days * 24.0, load));
            out.push(reading(ts, "disk", "wear_pct", (start_wear + DISK_WEAR_PCT * p).floor(), load));
            out.push(reading(ts, "disk", "realloc", realloc, load));

            let health = 100.0 - BATTERY_FADE_PCT * p + rng.noise(0.3);
            out.push(reading(ts, "battery", "health_pct", health, load));
            out.push(reading(ts, "battery", "cycle_count", (days * BATTERY_CYCLES_PER_DAY).floor(), load));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn series<'a>(r: &'a [Reading], c: &str, m: &str) -> Vec<&'a Reading> {
        r.iter().filter(|x| x.component == c && x.metric == m).collect()
    }

    fn mean(v: &[&Reading]) -> f64 {
        v.iter().map(|r| r.value).sum::<f64>() / v.len() as f64
    }

    fn heavy<'a>(v: &[&'a Reading]) -> Vec<&'a Reading> {
        v.iter().filter(|x| x.load.unwrap() > 65.0).copied().collect()
    }

    #[test]
    fn covers_the_period() {
        let r = generate(DAYS * 86_400);
        let cpu = series(&r, "cpu", "temp_c");
        assert_eq!(cpu.len() as i64, DAYS * 86_400 / FAST_STEP);
        assert_eq!(series(&r, "disk", "realloc").len() as i64, DAYS * 86_400 / SLOW_STEP);
    }

    #[test]
    fn degrades_over_time() {
        let r = generate(DAYS * 86_400);
        let month = (30 * 86_400 / FAST_STEP) as usize;

        // same load band, first month vs last month
        let cpu = series(&r, "cpu", "temp_c");
        let (early, late) = (heavy(&cpu[..month]), heavy(&cpu[cpu.len() - month..]));
        assert!(mean(&late) - mean(&early) > 5.0);

        let fan = series(&r, "cooling", "fan_rpm");
        let (early, late) = (heavy(&fan[..month]), heavy(&fan[fan.len() - month..]));
        assert!(mean(&late) < mean(&early) * 0.88);

        let realloc = series(&r, "disk", "realloc");
        assert_eq!(realloc[realloc.len() / 2].value, 0.0);
        assert!(realloc.last().unwrap().value > 30.0);
    }
}
