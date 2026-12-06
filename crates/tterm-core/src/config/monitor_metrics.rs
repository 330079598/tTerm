//! The figures the server monitor bar can show, from
//! `src/lib/monitorMetrics.ts`.

/// A figure the server monitor bar can show for an SSH host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MonitorMetricId {
    /// Processor use.
    Cpu,
    /// Memory use.
    Memory,
    /// Network throughput.
    Network,
    /// The host's addresses.
    Ip,
    /// Round-trip time.
    Latency,
    /// Disk use.
    Disk,
    /// Load averages.
    Load,
    /// Time since boot.
    Uptime,
}

/// The metrics shown when the user saved none.
pub const DEFAULT_MONITOR_VISIBLE_METRICS: [MonitorMetricId; 6] = [
    MonitorMetricId::Cpu,
    MonitorMetricId::Memory,
    MonitorMetricId::Network,
    MonitorMetricId::Ip,
    MonitorMetricId::Latency,
    MonitorMetricId::Disk,
];

impl MonitorMetricId {
    /// Every metric the monitor bar can show, in the order the settings page
    /// lists them.
    pub const ALL: [MonitorMetricId; 8] = [
        MonitorMetricId::Cpu,
        MonitorMetricId::Memory,
        MonitorMetricId::Network,
        MonitorMetricId::Ip,
        MonitorMetricId::Latency,
        MonitorMetricId::Disk,
        MonitorMetricId::Load,
        MonitorMetricId::Uptime,
    ];

    /// The id the setting stores.
    pub fn as_str(self) -> &'static str {
        match self {
            MonitorMetricId::Cpu => "cpu",
            MonitorMetricId::Memory => "memory",
            MonitorMetricId::Network => "network",
            MonitorMetricId::Ip => "ip",
            MonitorMetricId::Latency => "latency",
            MonitorMetricId::Disk => "disk",
            MonitorMetricId::Load => "load",
            MonitorMetricId::Uptime => "uptime",
        }
    }

    /// The metric a stored id names, or `None` for anything unknown.
    pub fn parse(value: &str) -> Option<MonitorMetricId> {
        MonitorMetricId::ALL
            .into_iter()
            .find(|metric| metric.as_str() == value)
    }
}

/// The saved metrics in their order, without unknown ids or repeats; the
/// defaults when none is left. `None` stands for a value that is not a list.
pub fn normalize_monitor_visible_metrics(value: Option<&[String]>) -> Vec<MonitorMetricId> {
    let Some(value) = value else {
        return DEFAULT_MONITOR_VISIBLE_METRICS.to_vec();
    };

    let mut metrics: Vec<MonitorMetricId> = Vec::new();
    for item in value {
        if let Some(metric) = MonitorMetricId::parse(item)
            && !metrics.contains(&metric)
        {
            metrics.push(metric);
        }
    }
    if metrics.is_empty() {
        return DEFAULT_MONITOR_VISIBLE_METRICS.to_vec();
    }
    metrics
}

/// The metrics with `source` moved to `target`'s place, as the settings page's
/// drag-and-drop does; the order is unchanged when either id is absent from
/// `metrics` or they name the same metric.
pub fn reorder_monitor_metrics(
    metrics: &[MonitorMetricId],
    source: MonitorMetricId,
    target: MonitorMetricId,
) -> Vec<MonitorMetricId> {
    if let Some(from) = metrics.iter().position(|metric| *metric == source)
        && let Some(to) = metrics.iter().position(|metric| *metric == target)
    {
        return move_monitor_metric(metrics, from, to);
    }
    metrics.to_vec()
}

/// The metrics with the one at `from` moved to `to`, keeping every other
/// metric in its order; out-of-range indexes leave the list as it is.
pub fn move_monitor_metric(
    metrics: &[MonitorMetricId],
    from: usize,
    to: usize,
) -> Vec<MonitorMetricId> {
    if from >= metrics.len() || to >= metrics.len() || from == to {
        return metrics.to_vec();
    }
    let mut moved = metrics.to_vec();
    let metric = moved.remove(from);
    moved.insert(to, metric);
    moved
}

/// The metrics after the page turns one on or off; the last visible metric
/// stays on, because the monitor bar shows nothing with none selected.
pub fn toggle_monitor_metric(
    metrics: &[MonitorMetricId],
    metric: MonitorMetricId,
) -> Vec<MonitorMetricId> {
    let Some(index) = metrics.iter().position(|showing| *showing == metric) else {
        let mut enabled = metrics.to_vec();
        enabled.push(metric);
        return enabled;
    };
    if metrics.len() == 1 {
        return metrics.to_vec();
    }
    let mut remaining = metrics.to_vec();
    remaining.remove(index);
    remaining
}

