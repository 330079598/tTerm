//! The server monitor's state-machine and headless-window tests.
//!
//! The state tests fold synthetic samples in directly, which keeps CPU and
//! network rates deterministic. The window tests drive the real entity, a
//! mock backend and a real GPUI window, so the bar, the panel and the polling
//! lifecycle are exercised together.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    App, AppContext as _, Bounds, Entity, ScrollDelta, ScrollEvent, TestAppContext,
    VisualTestContext, point, px, size,
};
use tterm_core::config::monitor_metrics::MonitorMetricId;
use tterm_core::events::ssh::LinuxDistributionInfo;
use tterm_core::i18n::language::Language;
use tterm_core::monitor::archive::recording::Mode;
use tterm_core::monitor::compute::{
    INITIAL_FOLLOWUP_MS, MONITOR_HISTORY_LIMIT, NetworkRate, percent_severity, stale_after_ms,
};
use tterm_core::monitor::types::{
    CpuCoreTimes, CpuTimes, DiskMetrics, LoadAverageMetrics, MemoryMetrics, NetworkMetrics,
    ServerMetricsSnapshot,
};
use tterm_core::workspace::tab::{ConnectionType, TabConnection, TerminalShellType};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::palette::DARK;

use super::bar::{
    BAR_ERROR_ID, BAR_ID, BAR_IP_ID, BAR_RETRY_ID, BAR_STALE_ID, BAR_TOGGLE_ID, BAR_UNSUPPORTED_ID,
    metric_id, stale_badge_label,
};
use super::charts;
use super::panel::{
    MAX_PANEL_HEIGHT, MIN_PANEL_HEIGHT, MonitorTab, PANEL_BODY_ID, PANEL_COLLAPSE_ID, PANEL_CPU_ID,
    PANEL_DISK_ID, PANEL_DISK_LIST_ID, PANEL_HEADER_ID, PANEL_ID, PANEL_MEMORY_ID,
    PANEL_NETWORK_ID, PANEL_OVERVIEW_ID, format_total,
};
use super::state::{MonitorState, MonitorStatus, SampleOutcome, clamp_refresh_interval_ms};
use super::{
    CopyIpHook, MonitorBackend, MonitorReleaseFuture, MonitorSnapshotFuture, ServerMonitorConfig,
    ServerMonitorInit, ServerMonitorTarget, ServerMonitorView,
};
use crate::locale::{Locale, LocaleGlobal};

/// A backend that answers from a queue and records what it was asked.
struct MockMonitor {
    results: Mutex<VecDeque<Result<ServerMetricsSnapshot, String>>>,
    requests: AtomicUsize,
    request_nonces: Mutex<Vec<u64>>,
    details: Mutex<Vec<super::Details>>,
    releases: Mutex<Vec<(String, u64)>>,
}

impl MockMonitor {
    fn new(results: Vec<Result<ServerMetricsSnapshot, String>>) -> Arc<Self> {
        Arc::new(Self {
            results: Mutex::new(results.into()),
            requests: AtomicUsize::new(0),
            request_nonces: Mutex::new(Vec::new()),
            details: Mutex::default(),
            releases: Mutex::new(Vec::new()),
        })
    }

    fn requests(&self) -> usize {
        self.requests.load(Ordering::SeqCst)
    }

    fn nonces(&self) -> Vec<u64> {
        self.request_nonces.lock().expect("request log").clone()
    }

    fn releases(&self) -> Vec<(String, u64)> {
        self.releases.lock().expect("release log").clone()
    }
}

impl MonitorBackend for MockMonitor {
    fn get_snapshot(
        &self,
        target: &ServerMonitorTarget,
        details: tterm_core::monitor::diagnostics::Details,
    ) -> MonitorSnapshotFuture {
        self.requests.fetch_add(1, Ordering::SeqCst);
        self.details.lock().unwrap().push(details);
        self.request_nonces
            .lock()
            .expect("request log")
            .push(target.session_nonce);
        let result = {
            let mut results = self.results.lock().expect("result queue");
            if results.len() > 1 {
                results
                    .pop_front()
                    .expect("a queued result while more than one remains")
            } else {
                results
                    .front()
                    .cloned()
                    .unwrap_or_else(|| Err("the mock has no answer".to_owned()))
            }
        };
        Box::pin(async move { result })
    }

    fn release_session(&self, tab_id: String, session_nonce: u64) -> MonitorReleaseFuture {
        self.releases
            .lock()
            .expect("release log")
            .push((tab_id, session_nonce));
        Box::pin(async { Ok(()) })
    }
}

fn cpu_times(user: u64, idle: u64) -> CpuTimes {
    CpuTimes {
        user,
        nice: 0,
        system: 0,
        idle,
        iowait: 0,
        irq: 0,
        softirq: 0,
        steal: 0,
        guest: 0,
        guest_nice: 0,
    }
}

fn core_times(id: &str, user: u64, idle: u64) -> CpuCoreTimes {
    CpuCoreTimes {
        id: id.to_owned(),
        times: cpu_times(user, idle),
    }
}

fn network(received: u64, transmitted: u64) -> NetworkMetrics {
    NetworkMetrics {
        interface: "eth0".to_owned(),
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
        filesystem_type: "xfs".to_owned(),
        mount: mount.to_owned(),
        total_kib: 100 * 1024 * 1024,
        used_kib: 40 * 1024 * 1024,
        available_kib: 60 * 1024 * 1024,
        used_percent,
    }
}

fn distro() -> LinuxDistributionInfo {
    LinuxDistributionInfo {
        id: "ubuntu".to_owned(),
        id_like: vec!["debian".to_owned()],
        name: "Ubuntu".to_owned(),
        pretty_name: "Ubuntu 24.04 LTS".to_owned(),
        version_id: Some("24.04".to_owned()),
    }
}

fn supported_snapshot(cpu: CpuTimes, network_metrics: NetworkMetrics) -> ServerMetricsSnapshot {
    let cores = vec![core_times("cpu0", cpu.user, cpu.idle)];
    ServerMetricsSnapshot {
        supported: true,
        distribution: Some(distro()),
        kernel: Some("Linux 6.8.0 x86_64".to_owned()),
        cpu_times: Some(cpu),
        cpu_percent: None,
        cpu_core_times: cores,
        memory: Some(MemoryMetrics::new(
            8 * 1024 * 1024,
            6 * 1024 * 1024,
            2 * 1024 * 1024,
            1024 * 1024,
        )),
        primary_ip: Some("203.0.113.10".to_owned()),
        disk: Some(disk("/", 47.0)),
        disks: vec![disk("/", 47.0), disk("/data", 82.0)],
        network: Some(network_metrics),
        load_average: Some(LoadAverageMetrics {
            one: 0.42,
            five: 0.38,
            fifteen: 0.31,
        }),
        uptime_secs: Some(90_061),
        network_latency_ms: Some(42),
        diagnostics: Default::default(),
    }
}

fn first_linux_snapshot() -> ServerMetricsSnapshot {
    supported_snapshot(cpu_times(100, 100), network(1_000, 2_000))
}

fn second_linux_snapshot() -> ServerMetricsSnapshot {
    supported_snapshot(cpu_times(150, 150), network(5_000, 4_000))
}

fn third_linux_snapshot() -> ServerMetricsSnapshot {
    supported_snapshot(cpu_times(200, 200), network(9_000, 6_000))
}

fn fourth_linux_snapshot() -> ServerMetricsSnapshot {
    supported_snapshot(cpu_times(260, 260), network(12_000, 8_000))
}

fn mac_snapshot() -> ServerMetricsSnapshot {
    ServerMetricsSnapshot {
        supported: true,
        distribution: None,
        kernel: Some("Darwin 23.4.0 arm64".to_owned()),
        cpu_times: None,
        cpu_percent: Some(37.0),
        cpu_core_times: Vec::new(),
        memory: Some(MemoryMetrics::new(8 * 1024 * 1024, 6 * 1024 * 1024, 0, 0)),
        primary_ip: Some("192.0.2.5".to_owned()),
        disk: Some(disk("/", 47.0)),
        disks: vec![disk("/", 47.0)],
        network: Some(network(1_000, 2_000)),
        load_average: Some(LoadAverageMetrics {
            one: 1.5,
            five: 1.2,
            fifteen: 0.9,
        }),
        uptime_secs: Some(3_600),
        network_latency_ms: Some(12),
        diagnostics: Default::default(),
    }
}

fn unsupported_snapshot() -> ServerMetricsSnapshot {
    ServerMetricsSnapshot {
        supported: false,
        kernel: Some("Darwin 23.4.0 arm64".to_owned()),
        ..ServerMetricsSnapshot::default()
    }
}

fn target(nonce: u64) -> ServerMonitorTarget {
    let mut connection = TabConnection::default();
    connection.set_connection_type(Some(ConnectionType::Ssh));
    connection.set_host(Some("db.example".to_owned()));
    connection.set_username(Some("root".to_owned()));
    connection.set_port(Some(22));
    ServerMonitorTarget {
        tab_id: "tab-1".to_owned(),
        session_nonce: nonce,
        connection,
    }
}

fn reconnected_target(nonce: u64) -> ServerMonitorTarget {
    let mut target = target(nonce);
    target.connection.set_host(Some("db2.example".to_owned()));
    target
}

fn config(visible_metrics: &[&str]) -> ServerMonitorConfig {
    ServerMonitorConfig {
        refresh_interval_secs: 5,
        visible_metrics: visible_metrics
            .iter()
            .map(|metric| (*metric).to_owned())
            .collect(),
    }
}

struct Harness<'a> {
    _root: Entity<gpui_kit::base::Root>,
    view: Entity<ServerMonitorView>,
    visual: &'a mut VisualTestContext,
    backend: Arc<MockMonitor>,
}

