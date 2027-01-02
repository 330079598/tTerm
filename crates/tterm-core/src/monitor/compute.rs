//! The server monitor's pure calculations and formatting, shared by both
//! clients.
//!
//! The rules here mirror the webview client's
//! `src/components/TerminalTab/serverMetrics.ts`,
//! `serverMonitorFormat.ts` and `ServerMonitorPanel.tsx`, so a host's figures
//! read the same in either window. Nothing here reads a setting, a session or
//! the clock; the caller samples the host.

use serde::Serialize;

use crate::monitor::types::{
    CpuCoreTimes, CpuTimes, DiskMetrics, NetworkMetrics, ServerMetricsSnapshot,
};

/// The number of CPU and network history samples the bar keeps.
pub const MONITOR_HISTORY_LIMIT: usize = 48;
/// The weight a previous CPU sample keeps when the next one is smoothed in.
pub const CPU_SMOOTHING_FACTOR: f64 = 0.45;
/// The delay before the second sample a fresh monitor session collects; one
/// pair of counters is not enough to tell usage from.
pub const INITIAL_FOLLOWUP_MS: u64 = 300;
/// The shortest time after which a missing sample reports the bar as stale.
pub const STALE_MIN_MS: u64 = 12_000;

/// How often a sample is due to arrive before a missing one counts as stale.
///
/// A refresh takes up to a round trip, so the bar waits for two intervals plus
/// two seconds, and never less than [`STALE_MIN_MS`].
pub fn stale_after_ms(refresh_interval_ms: u64) -> u64 {
    STALE_MIN_MS.max(refresh_interval_ms.saturating_mul(2).saturating_add(2_000))
}

/// A host's network throughput, in bytes per second.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkRate {
    pub received_bytes_per_second: f64,
    pub transmitted_bytes_per_second: f64,
}

/// How serious a figure is, which picks the color it is shown in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MetricSeverity {
    /// Nothing to show.
    Muted,
    /// Within its usual range.
    Normal,
    /// High enough to watch.
    Warning,
    /// High enough to act on.
    Critical,
}

/// The CPU use between two counter readings, or `None` when the totals did not
/// advance (a host whose counters a shell cannot read reliably).
///
/// `guest` and `guest_nice` are already counted in `user` and `nice`, so they
/// are left out of the total.
pub fn calculate_cpu_percent(previous: &CpuTimes, next: &CpuTimes) -> Option<f64> {
    let total_delta = cpu_total(next) - cpu_total(previous);
    if total_delta <= 0.0 {
        return None;
    }
    let idle_delta = cpu_idle(next) - cpu_idle(previous);
    Some((((total_delta - idle_delta) / total_delta) * 100.0).clamp(0.0, 100.0))
}

/// The CPU use of each core that appears in both readings, in the next
/// reading's order.
pub fn calculate_cpu_core_percents(
    previous: &[CpuCoreTimes],
    next: &[CpuCoreTimes],
) -> Vec<(String, f64)> {
    if previous.is_empty() || next.is_empty() {
        return Vec::new();
    }
    let mut percents = Vec::with_capacity(next.len());
    let mut by_id = None;
    for (index, core) in next.iter().enumerate() {
        // CPU order usually stays stable. Fall back to IDs after a hotplug.
        let Some(before) = previous
            .get(index)
            .filter(|candidate| candidate.id == core.id)
            .or_else(|| {
                by_id
                    .get_or_insert_with(|| {
                        previous
                            .iter()
                            .map(|c| (c.id.as_str(), c))
                            .collect::<std::collections::HashMap<_, _>>()
                    })
                    .get(core.id.as_str())
                    .copied()
            })
        else {
            continue;
        };
        if let Some(percent) = calculate_cpu_percent(&before.times, &core.times) {
            percents.push((core.id.clone(), percent));
        }
    }
    percents
}

/// The next CPU figure with the previous one smoothed in, so a sparkline does
/// not jump with every sample.
pub fn smooth_cpu(previous: Option<f64>, next: f64) -> f64 {
    let Some(previous) = previous else {
        return normalize_percent(next);
    };
    normalize_percent(previous * CPU_SMOOTHING_FACTOR + next * (1.0 - CPU_SMOOTHING_FACTOR))
}

