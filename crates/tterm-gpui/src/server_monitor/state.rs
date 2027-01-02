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
use tterm_core::monitor::types::ServerMetricsSnapshot;

use super::ServerMonitorView;
use super::panel::MonitorTab;
use std::collections::VecDeque;
use tterm_core::monitor::diagnostics::{Details, IoRate, Rank, cpu_parts, io_rate};

/// Display preferences for the CPU detail chart's multi-core overlay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CpuChartState {
    /// Whether the busiest per-core curves are overlaid on the CPU trend chart.
    pub show_cores: bool,
    /// A specific core id pinned by clicking its card or legend entry.
    pub selected_core: Option<String>,
}

impl Default for CpuChartState {
    fn default() -> Self {
        Self {
            show_cores: true,
            selected_core: None,
        }
    }
}

/// Raw readings use a separate timeline so smoothing never hides a spike.
#[derive(Clone, Copy, Debug)]
pub(super) struct Reading {
    pub at: Instant,
    pub time: chrono::DateTime<chrono::Local>,
    pub cpu: Option<f64>,
    pub memory: Option<f64>,
    pub network: Option<NetworkRate>,
    pub disk: Option<IoRate>,
    pub latency: Option<u64>,
    pub gap: bool,
}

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
    pub(super) paused: bool,
    pub(super) in_flight: bool,
    pub(super) manual: bool,
    pub(super) manual_followup: bool,
    pub(super) needs_follow_up: bool,
    pub(super) cost_ms: u128,
    pub(super) interface: Option<String>,
    failures: u32,
    pub(super) timeline: VecDeque<Reading>,
    pub(super) cores: tterm_core::monitor::history::CoreHistory,
    pub(super) current_cores: std::rc::Rc<Vec<(String, f64)>>,
    pub(super) cpu_chart: CpuChartState,
    pub(super) parts: Option<[f64; 4]>,
    pub(super) io: Option<IoRate>,
    ranked_at: Option<Instant>,
    pub(super) gap: bool,
    ranked_live: bool,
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
    pub(super) core_series: std::rc::Rc<Vec<Vec<f64>>>,
    /// Network rates for the panel's chart, oldest first.
    pub(super) network_history: Vec<NetworkRate>,
    /// When the newest sample arrived.
    pub(super) last_sample_at: Option<Instant>,
    /// Whether the newest sample has not been refreshed within its window.
    pub(super) stale: bool,
    /// The current polling interval, in milliseconds.
    pub(super) interval_ms: u64,
    /// Whether the newest sample came from a host the monitor cannot read.
    pub(super) unsupported: bool,
}