impl<'a> Harness<'a> {
    fn new(cx: &'a mut TestAppContext, init: ServerMonitorInit, backend: Arc<MockMonitor>) -> Self {
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            let locale = cx.new(|_| Locale::new(Language::En));
            LocaleGlobal::set(cx, locale);
        });
        cx.executor().allow_parking();
        let mut built = None;
        let (root, visual) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| ServerMonitorView::new(init, cx));
            built = Some(view.clone());
            gpui_kit::base::Root::new(view, window, cx)
        });
        Self {
            _root: root,
            view: built.expect("the monitor is built with the window"),
            visual,
            backend,
        }
    }

    fn pump(&mut self) {
        self.visual.run_until_parked();
        self.render();
    }

    fn advance(&mut self, duration: Duration) {
        self.visual.executor().advance_clock(duration);
        self.pump();
    }

    fn render(&mut self) {
        self.visual.update(|window, cx| window.render_frame(cx));
    }

    fn bounds(&mut self, id: &str) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
        let selector: &'static str = Box::leak(id.to_owned().into_boxed_str());
        self.render();
        self.visual.debug_bounds(selector)
    }

    fn shown(&mut self, id: &str) -> bool {
        self.bounds(id).is_some()
    }

    fn click(&mut self, id: &str) -> bool {
        let Some(bounds) = self.bounds(id) else {
            return false;
        };
        let center = bounds.center();
        self.visual
            .simulate_mouse_down(center, gpui_kit::MouseButton::Left, Default::default());
        self.visual
            .simulate_mouse_up(center, gpui_kit::MouseButton::Left, Default::default());
        self.pump();
        true
    }

    fn update<R>(
        &mut self,
        f: impl FnOnce(&mut ServerMonitorView, &mut gpui_kit::Context<ServerMonitorView>) -> R,
    ) -> R {
        let view = self.view.clone();
        self.visual.update(|_, cx| view.update(cx, f))
    }

    fn read<R>(&mut self, f: impl FnOnce(&ServerMonitorView) -> R) -> R {
        self.view.read_with(self.visual, |view, _| f(view))
    }

    fn status(&mut self) -> MonitorStatus {
        self.read(|view| view.status().clone())
    }
}

fn view_init(
    backend: Arc<MockMonitor>,
    config: ServerMonitorConfig,
    visible: bool,
    active: bool,
    connected: bool,
    on_copy_ip: Option<CopyIpHook>,
) -> ServerMonitorInit {
    let mut init = ServerMonitorInit::new(
        target(7),
        config,
        DARK,
        Arc::clone(&backend) as Arc<dyn MonitorBackend>,
    );
    init.visible = visible;
    init.active = active;
    init.connected = connected;
    init.on_copy_ip = on_copy_ip;
    init
}

#[test]
fn refresh_intervals_are_clamped_to_the_supported_range() {
    assert_eq!(clamp_refresh_interval_ms(0), 1_000);
    assert_eq!(clamp_refresh_interval_ms(1), 1_000);
    assert_eq!(clamp_refresh_interval_ms(5), 5_000);
    assert_eq!(clamp_refresh_interval_ms(60), 60_000);
    assert_eq!(clamp_refresh_interval_ms(600), 60_000);
}

#[test]
fn the_first_linux_sample_only_sets_baselines_and_asks_for_a_quick_follow_up() {
    let mut state = MonitorState::new(5_000);
    let first_at = Instant::now();
    let first = state.apply_sample(first_linux_snapshot(), first_at);
    assert!(matches!(
        first,
        SampleOutcome::Continue(delay) if delay == Duration::from_millis(INITIAL_FOLLOWUP_MS)
    ));
    assert_eq!(state.status, MonitorStatus::Ready);
    assert_eq!(state.cpu_percent, None);
    assert!(state.cpu_history.is_empty());
    assert!(state.network_history.is_empty());

    let second_at = first_at + Duration::from_secs(2);
    let second = state.apply_sample(second_linux_snapshot(), second_at);
    assert!(matches!(
        second,
        SampleOutcome::Continue(delay) if delay == Duration::from_millis(5_000)
    ));
    assert_eq!(state.cpu_percent, Some(50.0));
    assert_eq!(state.cpu_history, vec![50.0]);
    assert_eq!(
        state.network_rate,
        Some(NetworkRate {
            received_bytes_per_second: 2_000.0,
            transmitted_bytes_per_second: 1_000.0,
        })
    );
    assert_eq!(state.network_history.len(), 1);
    assert_eq!(state.core_series[0].len(), 1);
}

#[test]
fn a_host_that_reports_its_own_cpu_percent_needs_no_follow_up() {
    let mut state = MonitorState::new(5_000);
    let outcome = state.apply_sample(mac_snapshot(), Instant::now());
    assert!(matches!(
        outcome,
        SampleOutcome::Continue(delay) if delay == Duration::from_millis(5_000)
    ));
    assert_eq!(state.cpu_percent, Some(37.0));
    assert_eq!(state.cpu_history, vec![37.0]);
}

#[test]
fn an_unsupported_host_stops_polling_and_keeps_its_kernel_name() {
    let mut state = MonitorState::new(5_000);
    let outcome = state.apply_sample(unsupported_snapshot(), Instant::now());
    assert!(matches!(outcome, SampleOutcome::Unsupported));
    assert_eq!(state.status, MonitorStatus::Ready);
    assert!(state.unsupported);
    assert_eq!(
        state
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.kernel.as_deref()),
        Some("Darwin 23.4.0 arm64")
    );
}

#[test]
fn the_history_stops_growing_at_its_limit() {
    let mut state = MonitorState::new(5_000);
    let start = Instant::now();
    for index in 0..(MONITOR_HISTORY_LIMIT + 12) {
        let base = index as u64 * 100;
        let snapshot = supported_snapshot(cpu_times(100 + base, 100 + base), network(base, base));
        let _ = state.apply_sample(snapshot, start + Duration::from_secs(index as u64));
    }
    assert_eq!(state.cpu_history.len(), MONITOR_HISTORY_LIMIT);
    assert_eq!(state.core_series[0].len(), MONITOR_HISTORY_LIMIT);
    assert!(state.cpu_history.iter().all(|value| *value == 50.0));
}

#[test]
fn resuming_spends_one_sample_on_baselines_without_touching_the_history() {
    let mut state = MonitorState::new(5_000);
    let first_at = Instant::now();
    let _ = state.apply_sample(first_linux_snapshot(), first_at);
    let _ = state.apply_sample(second_linux_snapshot(), first_at + Duration::from_secs(2));
    assert_eq!(state.cpu_history.len(), 1);

    state.mark_resuming();
    assert!(state.gap);
    let resumed_at = first_at + Duration::from_secs(60);
    let outcome = state.apply_sample(
        supported_snapshot(cpu_times(9_000, 9_000), network(9_000, 9_000)),
        resumed_at,
    );
    assert!(matches!(
        outcome,
        SampleOutcome::Continue(delay) if delay == Duration::from_millis(INITIAL_FOLLOWUP_MS)
    ));
    assert_eq!(state.cpu_history.len(), 1);
    assert!(!state.gap);
    assert!(state.cpu_percent.is_none() && state.network_rate.is_none());
    assert_eq!(
        state
            .snapshot
            .as_ref()
            .unwrap()
            .network
            .as_ref()
            .unwrap()
            .received_bytes,
        9000
    );
    assert!(state.timeline.back().unwrap().gap);

    let next_at = resumed_at + Duration::from_millis(INITIAL_FOLLOWUP_MS);
    let outcome = state.apply_sample(
        supported_snapshot(cpu_times(9_200, 9_200), network(9_500, 9_500)),
        next_at,
    );
    assert!(matches!(
        outcome,
        SampleOutcome::Continue(delay) if delay == Duration::from_millis(5_000)
    ));
    assert_eq!(state.cpu_history.len(), 2);
}

#[test]
fn a_sample_is_stale_only_until_the_next_one_replaces_it() {
    let mut state = MonitorState::new(5_000);
    let at = Instant::now();
    let _ = state.apply_sample(first_linux_snapshot(), at);
    assert_eq!(stale_after_ms(state.interval_ms), stale_after_ms(5_000));
    assert!(state.note_stale(at));
    assert!(!state.note_stale(at));
    let next_at = at + Duration::from_secs(1);
    let _ = state.apply_sample(second_linux_snapshot(), next_at);
    assert!(!state.stale);
    assert!(!state.note_stale(at));
    assert!(state.note_stale(next_at));
}

#[test]
fn a_failed_sample_clears_the_stale_clock() {
    let mut state = MonitorState::new(5_000);
    let at = Instant::now();
    let _ = state.apply_sample(first_linux_snapshot(), at);
    state.mark_error("connection refused".to_owned());
    assert_eq!(
        state.status,
        MonitorStatus::Error("connection refused".to_owned())
    );
    assert!(!state.note_stale(at));
    assert_eq!(state.last_sample_at, None);
}

#[gpui_kit::test]
fn a_hidden_monitor_does_not_poll_and_showing_it_loads(cx: &mut TestAppContext) {
    let backend = MockMonitor::new(vec![
        Ok(first_linux_snapshot()),
        Ok(second_linux_snapshot()),
    ]);
    let copies = Rc::new(RefCell::new(Vec::new()));
    let hook = copy_hook_for(&copies);
    let init = view_init(
        Arc::clone(&backend),
        config(&["cpu", "memory"]),
        false,
        true,
        true,
        Some(hook),
    );
    let mut harness = Harness::new(cx, init, Arc::clone(&backend));
    harness.pump();
    assert_eq!(harness.backend.requests(), 0);
    assert!(!harness.shown(BAR_ID));

    harness.update(|view, cx| view.set_visible(true, cx));
    harness.pump();
    assert_eq!(harness.backend.requests(), 1);
    assert_eq!(harness.status(), MonitorStatus::Ready);
    assert!(harness.shown(BAR_ID));

    harness.advance(Duration::from_millis(INITIAL_FOLLOWUP_MS));
    assert_eq!(harness.backend.requests(), 2);
    assert_eq!(harness.read(|view| view.cpu_history().len()), 1);
}

#[gpui_kit::test]
fn a_mac_host_renders_its_own_cpu_percent_immediately(cx: &mut TestAppContext) {
    let backend = MockMonitor::new(vec![Ok(mac_snapshot())]);
    let copies = Rc::new(RefCell::new(Vec::new()));
    let init = view_init(
        Arc::clone(&backend),
        config(&["cpu"]),
        true,
        true,
        true,
        Some(copy_hook_for(&copies)),
    );
    let mut harness = Harness::new(cx, init, Arc::clone(&backend));
    harness.pump();
    assert_eq!(harness.status(), MonitorStatus::Ready);
    assert_eq!(harness.read(|view| view.cpu_history().to_vec()), vec![37.0]);
    assert_eq!(harness.backend.requests(), 1);

    harness.advance(Duration::from_millis(INITIAL_FOLLOWUP_MS));
    assert_eq!(harness.backend.requests(), 1);
}

