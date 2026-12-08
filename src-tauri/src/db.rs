use std::path::Path;
use std::sync::Mutex;

use rusqlite::{params, Connection, Result};
use serde::Serialize;

// shared as tauri state
pub struct Db(pub Mutex<Connection>);

#[derive(Debug, Clone, Serialize)]
pub struct Reading {
    pub ts: i64, // unix seconds
    pub component: String, // "cpu", "cooling", "disk"
    pub metric: String, // e.g. "temp_c", "fan_rpm", "wear_pct"
    pub value: f64,
    pub load: Option<f64>, // cpu load 0-100 when the reading was taken
}

pub fn open(path: &Path) -> Result<Connection> {
    let conn = Connection::open(path)?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS readings (
            id        INTEGER PRIMARY KEY,
            ts        INTEGER NOT NULL,
            source    TEXT NOT NULL,
            component TEXT NOT NULL,
            metric    TEXT NOT NULL,
            value     REAL NOT NULL,
            load      REAL
        );
        CREATE INDEX IF NOT EXISTS idx_readings_lookup
            ON readings (source, component, metric, ts);",
    )?;
    Ok(conn)
}

// expects columns ts, component, metric, value, load in that order
fn to_reading(row: &rusqlite::Row) -> Result<Reading> {
    Ok(Reading {
        ts: row.get(0)?,
        component: row.get(1)?,
        metric: row.get(2)?,
        value: row.get(3)?,
        load: row.get(4)?,
    })
}

// source is "live" or "sim"
pub fn insert(conn: &mut Connection, source: &str, readings: &[Reading]) -> Result<()> {
    let tx = conn.transaction()?;
    {
        let mut stmt = tx.prepare_cached(
            "INSERT INTO readings (ts, source, component, metric, value, load)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        for r in readings {
            stmt.execute(params![r.ts, source, r.component, r.metric, r.value, r.load])?;
        }
    }
    tx.commit()
}

// readings for one series with from <= ts < to, oldest first
pub fn query(
    conn: &Connection,
    source: &str,
    component: &str,
    metric: &str,
    from: i64,
    to: i64,
) -> Result<Vec<Reading>> {
    let mut stmt = conn.prepare_cached(
        "SELECT ts, component, metric, value, load FROM readings
         WHERE source = ?1 AND component = ?2 AND metric = ?3 AND ts >= ?4 AND ts < ?5
         ORDER BY ts",
    )?;
    let rows = stmt.query_map(params![source, component, metric, from, to], to_reading)?;
    rows.collect()
}

// newest reading of every component/metric pair.
// SQLite fills the bare columns from the row that has MAX(ts)
pub fn latest(conn: &Connection, source: &str) -> Result<Vec<Reading>> {
    let mut stmt = conn.prepare_cached(
        "SELECT MAX(ts), component, metric, value, load FROM readings
         WHERE source = ?1
         GROUP BY component, metric",
    )?;
    let rows = stmt.query_map(params![source], to_reading)?;
    rows.collect()
}

// first and last timestamp of a series, none when it has no readings
pub fn span(conn: &Connection, source: &str, component: &str, metric: &str) -> Result<Option<(i64, i64)>> {
    conn.query_row(
        "SELECT MIN(ts), MAX(ts) FROM readings WHERE source = ?1 AND component = ?2 AND metric = ?3",
        params![source, component, metric],
        |row| Ok(row.get::<_, Option<i64>>(0)?.zip(row.get::<_, Option<i64>>(1)?)),
    )
}

#[derive(Debug, Serialize)]
pub struct Point {
    pub ts: i64,
    pub value: f64,
}

// a series averaged into at most `points` equal time slices, for charts
pub fn history(conn: &Connection, source: &str, component: &str, metric: &str, points: i64) -> Result<Vec<Point>> {
    let Some((first, last)) = span(conn, source, component, metric)? else {
        return Ok(Vec::new());
    };
    let width = (last - first) / points + 1;
    let mut stmt = conn.prepare_cached(
        "SELECT CAST(AVG(ts) AS INTEGER), AVG(value) FROM readings
         WHERE source = ?1 AND component = ?2 AND metric = ?3
         GROUP BY (ts - ?4) / ?5
         ORDER BY 1",
    )?;
    let rows = stmt.query_map(params![source, component, metric, first, width], |row| {
        Ok(Point { ts: row.get(0)?, value: row.get(1)? })
    })?;
    rows.collect()
}

pub fn clear(conn: &Connection, source: &str) -> Result<usize> {
    conn.execute("DELETE FROM readings WHERE source = ?1", params![source])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(ts: i64, value: f64) -> Reading {
        Reading { ts, component: "cpu".into(), metric: "temp_c".into(), value, load: Some(50.0) }
    }

    #[test]
    fn insert_query_clear() {
        let mut c = open(Path::new(":memory:")).unwrap();
        insert(&mut c, "sim", &[r(30, 62.0), r(10, 60.0), r(20, 61.0)]).unwrap();
        insert(&mut c, "live", &[r(15, 50.0)]).unwrap();

        let ts = |v: Vec<Reading>| v.iter().map(|x| x.ts).collect::<Vec<_>>();
        assert_eq!(ts(query(&c, "sim", "cpu", "temp_c", 0, i64::MAX).unwrap()), vec![10, 20, 30]);
        assert_eq!(ts(query(&c, "sim", "cpu", "temp_c", 20, 30).unwrap()), vec![20]);
        assert_eq!(latest(&c, "sim").unwrap()[0].value, 62.0);

        assert_eq!(span(&c, "sim", "cpu", "temp_c").unwrap(), Some((10, 30)));
        assert_eq!(span(&c, "sim", "disk", "temp_c").unwrap(), None);
        // 3 points into 2 slices: (10, 20) average together, 30 stays alone
        let h = history(&c, "sim", "cpu", "temp_c", 2).unwrap();
        assert_eq!(h.iter().map(|p| (p.ts, p.value)).collect::<Vec<_>>(), vec![(15, 60.5), (30, 62.0)]);

        assert_eq!(clear(&c, "sim").unwrap(), 3);
        assert_eq!(query(&c, "live", "cpu", "temp_c", 0, i64::MAX).unwrap().len(), 1);
    }
}
