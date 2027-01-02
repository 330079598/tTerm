//! Optional Linux diagnostics share the main sample's SSH channel.
use super::compute::cpu_total;
use super::types::CpuTimes;
use serde::Serialize;
use std::borrow::Cow;

/// Only the visible detail page requests additional host work.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Details {
    pub io: bool,
    pub interfaces: bool,
    pub inode: bool,
    pub refresh: bool,
    /// A paired sample only needs new counters. Reuse the first sample's cold fields.
    pub counters_only: bool,
    pub live: bool,
    pub ports: bool,
    pub rank: Option<Rank>,
}

/// The server sorts before truncating the process list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Rank {
    Cpu,
    Memory,
}

impl Details {
    pub(super) fn script(self, base: &str) -> Cow<'_, str> {
        if !self.io && self.rank.is_none() && !self.interfaces && !self.inode && !self.ports {
            return Cow::Borrowed(base);
        }
        let mut extra = String::new();
        if self.ports {
            extra.push_str(include_str!("metrics/listeners.sh"));
            extra.push('\n');
        }
        if self.interfaces {
            extra.push_str("all_interfaces=1\n");
        }
        if self.inode {
            extra.push_str(include_str!("metrics/inode.sh"));
            extra.push('\n');
        }
        if self.io {
            extra.push_str(include_str!("metrics/io.sh"));
            extra.push('\n');
        }
        if let Some(rank) = self.rank {
            let field = match rank {
                Rank::Cpu => "pcpu",
                Rank::Memory => "rss",
            };
            if self.live {
                extra.push_str(&include_str!("metrics/live.sh").replace("SORT_FIELD", field));
            }
            extra.push_str(&include_str!("metrics/processes.sh").replace("SORT_FIELD", field));
            if self.live {
                extra.push_str("\n}\n");
            }
        }
        Cow::Owned(base.replace("# Optional Linux diagnostics.", &extra))
    }
}

/// Measurements unavailable on some systems are left empty.
#[derive(Clone, Default, Debug, Serialize)]
pub struct Diagnostics {
    pub memory: Option<Composition>,
    pub interfaces: Vec<super::types::NetworkMetrics>,
    pub inodes: std::collections::BTreeMap<String, u8>,
    pub devices: Vec<Device>,
    pub rank: Option<Rank>,
    pub live: bool,
    pub listeners: Option<Vec<std::net::SocketAddr>>,
    pub processes: Vec<Process>,
}

/// Raw /proc/meminfo values in KiB, separate from MemAvailable.
#[derive(Clone, Debug, Serialize)]
pub struct Composition {
    pub free: u64,
    pub buffers: u64,
    pub cached: u64,
    pub reclaimable: u64,
}

/// CPU is measured over the sample window when live, otherwise over the process lifetime.
#[derive(Clone, Debug, Serialize)]
pub struct Process {
    pub pid: u32,
    pub name: String,
    pub cpu: f64,
    pub rss: u64,
}

/// Linux cumulative counts in operations and 512-byte sectors.
#[derive(Clone, Debug, Serialize)]
pub struct Device {
    name: String,
    reads: u64,
    read_sectors: u64,
    writes: u64,
    written_sectors: u64,
    timing: Option<[u64; 3]>,
}

/// Combined throughput and operation rate for the same device set.
#[derive(Clone, Copy, Debug, Default)]
pub struct IoRate {
    pub read: f64,
    pub write: f64,
    pub iops: f64,
    /// Mean milliseconds per completed read or write across devices.
    pub await_ms: Option<f64>,
    /// Highest busy percentage among the sampled devices.
    pub peak_util: Option<f64>,
}

