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
    releases: Mutex<Vec<(String, u64)>>,
}

impl MockMonitor {
    fn new(results: Vec<Result<ServerMetricsSnapshot, String>>) -> Arc<Self> {
        Arc::new(Self {
            results: Mutex::new(results.into()),
            requests: AtomicUsize::new(0),
            request_nonces: Mutex::new(Vec::new()),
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
    fn get_snapshot(&self, target: ServerMonitorTarget) -> MonitorSnapshotFuture {
        self.requests.fetch_add(1, Ordering::SeqCst);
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
    assert_eq!(state.cpu_core_history.len(), 1);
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
    assert_eq!(state.cpu_core_history.len(), MONITOR_HISTORY_LIMIT);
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
    assert!(state.resuming);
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
    assert!(!state.resuming);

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
fn the_panel_renders_five_tabs_and_clamps_its_height(cx: &mut TestAppContext) {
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

    assert!(harness.click(MonitorTab::Cpu.debug_id()));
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
    assert!((f32::from(header.size.height) - 38.0).abs() < 0.5);
    let body = harness.bounds(PANEL_BODY_ID).expect("the body is drawn");
    assert!((f32::from(body.origin.y) - (f32::from(header.origin.y) + 38.0)).abs() < 0.5);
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
