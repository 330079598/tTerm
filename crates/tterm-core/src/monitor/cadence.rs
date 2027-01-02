//! Keep cold Linux fields on the authenticated monitor session so reconnects invalidate them.
use super::diagnostics::Details;
use super::metrics::METRICS_SCRIPT;
use super::types::{DiskMetrics, ServerMetricsSnapshot};
use crate::events::ssh::LinuxDistributionInfo;
use std::borrow::Cow;
use std::collections::BTreeMap;
use tokio::time::{Duration, Instant};

const FAST: &str = concat!(
    include_str!("metrics/linux.sh"),
    "\necho '__TTERM_UNAME__ Linux'\nlinux_metrics </dev/null\nexit 0\n"
);
const CAPACITY: &str = concat!(
    include_str!("metrics/capacity.sh"),
    "\n",
    include_str!("metrics/linux.sh"),
    "\necho '__TTERM_UNAME__ Linux'\nlinux_metrics </dev/null\nlinux_capacity </dev/null\nexit 0\n"
);

/// Each slow command has its own retry clock. A failed mount must not slow
/// down every CPU sample, or suppress a successful update of another field.
#[derive(Default)]
struct Schedule {
    next: Option<Instant>,
    failures: u8,
}

impl Schedule {
    fn due(&self, manual: bool) -> bool {
        manual || self.next.is_none_or(|next| Instant::now() >= next)
    }

    fn complete(&mut self, success: bool) {
        self.failures = if success {
            0
        } else {
            (self.failures + 1).min(3)
        };
        let seconds = match self.failures {
            1 => 15,
            2 => 30,
            _ => 60,
        };
        self.next = Some(Instant::now() + Duration::from_secs(seconds));
    }
}

#[derive(Default)]
pub(super) struct Cache {
    listeners: Option<(Instant, Vec<std::net::SocketAddr>)>,
    kernel: Option<String>,
    distribution: Option<LinuxDistributionInfo>,
    root: Schedule,
    list: Schedule,
    primary_ip: Option<String>,
    disk: Option<DiskMetrics>,
    disks: Vec<DiskMetrics>,
    inode: Schedule,
    inodes: BTreeMap<String, u8>,
}

pub(super) struct Request {
    pub source: Cow<'static, str>,
    root: bool,
    list: bool,
    inode: bool,
    ports: bool,
}

impl Cache {
    pub fn request(&self, mut details: Details) -> Request {
        let ports = details.ports;
        if details.counters_only {
            details.ports = false;
            details.rank = None;
        }
        details.ports &= details.refresh
            || self
                .listeners
                .as_ref()
                .is_none_or(|(at, _)| at.elapsed().as_secs() >= 30);
        let root = !details.counters_only && self.root.due(details.refresh);
        let list = !details.counters_only && self.list.due(details.refresh);
        details.inode &= !details.counters_only && self.inode.due(details.refresh);
        let base = if self.kernel.is_none() {
            METRICS_SCRIPT
        } else if root || list {
            CAPACITY
        } else {
            FAST
        };
        let mut source = details.script(base);
        if (self.kernel.is_none() || root || list) && (!root || !list) {
            source = Cow::Owned(format!(
                "monitor_root={}\nmonitor_list={}\n{source}",
                u8::from(root),
                u8::from(list)
            ));
        }
        Request {
            source,
            root,
            list,
            inode: details.inode,
            ports,
        }
    }

    pub fn timed_out(&mut self, request: &Request) {
        if request.root {
            self.root.complete(false);
        }
        if request.list {
            self.list.complete(false);
        }
        if request.inode {
            self.inode.complete(false);
        }
    }