/// Ignore counter resets and hotplug transitions.
pub fn io_rate(old: &[Device], new: &[Device], seconds: f64) -> Option<IoRate> {
    if old.is_empty() || old.len() != new.len() || seconds <= 0. || !seconds.is_finite() {
        return None;
    }
    let mut rate = IoRate::default();
    let mut timing = Some((0_f64, 0_f64));
    for (a, b) in old.iter().zip(new) {
        if a.name != b.name {
            return None;
        }
        timing = timing.and_then(|(wait, busy)| {
            let [ar, aw, ab] = a.timing?;
            let [br, bw, bb] = b.timing?;
            Some((
                wait + br.checked_sub(ar)? as f64 + bw.checked_sub(aw)? as f64,
                busy.max(bb.checked_sub(ab)? as f64),
            ))
        });
        rate.read += b.read_sectors.checked_sub(a.read_sectors)? as f64 * 512. / seconds;
        rate.write += b.written_sectors.checked_sub(a.written_sectors)? as f64 * 512. / seconds;
        rate.iops += (b.reads.checked_sub(a.reads)? as f64
            + b.writes.checked_sub(a.writes)? as f64)
            / seconds;
    }
    if let Some((wait, busy)) = timing {
        rate.peak_util = Some((busy / (seconds * 10.)).min(100.));
        if rate.iops > 0. {
            rate.await_ms = Some(wait / (rate.iops * seconds));
        }
    }
    Some(rate)
}

/// User includes nice, and system includes hardware and software interrupts.
pub fn cpu_parts(a: &CpuTimes, b: &CpuTimes) -> Option<[f64; 4]> {
    let total = cpu_total(b) - cpu_total(a);
    if total <= 0. || b.idle < a.idle {
        return None;
    }
    let part = |x: u64, y: u64| y.checked_sub(x).map(|d| d as f64 * 100. / total);
    Some([
        part(a.user, b.user)? + part(a.nice, b.nice)?,
        part(a.system, b.system)? + part(a.irq, b.irq)? + part(a.softirq, b.softirq)?,
        part(a.iowait, b.iowait)?,
        part(a.steal, b.steal)?,
    ])
}

fn composition(line: &str) -> Option<Composition> {
    let get = |field: &str| {
        line.split_whitespace()
            .find_map(|item| item.strip_prefix(field)?.parse::<u64>().ok())
    };
    Some(Composition {
        free: get("MemFree=")?,
        buffers: get("Buffers=")?,
        cached: get("Cached=")?,
        reclaimable: get("SReclaimable=").unwrap_or(0),
    })
}

fn device(line: &str) -> Option<Device> {
    let mut it = line.split_whitespace();
    Some(Device {
        name: it.next()?.to_owned(),
        reads: it.next()?.parse().ok()?,
        read_sectors: it.next()?.parse().ok()?,
        writes: it.next()?.parse().ok()?,
        written_sectors: it.next()?.parse().ok()?,
        timing: it.next().and_then(|r| {
            Some([
                r.parse().ok()?,
                it.next()?.parse().ok()?,
                it.next()?.parse().ok()?,
            ])
        }),
    })
}

fn process(line: &str) -> Option<Process> {
    let mut it = line.split_whitespace();
    let pid = it.next()?.parse().ok()?;
    let cpu = it.next()?.parse::<f64>().ok()?;
    let rss = it.next()?.parse().ok()?;
    let name = it.collect::<Vec<_>>().join(" ");
    if name.is_empty() || !cpu.is_finite() || cpu < 0. {
        return None;
    }
    Some(Process {
        pid,
        cpu,
        rss,
        name,
    })
}