#[gpui_kit::test]
fn hiding_the_tab_pauses_polling_without_releasing_the_session(cx: &mut TestAppContext) {
    let backend = MockMonitor::new(vec![
        Ok(first_linux_snapshot()),
        Ok(second_linux_snapshot()),
        Ok(third_linux_snapshot()),
        Ok(fourth_linux_snapshot()),
    ]);
    let copies = Rc::new(RefCell::new(Vec::new()));
    let init = view_init(
        Arc::clone(&backend),
        config(&["cpu"]),
        true,
        true,
        true,
        Some(copy_hook_for(&copies)),
    );
    let mut harness = Harness::new(cx, init, Arc::clone(&backend));
    harness.pump();
    harness.advance(Duration::from_millis(INITIAL_FOLLOWUP_MS));
    let history_len = harness.read(|view| view.cpu_history().len());
    assert!(history_len > 0);

    harness.update(|view, cx| view.set_active(false, cx));
    harness.pump();
    let requests = harness.backend.requests();
    harness.advance(Duration::from_secs(30));
    assert_eq!(harness.backend.requests(), requests);
    assert!(harness.backend.releases().is_empty());

    harness.update(|view, cx| view.set_active(true, cx));
    harness.pump();
    assert_eq!(harness.backend.requests(), requests + 1);
    assert_eq!(
        harness.read(|view| view.cpu_history().len()),
        history_len,
        "the resume sample only sets baselines"
    );
    harness.advance(Duration::from_millis(INITIAL_FOLLOWUP_MS));
    assert!(harness.read(|view| view.cpu_history().len()) > history_len);
}

#[gpui_kit::test]
fn hiding_disconnecting_and_rebinding_release_the_old_nonce(cx: &mut TestAppContext) {
    let backend = MockMonitor::new(vec![
        Ok(first_linux_snapshot()),
        Ok(second_linux_snapshot()),
    ]);
    let copies = Rc::new(RefCell::new(Vec::new()));
    let init = view_init(
        Arc::clone(&backend),
        config(&["cpu"]),
        true,
        true,
        true,
        Some(copy_hook_for(&copies)),
    );
    let mut harness = Harness::new(cx, init, Arc::clone(&backend));
    harness.pump();
    assert_eq!(harness.status(), MonitorStatus::Ready);

    harness.update(|view, cx| view.set_visible(false, cx));
    harness.pump();
    assert_eq!(harness.backend.releases(), vec![("tab-1".to_owned(), 7)]);
    assert!(harness.read(|view| view.cpu_history().is_empty()));

    harness.update(|view, cx| view.set_visible(true, cx));
    harness.pump();
    harness.update(|view, cx| view.set_connected(false, cx));
    harness.pump();
    assert_eq!(
        harness.backend.releases(),
        vec![("tab-1".to_owned(), 7), ("tab-1".to_owned(), 7)]
    );
    assert_eq!(harness.status(), MonitorStatus::Disconnected);
    assert!(!harness.shown(PANEL_ID));

    harness.update(|view, cx| view.set_connected(true, cx));
    harness.pump();
    harness.update(|view, cx| {
        view.rebind_session(9, reconnected_target(9).connection, true, cx);
    });
    harness.pump();
    assert_eq!(
        harness.backend.releases(),
        vec![
            ("tab-1".to_owned(), 7),
            ("tab-1".to_owned(), 7),
            ("tab-1".to_owned(), 7)
        ]
    );
    assert_eq!(harness.read(|view| view.cpu_history().len()), 0);
    harness.pump();
    assert_eq!(harness.backend.nonces().last().copied(), Some(9));
}

#[gpui_kit::test]
fn an_unsupported_host_shows_its_message_and_stops_polling(cx: &mut TestAppContext) {
    let backend = MockMonitor::new(vec![Ok(unsupported_snapshot())]);
    let copies = Rc::new(RefCell::new(Vec::new()));
    let init = view_init(
        Arc::clone(&backend),
        config(&["cpu"]),
        true,
        true,
        true,
        Some(copy_hook_for(&copies)),
    );
    let mut harness = Harness::new(cx, init, Arc::clone(&backend));
    harness.pump();
    assert_eq!(harness.status(), MonitorStatus::Ready);
    assert!(harness.shown(BAR_UNSUPPORTED_ID));
    assert!(!harness.read(|view| view.can_expand()));
    harness.click(BAR_TOGGLE_ID);
    assert!(!harness.read(ServerMonitorView::is_panel_expanded));
    assert!(!harness.shown(PANEL_ID));

    let requests = harness.backend.requests();
    harness.advance(Duration::from_secs(30));
    assert_eq!(harness.backend.requests(), requests);
}

#[gpui_kit::test]
fn an_error_shows_its_message_and_retry_releases_and_polls_again(cx: &mut TestAppContext) {
    let backend = MockMonitor::new(vec![
        Err("connection refused".to_owned()),
        Ok(first_linux_snapshot()),
        Ok(second_linux_snapshot()),
    ]);
    let copies = Rc::new(RefCell::new(Vec::new()));
    let init = view_init(
        Arc::clone(&backend),
        config(&["cpu"]),
        true,
        true,
        true,
        Some(copy_hook_for(&copies)),
    );
    let mut harness = Harness::new(cx, init, Arc::clone(&backend));
    harness.pump();
    assert_eq!(
        harness.status(),
        MonitorStatus::Error("connection refused".to_owned())
    );
    assert!(harness.shown(BAR_ERROR_ID));
    assert!(!harness.read(|view| view.can_expand()));

    assert!(harness.click(BAR_RETRY_ID));
    assert_eq!(harness.backend.releases(), vec![("tab-1".to_owned(), 7)]);
    assert_eq!(harness.status(), MonitorStatus::Ready);
    assert_eq!(harness.backend.requests(), 2);
}

#[gpui_kit::test]
fn monitor_bar_is_left_aligned_and_vertically_centered(cx: &mut TestAppContext) {
    let backend = MockMonitor::new(vec![
        Ok(first_linux_snapshot()),
        Ok(second_linux_snapshot()),
    ]);
    let init = view_init(
        backend.clone(),
        config(&["cpu", "ip", "memory"]),
        true,
        true,
        true,
        None,
    );
    let mut h = Harness::new(cx, init, backend);
    h.visual.simulate_resize(size(px(960.0), px(540.0)));
    h.pump();
    h.advance(Duration::from_millis(INITIAL_FOLLOWUP_MS));

    let bar = h.bounds(BAR_ID).unwrap();
    let first = h.bounds(super::bar::BAR_DISTRO_ID).unwrap();
    let wide = h.bounds(super::bar::BAR_STATUS_ID).unwrap();
    assert_eq!(first.origin.x - wide.origin.x, px(5.0));
    assert_eq!(bar.size.height, px(26.0));
    let toggle = h.bounds(BAR_TOGGLE_ID).unwrap();
    assert_eq!(toggle.size.height, bar.size.height);
    assert_eq!(toggle.center().y, bar.center().y);
    for id in [
        "monitor-server-icon",
        super::bar::BAR_DISTRO_ID,
        metric_id(MonitorMetricId::Cpu),
        BAR_IP_ID,
        metric_id(MonitorMetricId::Memory),
        "server-monitor-metric-memory-value",
        "monitor-toggle-icon",
    ] {
        let item = h.bounds(id).unwrap_or_else(|| panic!("missing {id}"));
        assert_eq!(item.center().y, bar.center().y, "{id} {item:?} {bar:?}");
    }

    h.visual.simulate_resize(size(px(320.0), px(540.0)));
    h.pump();
    let viewport = h.bounds(super::bar::BAR_STATUS_ID).unwrap();
    let toggle = h.bounds(BAR_TOGGLE_ID).unwrap();
    let distro = h.bounds(super::bar::BAR_DISTRO_ID).unwrap();
    assert_eq!(distro.origin.x - viewport.origin.x, px(5.0));
    assert!(viewport.origin.x + viewport.size.width <= toggle.origin.x);
    h.visual.simulate_event(ScrollEvent {
        position: viewport.center(),
        delta: ScrollDelta::Pixels(point(px(-1000.0), px(0.0))),
        ..Default::default()
    });
    h.render();
    let last = h.bounds(metric_id(MonitorMetricId::Memory)).unwrap();
    assert!(last.origin.x + last.size.width <= toggle.origin.x);
    assert_eq!(last.center().y, bar.center().y);
    assert_eq!(h.bounds(BAR_TOGGLE_ID).unwrap(), toggle);
    assert!(h.click(BAR_TOGGLE_ID));
    assert!(h.shown(PANEL_OVERVIEW_ID));
}

#[gpui_kit::test]
fn the_bar_follows_the_configured_metric_order_and_the_ip_copies(cx: &mut TestAppContext) {
    let backend = MockMonitor::new(vec![
        Ok(first_linux_snapshot()),
        Ok(second_linux_snapshot()),
        Ok(third_linux_snapshot()),
    ]);
    let copies = Rc::new(RefCell::new(Vec::new()));
    let init = view_init(
        Arc::clone(&backend),
        config(&["uptime", "cpu"]),
        true,
        true,
        true,
        Some(copy_hook_for(&copies)),
    );
    let mut harness = Harness::new(cx, init, Arc::clone(&backend));
    harness.pump();
    harness.advance(Duration::from_millis(INITIAL_FOLLOWUP_MS));

    let uptime = harness.bounds(metric_id(
        tterm_core::config::monitor_metrics::MonitorMetricId::Uptime,
    ));
    let cpu = harness.bounds(metric_id(
        tterm_core::config::monitor_metrics::MonitorMetricId::Cpu,
    ));
    let (Some(uptime), Some(cpu)) = (uptime, cpu) else {
        panic!("both configured metrics are drawn");
    };
    assert!(f32::from(uptime.origin.x) < f32::from(cpu.origin.x));

    let reordered = config(&["cpu", "uptime"]);
    harness.update(|view, cx| view.set_config(reordered.clone(), cx));
    harness.pump();
    let uptime = harness
        .bounds(metric_id(
            tterm_core::config::monitor_metrics::MonitorMetricId::Uptime,
        ))
        .expect("uptime is drawn");
    let cpu = harness
        .bounds(metric_id(
            tterm_core::config::monitor_metrics::MonitorMetricId::Cpu,
        ))
        .expect("CPU is drawn");
    assert!(f32::from(cpu.origin.x) < f32::from(uptime.origin.x));

    let mut live = reordered;
    live.refresh_interval_secs = 20;
    live.visible_metrics = vec![
        "memory".to_owned(),
        "network".to_owned(),
        "ip".to_owned(),
        "latency".to_owned(),
        "disk".to_owned(),
        "load".to_owned(),
    ];
    harness.update(|view, cx| view.set_config(live, cx));
    harness.pump();
    for metric in [
        tterm_core::config::monitor_metrics::MonitorMetricId::Memory,
        tterm_core::config::monitor_metrics::MonitorMetricId::Network,
        tterm_core::config::monitor_metrics::MonitorMetricId::Ip,
        tterm_core::config::monitor_metrics::MonitorMetricId::Latency,
        tterm_core::config::monitor_metrics::MonitorMetricId::Disk,
        tterm_core::config::monitor_metrics::MonitorMetricId::Load,
    ] {
        assert!(
            harness.shown(metric_id(metric)),
            "{} is drawn",
            metric_id(metric)
        );
    }
    assert_eq!(harness.read(|view| view.refresh_interval_ms()), 20_000);

    assert!(harness.click(BAR_IP_ID));
    assert_eq!(
        harness
            .visual
            .read(|cx| { cx.read_from_clipboard().and_then(|item| item.text()) }),
        Some("203.0.113.10".to_owned())
    );
    assert_eq!(copies.borrow().as_slice(), ["203.0.113.10".to_owned()]);
}