/// `value` kept within the percentage range the bar can draw.
pub fn normalize_percent(value: f64) -> f64 {
    value.clamp(0.0, 100.0)
}

/// The throughput between two readings of the same interface, or `None` when
/// the interface changed, the counters went backwards (a reset), or no time
/// passed between the readings.
pub fn calculate_network_rate(
    previous: &NetworkMetrics,
    next: &NetworkMetrics,
    elapsed_secs: f64,
) -> Option<NetworkRate> {
    if previous.interface != next.interface || !elapsed_secs.is_finite() || elapsed_secs <= 0.0 {
        return None;
    }
    if next.received_bytes < previous.received_bytes
        || next.transmitted_bytes < previous.transmitted_bytes
    {
        return None;
    }
    Some(NetworkRate {
        received_bytes_per_second: (next.received_bytes - previous.received_bytes) as f64
            / elapsed_secs,
        transmitted_bytes_per_second: (next.transmitted_bytes - previous.transmitted_bytes) as f64
            / elapsed_secs,
    })
}

/// The filesystem using the largest share of its space, or the snapshot's
/// primary disk when the host reported no list. Ties keep the first one.
pub fn select_most_used_disk(snapshot: &ServerMetricsSnapshot) -> Option<&DiskMetrics> {
    let mut most_used: Option<&DiskMetrics> = None;
    for disk in &snapshot.disks {
        if most_used.is_none_or(|best| disk.used_percent > best.used_percent) {
            most_used = Some(disk);
        }
    }
    most_used.or(snapshot.disk.as_ref())
}

/// The severity of a percentage the bar prints as a number: 70 warns, 90 is
/// critical.
pub fn percent_severity(percent: Option<f64>) -> MetricSeverity {
    match percent {
        None => MetricSeverity::Muted,
        Some(percent) if percent >= 90.0 => MetricSeverity::Critical,
        Some(percent) if percent >= 70.0 => MetricSeverity::Warning,
        Some(_) => MetricSeverity::Normal,
    }
}

/// The severity of a usage bar: 80 warns, 90 is critical.
pub fn usage_bar_severity(percent: Option<f64>) -> MetricSeverity {
    match percent {
        None => MetricSeverity::Muted,
        Some(percent) if percent >= 90.0 => MetricSeverity::Critical,
        Some(percent) if percent >= 80.0 => MetricSeverity::Warning,
        Some(_) => MetricSeverity::Normal,
    }
}

/// The severity of a round trip: 150 ms warns, 300 ms is critical.
pub fn latency_severity(ms: Option<u64>) -> MetricSeverity {
    match ms {
        None => MetricSeverity::Muted,
        Some(ms) if ms >= 300 => MetricSeverity::Critical,
        Some(ms) if ms >= 150 => MetricSeverity::Warning,
        Some(_) => MetricSeverity::Normal,
    }
}

/// Units a byte count is scaled through, largest last.
const BYTE_UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
/// One-letter units the compact status bar text is scaled through.
const COMPACT_UNITS: [&str; 5] = ["B", "K", "M", "G", "T"];
/// Units a network rate is scaled through; rates stay small on a shell.
const RATE_UNITS: [&str; 4] = ["B", "K", "M", "G"];

/// KiB as the compact text the monitor bar shows, such as `1.2G`.
pub fn format_kib_compact(kib: u64) -> String {
    let (current, index) = scale_bytes(kib as f64 * 1024.0, &COMPACT_UNITS);
    let digits = if current >= 10.0 || index < 2 { 0 } else { 1 };
    format!("{current:.digits$}{}", COMPACT_UNITS[index])
}

/// KiB as whole gigabytes, such as `1.2G`, for a bar with no room for a unit
/// that varies.
pub fn format_kib_as_g(kib: u64) -> String {
    let gib = kib as f64 / 1024.0 / 1024.0;
    let digits = if gib >= 10.0 { 0 } else { 1 };
    format!("{gib:.digits$}G")
}

