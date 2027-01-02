//! The server monitor's window wiring, exercised over the production window.
//!
//! Each test opens a real workspace with a local tab and one SSH tab whose
//! monitor answers from an in-memory backend, so the header toggle, the
//! visibility, connection, settings, theme and close lifecycles are the ones
//! the application runs. No test opens a monitor SSH connection.

use std::collections::VecDeque;
use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Wake, Waker};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, MouseButton, TestAppContext, VisualTestContext, px};
use tokio::sync::mpsc::UnboundedReceiver;
use tterm_core::config::AppConfig;
use tterm_core::config::connection_file::ConnectionSettingsEdit;
use tterm_core::config::monitor_metrics::MonitorMetricId;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::events::AppEvent;
use tterm_core::events::ssh::{SshConnectionProgressPayload, SshEvent};
use tterm_core::monitor::compute::INITIAL_FOLLOWUP_MS;
use tterm_core::monitor::types::{CpuTimes, MemoryMetrics, ServerMetricsSnapshot};
use tterm_core::services::AppServices;
use tterm_core::workspace::tab::{ConnectionType, TabConnection};

use crate::app::runtime::{GpuiRuntime, test_runtime};
use crate::app::test_support::quiet_child;
use crate::app::window::connections::connection_header::MONITOR_BUTTON_ID;
use crate::app::window::connections::saved_connections_tests::ensure_storage;
use crate::app::window::session::split_session_tests::make_workspace_with_config_state;
use crate::app::window::*;
use crate::config_state::ConfigState;
use crate::config_state::connection::ConnectionSettingsWriter;
use crate::server_monitor::bar::{BAR_ID, metric_id};
use crate::server_monitor::{
    LiveMonitorBackend, MonitorBackend, MonitorReleaseFuture, MonitorSnapshotFuture,
    ServerMonitorTarget,
};

/// A monitor backend that answers from memory and records what it was asked.
struct MockMonitor {
    results: Mutex<VecDeque<Result<ServerMetricsSnapshot, String>>>,
    requests: AtomicUsize,
    nonces: Mutex<Vec<u64>>,
    releases: Mutex<Vec<(String, u64)>>,
}

impl MockMonitor {
    fn new(results: Vec<Result<ServerMetricsSnapshot, String>>) -> Arc<Self> {
        Arc::new(Self {
            results: Mutex::new(results.into()),
            requests: AtomicUsize::new(0),
            nonces: Mutex::new(Vec::new()),
            releases: Mutex::new(Vec::new()),
        })
    }

    fn requests(&self) -> usize {
        self.requests.load(Ordering::SeqCst)
    }