#[gpui_kit::test]
fn the_panel_renders_seven_tabs_and_clamps_its_height(cx: &mut TestAppContext) {
    let backend = MockMonitor::new(vec![
        Ok(first_linux_snapshot()),
        Ok(second_linux_snapshot()),
    ]);
    let copies = Rc::new(RefCell::new(Vec::new()));
    let init = view_init(
        Arc::clone(&backend),
        config(&["cpu"]),
        true,
        true,
        true,
        Some(copy_hook_for(&copies)),
    );
    let mut harness = Harness::new(cx, init, Arc::clone(&backend));
    harness.pump();
    harness.advance(Duration::from_millis(INITIAL_FOLLOWUP_MS));

    assert!(harness.click(BAR_TOGGLE_ID));
    assert!(harness.read(ServerMonitorView::is_panel_expanded));
    assert!(harness.shown(PANEL_ID));
    let panel = harness.bounds(PANEL_ID).expect("the panel is drawn");
    assert!((f32::from(panel.size.height) - 228.0).abs() < 0.5);

    for tab in MonitorTab::ALL {
        assert!(harness.shown(tab.debug_id()), "{} is drawn", tab.debug_id());
    }
    assert!(harness.shown(PANEL_OVERVIEW_ID));
    assert!(harness.read(|v| v.details().io));
    assert_eq!(harness.read(|v| v.details().rank), Some(super::Rank::Cpu));
    assert!(harness.click("monitor-maximize"));
    assert!(harness.read(|v| v.maximized));
    assert!(harness.bounds(PANEL_ID).unwrap().size.height > panel.size.height);
    assert!(harness.click("monitor-maximize"));
    assert_eq!(
        harness.bounds(PANEL_ID).unwrap().size.height,
        panel.size.height
    );

    assert!(harness.click(MonitorTab::Cpu.debug_id()));
    assert_eq!(harness.read(|v| v.details()), super::Details::default());
    assert!(harness.click("monitor-range-15"));
    assert_eq!(harness.read(|v| v.range_minutes), 15);
    assert_eq!(harness.read(|view| view.active_tab), MonitorTab::Cpu);
    assert!(harness.shown(PANEL_CPU_ID));
    for body in [
        PANEL_OVERVIEW_ID,
        PANEL_MEMORY_ID,
        PANEL_NETWORK_ID,
        PANEL_DISK_ID,
    ] {
        assert!(!harness.shown(body), "{} is hidden", body);
    }

    for tab in [
        MonitorTab::Memory,
        MonitorTab::Network,
        MonitorTab::Disk,
        MonitorTab::Processes,
        MonitorTab::Archive,
        MonitorTab::Overview,
    ] {
        harness.update(|view, cx| view.set_active_tab(tab, cx));
        harness.pump();
        assert!(harness.shown(match tab {
            MonitorTab::Overview => PANEL_OVERVIEW_ID,
            MonitorTab::Cpu => PANEL_CPU_ID,
            MonitorTab::Memory => PANEL_MEMORY_ID,
            MonitorTab::Network => PANEL_NETWORK_ID,
            MonitorTab::Disk => PANEL_DISK_ID,
            MonitorTab::Processes => "server-monitor-processes",
            MonitorTab::Archive => "monitor-history",
        }));
    }

    harness.update(|view, cx| view.set_panel_height(10.0, cx));
    let panel = harness.bounds(PANEL_ID).expect("the panel is drawn");
    assert!((f32::from(panel.size.height) - MIN_PANEL_HEIGHT).abs() < 0.5);
    harness.update(|view, cx| view.set_panel_height(999.0, cx));
    let panel = harness.bounds(PANEL_ID).expect("the panel is drawn");
    assert!((f32::from(panel.size.height) - MAX_PANEL_HEIGHT).abs() < 0.5);

    harness.update(|view, cx| view.nudge_panel_height(-1_000.0, cx));
    let panel = harness.bounds(PANEL_ID).expect("the panel is drawn");
    assert!((f32::from(panel.size.height) - MIN_PANEL_HEIGHT).abs() < 0.5);
    harness.update(|view, cx| view.nudge_panel_height(1_000.0, cx));
    let panel = harness.bounds(PANEL_ID).expect("the panel is drawn");
    assert!((f32::from(panel.size.height) - MAX_PANEL_HEIGHT).abs() < 0.5);

    assert!(harness.click(PANEL_COLLAPSE_ID));
    assert!(!harness.read(ServerMonitorView::is_panel_expanded));
    assert!(!harness.shown(PANEL_ID));
}

#[test]
fn tab_connection_fields_become_the_monitor_connection_options() {
    let mut connection = TabConnection::default();
    connection.set_connection_type(Some(ConnectionType::Ssh));
    connection.set_profile_id(Some("profile-1".to_owned()));
    connection.set_profile_name(Some("Database".to_owned()));
    connection.set_host(Some("db.example".to_owned()));
    connection.set_port(Some(22));
    connection.set_username(Some("root".to_owned()));
    connection.set_ignore_saved_password(Some(true));
    connection.set_agent_forward(Some(true));
    connection.set_terminal_shell(Some(TerminalShellType::Custom));
    connection.set_terminal_shell_custom_path(Some("/bin/fish".to_owned()));
    connection.set_sftp_sudo(Some(true));
    let options = super::connection_options_from_tab(&connection);
    assert_eq!(options.connection_type.as_deref(), Some("ssh"));
    assert_eq!(options.profile_id.as_deref(), Some("profile-1"));
    assert_eq!(options.profile_name.as_deref(), Some("Database"));
    assert_eq!(options.host.as_deref(), Some("db.example"));
    assert_eq!(options.port, Some(22));
    assert_eq!(options.username.as_deref(), Some("root"));
    assert!(options.ignore_saved_password);
    assert!(options.agent_forward);
    assert_eq!(options.terminal_shell.as_deref(), Some("custom"));
    assert_eq!(
        options.terminal_shell_custom_path.as_deref(),
        Some("/bin/fish")
    );
    assert!(options.sftp_sudo);
}

/// The copy hook a harness installs when the test reads the clipboard itself.
fn copy_hook_for(copies: &Rc<RefCell<Vec<String>>>) -> CopyIpHook {
    let copies = Rc::clone(copies);
    Rc::new(move |address: String, _: &mut App| {
        copies.borrow_mut().push(address);
    })
}

#[test]
fn the_sparkline_takes_every_shade_from_the_cpu_severity() {
    let normal = charts::sparkline_palette(percent_severity(Some(20.0)), DARK);
    assert_eq!(normal.outline, hsla(DARK.colors.border, 0.58));
    assert_eq!(normal.area, hsla(DARK.colors.primary, 0.18));
    assert_eq!(normal.line, hsla(DARK.colors.primary, 1.0));
    assert_eq!(normal.dot, hsla(DARK.colors.primary, 1.0));
    assert_eq!(normal.core_lines[0], hsla(DARK.colors.primary, 0.48));
    assert_eq!(
        normal.core_fallback,
        hsla(DARK.colors.muted_foreground, 0.32)
    );

    let warning = charts::sparkline_palette(percent_severity(Some(72.0)), DARK);
    assert_eq!(warning.outline, hsla(DARK.colors.warning, 0.46));
    assert_eq!(warning.grid, hsla(DARK.colors.warning, 0.12));
    assert_eq!(warning.midline, hsla(DARK.colors.warning, 0.1));
    assert_eq!(warning.background, hsla(DARK.colors.warning, 0.08));
    assert_eq!(warning.area, hsla(DARK.colors.warning, 0.2));
    assert_eq!(warning.line, hsla(DARK.colors.warning, 1.0));
    assert_eq!(warning.dot, hsla(DARK.colors.warning, 1.0));
    assert_eq!(warning.core_lines[0], hsla(DARK.colors.warning, 0.44));
    assert_eq!(warning.core_lines[2], hsla(DARK.colors.warning, 0.26));
    assert_eq!(warning.core_fallback, hsla(DARK.colors.warning, 0.26));

    let critical = charts::sparkline_palette(percent_severity(Some(95.0)), DARK);
    assert_eq!(critical.outline, hsla(DARK.colors.destructive, 0.48));
    assert_eq!(critical.background, hsla(DARK.colors.destructive, 0.09));
    assert_eq!(critical.area, hsla(DARK.colors.destructive, 0.22));
    assert_eq!(critical.line, hsla(DARK.colors.destructive, 1.0));
    assert_eq!(critical.dot, hsla(DARK.colors.destructive, 1.0));
    assert_eq!(critical.core_lines[0], hsla(DARK.colors.destructive, 0.44));
    assert_eq!(critical.core_fallback, hsla(DARK.colors.destructive, 0.26));
    assert_ne!(warning.line, critical.line);
}