impl MonitorState {
    /// Builds an empty state that polls at `interval_ms`.
    pub fn new(interval_ms: u64) -> Self {
        Self {
            paused: false,
            in_flight: false,
            manual: false,
            manual_followup: false,
            needs_follow_up: false,
            cost_ms: 0,
            interface: None,
            failures: 0,
            timeline: VecDeque::new(),
            cores: Default::default(),
            current_cores: Default::default(),
            cpu_chart: CpuChartState::default(),
            parts: None,
            io: None,
            ranked_at: None,
            gap: false,
            ranked_live: false,
            status: MonitorStatus::Loading,
            snapshot: None,
            cpu_percent: None,
            network_rate: None,
            cpu_history: Vec::new(),
            core_series: Default::default(),
            network_history: Vec::new(),
            last_sample_at: None,
            stale: false,
            interval_ms: interval_ms.clamp(MIN_REFRESH_INTERVAL_MS, MAX_REFRESH_INTERVAL_MS),
            unsupported: false,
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
        self.paused = false;
        self.manual = false;
        self.manual_followup = false;
        self.needs_follow_up = false;
        self.failures = 0;
        self.cost_ms = 0;
        self.interface = None;
        self.timeline.clear();
        self.cores = Default::default();
        self.current_cores = Default::default();
        self.cpu_chart.selected_core = None;
        self.gap = false;
        self.parts = None;
        self.io = None;
        self.ranked_at = None;
        self.ranked_live = false;
        self.cpu_history.clear();
        self.core_series = Default::default();
        self.network_history.clear();
        self.last_sample_at = None;
        self.stale = false;
        self.unsupported = false;
    }

    /// Marks the session as closed, which is what the bar shows first.
    pub(super) fn mark_disconnected(&mut self) {
        self.status = MonitorStatus::Disconnected;
        self.stale = false;
        self.last_sample_at = None;
    }

    /// Records a failed sample while keeping the polling loop alive.
    pub(super) fn mark_error(&mut self, message: String) {
        self.gap = true;
        self.status = MonitorStatus::Error(message);
        self.stale = false;
        self.last_sample_at = None;
    }

    /// Start a new series so no rate spans the pause.
    pub(super) fn mark_resuming(&mut self) {
        self.gap = true;
    }

    /// Folds one sample in and says when the next one is due.
    pub(super) fn apply_sample(
        &mut self,
        mut snapshot: ServerMetricsSnapshot,
        captured_at: Instant,
    ) -> SampleOutcome {
        self.failures = 0;
        if let Some(name) = &self.interface
            && !snapshot.diagnostics.interfaces.is_empty()
        {
            if let Some(nic) = snapshot
                .diagnostics
                .interfaces
                .iter()
                .find(|n| &n.interface == name)
            {
                snapshot.network = Some(nic.clone());
            } else {
                self.interface = None;
            }
        }
        if let Some(old) = self.snapshot.as_ref().and_then(|s| s.network.as_ref())
            && snapshot
                .network
                .as_ref()
                .is_some_and(|n| n.interface != old.interface)
        {
            // Never join lines or counters belonging to different devices.
            self.network_history.clear();
            for reading in &mut self.timeline {
                reading.network = None;
            }
        }
        self.status = MonitorStatus::Ready;
        self.stale = false;
        let previous_at = self.last_sample_at.replace(captured_at);
        let elapsed = previous_at.map(|at| captured_at.saturating_duration_since(at));
        self.gap |=
            elapsed.is_some_and(|d| d.as_millis() > u128::from(stale_after_ms(self.interval_ms)));
        // Publish gauges immediately on resume, but only diff consecutive readings.
        // The snapshot itself owns the baseline, including every core and disk.
        let previous = self.snapshot.as_ref().filter(|_| !self.gap);
        let cpu = previous.and_then(|s| s.cpu_times.as_ref());
        let cpu_pair = cpu.zip(snapshot.cpu_times.as_ref());
        let had_cpu_baseline = cpu.is_some();
        let cpu_percent = snapshot
            .cpu_percent
            .or_else(|| cpu_pair.and_then(|(before, after)| calculate_cpu_percent(before, after)));
        let core_percents = previous.map_or_else(Vec::new, |old| {
            calculate_cpu_core_percents(&old.cpu_core_times, &snapshot.cpu_core_times)
        });
        let previous_nic = previous.and_then(|old| {
            let target = snapshot.network.as_ref()?.interface.as_str();
            old.network
                .as_ref()
                .filter(|n| n.interface == target)
                .or_else(|| {
                    old.diagnostics
                        .interfaces
                        .iter()
                        .find(|n| n.interface == target)
                })
        });
        let switched_without_baseline = previous
            .and_then(|old| old.network.as_ref())
            .zip(snapshot.network.as_ref())
            .is_some_and(|(old, new)| old.interface != new.interface)
            && previous_nic.is_none();
        let network_rate = previous_nic
            .zip(snapshot.network.as_ref())
            .zip(elapsed)
            .and_then(|((before, after), dt)| {
                calculate_network_rate(before, after, dt.as_secs_f64())
            });
        self.parts = cpu_pair.and_then(|(a, b)| cpu_parts(a, b));
        let had_io_baseline = previous.is_some_and(|old| !old.diagnostics.devices.is_empty());
        self.io = elapsed.zip(previous).and_then(|(dt, old)| {
            io_rate(
                &old.diagnostics.devices,
                &snapshot.diagnostics.devices,
                dt.as_secs_f64(),
            )
        });
        let needs_io_follow_up =
            !had_io_baseline && !snapshot.diagnostics.devices.is_empty() && self.io.is_none();
        if self.gap {
            self.ranked_at = None;
        }
        if snapshot.diagnostics.rank.is_some() {
            self.ranked_at = Some(captured_at);
        } else if (self.manual_followup || self.recent_rank(captured_at))
            && let Some(old) = self.snapshot.as_mut()
        {
            snapshot.diagnostics.rank = old.diagnostics.rank;
            snapshot.diagnostics.live = old.diagnostics.live;
            snapshot.diagnostics.processes = std::mem::take(&mut old.diagnostics.processes);
        }
        while self.timeline.len() >= 3601
            || self.timeline.front().is_some_and(|r| {
                captured_at.saturating_duration_since(r.at) > Duration::from_secs(3600)
            })
        {
            self.timeline.pop_front();
        }
        self.timeline.push_back(Reading {
            at: captured_at,
            time: chrono::Local::now(),
            cpu: cpu_percent,
            memory: snapshot.memory.as_ref().map(|m| m.used_percent),
            network: network_rate,
            disk: self.io,
            latency: snapshot.network_latency_ms,
            gap: std::mem::take(&mut self.gap),
        });
        self.cores
            .record(captured_at, &core_percents, self.timeline.len());
        if let Some(percent) = cpu_percent {
            let smoothed = smooth_cpu(self.cpu_history.last().copied(), percent);
            push_history(&mut self.cpu_history, smoothed);
        }
        self.current_cores = std::rc::Rc::new(core_percents);
        self.core_series = std::rc::Rc::new(super::charts::top_core_series(
            &self.cores,
            self.cpu_history.len(),
        ));
        if let Some(rate) = network_rate {
            push_history(&mut self.network_history, rate);
        }

        let supported = snapshot.supported;
        let needs_quick_follow_up = supported
            && ((!had_cpu_baseline && snapshot.cpu_times.is_some())
                || needs_io_follow_up
                || switched_without_baseline);
        self.needs_follow_up = needs_quick_follow_up;
        self.unsupported = !supported;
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

    fn recent_rank(&self, now: Instant) -> bool {
        self.ranked_at
            .is_some_and(|at| now.saturating_duration_since(at) < Duration::from_secs(3))
    }
}

impl ServerMonitorView {
    /// Re-evaluate demand at dispatch so rapid tab changes share one request.
    pub(super) fn details(&self) -> Details {
        if !self.polling_wanted() || !self.can_expand() {
            return Details::default();
        }
        if !self.panel_expanded {
            return Details {
                counters_only: self.state.manual_followup,
                interfaces: self.state.interface.is_some(),
                ..Default::default()
            };
        }
        if !self
            .state
            .snapshot
            .as_ref()
            .is_some_and(|s| s.kernel.as_deref().is_some_and(|k| k.starts_with("Linux")))
        {
            return Details::default();
        }
        let rank = match self.active_tab {
            MonitorTab::Overview => Some(Rank::Cpu),
            MonitorTab::Processes => Some(self.rank),
            _ => None,
        };
        let cached = !self.state.gap
            && self.state.recent_rank(Instant::now())
            && self.state.snapshot.as_ref().is_some_and(|s| {
                s.diagnostics.rank == rank
                    && (self.active_tab != MonitorTab::Processes || self.state.ranked_live)
            });
        Details {
            interfaces: (self.active_tab == MonitorTab::Network
                && self.network_mode == super::NetworkMode::Traffic)
                || self.state.interface.is_some(),
            inode: self.active_tab == MonitorTab::Disk,
            live: self.active_tab == MonitorTab::Processes,
            ports: self.active_tab == MonitorTab::Network
                && self.network_mode == super::NetworkMode::Listeners,
            counters_only: self.state.manual_followup,
            refresh: self.state.manual && !self.state.manual_followup,
            io: matches!(self.active_tab, MonitorTab::Overview | MonitorTab::Disk),
            rank: rank.filter(|_| !self.state.manual_followup && (self.state.manual || !cached)),
        }
    }

    /// Whether every condition for polling holds.
    pub(super) fn polling_wanted(&self) -> bool {
        self.visible && self.active && self.connected
    }

    /// Starts the polling loop, replacing any earlier one.
    pub(super) fn start_polling(&mut self, cx: &mut Context<Self>) {
        self.sync_recording(cx);
        if !self.polling_wanted() || (self.state.paused && !self.state.manual) {
            return;
        }
        self.schedule_poll(Duration::ZERO, cx);
    }

    /// Coalesce clicks and never interrupt a sample to fetch a different page.
    pub(super) fn request_details(&mut self, cx: &mut Context<Self>) {
        if self.polling
            && !self.state.in_flight
            && !self.state.paused
            && self.state.failures == 0
            && self.panel_expanded
            && self.active_tab != MonitorTab::Archive
            && self.details() != Details::default()
        {
            self.schedule_poll(Duration::from_millis(300), cx);
        }
    }

    fn schedule_poll(&mut self, delay: Duration, cx: &mut Context<Self>) {
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.polling = true;
        self.session_open = true;
        let backend = Arc::clone(&self.backend);
        self.poll_task = Some(cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            loop {
                let Ok(Some((request, sent))) = this.update(cx, |this, _| {
                    if !this.polling || this.generation != generation || !this.polling_wanted() {
                        return None;
                    }
                    this.state.in_flight = true;
                    let details = this.details();
                    Some((backend.get_snapshot(&this.target, details), details))
                }) else {
                    break;
                };
                let started = Instant::now();
                let result = request.await;
                let captured_at = Instant::now();
                let outcome = this.update(cx, |this, cx| {
                    if generation != this.generation {
                        return None;
                    }
                    this.state.in_flight = false;
                    let manual = std::mem::take(&mut this.state.manual);
                    if this.state.paused && !manual {
                        this.polling = false;
                        cx.notify();
                        return None;
                    }
                    this.state.cost_ms = captured_at.duration_since(started).as_millis();
                    if sent.rank.is_some() && result.is_ok() {
                        this.state.ranked_live = sent.live;
                    }
                    let delay = this.finish_poll(generation, result, captured_at, cx);
                    let was_followup = std::mem::take(&mut this.state.manual_followup);
                    let wanted = this.details();
                    let missing = (wanted.ports && !sent.ports)
                        || (wanted.inode && !sent.inode)
                        || (wanted.io && !sent.io)
                        || (wanted.interfaces && !sent.interfaces)
                        || (wanted.rank.is_some()
                            && (wanted.rank != sent.rank || (wanted.live && !sent.live)));
                    if this.state.paused {
                        // A manual refresh after a pause only establishes counter baselines
                        // on its first sample, so allow one quick follow-up to populate rates.
                        if manual
                            && !was_followup
                            && this.state.failures == 0
                            && this.state.needs_follow_up
                        {
                            this.state.manual = true;
                            this.state.manual_followup = true;
                            delay
                        } else {
                            this.polling = false;
                            this.stale_task.take();
                            None
                        }
                    } else if missing && this.state.failures == 0 {
                        delay.map(|d| d.min(Duration::from_millis(300)))
                    } else {
                        delay
                    }
                });
                let Ok(Some(delay)) = outcome else {
                    break;
                };
                cx.background_executor().timer(delay).await;
            }
        }));
    }

    /// Cancels the polling loop and the stale watchdog, and invalidates any
    /// answer still in flight.
    pub(super) fn cancel_polling(&mut self) {
        self.archive.sampling = Default::default();
        self.polling = false;
        self.generation = self.generation.wrapping_add(1);
        self.state.in_flight = false;
        self.state.manual = false;
        self.state.manual_followup = false;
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
        // The visible NIC is per-tab. Persist the host's default interface so
        // simultaneous panes do not combine unrelated network counters.
        let primary = result
            .as_ref()
            .ok()
            .and_then(|s| self.state.primary_rate(s, captured_at));
        match result {
            Err(message) => {
                self.state.failures = self.state.failures.saturating_add(1);
                if self.state.snapshot.is_some() && self.state.status == MonitorStatus::Ready {
                    self.state.stale = true;
                    self.state.gap = true;
                } else {
                    self.state.mark_error(message);
                }
                self.stale_task.take();
                cx.notify();
                Some(retry_delay(self.state.interval_ms, self.state.failures))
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
                    self.archive_reading(primary, cx);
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

pub(super) fn retry_delay(interval: u64, failures: u32) -> Duration {
    Duration::from_millis((interval << failures.saturating_sub(1).min(6)).min(60_000))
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