    pub fn merge(&mut self, request: Request, s: &mut ServerMetricsSnapshot, output: &str) {
        if !s.kernel.as_deref().is_some_and(|k| k.starts_with("Linux")) {
            return;
        }
        if self.kernel.is_none() {
            self.kernel = s.kernel.clone();
            self.distribution = s.distribution.clone();
        } else {
            s.kernel.clone_from(&self.kernel);
            s.distribution.clone_from(&self.distribution);
        }
        if request.root {
            self.root.complete(s.disk.is_some());
            if s.primary_ip.is_some() {
                self.primary_ip.clone_from(&s.primary_ip);
            }
        }
        // A retry of just the list can also refresh the root row.
        if s.disk.is_some() {
            self.disk.clone_from(&s.disk);
        }
        if s.primary_ip.is_none() {
            s.primary_ip.clone_from(&self.primary_ip);
        }
        if s.disk.is_none() {
            s.disk.clone_from(&self.disk);
        }
        let complete = request.list
            && !output.contains("__TTERM_DISKS_FAILED__")
            && (!s.disks.is_empty() || output.contains("__TTERM_DISKS_OK__"));
        if request.list {
            self.list.complete(complete);
        }
        if complete {
            self.disks.clone_from(&s.disks);
        } else {
            s.disks.clone_from(&self.disks);
            // The cached list's root row may predate the independent root probe.
            if let Some(root) = &s.disk
                && let Some(row) = s.disks.iter_mut().find(|d| d.mount == "/")
            {
                row.clone_from(root);
            }
        }
        if let Some(endpoints) = &s.diagnostics.listeners {
            self.listeners = Some((Instant::now(), endpoints.clone()));
        } else if request.ports {
            s.diagnostics.listeners = self.listeners.as_ref().map(|(_, items)| items.clone());
        }
        if request.inode {
            let success =
                !s.diagnostics.inodes.is_empty() && !output.contains("__TTERM_INODES_FAILED__");
            self.inode.complete(success);
            if success {
                self.inodes.clone_from(&s.diagnostics.inodes);
            } else {
                s.diagnostics.inodes.clone_from(&self.inodes);
            }
        } else {
            s.diagnostics.inodes.clone_from(&self.inodes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root_disk() -> DiskMetrics {
        DiskMetrics {
            filesystem: "/dev/vda1".into(),
            filesystem_type: "ext4".into(),
            mount: "/".into(),
            total_kib: 100,
            used_kib: 40,
            available_kib: 60,
            used_percent: 40.,
        }
    }

    #[test]
    fn hot_samples_omit_capacity_and_reuse_identity() {
        let mut cache = Cache::default();
        let details = Details {
            inode: true,
            ..Default::default()
        };
        let first = cache.request(details);
        assert!(first.source.contains("df -Pi"));
        let mut s = ServerMetricsSnapshot {
            kernel: Some("Linux 6".into()),
            primary_ip: Some("192.0.2.1".into()),
            disk: Some(root_disk()),
            disks: vec![root_disk()],
            ..Default::default()
        };
        s.diagnostics.inodes.insert("/".into(), 12);
        cache.merge(first, &mut s, "");
        let fast = cache.request(details);
        for cmd in ["df -", "os-release", "uname -", "hostname -I"] {
            assert!(!fast.source.contains(cmd));
        }
        s.kernel = Some("Linux".into());
        s.primary_ip = None;
        s.disk = None;
        s.disks.clear();
        s.diagnostics.inodes.clear();
        cache.merge(fast, &mut s, "");
        assert_eq!(s.kernel.as_deref(), Some("Linux 6"));
        assert_eq!(s.primary_ip.as_deref(), Some("192.0.2.1"));
        assert_eq!(s.disks.len(), 1);
        assert_eq!(s.diagnostics.inodes.get("/"), Some(&12));
        assert!(
            cache
                .request(Details {
                    refresh: true,
                    ..details
                })
                .source
                .contains("df -Pi")
        );
    }

    #[test]
    fn timed_out_capacity_and_inode_samples_keep_cached_values_and_retry() {
        let mut cache = Cache::default();
        let details = Details {
            inode: true,
            ..Default::default()
        };
        let first = cache.request(details);
        let mut seeded = ServerMetricsSnapshot {
            kernel: Some("Linux 6".into()),
            primary_ip: Some("192.0.2.1".into()),
            disk: Some(root_disk()),
            disks: vec![root_disk()],
            ..Default::default()
        };
        seeded.diagnostics.inodes.insert("/".into(), 33);
        cache.merge(first, &mut seeded, "");

        // Simulate a manual refresh whose df and df -Pi timed out and produced empty sections.
        let timed_out = cache.request(Details {
            refresh: true,
            ..details
        });
        assert!(timed_out.source.contains("df -Pi"));
        let mut empty = ServerMetricsSnapshot {
            kernel: Some("Linux".into()),
            ..Default::default()
        };
        cache.merge(timed_out, &mut empty, "");
        assert_eq!(empty.primary_ip.as_deref(), Some("192.0.2.1"));
        assert_eq!(empty.disks.len(), 1);
        assert_eq!(empty.diagnostics.inodes.get("/"), Some(&33));
    }

    #[test]
    fn partial_list_does_not_replace_the_last_good_mounts_or_delay_root_updates() {
        let mut cache = Cache::default();
        let mut data = root_disk();
        data.mount = "/data".into();
        let mut s = ServerMetricsSnapshot {
            kernel: Some("Linux".into()),
            disk: Some(root_disk()),
            disks: vec![root_disk(), data],
            ..Default::default()
        };
        let initial = cache.request(Details::default());
        cache.merge(initial, &mut s, "");
        for seconds in [15, 30, 60, 60] {
            let req = cache.request(Details {
                refresh: true,
                ..Default::default()
            });
            s.disk.as_mut().unwrap().used_percent = 53.;
            s.disks.truncate(1);
            let before = Instant::now();
            cache.merge(req, &mut s, "__TTERM_DISKS_FAILED__");
            assert_eq!(s.disks.len(), 2);
            assert_eq!(s.disks[0].used_percent, 53.);
            assert_eq!(s.disks[1].mount, "/data");
            assert!(!cache.request(Details::default()).list);
            let next = cache.list.next.unwrap();
            assert!(next >= before + Duration::from_secs(seconds));
            assert!(next <= Instant::now() + Duration::from_secs(seconds));
            cache.list.next = Some(before);
            let retry = cache.request(Details::default());
            assert!(retry.list && !retry.root);
            assert!(retry.source.contains("monitor_root=0"));
        }
        let retry = cache.request(Details::default());
        s.disks.clear();
        cache.merge(retry, &mut s, "__TTERM_DISKS_OK__");
        assert!(s.disks.is_empty());
        assert_eq!(cache.list.failures, 0);
    }

    #[test]
    fn timeout_keeps_slow_commands_out_of_the_next_sample() {
        let mut cache = Cache::default();
        let details = Details {
            inode: true,
            ..Default::default()
        };
        let req = cache.request(details);
        cache.timed_out(&req);
        let req = cache.request(details);
        assert!(!req.inode && !req.root && !req.list);
        assert!(req.source.contains("monitor_list=0"));
        cache.inode.next = None;
        let req = cache.request(details);
        assert!(req.inode && !req.root && !req.list);
    }

    #[test]
    fn followup_skips_all_cold_commands_even_if_their_timers_expire() {
        let cache = Cache {
            kernel: Some("Linux".into()),
            ..Default::default()
        };
        let req = cache.request(Details {
            counters_only: true,
            ports: true,
            live: true,
            rank: Some(crate::monitor::diagnostics::Rank::Cpu),
            inode: true,
            io: true,
            ..Default::default()
        });
        assert!(req.source.contains("diskstats"));
        for fragment in ["df -", "live_rank", "ps -e", "ss -nlt"] {
            assert!(!req.source.contains(fragment));
        }
    }
}