    fn nonces(&self) -> Vec<u64> {
        self.nonces
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn releases(&self) -> Vec<(String, u64)> {
        self.releases
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl MonitorBackend for MockMonitor {
    fn get_snapshot(
        &self,
        target: &ServerMonitorTarget,
        _details: tterm_core::monitor::diagnostics::Details,
    ) -> MonitorSnapshotFuture {
        self.requests.fetch_add(1, Ordering::SeqCst);
        self.nonces
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(target.session_nonce);
        let result = {
            let mut results = self.results.lock().unwrap_or_else(PoisonError::into_inner);
            if results.len() > 1 {
                results.pop_front()
            } else {
                results.front().cloned()
            }
        }
        .unwrap_or_else(|| Err("the mock has no answer".to_owned()));
        Box::pin(async move { result })
    }

    fn release_session(&self, tab_id: String, session_nonce: u64) -> MonitorReleaseFuture {
        self.releases
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((tab_id, session_nonce));
        Box::pin(async { Ok(()) })
    }
}

/// A supported host sample; the mock repeats it, so polling never stops for
/// a reason of its own.
fn sample() -> ServerMetricsSnapshot {
    ServerMetricsSnapshot {
        supported: true,
        distribution: None,
        kernel: Some("Linux 6.8.0 x86_64".to_owned()),
        cpu_times: Some(CpuTimes {
            user: 100,
            idle: 100,
            ..CpuTimes::default()
        }),
        cpu_percent: Some(42.0),
        cpu_core_times: Vec::new(),
        memory: Some(MemoryMetrics::new(
            8 * 1024 * 1024,
            6 * 1024 * 1024,
            2 * 1024 * 1024,
            1024 * 1024,
        )),
        primary_ip: Some("203.0.113.10".to_owned()),
        disk: None,
        disks: Vec::new(),
        network: None,
        load_average: None,
        uptime_secs: Some(90_061),
        network_latency_ms: Some(42),
        diagnostics: Default::default(),
    }
}

/// The connection an SSH pane's header names. Nothing dials it: the tab is a
/// local shell the test marks as SSH, and the monitor answers from memory.
fn ssh_options() -> PtyConnectionOptions {
    PtyConnectionOptions {
        connection_type: Some("ssh".to_owned()),
        host: Some("127.0.0.1".to_owned()),
        port: Some(1),
        username: Some("user".to_owned()),
        ..PtyConnectionOptions::default()
    }
}

/// The Connection settings writer that answers without touching the file.
fn memory_writer() -> ConnectionSettingsWriter {
    Arc::new(|edit: &ConnectionSettingsEdit| {
        let mut config = AppConfig::default();
        edit.apply_to_config(&mut config)?;
        Ok(config)
    })
}

/// One SSH progress phase for a tab the workspace keyed as `gpui-{tab_id}`.
fn progress(tab_id: usize, phase: &str) -> AppEvent {
    AppEvent::Ssh(SshEvent::ConnectionProgress {
        tab_id: format!("gpui-{tab_id}"),
        payload: SshConnectionProgressPayload::new(phase, phase),
    })
}

struct Harness<'a> {
    _runtime: GpuiRuntime,
    root: Entity<Prototype>,
    visual: &'a mut VisualTestContext,
    backend: Arc<MockMonitor>,
    config: Entity<ConfigState>,
    services: Arc<AppServices>,
}

impl Drop for Harness<'_> {
    fn drop(&mut self) {
        let visual = &mut *self.visual;
        let handle = gpui_kit::VisualContext::window_handle(visual);
        let _ = gpui_kit::AppContext::update_window(visual, handle, |_, window, _| {
            window.remove_window();
        });
    }
}

impl<'a> Harness<'a> {
    fn new(cx: &'a mut TestAppContext) -> Self {
        let mut runtime = test_runtime();
        let events: UnboundedReceiver<AppEvent> = std::mem::replace(
            &mut runtime.events,
            tokio::sync::mpsc::unbounded_channel().1,
        );
        cx.executor().allow_parking();
        cx.update(|cx| {
            gpui_kit::init(cx);
            tterm_terminal_view::view::bind_keys(cx);
        });
        let handle = runtime._runtime.handle().clone();
        let config = cx.update(|cx| {
            cx.new(|_| {
                ConfigState::with_connection_settings_writer(
                    AppConfig::default(),
                    &handle,
                    memory_writer(),
                )
            })
        });
        let services = Arc::clone(&runtime.services);
        let (root, visual) = cx.add_window_view(|_, cx| {
            make_workspace_with_config_state(&runtime, events, quiet_child(), config.clone(), cx)
        });
        visual.update(|window, cx| {
            root.update(cx, |workspace, cx| {
                workspace.initialize_workspace(window, cx)
            })
        });
        let backend = MockMonitor::new(vec![Ok(sample())]);
        visual.update(|_, cx| {
            root.update(cx, |workspace, _| {
                workspace.set_test_monitor_backend(Arc::clone(&backend) as Arc<dyn MonitorBackend>);
            });
        });
        Self {
            _runtime: runtime,
            root,
            visual,
            backend,
            config,
            services,
        }
    }