#[test]
fn a_lone_sample_still_gets_its_end_dot() {
    let bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(78.0), px(16.0)));
    assert!(charts::sparkline_end_dot(&[]).is_none());

    let single = charts::sparkline_points(&[42.0], bounds);
    assert_eq!(single.len(), 1);
    let dot = charts::sparkline_end_dot(&single).expect("a lone sample is still marked");
    assert!((f32::from(dot.x) - 39.0).abs() < 0.5);
    assert!(f32::from(dot.y) > 0.0 && f32::from(dot.y) < 16.0);
}

#[test]
fn the_stale_badge_uppercases_its_label() {
    assert_eq!(stale_badge_label("stale"), "STALE");
    assert_eq!(stale_badge_label("Stale"), "STALE");
}

#[test]
fn a_missing_network_reports_dashes_instead_of_zero_bytes() {
    assert_eq!(format_total(None), "--");
    assert_eq!(format_total(Some(0)), "0 B");
    assert_eq!(format_total(Some(2_048)), "2.00 KB");
}

#[gpui_kit::test]
fn a_stale_sample_shows_the_uppercase_badge(cx: &mut TestAppContext) {
    let backend = MockMonitor::new(vec![Ok(first_linux_snapshot())]);
    let copies = Rc::new(RefCell::new(Vec::new()));
    let init = view_init(
        Arc::clone(&backend),
        config(&["cpu"]),
        true,
        true,
        true,
        Some(copy_hook_for(&copies)),
    );
    let mut harness = Harness::new(cx, init, Arc::clone(&backend));
    harness.pump();
    assert!(!harness.shown(BAR_STALE_ID));

    harness.update(|view, cx| {
        let sampled_at = view.state.last_sample_at.expect("a sample arrived");
        assert!(view.state.note_stale(sampled_at));
        cx.notify();
    });
    harness.pump();
    assert!(harness.shown(BAR_STALE_ID));
}

/// A snapshot whose only disk is mounted at `mount`.
fn snapshot_with_mount(mount: &str) -> ServerMetricsSnapshot {
    let mut snapshot = first_linux_snapshot();
    snapshot.disk = Some(disk(mount, 47.0));
    snapshot.disks = vec![disk(mount, 47.0)];
    snapshot
}

#[gpui_kit::test]
fn a_long_disk_mount_is_truncated_so_later_metrics_stay_in_view(cx: &mut TestAppContext) {
    let long_mount = format!("/srv/{}", "very-long-segment/".repeat(20));
    let longer_mount = format!("/srv/{}", "very-long-segment/".repeat(40));
    let backend = MockMonitor::new(vec![
        Ok(snapshot_with_mount(&long_mount)),
        Ok(snapshot_with_mount(&longer_mount)),
    ]);
    let copies = Rc::new(RefCell::new(Vec::new()));
    let init = view_init(
        Arc::clone(&backend),
        config(&["disk", "ip"]),
        true,
        true,
        true,
        Some(copy_hook_for(&copies)),
    );
    let mut harness = Harness::new(cx, init, Arc::clone(&backend));
    harness.pump();

    let disk_id = metric_id(MonitorMetricId::Disk);
    let first = harness.bounds(disk_id).expect("the disk metric is drawn");
    assert!(harness.shown(BAR_IP_ID), "the metrics after it still fit");

    harness.advance(Duration::from_millis(INITIAL_FOLLOWUP_MS));
    let second = harness.bounds(disk_id).expect("the disk metric is drawn");
    assert!(
        (f32::from(first.size.width) - f32::from(second.size.width)).abs() < 0.5,
        "a longer mount is truncated instead of widening the metric"
    );
    let bar = harness.bounds(BAR_ID).expect("the bar is drawn");
    assert!(f32::from(second.size.width) < f32::from(bar.size.width) / 2.0);
}

#[gpui_kit::test]
fn overview_resources_and_detail_controls_stay_aligned(cx: &mut TestAppContext) {
    let backend = MockMonitor::new(vec![
        Ok(first_linux_snapshot()),
        Ok(second_linux_snapshot()),
    ]);
    let init = view_init(backend.clone(), config(&["cpu"]), true, true, true, None);
    let mut h = Harness::new(cx, init, backend);
    h.visual.simulate_resize(size(px(960.0), px(540.0)));
    h.pump();
    h.advance(Duration::from_millis(INITIAL_FOLLOWUP_MS));
    assert!(h.click(BAR_TOGGLE_ID));
    let panel = h.bounds(PANEL_ID).unwrap();
    let cpu = h.bounds("server-monitor-stat-cpu").unwrap();
    let load = h.bounds("server-monitor-stat-load").unwrap();
    assert_eq!(cpu.origin.x - panel.origin.x, px(16.0));
    assert!(cpu.size.height >= px(90.0), "{cpu:?}");
    assert!(load.origin.y >= cpu.origin.y + cpu.size.height);
    assert!(
        load.origin.y + load.size.height <= panel.origin.y + panel.size.height,
        "{panel:?} {load:?}"
    );
    for metric in ["memory", "disk"] {
        let card = h.bounds(&format!("server-monitor-stat-{metric}")).unwrap();
        assert_eq!(cpu.center().y, card.center().y);
        assert!((f32::from(cpu.size.width - card.size.width)).abs() <= 1.0);
    }
    assert!(h.click("server-monitor-stat-download"));
    assert!(h.shown(PANEL_NETWORK_ID));
    for (tab, ids) in [
        (MonitorTab::Network, ["monitor-net-0", "monitor-net-1"]),
        (
            MonitorTab::Cpu,
            ["monitor-cpu-total", "monitor-cpu-multicore"],
        ),
        (MonitorTab::Processes, ["rank-cpu", "rank-rss"]),
        (MonitorTab::Archive, ["archive-1h", "archive-refresh"]),
    ] {
        assert!(h.click(tab.debug_id()));
        let [a, b] = ids.map(|id| h.bounds(id).unwrap_or_else(|| panic!("{id}")));
        assert_eq!(a.size.height, px(28.0), "{ids:?}");
        assert_eq!(a.size.height, b.size.height, "{ids:?}");
        assert_eq!(a.center().y, b.center().y, "{ids:?}");
    }
    h.visual.simulate_resize(size(px(420.0), px(540.0)));
    h.update(|v, cx| v.set_active_tab(MonitorTab::Memory, cx));
    h.pump();
    let nav = h.bounds(MonitorTab::Memory.debug_id()).unwrap();
    let pause = h.bounds("monitor-pause").unwrap();
    assert!(
        pause.origin.y + pause.size.height <= nav.origin.y,
        "{pause:?} {nav:?}"
    );
    assert!(h.click(MonitorTab::Memory.debug_id()));
    let physical = h.bounds("server-monitor-memory-physical").unwrap();
    let swap = h.bounds("server-monitor-memory-swap").unwrap();
    assert!(physical.origin.y + physical.size.height <= swap.origin.y);
    assert_eq!(physical.size.width, swap.size.width);
}

#[gpui_kit::test]
fn the_panel_header_sits_above_a_scrolling_body(cx: &mut TestAppContext) {
    let backend = MockMonitor::new(vec![
        Ok(first_linux_snapshot()),
        Ok(second_linux_snapshot()),
    ]);
    let copies = Rc::new(RefCell::new(Vec::new()));
    let init = view_init(
        Arc::clone(&backend),
        config(&["cpu"]),
        true,
        true,
        true,
        Some(copy_hook_for(&copies)),
    );
    let mut harness = Harness::new(cx, init, Arc::clone(&backend));
    harness.pump();
    harness.advance(Duration::from_millis(INITIAL_FOLLOWUP_MS));
    assert!(harness.click(BAR_TOGGLE_ID));
    assert!(harness.shown(PANEL_ID));

    let header = harness
        .bounds(PANEL_HEADER_ID)
        .expect("the header is drawn");
    assert!((f32::from(header.size.height) - 40.0).abs() < 0.5);
    let track = harness.bounds("monitor-tabs").expect("tab background");
    assert_eq!(track.size.height, px(32.0));
    assert_eq!(track.origin.x, header.origin.x + px(16.0));
    let overview = harness.bounds(MonitorTab::Overview.debug_id()).unwrap();
    assert_eq!(overview.origin.x, track.origin.x + px(2.0));
    assert_eq!(overview.center().y, track.center().y);
    for id in MonitorTab::ALL
        .map(MonitorTab::debug_id)
        .into_iter()
        .chain([
            "monitor-interval",
            "monitor-pause",
            "monitor-refresh",
            "monitor-maximize",
            PANEL_COLLAPSE_ID,
        ])
    {
        let button = harness.bounds(id).expect("toolbar button");
        assert_eq!(button.size.height, px(28.0), "{id} {button:?}");
        assert!(
            (f32::from(button.center().y - header.center().y)).abs() <= 1.0,
            "{id} {button:?} {header:?}"
        );
    }
    let body = harness.bounds(PANEL_BODY_ID).expect("the body is drawn");
    assert!(
        (f32::from(body.origin.y) - (f32::from(header.origin.y + header.size.height))).abs() < 0.5
    );
    let panel = harness.bounds(PANEL_ID).expect("the panel is drawn");
    assert!(
        f32::from(body.origin.y) + f32::from(body.size.height)
            <= f32::from(panel.origin.y) + f32::from(panel.size.height) + 0.5
    );

    harness.update(|view, cx| view.set_panel_height(10.0, cx));
    let panel = harness.bounds(PANEL_ID).expect("the panel is drawn");
    assert!((f32::from(panel.size.height) - MIN_PANEL_HEIGHT).abs() < 0.5);
    let body = harness.bounds(PANEL_BODY_ID).expect("the body is drawn");
    assert!(f32::from(body.size.height) > 0.0);
    assert!(
        f32::from(body.origin.y) + f32::from(body.size.height)
            <= f32::from(panel.origin.y) + f32::from(panel.size.height) + 0.5,
        "the body is clipped by the panel's shortest height instead of overflowing it"
    );
}

