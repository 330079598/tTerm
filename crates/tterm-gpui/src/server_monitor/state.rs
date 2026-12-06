//! The monitor's polling state machine and the asynchronous scheduler that
//! drives it.
//!
//! Every calculation is synchronous and testable without a window: a sample
//! is folded into [`MonitorState`], which keeps the smoothed history, the
//! counters the next sample is diffed against and whether the newest sample is
//! stale. The scheduler only decides when the next sample is due and where it
//! is delivered.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::Context;
use tterm_core::monitor::compute::{
    INITIAL_FOLLOWUP_MS, MONITOR_HISTORY_LIMIT, NetworkRate, calculate_cpu_core_percents,
    calculate_cpu_percent, calculate_network_rate, smooth_cpu, stale_after_ms,
};
use tterm_core::monitor::types::{CpuCoreTimes, CpuTimes, NetworkMetrics, ServerMetricsSnapshot};

use super::ServerMonitorView;

/// The shortest interval a monitor may poll at, in milliseconds.
pub const MIN_REFRESH_INTERVAL_MS: u64 = 1_000;
/// The longest interval a monitor may poll at, in milliseconds.
pub const MAX_REFRESH_INTERVAL_MS: u64 = 60_000;

/// The interval a configured number of seconds asks for, clamped to the range
/// the backend tolerates.
pub fn clamp_refresh_interval_ms(refresh_interval_secs: u16) -> u64 {
    (u64::from(refresh_interval_secs) * 1_000)
        .clamp(MIN_REFRESH_INTERVAL_MS, MAX_REFRESH_INTERVAL_MS)
}

/// What the bar shows about the newest sample.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MonitorStatus {
    /// The SSH session is not connected.
    Disconnected,
    /// No sample has arrived yet.
    Loading,
    /// The host answered; its snapshot says whether it is supported.
    Ready,
    /// The newest request failed with this message.
    Error(String),
}

/// Whether polling continues after a sample was folded in.
pub(super) enum SampleOutcome {
    /// Poll again after the delay the sample asks for.
    Continue(Duration),
    /// The host cannot be monitored, so polling stops.
    Unsupported,
}

/// One tab's newest sample, its history and the counters to diff against.
pub struct MonitorState {
    /// What the bar shows.
    pub(super) status: MonitorStatus,
    /// The newest supported or unsupported sample.
    pub(super) snapshot: Option<ServerMetricsSnapshot>,
    /// The CPU use between the last two readings, when the host reports it.
    pub(super) cpu_percent: Option<f64>,
    /// The network throughput between the last two readings.
    pub(super) network_rate: Option<NetworkRate>,
    /// Smoothed CPU totals for the bar's sparkline, oldest first.
    pub(super) cpu_history: Vec<f64>,
    /// Every core's use at each sampled point, oldest first.
    pub(super) cpu_core_history: Vec<Vec<(String, f64)>>,
    /// Network rates for the panel's chart, oldest first.
    pub(super) network_history: Vec<NetworkRate>,
    /// When the newest sample arrived.
    pub(super) last_sample_at: Option<Instant>,
    /// Whether the newest sample has not been refreshed within its window.
    pub(super) stale: bool,
    /// The current polling interval, in milliseconds.
    pub(super) interval_ms: u64,
    /// Whether the next sample only re-establishes the pause's baselines.
    pub(super) resuming: bool,
    /// Whether the newest sample came from a host the monitor cannot read.
    pub(super) unsupported: bool,
    /// The counters the next sample is diffed against.
    previous_cpu_times: Option<CpuTimes>,
    /// The per-core counters the next sample is diffed against.
    previous_cpu_core_times: Vec<CpuCoreTimes>,
    /// The interface counters and their capture time.
    previous_network: Option<(NetworkMetrics, Instant)>,
}

impl MonitorState {
    /// Builds an empty state that polls at `interval_ms`.
    pub fn new(interval_ms: u64) -> Self {
        Self {
            status: MonitorStatus::Loading,
            snapshot: None,
            cpu_percent: None,
            network_rate: None,
            cpu_history: Vec::new(),
            cpu_core_history: Vec::new(),
            network_history: Vec::new(),
            last_sample_at: None,
            stale: false,
            interval_ms: interval_ms.clamp(MIN_REFRESH_INTERVAL_MS, MAX_REFRESH_INTERVAL_MS),
            resuming: false,
            unsupported: false,
            previous_cpu_times: None,
            previous_cpu_core_times: Vec::new(),
            previous_network: None,
        }
    }