    /// Opens the SSH tab the monitor tests drive and returns its window id.
    fn open_ssh_tab(&mut self) -> usize {
        let root = self.root.clone();
        self.visual.update(|window, cx| {
            root.update(cx, |workspace, cx| {
                let previous = workspace.visible_ids();
                workspace.tabs.push(|id| {
                    workspace
                        .factory
                        .open(id, quiet_child(), &workspace.ui.locale, cx)
                });
                let opened = workspace.tabs.active_id();
                workspace.splits.open(opened);
                if let Some(binding) = workspace
                    .tabs
                    .get(opened)
                    .and_then(|tab| tab.binding.clone())
                {
                    binding.set_test_sftp_connection(&ssh_options());
                }
                workspace.attach_test_server_monitor(opened, cx);
                workspace.refresh_panes(previous, window, cx);
            });
        });
        self.visual
            .update(|_, cx| self.root.read(cx).tabs.active_id())
    }

    fn select(&mut self, tab_id: usize) {
        let root = self.root.clone();
        self.visual.update(|window, cx| {
            root.update(cx, |workspace, cx| workspace.select_tab(tab_id, window, cx));
        });
        self.pump();
    }

    fn dispatch(&mut self, tab_id: usize, event: AppEvent) -> bool {
        let root = self.root.clone();
        let services = Arc::clone(&self.services);
        let binding = self
            .visual
            .update(|_, cx| {
                root.read(cx)
                    .tabs
                    .get(tab_id)
                    .and_then(|tab| tab.binding.clone())
            })
            .expect("the tab has a live binding");
        self.visual.update(|_, cx| {
            root.update(cx, |workspace, cx| {
                workspace.dispatch_tab_event(&binding, event, &services, cx)
            })
        })
    }

    /// Reports a connected SSH session, which is what enables sampling.
    fn connect(&mut self, tab_id: usize) {
        assert!(self.dispatch(tab_id, progress(tab_id, "ready")));
        self.pump();
    }

    fn pump(&mut self) {
        self.visual.run_until_parked();
        self.render();
    }

    fn render(&mut self) {
        self.visual.update(|window, cx| window.render_frame(cx));
    }

    fn advance(&mut self, duration: Duration) {
        self.visual.executor().advance_clock(duration);
        self.pump();
    }

    fn shown(&mut self, selector: &str) -> bool {
        self.render();
        let selector: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.visual.debug_bounds(selector).is_some()
    }

    fn click(&mut self, selector: &str) -> bool {
        self.render();
        let selector: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let Some(bounds) = self.visual.debug_bounds(selector) else {
            return false;
        };
        let center = bounds.center();
        self.visual
            .simulate_mouse_down(center, MouseButton::Left, Default::default());
        self.visual
            .simulate_mouse_up(center, MouseButton::Left, Default::default());
        self.pump();
        true
    }

    fn monitor_visible(&mut self, tab_id: usize) -> Option<bool> {
        let root = self.root.clone();
        self.visual
            .update(|_, cx| root.read(cx).server_monitor_visible(tab_id, cx))
    }

    fn saved_visible(&mut self, tab_id: usize) -> Option<bool> {
        let root = self.root.clone();
        self.visual.update(|_, cx| {
            root.read(cx)
                .tabs
                .get(tab_id)
                .and_then(|tab| tab.saved.connection.as_ref())
                .and_then(|connection| connection.server_monitor_visible)
        })
    }

    fn interval_ms(&mut self, tab_id: usize) -> u64 {
        let root = self.root.clone();
        self.visual.update(|_, cx| {
            let monitor = root
                .read(cx)
                .tabs
                .get(tab_id)
                .and_then(|tab| tab.server_monitor.clone())
                .expect("the tab owns a monitor");
            monitor.read(cx).refresh_interval_ms()
        })
    }