#[cfg(test)]
mod tests {
    use super::{
        DEFAULT_MONITOR_VISIBLE_METRICS, MonitorMetricId, move_monitor_metric,
        normalize_monitor_visible_metrics, reorder_monitor_metrics, toggle_monitor_metric,
    };

    fn stored(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    fn metrics() -> Vec<MonitorMetricId> {
        vec![
            MonitorMetricId::Cpu,
            MonitorMetricId::Memory,
            MonitorMetricId::Network,
            MonitorMetricId::Disk,
        ]
    }

    #[test]
    fn keeps_known_metrics_in_their_order_once_each() {
        assert_eq!(
            normalize_monitor_visible_metrics(Some(&stored(&["uptime", "cpu", "bogus", "cpu"]))),
            vec![MonitorMetricId::Uptime, MonitorMetricId::Cpu]
        );
    }

    #[test]
    fn falls_back_to_the_defaults() {
        assert_eq!(
            normalize_monitor_visible_metrics(None),
            DEFAULT_MONITOR_VISIBLE_METRICS
        );
        assert_eq!(
            normalize_monitor_visible_metrics(Some(&stored(&["bogus"]))),
            DEFAULT_MONITOR_VISIBLE_METRICS
        );
    }

    #[test]
    fn a_dragged_metric_moves_forward_and_backward() {
        assert_eq!(
            reorder_monitor_metrics(&metrics(), MonitorMetricId::Cpu, MonitorMetricId::Network),
            vec![
                MonitorMetricId::Memory,
                MonitorMetricId::Network,
                MonitorMetricId::Cpu,
                MonitorMetricId::Disk,
            ]
        );
        assert_eq!(
            reorder_monitor_metrics(&metrics(), MonitorMetricId::Disk, MonitorMetricId::Memory),
            vec![
                MonitorMetricId::Cpu,
                MonitorMetricId::Disk,
                MonitorMetricId::Memory,
                MonitorMetricId::Network,
            ]
        );
    }

    #[test]
    fn a_drop_that_changes_nothing_keeps_the_order() {
        assert_eq!(
            reorder_monitor_metrics(&metrics(), MonitorMetricId::Memory, MonitorMetricId::Memory),
            metrics()
        );
        assert_eq!(
            reorder_monitor_metrics(
                &metrics(),
                MonitorMetricId::Memory,
                MonitorMetricId::Latency
            ),
            metrics()
        );
    }

    #[test]
    fn a_metric_moved_by_index_keeps_the_others_in_order() {
        assert_eq!(
            move_monitor_metric(&metrics(), 0, 1),
            vec![
                MonitorMetricId::Memory,
                MonitorMetricId::Cpu,
                MonitorMetricId::Network,
                MonitorMetricId::Disk,
            ]
        );
        assert_eq!(
            move_monitor_metric(&metrics(), 3, 0),
            vec![
                MonitorMetricId::Disk,
                MonitorMetricId::Cpu,
                MonitorMetricId::Memory,
                MonitorMetricId::Network,
            ]
        );
        assert_eq!(move_monitor_metric(&metrics(), 4, 0), metrics());
        assert_eq!(move_monitor_metric(&metrics(), 0, 4), metrics());
    }

    #[test]
    fn toggling_adds_a_metric_at_the_end() {
        assert_eq!(
            toggle_monitor_metric(&metrics(), MonitorMetricId::Uptime),
            vec![
                MonitorMetricId::Cpu,
                MonitorMetricId::Memory,
                MonitorMetricId::Network,
                MonitorMetricId::Disk,
                MonitorMetricId::Uptime,
            ]
        );
    }

    #[test]
    fn toggling_removes_a_metric_but_never_the_last_one() {
        assert_eq!(
            toggle_monitor_metric(&metrics(), MonitorMetricId::Memory),
            vec![
                MonitorMetricId::Cpu,
                MonitorMetricId::Network,
                MonitorMetricId::Disk,
            ]
        );
        assert_eq!(
            toggle_monitor_metric(&[MonitorMetricId::Cpu], MonitorMetricId::Cpu),
            vec![MonitorMetricId::Cpu]
        );
        assert_eq!(
            toggle_monitor_metric(&[], MonitorMetricId::Cpu),
            vec![MonitorMetricId::Cpu]
        );
    }
}