#[gpui_kit::test]
fn the_disk_tab_scrolls_its_list_when_the_panel_is_short(cx: &mut TestAppContext) {
    let mut snapshot = first_linux_snapshot();
    snapshot.disks = (0..12)
        .map(|index| disk(&format!("/data{index}"), 40.0 + index as f64))
        .collect();
    snapshot.disk = Some(snapshot.disks[0].clone());
    let backend = MockMonitor::new(vec![Ok(snapshot)]);
    let copies = Rc::new(RefCell::new(Vec::new()));
    let init = view_init(
        Arc::clone(&backend),
        config(&["disk"]),
        true,
        true,
        true,
        Some(copy_hook_for(&copies)),
    );
    let mut harness = Harness::new(cx, init, Arc::clone(&backend));
    harness.pump();
    assert!(harness.click(BAR_TOGGLE_ID));
    assert!(harness.click(MonitorTab::Disk.debug_id()));
    assert_eq!(harness.read(|view| view.active_tab), MonitorTab::Disk);
    harness.update(|view, cx| view.set_panel_height(10.0, cx));

    let body = harness
        .bounds(PANEL_BODY_ID)
        .expect("the panel body is drawn");
    let list_before = harness
        .bounds(PANEL_DISK_LIST_ID)
        .expect("the disk list is drawn");
    assert!(
        list_before.size.height > body.size.height,
        "twelve disks should overflow the shortest panel"
    );

    harness.visual.simulate_event(ScrollEvent {
        position: body.center(),
        delta: ScrollDelta::Pixels(point(px(0.0), px(-160.0))),
        ..Default::default()
    });
    harness.render();

    let list_after = harness
        .bounds(PANEL_DISK_LIST_ID)
        .expect("the disk list is drawn");
    assert!(
        list_after.origin.y < list_before.origin.y - px(1.0),
        "the wheel over the panel body should scroll the disk list: before={}, after={}",
        list_before.origin.y.as_f32(),
        list_after.origin.y.as_f32()
    );
}

#[test]
fn timeline_preserves_raw_spikes_gaps_and_expires_old_samples() {
    let mut state = MonitorState::new(1000);
    let start = Instant::now();
    for (secs, percent) in [(0, 0.), (1, 100.), (2, 0.), (3601, 35.)] {
        let mut sample = mac_snapshot();
        sample.cpu_percent = Some(percent);
        let _ = state.apply_sample(sample, start + Duration::from_secs(secs));
    }
    assert_eq!(state.timeline.len(), 3);
    assert_eq!(state.timeline[0].cpu, Some(100.));
    assert!(state.timeline[2].gap);
    state.reset_session();
    assert!(state.timeline.is_empty());
}

#[test]
fn io_needs_two_successive_visible_samples_and_process_ranking_is_throttled() {
    let mut state = MonitorState::new(1000);
    let start = Instant::now();
    let sample = |sectors: u64, rank: bool| {
        let heading = if rank {
            "__TTERM_RANK__ pcpu\n__TTERM_PROCESS__ 10 25.0 1024 worker\n"
        } else {
            ""
        };
        tterm_core::monitor::metrics::parse_metrics_output(&format!(
            "__TTERM_UNAME__ Linux 6 x86_64\n{heading}__TTERM_IO__ sda 10 {sectors} 15 20\n"
        ))
    };
    let _ = state.apply_sample(sample(20, true), start);
    assert!(state.io.is_none());
    let _ = state.apply_sample(sample(24, false), start + Duration::from_secs(1));
    assert_eq!(state.io.unwrap().read, 2048.);
    assert_eq!(
        state.snapshot.as_ref().unwrap().diagnostics.processes.len(),
        1
    );
    let _ = state.apply_sample(first_linux_snapshot(), start + Duration::from_secs(3));
    assert!(
        state
            .snapshot
            .as_ref()
            .unwrap()
            .diagnostics
            .processes
            .is_empty()
    );
    let _ = state.apply_sample(sample(50, false), start + Duration::from_secs(4));
    assert!(state.io.is_none());
}

#[test]
fn sparkline_only_prepares_the_six_busiest_cores_by_identity() {
    let a = (0..16)
        .map(|i| (format!("cpu{i}"), f64::from(i)))
        .collect::<Vec<_>>();
    let b = a.iter().rev().cloned().collect::<Vec<_>>();
    let mut history = tterm_core::monitor::history::CoreHistory::default();
    let now = Instant::now();
    history.record(now, &a, 1);
    history.record(now + Duration::from_secs(1), &b, 2);
    let lines = charts::top_core_series(&history, 2);
    assert_eq!(lines.len(), 6);
    assert_eq!(lines[0], [15., 15.]);
    assert_eq!(lines[5], [10., 10.]);
}

#[gpui_kit::test]
fn quick_links_and_pause_allow_a_single_manual_refresh(cx: &mut TestAppContext) {
    let backend = MockMonitor::new(vec![
        Ok(first_linux_snapshot()),
        Ok(second_linux_snapshot()),
        Ok(third_linux_snapshot()),
        Ok(fourth_linux_snapshot()),
    ]);
    let init = view_init(
        backend.clone(),
        config(&["cpu", "latency"]),
        true,
        true,
        true,
        None,
    );
    let mut h = Harness::new(cx, init, backend.clone());
    h.pump();
    h.advance(Duration::from_millis(INITIAL_FOLLOWUP_MS));
    assert!(h.click(metric_id(MonitorMetricId::Cpu)));
    assert!(h.shown(PANEL_CPU_ID));
    assert!(h.click("monitor-pause"));
    assert!(h.read(|v| v.state.paused));
    let count = backend.requests();
    h.advance(Duration::from_secs(30));
    assert_eq!(backend.requests(), count);
    // Manual refresh after a pause runs baseline + one quick follow-up so CPU% is populated, then stops.
    assert!(h.click("monitor-refresh"));
    h.advance(Duration::from_secs(30));
    assert_eq!(backend.requests(), count + 2);
    assert!(h.read(|v| v.state.cpu_percent.is_some()));
    assert!(h.click("monitor-interval"));
    assert_eq!(h.read(|v| v.refresh_interval_ms()), 5_000);
    for choice in [1, 2, 5, 10, 15, 30, 60] {
        assert!(h.shown(&format!("monitor-interval-{choice}")));
    }
    assert!(h.click("monitor-interval-10"));
    assert!(!h.shown("monitor-interval-10"));
    assert_eq!(backend.requests(), count + 2);
    assert_eq!(h.read(|v| v.refresh_interval_ms()), 10000);
    assert!(h.click("monitor-pause"));
    h.pump();
    assert!(backend.requests() > count + 2);
    assert!(h.click(metric_id(MonitorMetricId::Latency)));
    assert!(
        h.read(|v| v.network_mode == super::NetworkMode::Latency
            && v.active_tab == MonitorTab::Network)
    );
}

#[test]
fn changing_interface_does_not_join_unrelated_counters() {
    let mut state = MonitorState::new(1000);
    let start = Instant::now();
    let _ = state.apply_sample(first_linux_snapshot(), start);
    let _ = state.apply_sample(second_linux_snapshot(), start + Duration::from_secs(1));
    state.interface = Some("wg0".into());
    let mut sample = third_linux_snapshot();
    let mut nic = network(9000, 6000);
    nic.interface = "wg0".into();
    sample.diagnostics.interfaces.push(nic);
    let _ = state.apply_sample(sample, start + Duration::from_secs(2));
    assert!(state.timeline.iter().all(|r| r.network.is_none()));
    assert!(state.timeline.iter().all(|r| r.latency == Some(42)));
    assert_eq!(state.snapshot.unwrap().network.unwrap().interface, "wg0");
}

#[test]
fn retry_delays_are_bounded() {
    assert_eq!(super::state::retry_delay(5000, 2), Duration::from_secs(10));
    assert_eq!(super::state::retry_delay(5000, 80), Duration::from_secs(60));
}

#[gpui_kit::test]
fn disk_card_hands_the_exact_mount_to_sftp(cx: &mut TestAppContext) {
    let backend = MockMonitor::new(vec![Ok(snapshot_with_mount("/srv/shared files"))]);
    let opened = Rc::new(RefCell::new(Vec::new()));
    let captured = opened.clone();
    let mut init = view_init(backend.clone(), config(&["disk"]), true, true, true, None);
    init.open_mount = Some(Rc::new(move |path, _, _| captured.borrow_mut().push(path)));
    let mut h = Harness::new(cx, init, backend);
    h.pump();
    assert!(h.click(metric_id(MonitorMetricId::Disk)));
    assert!(h.click("monitor-maximize"));
    assert!(h.click("mount-/srv/shared files"));
    h.pump();
    assert_eq!(&*opened.borrow(), &["/srv/shared files"]);
    assert!(!h.read(|v| v.panel_expanded));
}

#[gpui_kit::test]
fn only_a_visible_listener_page_requests_ports_and_hands_off_a_draft(cx: &mut TestAppContext) {
    let endpoint = "127.0.0.1:5432".parse().unwrap();
    let mut sample = first_linux_snapshot();
    sample.diagnostics.listeners = Some(vec![endpoint]);
    let backend = MockMonitor::new(vec![Ok(sample)]);
    let mut init = view_init(
        backend.clone(),
        config(&["network"]),
        true,
        true,
        true,
        None,
    );
    init.target.connection.set_profile_id(Some("work".into()));
    let opened = Rc::new(RefCell::new(Vec::new()));
    let captured = opened.clone();
    init.forward = Some(Rc::new(move |addr, profile, _, _| {
        captured.borrow_mut().push((addr, profile))
    }));
    let mut h = Harness::new(cx, init, backend);
    h.pump();
    assert!(!h.read(|v| v.details().ports));
    assert!(h.click(metric_id(MonitorMetricId::Network)));
    assert!(!h.read(|v| v.details().ports));
    assert!(h.click("monitor-net-2"));
    assert!(h.read(|v| v.details().ports));
    assert!(h.click("monitor-forward-0"));
    h.pump();
    assert_eq!(
        opened.borrow().as_slice(),
        [(endpoint, Some("work".into()))]
    );
    h.update(|v, cx| v.set_active_tab(MonitorTab::Processes, cx));
    assert!(h.read(|v| v.details().live && !v.details().ports));
    h.update(|v, cx| v.set_panel_expanded(false, cx));
    assert_eq!(h.read(|v| v.details()), super::Details::default());
}