    fn session_nonce(&mut self, tab_id: usize) -> u64 {
        let root = self.root.clone();
        self.visual.update(|_, cx| {
            u64::from(
                root.read(cx)
                    .tabs
                    .get(tab_id)
                    .and_then(|tab| tab.binding.as_ref())
                    .expect("the tab has a live binding")
                    .scoped_state()
                    .session_nonce(),
            )
        })
    }
}

#[gpui_kit::test]
fn island_monitor_centers_the_visible_row_down_to_the_window_edge(cx: &mut TestAppContext) {
    use crate::app_window::chrome::shell::{ISLANDS_CARD, ISLANDS_FRAME};

    let mut h = Harness::new(cx);
    let ssh = h.open_ssh_tab();
    h.connect(ssh);
    let frame = h.visual.debug_bounds(ISLANDS_FRAME).unwrap();
    let card = h.visual.debug_bounds(ISLANDS_CARD).unwrap();
    let gap = frame.bottom() - card.bottom();
    assert_eq!(gap, px(6.0));
    assert!(h.click(MONITOR_BUTTON_ID));
    h.advance(Duration::from_millis(INITIAL_FOLLOWUP_MS));
    let bar = h.visual.debug_bounds(BAR_ID).unwrap();
    assert_eq!(bar.top(), card.bottom() - px(26.0));
    assert_eq!(bar.bottom(), frame.bottom());
    let center = (bar.top() + frame.bottom()) / 2.0;
    for id in [
        "monitor-server-icon",
        metric_id(MonitorMetricId::Cpu),
        "server-monitor-metric-memory-value",
        "monitor-toggle-icon",
    ] {
        let content = h
            .visual
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("missing {id}"));
        assert_eq!(content.center().y, center, "{id}");
    }
    assert!(h.click(MONITOR_BUTTON_ID));
    assert_eq!(h.visual.debug_bounds(ISLANDS_CARD), Some(card));
}

#[gpui_kit::test]
fn the_header_toggle_shows_the_monitor_and_remembers_the_choice(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    let ssh = harness.open_ssh_tab();
    assert_eq!(
        harness.monitor_visible(ssh),
        Some(false),
        "a new SSH tab starts with its monitor hidden"
    );
    harness.connect(ssh);
    assert_eq!(
        harness.backend.requests(),
        0,
        "a hidden monitor samples nothing"
    );

    assert!(
        harness.click(MONITOR_BUTTON_ID),
        "the SSH header draws the Monitor toggle"
    );
    assert_eq!(harness.monitor_visible(ssh), Some(true));
    assert_eq!(
        harness.saved_visible(ssh),
        Some(true),
        "the tab's saved connection remembers the choice"
    );
    assert!(harness.shown(BAR_ID), "the bar is drawn under the pane");
    let bar = harness.visual.debug_bounds(BAR_ID).expect("monitor bounds");
    harness.visual.update(|window, _| {
        let scale = window.scale_factor();
        let bottom_left = bar.inset(px(0.5)).bottom_left().scale(scale);
        let quads = window.painted_quads();
        let fill = quads
            .iter()
            .find(|quad| {
                quad.bounds == bar.scale(scale)
                    && quad.content_mask.bounds.contains(&bottom_left)
                    && !quad.background.is_transparent()
            })
            .expect("the monitor paints the card's bottom edge");
        assert_eq!(fill.corner_radii.top_left.as_f32(), 0.);
        assert_eq!(fill.corner_radii.bottom_left.as_f32(), 8. * scale);
        assert_eq!(fill.corner_radii.bottom_right.as_f32(), 8. * scale);
    });
    assert!(
        harness.backend.requests() > 0,
        "showing the monitor of a connected tab starts polling"
    );
    harness.advance(Duration::from_millis(INITIAL_FOLLOWUP_MS));
    assert!(harness.backend.requests() > 1);

    assert!(harness.click(MONITOR_BUTTON_ID));
    assert_eq!(harness.monitor_visible(ssh), Some(false));
    assert_eq!(harness.saved_visible(ssh), Some(false));
    assert!(!harness.shown(BAR_ID));
    assert_eq!(
        harness.backend.releases(),
        vec![(format!("gpui-{ssh}"), harness.session_nonce(ssh))],
        "hiding the monitor releases the backend session"
    );
    let requests = harness.backend.requests();
    harness.advance(Duration::from_secs(30));
    assert_eq!(
        harness.backend.requests(),
        requests,
        "a hidden monitor stops polling"
    );
}