pub(super) fn parse(output: &str) -> Diagnostics {
    let mut result = Diagnostics::default();
    for line in output.lines() {
        if line.trim() == "__TTERM_LIVE__ 1" {
            result.live = true;
        } else if let Some(rest) = line.strip_prefix("__TTERM_INODE__ ")
            && let Some((percent, mount)) = rest.split_once("% ")
            && let Ok(value) = percent.parse::<u8>()
        {
            result.inodes.insert(mount.to_owned(), value);
        } else if let Some(rest) = line.strip_prefix("__TTERM_MEMINFO__ ") {
            result.memory = composition(rest);
        } else if let Some(rest) = line.strip_prefix("__TTERM_IO__ ") {
            result.devices.extend(device(rest));
        } else if let Some(rest) = line.strip_prefix("__TTERM_RANK__ ") {
            result.rank = match rest.trim() {
                "pcpu" => Some(Rank::Cpu),
                "rss" => Some(Rank::Memory),
                _ => None,
            };
        } else if let Some(rest) = line.strip_prefix("__TTERM_PROCESS__ ")
            && result.processes.len() < 10
        {
            result.processes.extend(process(rest));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitor::metrics::METRICS_SCRIPT;

    #[test]
    fn only_requested_sections_are_sent() {
        let base = Details::default().script(METRICS_SCRIPT);
        assert!(matches!(base, Cow::Borrowed(_)));
        assert!(!base.contains("diskstats") && !base.contains("--sort"));
        let ps = Details {
            io: false,
            rank: Some(Rank::Memory),
            ..Default::default()
        }
        .script(METRICS_SCRIPT);
        assert!(ps.contains("--sort=-rss"));
        assert!(!ps.contains("diskstats"));
        let io = Details {
            io: true,
            rank: None,
            ..Default::default()
        }
        .script(METRICS_SCRIPT);
        assert!(io.contains("diskstats") && !io.contains("--sort"));
    }

    #[test]
    fn counters_are_differenced_before_aggregation() {
        let a = parse("__TTERM_IO__ sda 1 3 2 4\n__TTERM_IO__ vda 8 4 4 5");
        let b = parse("__TTERM_IO__ sda 3 7 6 12\n__TTERM_IO__ vda 10 4 4 5");
        let rate = io_rate(&a.devices, &b.devices, 2.).unwrap();
        assert_eq!((rate.read, rate.write, rate.iops), (1024., 2048., 4.));
        assert!(io_rate(&b.devices, &a.devices, 1.).is_none());
        assert!(io_rate(&a.devices, &b.devices[..1], 1.).is_none());
        assert!(io_rate(&a.devices, &b.devices, 0.).is_none());
    }

    #[test]
    fn process_names_can_contain_spaces_and_bad_rows_are_ignored() {
        let data = parse(&format!(
            "__TTERM_MEMINFO__ MemFree=8 Buffers=3 Cached=20 SReclaimable=7\n__TTERM_RANK__ pcpu\n__TTERM_PROCESS__ 9 NaN 8 bad\n{}",
            "__TTERM_PROCESS__  82 150.4 2048 worker task\n".repeat(15)
        ));
        assert_eq!(data.processes.len(), 10);
        assert_eq!(data.processes[0].name, "worker task");
        let memory = data.memory.unwrap();
        assert_eq!(memory.buffers, 3);
        assert_eq!(memory.reclaimable, 7);
        assert_eq!(data.rank, Some(Rank::Cpu));
        let without_reclaimable = parse("__TTERM_MEMINFO__ MemFree=8 Buffers=3 Cached=20\n");
        assert_eq!(without_reclaimable.memory.unwrap().reclaimable, 0);
    }

    #[test]
    fn guest_time_is_never_double_counted() {
        let next = CpuTimes {
            user: 20,
            nice: 5,
            system: 8,
            irq: 1,
            softirq: 1,
            idle: 50,
            iowait: 10,
            steal: 5,
            guest: 4,
            ..Default::default()
        };
        assert_eq!(
            cpu_parts(&CpuTimes::default(), &next),
            Some([25., 10., 10., 5.])
        );
        assert!(cpu_parts(&next, &next).is_none());
    }

    #[test]
    fn weighted_wait_and_peak_util_do_not_average_device_percentages() {
        let a = parse("__TTERM_IO__ sda 1 3 2 4 100 200 10\n__TTERM_IO__ vda 8 4 4 5 0 0 0");
        let b = parse(
            "__TTERM_IO__ sda 3 7 6 12 120 240 1510\n__TTERM_IO__ vda 10 4 4 5 20 0 500\n__TTERM_INODE__ 96% /mnt/a b",
        );
        let rate = io_rate(&a.devices, &b.devices, 2.).unwrap();
        assert_eq!(rate.await_ms, Some(10.));
        assert_eq!(rate.peak_util, Some(75.));
        assert_eq!(b.inodes["/mnt/a b"], 96);
        assert!(
            io_rate(&a.devices, &a.devices, 2.)
                .unwrap()
                .await_ms
                .is_none()
        );
    }
}