#[test]
fn a_failure_breaks_cpu_network_and_io_deltas() {
    let mut state = MonitorState::new(5000);
    let at = Instant::now();
    let devices = |n| {
        tterm_core::monitor::metrics::parse_metrics_output(&format!(
            "__TTERM_UNAME__ Linux 6\n__TTERM_IO__ sda 1 {n} 3 4\n"
        ))
        .diagnostics
        .devices
    };
    let mut before = first_linux_snapshot();
    before.diagnostics.devices = devices(10);
    let _ = state.apply_sample(before, at);
    state.mark_error("timeout".to_owned());
    let mut recovered = second_linux_snapshot();
    recovered.diagnostics.devices = devices(20);
    let _ = state.apply_sample(recovered, at + Duration::from_secs(2));
    assert!(state.io.is_none());
    assert!(state.cpu_percent.is_none() && state.parts.is_none());
    assert!(state.network_rate.is_none());
    assert!(state.timeline.back().unwrap().gap);
    let mut after = third_linux_snapshot();
    after.diagnostics.devices = devices(21);
    let _ = state.apply_sample(after, at + Duration::from_secs(3));
    assert_eq!(state.io.unwrap().read, 512.);
    assert_eq!(state.cpu_percent, Some(50.));
    assert_eq!(state.network_rate.unwrap().received_bytes_per_second, 4000.);
}

#[gpui_kit::test]
fn switching_pages_coalesces_requests_and_live_rank_ignores_overview_cache(
    cx: &mut TestAppContext,
) {
    let mut sample = first_linux_snapshot();
    sample.diagnostics.rank = Some(super::Rank::Cpu);
    let backend = MockMonitor::new(vec![Ok(sample)]);
    let mut init = view_init(backend.clone(), config(&["cpu"]), true, true, true, None);
    init.config.refresh_interval_secs = 60;
    let mut h = Harness::new(cx, init, backend.clone());
    h.pump();
    h.advance(Duration::from_millis(INITIAL_FOLLOWUP_MS));
    let count = backend.requests();
    h.update(|v, cx| {
        v.set_panel_expanded(true, cx);
        assert_eq!(v.details().rank, None);
        v.set_active_tab(MonitorTab::Disk, cx);
        v.set_active_tab(MonitorTab::Processes, cx);
        assert_eq!(v.details().rank, Some(super::Rank::Cpu));
        assert!(v.details().live);
    });
    h.pump();
    assert_eq!(backend.requests(), count);
    h.advance(Duration::from_millis(300));
    assert_eq!(backend.requests(), count + 1);
    assert_eq!(h.read(|v| v.details().rank), None);
    h.advance(Duration::from_secs(2));
    assert_eq!(backend.requests(), count + 1);
}

#[test]
fn first_disk_io_sample_and_nic_switch_request_quick_follow_up_or_diff_immediately() {
    let mut state = MonitorState::new(30_000);
    let start = Instant::now();
    let _ = state.apply_sample(first_linux_snapshot(), start);
    let mut second = second_linux_snapshot();
    let mut wg0_before = network(1_000, 2_000);
    wg0_before.interface = "wg0".into();
    second.diagnostics.interfaces.push(wg0_before);
    let _ = state.apply_sample(second, start + Duration::from_secs(1));

    // Switching to an interface already present in the previous diagnostics computes its rate immediately.
    state.interface = Some("wg0".into());
    let mut third = third_linux_snapshot();
    let mut wg0_after = network(5_000, 4_000);
    wg0_after.interface = "wg0".into();
    third.diagnostics.interfaces.push(wg0_after);
    let baseline = state.snapshot.as_ref().unwrap().network.as_ref().unwrap();
    third.network = Some(network(
        baseline.received_bytes + 100,
        baseline.transmitted_bytes + 80,
    ));
    assert_eq!(
        state.primary_rate(&third, start + Duration::from_secs(3)),
        Some(NetworkRate {
            received_bytes_per_second: 50.,
            transmitted_bytes_per_second: 40.
        })
    );
    let outcome = state.apply_sample(third, start + Duration::from_secs(3));
    assert!(matches!(
        outcome,
        SampleOutcome::Continue(delay) if delay == Duration::from_millis(30_000)
    ));
    assert_eq!(
        state.network_rate,
        Some(NetworkRate {
            received_bytes_per_second: 2_000.0,
            transmitted_bytes_per_second: 1_000.0,
        })
    );

    // First sample containing disk devices asks for a quick follow-up instead of waiting 30s.
    let mut with_io = fourth_linux_snapshot();
    with_io.diagnostics.devices = tterm_core::monitor::metrics::parse_metrics_output(
        "__TTERM_UNAME__ Linux 6\n__TTERM_IO__ sda 10 20 15 20\n",
    )
    .diagnostics
    .devices;
    let outcome = state.apply_sample(with_io, start + Duration::from_secs(4));
    assert!(matches!(
        outcome,
        SampleOutcome::Continue(delay) if delay == Duration::from_millis(INITIAL_FOLLOWUP_MS)
    ));
}

#[gpui_kit::test]
fn non_linux_hosts_hide_processes_and_escape_restores_maximized_panel(cx: &mut TestAppContext) {
    let backend = MockMonitor::new(vec![Ok(mac_snapshot())]);
    let init = view_init(
        backend.clone(),
        config(&["cpu", "network"]),
        true,
        true,
        true,
        None,
    );
    let mut h = Harness::new(cx, init, backend);
    h.pump();
    assert!(h.click(BAR_TOGGLE_ID));
    assert!(!h.shown(MonitorTab::Processes.debug_id()));

    assert!(h.click("monitor-maximize"));
    assert!(h.read(|v| v.maximized));
    h.visual.simulate_keystrokes("escape");
    h.pump();
    assert!(!h.read(|v| v.maximized));
}

#[gpui_kit::test]
fn bar_clicks_preserve_listener_mode_on_other_tabs_and_switch_back_on_net(cx: &mut TestAppContext) {
    let backend = MockMonitor::new(vec![
        Ok(first_linux_snapshot()),
        Ok(second_linux_snapshot()),
    ]);
    let mut init = view_init(
        backend.clone(),
        config(&["cpu", "network"]),
        true,
        true,
        true,
        None,
    );
    init.config.refresh_interval_secs = 60;
    let mut h = Harness::new(cx, init, backend.clone());
    h.pump();
    h.advance(Duration::from_millis(INITIAL_FOLLOWUP_MS));
    assert!(h.click(metric_id(MonitorMetricId::Network)));
    assert!(h.click("monitor-net-2"));
    assert!(h.read(|v| v.network_mode == super::NetworkMode::Listeners));

    // Clicking CPU should not clobber the user's selected Network sub-mode.
    assert!(h.click(metric_id(MonitorMetricId::Cpu)));
    assert_eq!(h.read(|v| v.active_tab), MonitorTab::Cpu);
    assert!(h.read(|v| v.network_mode == super::NetworkMode::Listeners));

    // Return to Network -> Listeners, then click NET in the bar to switch back to Traffic.
    h.update(|v, cx| v.set_active_tab(MonitorTab::Network, cx));
    h.advance(Duration::from_millis(300));
    let before = backend.requests();
    assert!(h.click(metric_id(MonitorMetricId::Network)));
    assert!(h.read(|v| v.network_mode == super::NetworkMode::Traffic));
    h.advance(Duration::from_millis(300));
    assert!(backend.requests() > before);
}

#[test]
fn core_timeline_tracks_per_core_tenths_and_expires_with_timeline() {
    let mut state = MonitorState::new(1_000);
    let start = Instant::now();
    let sample = |u0: u64, i0: u64, u1: u64, i1: u64| {
        let mut s = supported_snapshot(cpu_times(u0 + u1, i0 + i1), network(1_000, 1_000));
        s.cpu_core_times = vec![core_times("cpu0", u0, i0), core_times("cpu1", u1, i1)];
        s
    };
    let _ = state.apply_sample(sample(100, 100, 100, 100), start);
    assert!(state.cores.busiest(6).is_empty());

    let _ = state.apply_sample(sample(180, 120, 120, 180), start + Duration::from_secs(1));
    assert_eq!(state.cores.busiest(6), [0, 1]);
    for (id, value) in [("cpu0", 80.), ("cpu1", 20.)] {
        let mut points = Vec::new();
        state.cores.visit(
            state.cores.slot(id).unwrap(),
            state.timeline.len(),
            |i, v, _| points.push((i, v)),
        );
        assert_eq!(points, [(1, value)]);
    }

    // Jumping past the one-hour window evicts stale per-core snapshots alongside timeline entries.
    let _ = state.apply_sample(
        sample(200, 200, 200, 200),
        start + Duration::from_secs(3605),
    );
    assert!(state.cores.busiest(6).is_empty());
}

#[gpui_kit::test]
fn cpu_panel_toggles_multicore_mode_and_pins_clicked_core(cx: &mut TestAppContext) {
    let mut first = first_linux_snapshot();
    first.cpu_core_times = vec![core_times("cpu0", 100, 100), core_times("cpu1", 100, 100)];
    let mut second = second_linux_snapshot();
    second.cpu_core_times = vec![core_times("cpu0", 190, 110), core_times("cpu1", 110, 190)];
    let mut third = third_linux_snapshot();
    third.cpu_core_times = vec![core_times("cpu0", 280, 120), core_times("cpu1", 120, 280)];
    let backend = MockMonitor::new(vec![Ok(first), Ok(second), Ok(third)]);
    let init = view_init(backend.clone(), config(&["cpu"]), true, true, true, None);
    let mut h = Harness::new(cx, init, backend);
    h.pump();
    h.advance(Duration::from_millis(INITIAL_FOLLOWUP_MS));
    h.advance(Duration::from_secs(5));

    assert!(h.click(metric_id(MonitorMetricId::Cpu)));
    assert!(h.click("monitor-maximize"));
    assert!(h.read(|v| v.state.cpu_chart.show_cores));
    assert!(h.shown("monitor-cpu-total"));
    assert!(h.shown("monitor-cpu-multicore"));
    assert!(h.shown("monitor-cpu-core-cpu0"));

    assert!(h.click("monitor-cpu-core-cpu0"));
    assert_eq!(
        h.read(|v| v.state.cpu_chart.selected_core.clone()),
        Some("cpu0".to_owned())
    );
    assert!(h.shown("monitor-cpu-clear-core"));

    assert!(h.click("monitor-cpu-clear-core"));
    assert_eq!(h.read(|v| v.state.cpu_chart.selected_core.clone()), None);

    assert!(h.click("monitor-cpu-total"));
    assert!(!h.read(|v| v.state.cpu_chart.show_cores));
    assert!(h.click("monitor-cpu-multicore"));
    assert!(h.read(|v| v.state.cpu_chart.show_cores));
}