#[gpui_kit::test]
fn a_tab_out_of_sight_pauses_polling_without_releasing_the_session(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    let ssh = harness.open_ssh_tab();
    harness.connect(ssh);
    assert!(harness.click(MONITOR_BUTTON_ID));
    assert!(harness.backend.requests() > 0);

    // Another tab in front pauses the monitor but keeps the pooled session.
    harness.select(1);
    let paused = harness.backend.requests();
    harness.advance(Duration::from_secs(30));
    assert_eq!(
        harness.backend.requests(),
        paused,
        "a background tab samples nothing"
    );
    assert!(
        harness.backend.releases().is_empty(),
        "a background tab keeps its pooled session"
    );
    harness.select(ssh);
    assert!(
        harness.backend.requests() > paused,
        "returning to the tab resumes polling"
    );

    // The Settings page covers the panes the same way.
    let settings_paused = harness.backend.requests();
    let root = harness.root.clone();
    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| workspace.open_settings(window, cx));
    });
    harness.advance(Duration::from_secs(30));
    assert_eq!(harness.backend.requests(), settings_paused);
    assert!(harness.backend.releases().is_empty());
    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| workspace.close_settings(window, cx));
    });
    harness.pump();
    assert!(
        harness.backend.requests() > settings_paused,
        "closing Settings resumes the monitor"
    );

    // So does the Port Forwarding page.
    let tunnel_paused = harness.backend.requests();
    let root = harness.root.clone();
    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| workspace.open_tunnel_page(window, cx));
    });
    harness.advance(Duration::from_secs(30));
    assert_eq!(harness.backend.requests(), tunnel_paused);
    assert!(harness.backend.releases().is_empty());
    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| workspace.close_tunnel_page(window, cx));
    });
    harness.pump();
    assert!(
        harness.backend.requests() > tunnel_paused,
        "closing Port Forwarding resumes the monitor"
    );
}

#[gpui_kit::test]
fn a_dropped_connection_stops_polling_and_a_ready_restarts_it(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    let ssh = harness.open_ssh_tab();
    harness.connect(ssh);
    assert!(harness.click(MONITOR_BUTTON_ID));
    assert!(harness.backend.requests() > 0);
    let nonce = harness.session_nonce(ssh);

    assert!(harness.dispatch(ssh, progress(ssh, "retry_exhausted")));
    // The release is a detached task, so the window has to drain it before
    // the backend records the call.
    harness.pump();
    assert_eq!(
        harness.backend.releases(),
        vec![(format!("gpui-{ssh}"), nonce)],
        "a dropped connection releases its monitor session"
    );
    let dropped = harness.backend.requests();
    harness.advance(Duration::from_secs(30));
    assert_eq!(
        harness.backend.requests(),
        dropped,
        "a disconnected tab samples nothing"
    );

    harness.connect(ssh);
    assert!(
        harness.backend.requests() > dropped,
        "the ready connection polls again"
    );
    assert_eq!(harness.monitor_visible(ssh), Some(true));
}

#[gpui_kit::test]
fn an_accepted_connection_edit_reaches_every_open_monitor(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    let ssh = harness.open_ssh_tab();
    harness.connect(ssh);
    assert!(harness.click(MONITOR_BUTTON_ID));
    assert_eq!(harness.interval_ms(ssh), 5_000);
    assert!(harness.shown(metric_id(MonitorMetricId::Cpu)));

    let edit = ConnectionSettingsEdit {
        monitor_refresh_interval_secs: Some(20),
        monitor_visible_metrics: Some(vec![MonitorMetricId::Uptime.as_str().to_owned()]),
        ..ConnectionSettingsEdit::default()
    };
    let config = harness.config.clone();
    harness.visual.update(|_, cx| {
        config.update(cx, |state, cx| {
            drop(state.save_connection_settings(edit, cx));
        });
    });
    let deadline = Instant::now() + Duration::from_secs(20);
    while harness.interval_ms(ssh) != 20_000 {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the saved Connection settings"
        );
        harness.visual.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
    harness.pump();
    assert!(
        harness.shown(metric_id(MonitorMetricId::Uptime)),
        "the bar follows the new metric list"
    );
    assert!(
        !harness.shown(metric_id(MonitorMetricId::Cpu)),
        "a metric the user removed is no longer drawn"
    );
}

