use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chin_tools::{aanyhow, AResult};
use rusqlite::{params, Connection, OptionalExtension};

use super::PowerStatus;

const RETENTION_SECS: i64 = 30 * 24 * 3600;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeRange {
    Hour1,
    Hour6,
    Hour24,
    Day7,
}

impl TimeRange {
    pub const ALL: [TimeRange; 4] = [
        TimeRange::Hour1,
        TimeRange::Hour6,
        TimeRange::Hour24,
        TimeRange::Day7,
    ];

    pub fn label(self) -> &'static str {
        match self {
            TimeRange::Hour1 => "1h",
            TimeRange::Hour6 => "6h",
            TimeRange::Hour24 => "24h",
            TimeRange::Day7 => "7d",
        }
    }

    pub fn duration_secs(self) -> i64 {
        match self {
            TimeRange::Hour1 => 3600,
            TimeRange::Hour6 => 6 * 3600,
            TimeRange::Hour24 => 24 * 3600,
            TimeRange::Day7 => 7 * 24 * 3600,
        }
    }

    /// Max gap between consecutive points before the curve breaks (e.g. system suspend).
    pub fn gap_break_secs(self) -> i64 {
        match self {
            TimeRange::Hour1 => 300,
            TimeRange::Hour6 => 300,
            TimeRange::Hour24 => 600,
            TimeRange::Day7 => 1800,
        }
    }

    pub fn bucket_secs(self) -> Option<i64> {
        match self {
            TimeRange::Day7 => Some(600),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PowerSample {
    pub timestamp: i64,
    pub power_w: f64,
    pub capacity: u8,
    pub status: PowerStatus,
    pub energy_wh: Option<f64>,
    pub voltage_v: Option<f64>,
}

#[derive(Clone)]
pub struct BatteryStore {
    conn: Arc<Mutex<Connection>>,
    path: Option<PathBuf>,
}

impl BatteryStore {
    pub fn default_db_path() -> AResult<PathBuf> {
        let base = if let Ok(xdg_data) = env::var("XDG_DATA_HOME") {
            if !xdg_data.trim().is_empty() {
                PathBuf::from(xdg_data)
            } else {
                let home = env::var("HOME").map_err(|e| aanyhow!("HOME not set: {e}"))?;
                PathBuf::from(home).join(".local/share")
            }
        } else {
            let home = env::var("HOME").map_err(|e| aanyhow!("HOME not set: {e}"))?;
            PathBuf::from(home).join(".local/share")
        };
        Ok(base.join("rgbar").join("rgbar.db"))
    }

    pub fn open_default() -> AResult<Self> {
        let path = Self::default_db_path()?;
        Self::open_path(&path)
    }

    pub fn open_path(path: &Path) -> AResult<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        let store = Self {
            conn: Arc::new(Mutex::new(conn)),
            path: Some(path.to_path_buf()),
        };
        store.init_schema()?;
        Ok(store)
    }

    #[cfg(test)]
    pub fn open_in_memory() -> AResult<Self> {
        let conn = Connection::open_in_memory()?;
        let store = Self {
            conn: Arc::new(Mutex::new(conn)),
            path: None,
        };
        store.init_schema()?;
        Ok(store)
    }

    #[allow(dead_code)]
    pub fn db_path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    fn init_schema(&self) -> AResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| aanyhow!("sqlite lock poisoned: {e}"))?;
        conn.busy_timeout(Duration::from_secs(3))?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;

            CREATE TABLE IF NOT EXISTS battery_power_history (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                timestamp INTEGER NOT NULL,
                power_w REAL NOT NULL,
                capacity INTEGER NOT NULL,
                status TEXT NOT NULL,
                energy_wh REAL,
                voltage_v REAL
            );

            CREATE INDEX IF NOT EXISTS idx_battery_power_history_ts
                ON battery_power_history(timestamp);
            ",
        )?;

        let cutoff = chrono::Utc::now().timestamp() - RETENTION_SECS;
        conn.execute(
            "DELETE FROM battery_power_history WHERE timestamp < ?1",
            params![cutoff],
        )?;

        Ok(())
    }

    pub fn insert(&self, sample: &PowerSample) -> AResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| aanyhow!("sqlite lock poisoned: {e}"))?;
        conn.execute(
            "INSERT INTO battery_power_history (timestamp, power_w, capacity, status, energy_wh, voltage_v)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                sample.timestamp,
                sample.power_w,
                sample.capacity as i64,
                sample.status.as_str(),
                sample.energy_wh,
                sample.voltage_v,
            ],
        )?;
        Ok(())
    }

    pub fn latest_timestamp(&self) -> AResult<Option<i64>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| aanyhow!("sqlite lock poisoned: {e}"))?;
        let ts: Option<i64> = conn
            .query_row(
                "SELECT MAX(timestamp) FROM battery_power_history",
                [],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        Ok(ts)
    }

    pub fn query_range(&self, range: TimeRange, now_ts: i64) -> AResult<Vec<PowerSample>> {
        let start_ts = now_ts - range.duration_secs();
        let conn = self
            .conn
            .lock()
            .map_err(|e| aanyhow!("sqlite lock poisoned: {e}"))?;

        if let Some(bucket) = range.bucket_secs() {
            let mut stmt = conn.prepare(
                "SELECT MAX(timestamp) AS ts,
                        AVG(power_w) AS avg_power,
                        capacity,
                        status,
                        AVG(energy_wh) AS avg_energy,
                        AVG(voltage_v) AS avg_voltage
                 FROM battery_power_history
                 WHERE timestamp >= ?1 AND timestamp <= ?2
                 GROUP BY (timestamp / ?3)
                 ORDER BY ts ASC",
            )?;
            let rows = stmt.query_map(params![start_ts, now_ts, bucket], |row| {
                let status_str: String = row.get(3)?;
                let cap: i64 = row.get(2)?;
                Ok(PowerSample {
                    timestamp: row.get(0)?,
                    power_w: row.get(1)?,
                    capacity: cap.clamp(0, 100) as u8,
                    status: PowerStatus::from_db_str(&status_str),
                    energy_wh: row.get(4)?,
                    voltage_v: row.get(5)?,
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        } else {
            let mut stmt = conn.prepare(
                "SELECT timestamp, power_w, capacity, status, energy_wh, voltage_v
                 FROM battery_power_history
                 WHERE timestamp >= ?1 AND timestamp <= ?2
                 ORDER BY timestamp ASC",
            )?;
            let rows = stmt.query_map(params![start_ts, now_ts], |row| {
                let status_str: String = row.get(3)?;
                let cap: i64 = row.get(2)?;
                Ok(PowerSample {
                    timestamp: row.get(0)?,
                    power_w: row.get(1)?,
                    capacity: cap.clamp(0, 100) as u8,
                    status: PowerStatus::from_db_str(&status_str),
                    energy_wh: row.get(4)?,
                    voltage_v: row.get(5)?,
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_and_query_samples() {
        let store = BatteryStore::open_in_memory().unwrap();
        let now = chrono::Utc::now().timestamp();

        assert_eq!(store.latest_timestamp().unwrap(), None);

        for i in 0..10 {
            store
                .insert(&PowerSample {
                    timestamp: now - (9 - i) * 60,
                    power_w: 5.0 + i as f64 * 0.5,
                    capacity: (80 - i) as u8,
                    status: PowerStatus::Discharging,
                    energy_wh: Some(40.0 - i as f64 * 0.1),
                    voltage_v: Some(12.2),
                })
                .unwrap();
        }

        assert_eq!(store.latest_timestamp().unwrap(), Some(now));

        let rows = store.query_range(TimeRange::Hour1, now).unwrap();
        assert_eq!(rows.len(), 10);
        assert!((rows[0].power_w - 5.0).abs() < 1e-6);
        assert!((rows[9].power_w - 9.5).abs() < 1e-6);
        assert_eq!(rows[9].capacity, 71);
        assert_eq!(rows[9].status, PowerStatus::Discharging);
    }

    #[test]
    fn day7_buckets_samples() {
        let store = BatteryStore::open_in_memory().unwrap();
        let base = (chrono::Utc::now().timestamp() / 600) * 600;

        // 5 samples in first 10-minute bucket, 5 in second bucket
        for i in 0..5 {
            store
                .insert(&PowerSample {
                    timestamp: base - 1200 + i * 60,
                    power_w: 6.0,
                    capacity: 75,
                    status: PowerStatus::Discharging,
                    energy_wh: Some(38.0),
                    voltage_v: Some(12.0),
                })
                .unwrap();
        }
        for i in 0..5 {
            store
                .insert(&PowerSample {
                    timestamp: base - 600 + i * 60,
                    power_w: 20.0,
                    capacity: 82,
                    status: PowerStatus::Charging,
                    energy_wh: Some(42.0),
                    voltage_v: Some(12.8),
                })
                .unwrap();
        }

        let rows = store.query_range(TimeRange::Day7, base).unwrap();
        assert_eq!(rows.len(), 2);
        assert!((rows[0].power_w - 6.0).abs() < 1e-6);
        assert_eq!(rows[0].status, PowerStatus::Discharging);
        assert!((rows[1].power_w - 20.0).abs() < 1e-6);
        assert_eq!(rows[1].status, PowerStatus::Charging);
        assert_eq!(rows[1].capacity, 82);
    }
}
