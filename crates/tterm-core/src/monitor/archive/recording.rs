//! Recording defaults and per-server overrides. Only samples stay device-local.
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

/// Only continuous mode may initiate work on a hidden tab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[repr(i64)]
pub enum Mode {
    #[default]
    Live = 0,
    Foreground = 1,
    Continuous = 2,
}

impl Mode {
    pub(super) fn from_db(value: i64) -> Self {
        match value {
            1 => Self::Foreground,
            2 => Self::Continuous,
            _ => Self::Live,
        }
    }
}

/// Settings shared by connections on this device.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Defaults {
    pub mode: Mode,
    pub days: i64,
    pub seconds: u16,
}

impl Default for Defaults {
    fn default() -> Self {
        Self {
            mode: Mode::Live,
            days: 7,
            seconds: 30,
        }
    }
}

/// Overrides can inherit the recording mode and retention independently.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Policy {
    pub defaults: Defaults,
    pub mode: Option<Mode>,
    pub days: Option<i64>,
}

impl Policy {
    /// Effective mode for an open SSH session.
    pub fn effective_mode(self) -> Mode {
        self.mode.unwrap_or(self.defaults.mode)
    }

    /// History lifetime, including while recording is disabled.
    pub fn retention(self) -> i64 {
        self.days.unwrap_or(self.defaults.days)
    }
}

/// An immutable copy lets a tab decide whether to poll without waiting for SQLite.
#[derive(Default)]
pub struct Preferences {
    pub defaults: Defaults,
    pub(super) servers: HashMap<Arc<str>, Policy>,
}

impl Preferences {
    /// Servers without saved choices follow the device settings.
    pub fn policy(&self, key: &str) -> Policy {
        self.servers.get(key).copied().unwrap_or(Policy {
            defaults: self.defaults,
            ..Default::default()
        })
    }
}

/// Background sampling keeps only the counters needed for rates, with no
/// per-core graphs, process lists, or retained UI snapshots.
#[derive(Default)]
pub struct Counters {
    at: Option<std::time::Instant>,
    cpu: Option<super::super::types::CpuTimes>,
    network: Option<super::super::types::NetworkMetrics>,
    devices: Vec<super::super::diagnostics::Device>,
}

impl Counters {
    /// Carry the last visible counters across a tab switch without copying
    /// the process list or retaining sensitive connection information.
    pub fn from_visible(
        snapshot: &super::super::types::ServerMetricsSnapshot,
        at: std::time::Instant,
    ) -> Self {
        Self {
            at: Some(at),
            cpu: snapshot.cpu_times.clone(),
            network: snapshot.network.clone(),
            devices: snapshot.diagnostics.devices.clone(),
        }
    }

    /// A first sample or a long gap provides gauges but no artificial zero rates.
    pub fn sample(
        &mut self,
        snapshot: super::super::types::ServerMetricsSnapshot,
        at: std::time::Instant,
        interval: std::time::Duration,
    ) -> super::Sample {
        use super::super::compute::{calculate_cpu_percent, calculate_network_rate};
        use super::super::diagnostics::io_rate;
        let elapsed = self
            .at
            .replace(at)
            .map(|old| at.saturating_duration_since(old))
            .filter(|dt| *dt <= interval * 2 && !dt.is_zero())
            .map(|dt| dt.as_secs_f64());
        let cpu = snapshot.cpu_percent.or_else(|| {
            elapsed?;
            calculate_cpu_percent(self.cpu.as_ref()?, snapshot.cpu_times.as_ref()?)
        });
        let network = elapsed.and_then(|secs| {
            calculate_network_rate(self.network.as_ref()?, snapshot.network.as_ref()?, secs)
        });
        let disk =
            elapsed.and_then(|secs| io_rate(&self.devices, &snapshot.diagnostics.devices, secs));
        self.cpu = snapshot.cpu_times;
        self.network = snapshot.network;
        self.devices = snapshot.diagnostics.devices;
        super::Sample {
            stamp: chrono::Utc::now().timestamp(),
            cpu,
            memory: snapshot.memory.map(|m| m.used_percent),
            rx: network.map(|r| r.received_bytes_per_second),
            tx: network.map(|r| r.transmitted_bytes_per_second),
            read: disk.map(|r| r.read),
            write: disk.map(|r| r.write),
            latency: snapshot.network_latency_ms.map(|ms| ms as f64),
            root: snapshot.disk.map(|d| d.used_percent),
        }
    }
}