    /// Replaces the interval and reports whether it changed.
    pub(super) fn set_interval(&mut self, interval_ms: u64) -> bool {
        let interval_ms = interval_ms.clamp(MIN_REFRESH_INTERVAL_MS, MAX_REFRESH_INTERVAL_MS);
        if self.interval_ms == interval_ms {
            return false;
        }
        self.interval_ms = interval_ms;
        true
    }

    /// Forgets the sample, its history and every baseline, ready for a fresh
    /// session.
    pub(super) fn reset_session(&mut self) {
        self.status = MonitorStatus::Loading;
        self.snapshot = None;
        self.cpu_percent = None;
        self.network_rate = None;
        self.cpu_history.clear();
        self.cpu_core_history.clear();
        self.network_history.clear();
        self.last_sample_at = None;
        self.stale = false;
        self.resuming = false;
        self.unsupported = false;
        self.previous_cpu_times = None;
        self.previous_cpu_core_times.clear();
        self.previous_network = None;
    }

    /// Marks the session as closed, which is what the bar shows first.
    pub(super) fn mark_disconnected(&mut self) {
        self.status = MonitorStatus::Disconnected;
        self.stale = false;
        self.last_sample_at = None;
        self.resuming = false;
    }

    /// Records a failed sample while keeping the polling loop alive.
    pub(super) fn mark_error(&mut self, message: String) {
        self.status = MonitorStatus::Error(message);
        self.stale = false;
        self.last_sample_at = None;
    }

    /// Marks the next sample as the one that only re-establishes baselines
    /// after a pause, so no average spans the pause.
    pub(super) fn mark_resuming(&mut self) {
        self.resuming = self.previous_cpu_times.is_some();
    }

    /// Folds one sample in and says when the next one is due.
    pub(super) fn apply_sample(
        &mut self,
        snapshot: ServerMetricsSnapshot,
        captured_at: Instant,
    ) -> SampleOutcome {
        self.status = MonitorStatus::Ready;
        self.stale = false;
        self.last_sample_at = Some(captured_at);
        if std::mem::take(&mut self.resuming) {
            self.capture_baselines(&snapshot, captured_at);
            return SampleOutcome::Continue(quick_follow_up(self.interval_ms));
        }

        let had_cpu_baseline = self.previous_cpu_times.is_some();
        let cpu_percent = snapshot.cpu_percent.or_else(|| {
            match (&self.previous_cpu_times, snapshot.cpu_times.as_ref()) {
                (Some(previous), Some(next)) => calculate_cpu_percent(previous, next),
                _ => None,
            }
        });
        let core_percents =
            calculate_cpu_core_percents(&self.previous_cpu_core_times, &snapshot.cpu_core_times);
        let network_rate = match (&self.previous_network, snapshot.network.as_ref()) {
            (Some((previous, previous_at)), Some(next)) => calculate_network_rate(
                previous,
                next,
                captured_at
                    .saturating_duration_since(*previous_at)
                    .as_secs_f64(),
            ),
            _ => None,
        };
        if let Some(percent) = cpu_percent {
            let smoothed = smooth_cpu(self.cpu_history.last().copied(), percent);
            push_history(&mut self.cpu_history, smoothed);
        }
        if !core_percents.is_empty() {
            push_history(&mut self.cpu_core_history, core_percents);
        }
        if let Some(rate) = network_rate {
            push_history(&mut self.network_history, rate);
        }

        let supported = snapshot.supported;
        let needs_quick_follow_up = supported && !had_cpu_baseline && snapshot.cpu_times.is_some();
        self.unsupported = !supported;
        self.capture_baselines(&snapshot, captured_at);
        self.cpu_percent = cpu_percent;
        self.network_rate = network_rate;
        self.snapshot = Some(snapshot);

        if !supported {
            return SampleOutcome::Unsupported;
        }
        if needs_quick_follow_up {
            return SampleOutcome::Continue(quick_follow_up(self.interval_ms));
        }
        SampleOutcome::Continue(Duration::from_millis(self.interval_ms))
    }

    /// Marks the sample captured at `sampled_at` stale while it is still the
    /// newest one; returns whether the bar needs a repaint.
    pub(super) fn note_stale(&mut self, sampled_at: Instant) -> bool {
        if self.status != MonitorStatus::Ready
            || self.last_sample_at != Some(sampled_at)
            || self.stale
        {
            return false;
        }
        self.stale = true;
        true
    }

