//! Per-server history. Aggregates retain sample counts so rollups never
//! average the averages of two unevenly sampled intervals.
mod store;
#[cfg(test)]
mod tests;
pub mod worker;

use crate::workspace::tab::TabConnection;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::sync::Arc;

const DAY: i64 = 86_400;
const COLUMNS: [&str; 8] = [
    "cpu_pct",
    "memory_pct",
    "rx_bytes_s",
    "tx_bytes_s",
    "read_bytes_s",
    "write_bytes_s",
    "latency_ms",
    "root_pct",
];

/// A stable, credential-free identity shared by tabs and reconnects.
/// A changed destination on a saved connection starts a separate series.
pub fn identity(connection: &TabConnection) -> Option<Arc<str>> {
    let host = connection
        .host
        .as_deref()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let profile = connection.profile_id.as_deref().unwrap_or_default();
    if host.is_empty() && profile.is_empty() {
        return None;
    }
    let user = connection.username.as_deref().unwrap_or_default();
    let port = connection.port.unwrap_or(22);
    serde_json::to_string(&(profile, host, port, user))
        .ok()
        .map(Into::into)
}

/// A single accepted monitor reading, before aggregation.
#[derive(Clone, Copy, Default)]
pub struct Sample {
    pub stamp: i64,
    pub cpu: Option<f64>,
    pub memory: Option<f64>,
    pub rx: Option<f64>,
    pub tx: Option<f64>,
    pub read: Option<f64>,
    pub write: Option<f64>,
    pub latency: Option<f64>,
    pub root: Option<f64>,
}

/// Statistics for a single metric. Unobserved metrics have a zero count.
#[derive(Default, Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Stats {
    pub count: u64,
    sum: f64,
    pub low: f64,
    pub high: f64,
}

impl Stats {
    /// Returns no value for an unobserved interval.
    pub fn average(self) -> Option<f64> {
        if self.count == 0 {
            None
        } else {
            Some(self.sum / self.count as f64)
        }
    }

    fn merge(&mut self, other: Self) {
        if other.count == 0 {
            return;
        }
        if self.count == 0 {
            *self = other;
            return;
        }
        self.count += other.count;
        self.sum += other.sum;
        self.low = self.low.min(other.low);
        self.high = self.high.max(other.high);
    }
}

/// Per-metric statistics in the same order as the export columns.
pub type Metrics = [Stats; COLUMNS.len()];

fn combine(target: &mut Metrics, source: &Metrics) {
    for (a, b) in target.iter_mut().zip(source) {
        a.merge(*b);
    }
}

impl Sample {
    fn add(self, values: &mut Metrics) {
        let fields = [
            self.cpu,
            self.memory,
            self.rx,
            self.tx,
            self.read,
            self.write,
            self.latency,
            self.root,
        ];
        for (slot, value) in values.iter_mut().zip(fields) {
            if let Some(v) = value.filter(|v| v.is_finite() && *v >= 0.) {
                slot.merge(Stats {
                    count: 1,
                    sum: v,
                    low: v,
                    high: v,
                });
            }
        }
    }
}

/// A UTC-aligned interval with a duration in seconds.
#[derive(Debug)]
pub struct Bucket {
    pub stamp: i64,
    pub step: i64,
    pub metrics: Metrics,
}

/// Server-specific local recording settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    pub enabled: bool,
    pub days: i64,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            enabled: true,
            days: 30,
        }
    }
}

/// Ordered with samples so a clear cannot resurrect a pending batch.
#[derive(Clone, Copy, Default)]
pub enum Change {
    #[default]
    Read,
    Enable(bool),
    Retain(i64),
    Clear,
}

/// Snapshot of buckets overlapping the requested interval, including
/// the current uncommitted minute. Timestamps are Unix seconds.
#[derive(Debug)]
pub struct Page {
    pub start: i64,
    pub end: i64,
    pub policy: Policy,
    pub rows: Vec<Bucket>,
    pub totals: Metrics,
    /// A failed background save need not prevent reading previous measurements.
    pub warning: Option<String>,
}

impl Page {
    /// Writes the displayed snapshot, including min/max and independent counts.
    pub fn export(&self, path: &std::path::Path) -> Result<(), String> {
        let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
        self.csv(std::io::BufWriter::new(file))
            .map_err(|e| e.to_string())
    }

    fn csv(&self, mut out: impl Write) -> std::io::Result<()> {
        write!(out, "start_utc,seconds")?;
        for col in COLUMNS {
            write!(out, ",{col}_avg,{col}_min,{col}_max,{col}_count")?;
        }
        writeln!(out)?;
        for b in &self.rows {
            let Some(time) = chrono::DateTime::from_timestamp(b.stamp, 0) else {
                continue;
            };
            write!(out, "{},{}", time.format("%Y-%m-%dT%H:%M:%SZ"), b.step)?;
            for stat in b.metrics {
                if let Some(avg) = stat.average() {
                    write!(out, ",{avg},{},{},{}", stat.low, stat.high, stat.count)?;
                } else {
                    write!(out, ",,,,0")?;
                }
            }
            writeln!(out)?;
        }
        out.flush()
    }
}