/// Bytes as the panel prints them, such as `2.00 MB`, or `2.00 MB/s` for a
/// rate.
pub fn format_bytes(bytes: f64, per_second: bool) -> String {
    if !bytes.is_finite() {
        return "--".to_string();
    }
    let (current, index) = scale_bytes(bytes.max(0.0), &BYTE_UNITS);
    let digits = if current >= 100.0 || index == 0 {
        0
    } else if current >= 10.0 {
        1
    } else {
        2
    };
    let suffix = if per_second { "/s" } else { "" };
    format!("{current:.digits$} {}{suffix}", BYTE_UNITS[index])
}

/// Bytes per second as the compact status bar text, such as `2.00K/s`.
pub fn format_network_rate_compact(bytes_per_sec: f64) -> String {
    if !bytes_per_sec.is_finite() {
        return "--".to_string();
    }
    let (current, index) = scale_bytes(bytes_per_sec.max(0.0), &RATE_UNITS);
    let digits = if current >= 100.0 || index == 0 {
        0
    } else if current >= 10.0 {
        1
    } else {
        2
    };
    format!("{current:.digits$}{}/s", RATE_UNITS[index])
}

/// A round trip in milliseconds; a host that answers within the timer's
/// resolution shows `"<1 ms"`.
pub fn format_latency(ms: Option<u64>) -> String {
    match ms {
        None => "--".to_string(),
        Some(0) => "<1 ms".to_string(),
        Some(ms) => format!("{ms} ms"),
    }
}

/// How long the host has been up: days when it has any, otherwise hours.
pub fn format_uptime(secs: Option<u64>) -> String {
    let Some(secs) = secs else {
        return "--".to_string();
    };
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3_600;
    if days > 0 {
        format!("{days}d {hours}h")
    } else {
        format!("{hours}h")
    }
}

/// The distribution's name, or `"Linux"` when the host did not say.
pub fn get_distro_label(snapshot: &ServerMetricsSnapshot) -> String {
    let Some(distribution) = snapshot.distribution.as_ref() else {
        return "Linux".to_string();
    };
    if !distribution.pretty_name.is_empty() {
        return distribution.pretty_name.clone();
    }
    if !distribution.name.is_empty() {
        return distribution.name.clone();
    }
    "Linux".to_string()
}

/// The operating system the monitor cannot read, as `uname -s` names it: the
/// first word of the kernel line.
pub fn unsupported_os_name(snapshot: &ServerMetricsSnapshot) -> Option<&str> {
    snapshot
        .kernel
        .as_deref()
        .and_then(|kernel| kernel.split_whitespace().next())
}

/// The sum of the counters that advance with time, which is the CPU's total.
pub(super) fn cpu_total(times: &CpuTimes) -> f64 {
    let counters = [
        times.user,
        times.nice,
        times.system,
        times.idle,
        times.iowait,
        times.irq,
        times.softirq,
        times.steal,
    ];
    counters.iter().map(|counter| *counter as f64).sum()
}

/// The counters that only advance while the CPU is idle.
fn cpu_idle(times: &CpuTimes) -> f64 {
    times.idle as f64 + times.iowait as f64
}