#[gpui_kit::test]
fn a_theme_change_repaints_the_monitor_and_closing_the_tab_releases_it(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    let ssh = harness.open_ssh_tab();
    harness.connect(ssh);
    assert!(harness.click(MONITOR_BUTTON_ID));
    assert!(harness.shown(BAR_ID));
    let nonce = harness.session_nonce(ssh);

    let root = harness.root.clone();
    let dark = harness.visual.update(|_, cx| !root.read(cx).system_dark);
    harness.visual.update(|_, cx| {
        root.update(cx, |workspace, cx| {
            workspace.set_system_dark_for_test(dark, cx)
        });
    });
    harness.pump();
    assert!(
        harness.shown(BAR_ID),
        "the bar is redrawn with the new palette"
    );
    let themed = harness.backend.requests();
    harness.advance(Duration::from_secs(30));
    assert!(
        harness.backend.requests() > themed,
        "a theme change does not disturb polling"
    );

    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| workspace.close_tab(ssh, window, cx));
    });
    harness.pump();
    assert!(
        harness
            .backend
            .releases()
            .iter()
            .any(|(_, released)| *released == nonce),
        "closing the tab releases its monitor session"
    );
    let closed = harness.backend.requests();
    harness.advance(Duration::from_secs(30));
    assert_eq!(
        harness.backend.requests(),
        closed,
        "a closed tab's monitor stops polling"
    );
    assert!(harness.backend.nonces().contains(&nonce));
}

/// Polls a future on the current thread without entering any Tokio runtime.
///
/// The regression test needs the plain-thread context GPUI's executor gives a
/// spawned task; `Runtime::block_on` would enter a runtime and hide the bug.
fn block_on<F: Future>(future: F) -> F::Output {
    struct Unpark(std::thread::Thread);

    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }

    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
        std::thread::park();
    }
}

#[test]
fn the_live_backend_polls_outside_a_tokio_runtime() {
    // Keep the test services in the binary's shared isolated config directory.
    ensure_storage();
    let runtime = test_runtime();
    let backend = Arc::new(LiveMonitorBackend::new(Arc::clone(&runtime.services)));

    // A plain thread has no Tokio context, exactly like the executor GPUI
    // spawns onto, so a backend that opens its SSH connection on the caller's
    // thread panics with "there is no reactor running" here.
    let worker = std::thread::spawn(move || {
        let mut connection = TabConnection::default();
        connection.set_connection_type(Some(ConnectionType::Ssh));
        connection.set_host(Some("127.0.0.1".to_owned()));
        connection.set_port(Some(1));
        connection.set_username(Some("monitor-test".to_owned()));
        connection.set_ignore_saved_password(Some(true));
        let target = ServerMonitorTarget {
            tab_id: "live-monitor".to_owned(),
            session_nonce: 11,
            connection,
        };
        let snapshot = block_on(backend.get_snapshot(&target, Default::default()));
        let release = block_on(backend.release_session("live-monitor".to_owned(), 11));
        (snapshot, release)
    });

    let (snapshot, release) = worker
        .join()
        .expect("the live backend must not panic off the Tokio runtime");
    let error = snapshot.expect_err("the terminal is already gone");
    assert_eq!(
        error, "SSH terminal closed",
        "a late poll must not dial the host"
    );
    assert!(
        !error.contains("there is no reactor running"),
        "Tokio's reactor was missing while the sample ran: {error}"
    );
    release.expect("releasing a session that was never opened succeeds");
}
