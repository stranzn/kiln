use std::process::Command;

use serde_json::Value;

// (metric, value) pairs, the collector turns them into readings
pub type Metrics = Vec<(&'static str, f64)>;

// first device from smartctl --scan, which works without root
pub fn scan() -> Option<String> {
    let out = Command::new("smartctl").args(["--scan", "--json"]).output().ok()?;
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    v["devices"][0]["name"].as_str().map(String::from)
}

// plain smartctl first, then sudo -n, which only works with a NOPASSWD sudoers rule and never prompts.
// none when both fail
pub fn read(dev: &str) -> Option<Metrics> {
    run(&["smartctl", "--json", "-a", dev])
        .or_else(|| run(&["sudo", "-n", "smartctl", "--json", "-a", dev]))
}

fn run(cmd: &[&str]) -> Option<Metrics> {
    let out = Command::new(cmd[0]).args(&cmd[1..]).output().ok()?;
    parse(&serde_json::from_slice(&out.stdout).ok()?)
}

pub fn parse(v: &Value) -> Option<Metrics> {
    // exit status is a bitmask, bits 0 and 1 mean the device could not be read at all
    if v["smartctl"]["exit_status"].as_u64().unwrap_or(0) & 0b11 != 0 {
        return None;
    }

    let mut m = Metrics::new();
    let mut push = |metric, val: &Value| {
        if let Some(x) = val.as_f64() {
            m.push((metric, x));
        }
    };
    push("temp_c", &v["temperature"]["current"]);
    push("power_on_hours", &v["power_on_time"]["hours"]);

    let nvme = &v["nvme_smart_health_information_log"];
    if nvme.is_object() {
        push("wear_pct", &nvme["percentage_used"]);
        push("media_errors", &nvme["media_errors"]);
    } else if let Some(attrs) = v["ata_smart_attributes"]["table"].as_array() {
        let raw = |id: u64| attrs.iter().find(|a| a["id"] == id).map(|a| &a["raw"]["value"]);
        // ata attributes: 5 reallocated sectors, 197 pending sectors
        if let Some(x) = raw(5) {
            push("realloc", x);
        }
        if let Some(x) = raw(197) {
            push("pending", x);
        }
    }
    Some(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_nvme_fixture() {
        let v: Value = serde_json::from_str(include_str!("../fixtures/smartctl_nvme.json")).unwrap();
        let m = parse(&v).unwrap();
        assert_eq!(
            m,
            vec![("temp_c", 31.0), ("power_on_hours", 7795.0), ("wear_pct", 1.0), ("media_errors", 0.0)]
        );
    }

    #[test]
    fn parses_ata_attributes() {
        let v = json!({
            "smartctl": { "exit_status": 0 },
            "temperature": { "current": 35 },
            "ata_smart_attributes": { "table": [
                { "id": 5, "raw": { "value": 8 } },
                { "id": 197, "raw": { "value": 2 } }
            ]}
        });
        assert_eq!(parse(&v).unwrap(), vec![("temp_c", 35.0), ("realloc", 8.0), ("pending", 2.0)]);
    }

    #[test]
    fn permission_denied_is_none() {
        // exit status 2 is what smartctl gives without root
        assert!(parse(&json!({ "smartctl": { "exit_status": 2 } })).is_none());
    }
}