/// `bytes` divided down into the largest listed unit that still fits.
fn scale_bytes(mut bytes: f64, units: &[&str]) -> (f64, usize) {
    let mut index = 0;
    while bytes >= 1024.0 && index < units.len() - 1 {
        bytes /= 1024.0;
        index += 1;
    }
    (bytes, index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::ssh::LinuxDistributionInfo;
    use crate::monitor::types::LoadAverageMetrics;

    fn times(user: u64, nice: u64, system: u64, idle: u64, iowait: u64) -> CpuTimes {
        CpuTimes {
            user,
            nice,
            system,
            idle,
            iowait,
            irq: 0,
            softirq: 0,
            steal: 0,
            guest: 0,
            guest_nice: 0,
        }
    }

    fn core(id: &str, times: CpuTimes) -> CpuCoreTimes {
        CpuCoreTimes {
            id: id.to_string(),
            times,
        }
    }

    fn network(interface: &str, received: u64, transmitted: u64) -> NetworkMetrics {
        NetworkMetrics {
            interface: interface.to_string(),
            received_bytes: received,
            transmitted_bytes: transmitted,
            receive_errors: 0,
            transmit_errors: 0,
            receive_dropped: 0,
            transmit_dropped: 0,
        }
    }

    fn disk(mount: &str, used_percent: f64) -> DiskMetrics {
        DiskMetrics {
            filesystem: format!("/dev/{mount}"),
            filesystem_type: "xfs".to_string(),
            mount: mount.to_string(),
            total_kib: 100,
            used_kib: 40,
            available_kib: 60,
            used_percent,
        }
    }

    fn snapshot() -> ServerMetricsSnapshot {
        ServerMetricsSnapshot {
            supported: true,
            load_average: Some(LoadAverageMetrics {
                one: 0.5,
                five: 0.4,
                fifteen: 0.3,
            }),
            ..ServerMetricsSnapshot::default()
        }
    }

    fn distro(name: &str, pretty_name: &str) -> LinuxDistributionInfo {
        LinuxDistributionInfo {
            id: "ubuntu".to_string(),
            id_like: vec!["debian".to_string()],
            name: name.to_string(),
            pretty_name: pretty_name.to_string(),
            version_id: Some("24.04".to_string()),
        }
    }

    #[test]
    fn cpu_use_comes_from_the_advancing_counters() {
        let previous = times(100, 0, 0, 100, 0);
        let next = times(150, 0, 0, 150, 0);

        assert_eq!(calculate_cpu_percent(&previous, &next), Some(50.0));
    }

    #[test]
    fn guest_counters_are_counted_once() {
        let mut previous = times(100, 0, 0, 100, 0);
        let mut next = times(150, 0, 0, 150, 0);
        previous.guest = 1_000;
        previous.guest_nice = 1_000;
        next.guest = 2_000;
        next.guest_nice = 2_000;

        assert_eq!(calculate_cpu_percent(&previous, &next), Some(50.0));
    }

    #[test]
    fn cpu_use_is_unknown_when_the_counters_did_not_advance() {
        let previous = times(100, 0, 0, 100, 0);

        assert_eq!(calculate_cpu_percent(&previous, &previous), None);
    }

    #[test]
    fn cpu_use_stays_within_the_percentage_range() {
        let previous = times(100, 0, 0, 100, 0);
        let reset = times(0, 0, 0, 300, 0);

        assert_eq!(calculate_cpu_percent(&previous, &reset), Some(0.0));
    }

    #[test]
    fn core_use_pairs_the_cores_by_id() {
        let previous = [
            core("cpu0", times(0, 0, 0, 100, 0)),
            core("cpu1", times(0, 0, 0, 100, 0)),
        ];
        let next = [
            core("cpu1", times(50, 0, 0, 150, 0)),
            core("cpu2", times(50, 0, 0, 150, 0)),
        ];

        assert_eq!(
            calculate_cpu_core_percents(&previous, &next),
            vec![("cpu1".to_string(), 50.0)]
        );
    }

    #[test]
    fn core_use_is_empty_without_both_readings() {
        assert!(calculate_cpu_core_percents(&[], &[core("cpu0", times(1, 0, 0, 1, 0))]).is_empty());
        assert!(calculate_cpu_core_percents(&[core("cpu0", times(1, 0, 0, 1, 0))], &[]).is_empty());
    }

    #[test]
    fn a_smoothed_sample_keeps_the_previous_weight() {
        assert_eq!(smooth_cpu(None, 40.0), 40.0);
        assert_eq!(smooth_cpu(None, 140.0), 100.0);
        assert_eq!(smooth_cpu(Some(40.0), 60.0), 51.0);
        assert_eq!(smooth_cpu(Some(-40.0), -60.0), 0.0);
    }

    #[test]
    fn network_rates_come_from_the_cumulative_counters() {
        let previous = network("eth0", 1_000, 2_000);
        let next = network("eth0", 5_000, 4_000);

        assert_eq!(
            calculate_network_rate(&previous, &next, 2.0),
            Some(NetworkRate {
                received_bytes_per_second: 2_000.0,
                transmitted_bytes_per_second: 1_000.0,
            })
        );
    }

    #[test]
    fn network_rates_ignore_interface_changes_and_reset_counters() {
        let previous = network("eth0", 1_000, 2_000);

        assert_eq!(
            calculate_network_rate(&previous, &network("wlan0", 5_000, 4_000), 1.0),
            None
        );
        assert_eq!(
            calculate_network_rate(&previous, &network("eth0", 1, 4_000), 1.0),
            None
        );
        assert_eq!(
            calculate_network_rate(&previous, &network("eth0", 5_000, 1), 1.0),
            None
        );
    }

    #[test]
    fn network_rates_need_time_to_pass() {
        let previous = network("eth0", 1_000, 2_000);
        let next = network("eth0", 5_000, 4_000);

        assert_eq!(calculate_network_rate(&previous, &next, 0.0), None);
        assert_eq!(calculate_network_rate(&previous, &next, -1.0), None);
        assert_eq!(calculate_network_rate(&previous, &next, f64::NAN), None);
    }

    #[test]
    fn the_most_used_disk_is_the_fullest_one() {
        let mut metrics = snapshot();
        metrics.disks = vec![disk("/", 47.0), disk("/boot", 15.0), disk("/data", 82.0)];

        assert_eq!(
            select_most_used_disk(&metrics).map(|disk| disk.mount.as_str()),
            Some("/data")
        );
    }

    #[test]
    fn the_first_disk_wins_a_tie_and_the_primary_disk_is_the_fallback() {
        let mut metrics = snapshot();
        metrics.disks = vec![disk("/", 47.0), disk("/data", 47.0)];
        assert_eq!(
            select_most_used_disk(&metrics).map(|disk| disk.mount.as_str()),
            Some("/")
        );

        metrics.disks.clear();
        assert!(select_most_used_disk(&metrics).is_none());
        metrics.disk = Some(disk("/srv", 61.0));
        assert_eq!(
            select_most_used_disk(&metrics).map(|disk| disk.mount.as_str()),
            Some("/srv")
        );
    }

    #[test]
    fn percent_severity_warns_at_seventy_and_is_critical_at_ninety() {
        assert_eq!(percent_severity(None), MetricSeverity::Muted);
        assert_eq!(percent_severity(Some(0.0)), MetricSeverity::Normal);
        assert_eq!(percent_severity(Some(69.9)), MetricSeverity::Normal);
        assert_eq!(percent_severity(Some(70.0)), MetricSeverity::Warning);
        assert_eq!(percent_severity(Some(89.9)), MetricSeverity::Warning);
        assert_eq!(percent_severity(Some(90.0)), MetricSeverity::Critical);
    }

    #[test]
    fn usage_bar_severity_warns_at_eighty_and_is_critical_at_ninety() {
        assert_eq!(usage_bar_severity(None), MetricSeverity::Muted);
        assert_eq!(usage_bar_severity(Some(79.9)), MetricSeverity::Normal);
        assert_eq!(usage_bar_severity(Some(80.0)), MetricSeverity::Warning);
        assert_eq!(usage_bar_severity(Some(90.0)), MetricSeverity::Critical);
    }

    #[test]
    fn latency_severity_warns_at_one_fifty_and_is_critical_at_three_hundred() {
        assert_eq!(latency_severity(None), MetricSeverity::Muted);
        assert_eq!(latency_severity(Some(149)), MetricSeverity::Normal);
        assert_eq!(latency_severity(Some(150)), MetricSeverity::Warning);
        assert_eq!(latency_severity(Some(300)), MetricSeverity::Critical);
    }

    #[test]
    fn compact_kib_text_uses_the_largest_fitting_unit() {
        assert_eq!(format_kib_compact(0), "0B");
        assert_eq!(format_kib_compact(1), "1K");
        assert_eq!(format_kib_compact(512), "512K");
        assert_eq!(format_kib_compact(1_536), "1.5M");
        assert_eq!(format_kib_compact(12 * 1024), "12M");
        assert_eq!(format_kib_compact(1_258_291), "1.2G");
        assert_eq!(format_kib_compact(20 * 1024 * 1024), "20G");
    }

    #[test]
    fn kib_as_gigabytes_keeps_one_decimal_below_ten() {
        assert_eq!(format_kib_as_g(0), "0.0G");
        assert_eq!(format_kib_as_g(5 * 1024 * 1024), "5.0G");
        assert_eq!(format_kib_as_g(10 * 1024 * 1024), "10G");
    }

    #[test]
    fn panel_bytes_have_a_space_and_an_optional_rate_suffix() {
        assert_eq!(format_bytes(512.0, false), "512 B");
        assert_eq!(format_bytes(2_048.0, false), "2.00 KB");
        assert_eq!(format_bytes(15.0 * 1024.0, false), "15.0 KB");
        assert_eq!(format_bytes(150.0 * 1024.0, false), "150 KB");
        assert_eq!(format_bytes(2.0 * 1024.0 * 1024.0, true), "2.00 MB/s");
        assert_eq!(format_bytes(-1.0, false), "0 B");
        assert_eq!(format_bytes(f64::NAN, false), "--");
        assert_eq!(format_bytes(f64::INFINITY, true), "--");
    }

    #[test]
    fn compact_network_rates_use_one_letter_units() {
        assert_eq!(format_network_rate_compact(512.0), "512B/s");
        assert_eq!(format_network_rate_compact(2_048.0), "2.00K/s");
        assert_eq!(format_network_rate_compact(15.0 * 1024.0), "15.0K/s");
        assert_eq!(format_network_rate_compact(150.0 * 1024.0), "150K/s");
        assert_eq!(
            format_network_rate_compact(2.0 * 1024.0 * 1024.0),
            "2.00M/s"
        );
        assert_eq!(format_network_rate_compact(f64::NAN), "--");
    }

    #[test]
    fn latency_text_shows_a_sub_millisecond_round_trip() {
        assert_eq!(format_latency(None), "--");
        assert_eq!(format_latency(Some(0)), "<1 ms");
        assert_eq!(format_latency(Some(42)), "42 ms");
    }

    #[test]
    fn uptime_text_shows_days_only_when_it_has_any() {
        assert_eq!(format_uptime(None), "--");
        assert_eq!(format_uptime(Some(0)), "0h");
        assert_eq!(format_uptime(Some(3_600)), "1h");
        assert_eq!(format_uptime(Some(86_399)), "23h");
        assert_eq!(format_uptime(Some(90_061)), "1d 1h");
    }

    #[test]
    fn the_distro_label_falls_back_from_pretty_name_to_name_to_linux() {
        let mut metrics = snapshot();
        assert_eq!(get_distro_label(&metrics), "Linux");

        metrics.distribution = Some(distro("Ubuntu", "Ubuntu 24.04.1 LTS"));
        assert_eq!(get_distro_label(&metrics), "Ubuntu 24.04.1 LTS");

        metrics.distribution = Some(distro("Debian", ""));
        assert_eq!(get_distro_label(&metrics), "Debian");

        metrics.distribution = Some(distro("", ""));
        assert_eq!(get_distro_label(&metrics), "Linux");
    }

    #[test]
    fn an_unsupported_os_is_the_kernel_lines_first_word() {
        let mut metrics = snapshot();
        assert_eq!(unsupported_os_name(&metrics), None);

        metrics.kernel = Some("Darwin 23.4.0 arm64".to_string());
        assert_eq!(unsupported_os_name(&metrics), Some("Darwin"));

        metrics.kernel = Some("  ".to_string());
        assert_eq!(unsupported_os_name(&metrics), None);
    }

    #[test]
    fn a_missing_sample_is_stale_after_two_intervals_or_the_minimum() {
        assert_eq!(stale_after_ms(0), STALE_MIN_MS);
        assert_eq!(stale_after_ms(5_000), STALE_MIN_MS);
        assert_eq!(stale_after_ms(6_000), 14_000);
        assert_eq!(stale_after_ms(60_000), 122_000);
        assert_eq!(stale_after_ms(u64::MAX), u64::MAX);
    }
}