    /// Stores the counters the next sample is diffed against.
    fn capture_baselines(&mut self, snapshot: &ServerMetricsSnapshot, captured_at: Instant) {
        self.previous_cpu_times = snapshot.cpu_times.clone();
        self.previous_cpu_core_times = snapshot.cpu_core_times.clone();
        self.previous_network = snapshot
            .network
            .clone()
            .map(|network| (network, captured_at));
    }
}

impl ServerMonitorView {
    /// Whether every condition for polling holds.
    pub(super) fn polling_wanted(&self) -> bool {
        self.visible && self.active && self.connected
    }

    /// Starts the polling loop, replacing any earlier one.
    pub(super) fn start_polling(&mut self, cx: &mut Context<Self>) {
        if !self.polling_wanted() {
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.polling = true;
        self.session_open = true;
        let backend = Arc::clone(&self.backend);
        self.poll_task = Some(cx.spawn(async move |this, cx| {
            loop {
                let Ok(target) = this.update(cx, |this, _| this.target.clone()) else {
                    break;
                };
                let result = backend.get_snapshot(target).await;
                let captured_at = Instant::now();
                let outcome = this.update(cx, |this, cx| {
                    this.finish_poll(generation, result, captured_at, cx)
                });
                let Ok(Some(delay)) = outcome else {
                    break;
                };
                cx.background_executor().timer(delay).await;
                let keep = this
                    .update(cx, |this, _| {
                        this.polling && this.generation == generation && this.polling_wanted()
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        }));
    }

    /// Cancels the polling loop and the stale watchdog, and invalidates any
    /// answer still in flight.
    pub(super) fn cancel_polling(&mut self) {
        self.polling = false;
        self.generation = self.generation.wrapping_add(1);
        self.poll_task.take();
        self.stale_task.take();
    }

    /// Asks the backend to drop the pooled session, once per opened session.
    pub(super) fn release_session(&mut self, cx: &mut Context<Self>) {
        if !self.session_open {
            return;
        }
        self.session_open = false;
        let backend = Arc::clone(&self.backend);
        let tab_id = self.target.tab_id.clone();
        let session_nonce = self.target.session_nonce;
        cx.spawn(async move |_this, _cx| {
            let _ = backend.release_session(tab_id, session_nonce).await;
        })
        .detach();
    }

    /// Folds one poll's answer into the state and returns the delay before
    /// the next one, or `None` when polling stops.
    fn finish_poll(
        &mut self,
        generation: u64,
        result: Result<ServerMetricsSnapshot, String>,
        captured_at: Instant,
        cx: &mut Context<Self>,
    ) -> Option<Duration> {
        if generation != self.generation || !self.polling || !self.polling_wanted() {
            return None;
        }
        match result {
            Err(message) => {
                self.state.mark_error(message);
                self.stale_task.take();
                cx.notify();
                Some(Duration::from_millis(self.state.interval_ms))
            }
            Ok(snapshot) => match self.state.apply_sample(snapshot, captured_at) {
                SampleOutcome::Unsupported => {
                    self.polling = false;
                    self.panel_expanded = false;
                    self.stale_task.take();
                    cx.notify();
                    None
                }
                SampleOutcome::Continue(delay) => {
                    self.arm_stale_watchdog(captured_at, cx);
                    cx.notify();
                    Some(delay)
                }
            },
        }
    }

    /// Re-arms the timer that marks the newest sample stale when no newer one
    /// replaces it in time.
    pub(super) fn arm_stale_watchdog(&mut self, sampled_at: Instant, cx: &mut Context<Self>) {
        self.stale_task.take();
        let delay = Duration::from_millis(stale_after_ms(self.state.interval_ms));
        self.stale_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |this, cx| {
                if this.state.note_stale(sampled_at) {
                    cx.notify();
                }
            });
        }));
    }
}

/// The delay before the second sample a fresh session collects.
fn quick_follow_up(interval_ms: u64) -> Duration {
    Duration::from_millis(INITIAL_FOLLOWUP_MS.min(interval_ms))
}

/// Appends one value, dropping the oldest once the history is full.
fn push_history<T>(history: &mut Vec<T>, value: T) {
    if history.len() >= MONITOR_HISTORY_LIMIT {
        history.remove(0);
    }
    history.push(value);
}