#[gpui_kit::test]
fn paired_manual_sample_reuses_the_first_process_ranking(cx: &mut TestAppContext) {
    let mut ranked = third_linux_snapshot();
    ranked.diagnostics.rank = Some(super::Rank::Cpu);
    ranked.diagnostics.live = true;
    let backend = MockMonitor::new(vec![
        Ok(first_linux_snapshot()),
        Ok(second_linux_snapshot()),
        Ok(ranked),
        Ok(fourth_linux_snapshot()),
    ]);
    let init = view_init(backend.clone(), config(&["cpu"]), true, true, true, None);
    let mut h = Harness::new(cx, init, backend.clone());
    h.pump();
    h.advance(Duration::from_millis(INITIAL_FOLLOWUP_MS));
    assert!(h.click(metric_id(MonitorMetricId::Cpu)));
    assert!(h.click("monitor-pause"));
    h.update(|v, cx| v.set_active_tab(MonitorTab::Processes, cx));
    let count = backend.requests();
    assert!(h.click("monitor-refresh"));
    h.advance(Duration::from_secs(30));
    assert_eq!(backend.requests(), count + 2);
    let requests = backend.details.lock().unwrap();
    assert_eq!(requests[count].rank, Some(super::Rank::Cpu));
    assert!(requests[count].live && requests[count].refresh);
    assert!(requests[count + 1].counters_only && !requests[count + 1].refresh);
    assert!(requests[count + 1].rank.is_none());
    assert!(h.read(|v| v.snapshot().unwrap().diagnostics.live && v.state.cpu_percent.is_some()));
}

#[gpui_kit::test]
fn local_history_survives_panel_collapse_and_never_requests_a_remote_refresh(
    cx: &mut TestAppContext,
) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    cx.update(|cx| super::archive::install_test_recorder(rt.handle(), Mode::Foreground, cx));
    let backend = MockMonitor::new(vec![
        Ok(first_linux_snapshot()),
        Ok(second_linux_snapshot()),
    ]);
    let init = view_init(backend.clone(), config(&["cpu"]), true, true, true, None);
    let mut h = Harness::new(cx, init, backend.clone());
    h.pump();
    h.advance(Duration::from_millis(INITIAL_FOLLOWUP_MS));
    let before = backend.requests();
    h.update(|v, cx| {
        v.set_active_tab(MonitorTab::Archive, cx);
        v.set_panel_expanded(true, cx);
        assert_eq!(v.details(), super::Details::default());
    });
    let wait = |h: &mut Harness<'_>, id: &str| {
        let start = Instant::now();
        while !h.shown(id) {
            assert!(start.elapsed() < Duration::from_secs(5), "Expected {id}");
            std::thread::yield_now();
            h.pump();
        }
    };
    wait(&mut h, "archive-export");
    assert!(h.click("monitor-maximize"));
    // A server can opt out and then inherit the foreground default again.
    assert!(h.click("archive-toggle"));
    for id in [
        "archive-toggle-0",
        "archive-toggle-1",
        "archive-toggle-2",
        "archive-toggle-3",
    ] {
        assert!(h.shown(id), "missing server recording option {id}");
    }
    assert!(h.click("archive-toggle-1"));
    wait(&mut h, "archive-toggle");
    assert!(!h.shown("archive-retention"));
    assert!(h.shown("archive-export"));
    assert!(h.click("archive-toggle"));
    assert!(h.click("archive-toggle-0"));
    wait(&mut h, "archive-retention");
    assert!(h.click("archive-7d"));
    wait(&mut h, "archive-export");
    assert!(h.click("archive-custom"));
    assert!(h.shown("archive-apply"));
    assert!(h.click("archive-cancel"));
    h.update(|v, cx| {
        v.set_panel_expanded(false, cx);
        v.set_panel_expanded(true, cx);
    });
    wait(&mut h, "archive-export");
    assert!(h.click("monitor-maximize"));
    assert!(h.click("archive-clear"));
    assert!(h.shown("archive-confirm"));
    assert!(h.click("archive-cancel"));
    assert!(h.shown("archive-export"));
    // Clearing from another tab invalidates even a visible, previously loaded page.
    let sibling = h.update(|_, cx| {
        let mut init = view_init(backend.clone(), config(&["cpu"]), true, true, false, None);
        init.target.tab_id = "tab-2".to_owned();
        cx.new(|cx| ServerMonitorView::new(init, cx))
    });
    h.update(|_, cx| {
        sibling.update(cx, |v, cx| {
            v.load_archive(tterm_core::monitor::archive::Change::Clear, cx)
        })
    });
    let start = Instant::now();
    while h.shown("archive-export") {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "Sibling still offers stale CSV"
        );
        std::thread::yield_now();
        h.pump();
    }
    wait(&mut h, "archive-toggle");
    assert!(!h.shown("archive-export"));
    h.advance(Duration::from_millis(500));
    assert_eq!(backend.requests(), before);
}

#[gpui_kit::test]
fn continuous_background_recording_skips_charts_and_stops_on_policy_change(
    cx: &mut TestAppContext,
) {
    use tterm_core::monitor::archive::{Change, identity};
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    cx.update(|cx| super::archive::install_test_recorder(rt.handle(), Mode::Continuous, cx));
    let backend = MockMonitor::new(vec![
        Ok(first_linux_snapshot()),
        Ok(second_linux_snapshot()),
    ]);
    let init = view_init(backend.clone(), config(&["cpu"]), true, true, true, None);
    let key = identity(&init.target.connection).unwrap();
    let mut h = Harness::new(cx, init, backend.clone());
    h.pump();
    h.advance(Duration::from_millis(INITIAL_FOLLOWUP_MS));
    h.update(|v, cx| {
        v.set_panel_expanded(true, cx);
        v.set_active_tab(MonitorTab::Processes, cx);
        v.set_active(false, cx);
    });
    h.pump();
    let n = backend.requests();
    let before = h.read(|v| v.state.timeline.len());
    h.advance(Duration::from_secs(1));
    assert_eq!(backend.requests(), n + 1);
    h.advance(Duration::from_secs(29));
    assert_eq!(backend.requests(), n + 1);
    h.advance(Duration::from_secs(1));
    assert_eq!(backend.requests(), n + 2);
    assert_eq!(h.read(|v| v.state.timeline.len()), before);
    for details in &backend.details.lock().unwrap()[n..] {
        assert!(details.io && details.rank.is_none() && !details.ports && !details.interfaces);
    }
    let recorder = h.update(|_, cx| super::archive::recorder(cx).unwrap());
    let now = chrono::Utc::now().timestamp();
    let page = rt
        .block_on(recorder.query(
            key,
            now - 600,
            now + 1,
            Change::Mode(Some(Mode::Foreground)),
        ))
        .unwrap();
    assert_eq!(page.totals[1].count, before as u64 + 2);
    h.pump();
    h.advance(Duration::from_secs(120));
    assert_eq!(backend.requests(), n + 2);
    h.update(|v, cx| v.set_active(true, cx));
    h.pump();
    assert!(backend.requests() > n + 2);
}

#[gpui_kit::test]
fn hidden_twins_share_a_single_sampler_and_stop_when_disconnected(cx: &mut TestAppContext) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    cx.update(|cx| super::archive::install_test_recorder(rt.handle(), Mode::Continuous, cx));
    let backend = MockMonitor::new(vec![Ok(first_linux_snapshot())]);
    let init = view_init(backend.clone(), config(&["cpu"]), true, false, true, None);
    let mut h = Harness::new(cx, init, backend.clone());
    let sibling = h.update(|_, cx| {
        let mut init = view_init(backend.clone(), config(&["cpu"]), true, false, true, None);
        init.target.tab_id = "second".to_owned();
        cx.new(|cx| ServerMonitorView::new(init, cx))
    });
    h.pump();
    h.advance(Duration::from_secs(15));
    assert_eq!(backend.requests(), 1);
    h.update(|v, cx| {
        v.set_visible(false, cx);
        sibling.update(cx, |s, cx| s.set_connected(false, cx));
    });
    h.advance(Duration::from_secs(120));
    assert_eq!(backend.requests(), 1);
}

#[gpui_kit::test]
fn thirty_slow_background_hosts_leave_the_foreground_ssh_request_unblocked(
    cx: &mut TestAppContext,
) {
    struct Blocked(AtomicUsize);
    impl MonitorBackend for Blocked {
        fn get_snapshot(
            &self,
            _: &ServerMonitorTarget,
            _: super::Details,
        ) -> MonitorSnapshotFuture {
            self.0.fetch_add(1, Ordering::SeqCst);
            Box::pin(std::future::pending())
        }
        fn release_session(&self, _: String, _: u64) -> MonitorReleaseFuture {
            Box::pin(async { Ok(()) })
        }
    }
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    cx.update(|cx| super::archive::install_test_recorder(rt.handle(), Mode::Continuous, cx));
    let backend = MockMonitor::new(vec![Ok(first_linux_snapshot())]);
    let init = view_init(backend.clone(), config(&["cpu"]), true, false, false, None);
    let mut h = Harness::new(cx, init, backend.clone());
    let blocked = Arc::new(Blocked(AtomicUsize::new(0)));
    let hosts = h.update(|_, cx| {
        (0..30)
            .map(|i| {
                let mut init =
                    view_init(backend.clone(), config(&["cpu"]), true, false, true, None);
                init.target.tab_id = format!("tab-{i}");
                init.target
                    .connection
                    .set_host(Some(format!("server-{i}.example")));
                init.backend = blocked.clone();
                cx.new(|cx| ServerMonitorView::new(init, cx))
            })
            .collect::<Vec<_>>()
    });
    h.pump();
    h.advance(Duration::from_secs(31));
    assert_eq!(blocked.0.load(Ordering::SeqCst), 2);
    h.update(|v, cx| {
        v.set_active(true, cx);
        v.set_connected(true, cx);
    });
    h.pump();
    assert_eq!(backend.requests(), 1);
    assert_eq!(h.status(), MonitorStatus::Ready);
    h.update(|_, cx| {
        for host in hosts {
            host.update(cx, |v, cx| v.shutdown(cx))
        }
    });
    h.advance(Duration::from_secs(61));
    assert_eq!(blocked.0.load(Ordering::SeqCst), 2);
}
