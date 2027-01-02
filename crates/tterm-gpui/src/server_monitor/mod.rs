//! The SSH server monitor: a status bar, an expandable detail panel and the
//! polling that feeds both.
//!
//! The core crate owns the metric maths and the formatting, so this module
//! only schedules samples, keeps their history and draws them. The window
//! mounts one [`ServerMonitorView`] per SSH tab and forwards the tab's
//! visibility, activity and connection state; the view talks to the host
//! through [`MonitorBackend`], which tests replace with an in-memory answer.

use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, Entity, FocusHandle, Hsla, Pixels, Render, Task,
    Window, div,
};
use tterm_core::config::monitor_metrics::DEFAULT_MONITOR_VISIBLE_METRICS;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::i18n::translate::{TranslationKey, TranslationRequest};
use tterm_core::monitor::compute::MetricSeverity;
use tterm_core::monitor::diagnostics::{Details, Rank};
use tterm_core::monitor::types::ServerMetricsSnapshot;
use tterm_core::monitor::{GetServerMetricsSnapshotInput, ReleaseServerMonitorSessionInput};
use tterm_core::services::AppServices;
use tterm_core::workspace::tab::{TabConnection, TerminalShellType};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use self::panel::{DEFAULT_PANEL_HEIGHT, MAX_PANEL_HEIGHT, MIN_PANEL_HEIGHT, MonitorTab};
use self::state::{MonitorState, MonitorStatus, clamp_refresh_interval_ms};
use crate::locale::{Locale, LocaleGlobal};

#[derive(Clone, Copy, PartialEq, Eq)]
enum NetworkMode {
    Traffic,
    Latency,
    Listeners,
}

pub(crate) mod archive;
pub mod bar;
pub mod charts;
pub mod panel;
pub mod state;
#[cfg(test)]
mod tests;

/// The number of seconds between samples when the user saved none.
pub const DEFAULT_REFRESH_INTERVAL_SECS: u16 = 5;

/// The server monitor's refresh interval and the metrics its bar lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerMonitorConfig {
    /// How long to wait between samples. Clamped to 1..=60 seconds.
    pub refresh_interval_secs: u16,
    /// The metric ids in the order the bar shows them.
    pub visible_metrics: Vec<String>,
}

impl Default for ServerMonitorConfig {
    fn default() -> Self {
        Self {
            refresh_interval_secs: DEFAULT_REFRESH_INTERVAL_SECS,
            visible_metrics: DEFAULT_MONITOR_VISIBLE_METRICS
                .iter()
                .map(|metric| metric.as_str().to_owned())
                .collect(),
        }
    }
}

/// The SSH tab a monitor follows.
#[derive(Clone, Debug, PartialEq)]
pub struct ServerMonitorTarget {
    /// The tab whose monitor session the backend pools.
    pub tab_id: String,
    /// The session generation; a reconnect hands out a new one.
    pub session_nonce: u64,
    /// The profile used for display and forwarding actions.
    pub connection: TabConnection,
}

/// Asks the host for one metrics sample.
pub type MonitorSnapshotFuture =
    Pin<Box<dyn Future<Output = Result<ServerMetricsSnapshot, String>>>>;
/// Asks the host to drop a pooled monitor session.
pub type MonitorReleaseFuture = Pin<Box<dyn Future<Output = Result<(), String>>>>;

/// The host calls a monitor needs. Tests answer from memory.
pub trait MonitorBackend: 'static {
    /// Collects one sample of the target's metrics.
    fn get_snapshot(&self, target: &ServerMonitorTarget, details: Details)
    -> MonitorSnapshotFuture;
    /// Releases the pooled session of the tab whose nonce is given.
    fn release_session(&self, tab_id: String, session_nonce: u64) -> MonitorReleaseFuture;
}

/// The backend that talks to the real host through [`AppServices`].
pub struct LiveMonitorBackend {
    services: Arc<AppServices>,
}

impl LiveMonitorBackend {
    /// Builds the backend over the running application's services.
    pub fn new(services: Arc<AppServices>) -> Self {
        Self { services }
    }
}

impl MonitorBackend for LiveMonitorBackend {
    fn get_snapshot(
        &self,
        target: &ServerMonitorTarget,
        details: Details,
    ) -> MonitorSnapshotFuture {
        let runtime = self.services.shared.runtime.clone();
        let services = Arc::clone(&self.services);
        let tab_id = target.tab_id.clone();
        let session_nonce = target.session_nonce as u32;
        Box::pin(async move {
            // Dropping a Tokio JoinHandle detaches its task. Keep a separate cancellation
            // signal so hiding the view can stop a command already running on the host.
            let (_lifetime, cancel) = tokio::sync::oneshot::channel();
            let input = GetServerMetricsSnapshotInput {
                details,
                tab_id,
                session_nonce,
                connection: None,
                cancel: Some(cancel),
            };
            // GPUI polls its own executor, which has no Tokio reactor, so the
            // monitor channel has to run on the application
            // runtime that owns the network drivers.
            runtime
                .spawn(async move { services.get_server_metrics_snapshot(input).await })
                .await
                .map_err(|error| format!("Server monitor task failed: {error}"))?
        })
    }

    fn release_session(&self, tab_id: String, session_nonce: u64) -> MonitorReleaseFuture {
        let runtime = self.services.shared.runtime.clone();
        let services = Arc::clone(&self.services);
        Box::pin(async move {
            runtime
                .spawn(async move {
                    services
                        .release_server_monitor_session(ReleaseServerMonitorSessionInput {
                            tab_id,
                            session_nonce: Some(session_nonce as u32),
                        })
                        .await
                })
                .await
                .map_err(|error| format!("Server monitor task failed: {error}"))?
        })
    }
}

/// Converts saved fields for standalone clients. Live tab polling never needs credentials.
pub fn connection_options_from_tab(connection: &TabConnection) -> PtyConnectionOptions {
    PtyConnectionOptions {
        connection_type: connection
            .connection_type
            .map(|kind| kind.as_str().to_owned()),
        profile_id: connection.profile_id.clone(),
        profile_name: connection.profile_name.clone(),
        host: connection.host.clone(),
        port: connection.port.and_then(|port| u16::try_from(port).ok()),
        username: connection.username.clone(),
        password: connection.password.clone(),
        ignore_saved_password: connection.ignore_saved_password.unwrap_or(false),
        remember_password: connection.remember_password,
        keepalive_interval_secs: connection
            .keepalive_interval_secs
            .and_then(|secs| u16::try_from(secs).ok()),
        keepalive_count_max: connection
            .keepalive_count_max
            .and_then(|count| u16::try_from(count).ok()),
        private_key_path: connection.private_key_path.clone(),
        private_key_passphrase: connection.private_key_passphrase.clone(),
        certificate_path: connection.certificate_path.clone(),
        auth_method: connection.auth_method.clone(),
        agent_forward: connection.agent_forward.unwrap_or(false),
        jump_hosts: saved_value(connection.jump_hosts.as_ref()),
        encoding: connection.encoding.clone(),
        ssh_shell_integration: connection.ssh_shell_integration,
        session_log: connection.session_log.clone(),
        proxy: saved_value(connection.proxy.as_ref()),
        terminal_shell: connection.terminal_shell.map(shell_name).map(str::to_owned),
        terminal_shell_custom_path: connection.terminal_shell_custom_path.clone(),
        terminal_shell_custom_args: connection.terminal_shell_custom_args.clone(),
        #[cfg(windows)]
        terminal_shell_wsl_distro: connection.terminal_shell_wsl_distro.clone(),
        cwd: connection.cwd.clone(),
        serial: saved_value(connection.serial.as_ref()),
        sftp_sudo: connection.sftp_sudo.unwrap_or(false),
    }
}

/// The stored shell kind as the connection options spell it.
fn shell_name(shell: TerminalShellType) -> &'static str {
    match shell {
        TerminalShellType::Auto => "auto",
        TerminalShellType::Cmd => "cmd",
        TerminalShellType::Powershell => "powershell",
        TerminalShellType::Pwsh => "pwsh",
        TerminalShellType::Wsl => "wsl",
        TerminalShellType::GitBash => "git-bash",
        TerminalShellType::Custom => "custom",
    }
}

/// Reads a saved structured connection field, falling back to its default
/// when the saved value no longer fits the current shape.
fn saved_value<T: serde::de::DeserializeOwned + Default>(value: Option<&serde_json::Value>) -> T {
    value
        .cloned()
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

/// What the monitor bar does when the user copies the host's address, such as
/// showing a toast.
pub type CopyIpHook = Rc<dyn Fn(String, &mut App)>;

/// Prepares an unsaved local forward in the originating workspace.
pub type ForwardHook = Rc<dyn Fn(std::net::SocketAddr, Option<String>, &mut Window, &mut App)>;

/// Opens a mount in the originating tab's SFTP drawer.
pub type MountHook = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// The fields a monitor is built from, grouped so the constructor keeps a
/// readable argument list.
pub struct ServerMonitorInit {
    /// The SSH tab the monitor follows.
    pub target: ServerMonitorTarget,
    /// The refresh interval and bar metric order.
    pub config: ServerMonitorConfig,
    /// The palette the bar and panel draw with.
    pub theme: Theme,
    /// Where samples come from.
    pub backend: Arc<dyn MonitorBackend>,
    /// Whether the monitor bar is shown.
    pub visible: bool,
    /// Whether the tab is in view; polling pauses while it is not.
    pub active: bool,
    /// Whether the SSH session is connected.
    pub connected: bool,
    /// Runs after the host's address reaches the clipboard.
    pub on_copy_ip: Option<CopyIpHook>,
    /// Opens a directory through the window that owns this tab.
    pub open_mount: Option<MountHook>,
    /// Opens the forwarding editor without starting a tunnel.
    pub forward: Option<ForwardHook>,
}

impl ServerMonitorInit {
    /// A monitor for `target` that starts hidden, with the tab in view and
    /// connected, and no copy hook.
    pub fn new(
        target: ServerMonitorTarget,
        config: ServerMonitorConfig,
        theme: Theme,
        backend: Arc<dyn MonitorBackend>,
    ) -> Self {
        Self {
            target,
            config,
            theme,
            backend,
            visible: false,
            active: true,
            connected: true,
            on_copy_ip: None,
            open_mount: None,
            forward: None,
        }
    }
}

/// One SSH tab's server monitor.
pub struct ServerMonitorView {
    archive: archive::Archive,
    /// The tab and generation the samples belong to.
    pub(super) target: ServerMonitorTarget,
    /// The bar's metric order and the polling interval.
    pub(super) config: ServerMonitorConfig,
    /// The palette both views draw with.
    pub(super) theme: Theme,
    /// Whether the window blurs behind the pane, so child surfaces soften.
    pub(super) window_blur: bool,
    /// Whether the view paints its own background at the saved opacity.
    pub(super) window_blur_cells: bool,
    /// The saved content opacity, used by child surfaces over the blur.
    pub(super) window_opacity_percent: u8,
    /// The card's lower corners when the bar sits on its bottom edge.
    pub(super) bottom_radius: Pixels,
    /// Where samples and releases go.
    pub(super) backend: Arc<dyn MonitorBackend>,
    /// The newest sample, its history and whether it is stale.
    pub(super) state: MonitorState,
    /// Whether the monitor is shown for this tab.
    pub(super) visible: bool,
    /// Whether the tab is in view.
    pub(super) active: bool,
    /// Whether the SSH session is connected.
    pub(super) connected: bool,
    /// Whether the detail panel is open.
    pub(super) panel_expanded: bool,
    maximized: bool,
    previous_focus: Option<gpui_kit::WeakFocusHandle>,
    open_mount: Option<MountHook>,
    forward: Option<ForwardHook>,
    network_mode: NetworkMode,
    rank: Rank,
    range_minutes: u64,
    trend_cache: panel::trend::TrendCache,
    hover_sample: Option<std::time::Instant>,
    /// The detail panel's height in logical pixels.
    pub(super) panel_height: f32,
    /// The detail panel's selected tab.
    pub(super) active_tab: MonitorTab,
    /// Runs after the host's address reaches the clipboard.
    pub(super) on_copy_ip: Option<CopyIpHook>,
    /// The language the labels are read in, when startup installed one.
    pub(super) locale: Option<Entity<Locale>>,
    /// The running polling loop.
    pub(super) poll_task: Option<Task<()>>,
    /// The timer that marks the newest sample stale.
    pub(super) stale_task: Option<Task<()>>,
    /// Whether the polling loop should keep going.
    pub(super) polling: bool,
    /// Whether the backend may still hold a session for this target.
    pub(super) session_open: bool,
    /// The generation that newer lifecycle changes invalidate.
    pub(super) generation: u64,
    /// The pointer and height a drag-resize started from.
    pub(super) resize_origin: Option<(f32, f32)>,
    /// The focus handle that claims the resize handle's arrow keys.
    pub(super) resize_focus: FocusHandle,
    /// Focus handle for Escape-to-restore when maximized.
    pub(super) panel_focus: FocusHandle,
}

impl ServerMonitorView {
    /// Builds the monitor and starts polling when it is already on screen.
    pub fn new(init: ServerMonitorInit, cx: &mut Context<Self>) -> Self {
        let ServerMonitorInit {
            target,
            config,
            theme,
            backend,
            visible,
            active,
            connected,
            on_copy_ip,
            open_mount,
            forward,
        } = init;
        let interval_ms = clamp_refresh_interval_ms(config.refresh_interval_secs);
        let locale = LocaleGlobal::get(cx);
        if let Some(locale) = locale.as_ref() {
            cx.observe(locale, |_, _, cx| cx.notify()).detach();
        }
        let mut view = Self {
            archive: archive::Archive::new(&target.connection),
            target,
            config,
            theme,
            window_blur: false,
            window_blur_cells: true,
            window_opacity_percent: 100,
            bottom_radius: Pixels::default(),
            backend,
            state: MonitorState::new(interval_ms),
            visible,
            active,
            connected,
            panel_expanded: false,
            maximized: false,
            previous_focus: None,
            open_mount,
            forward,
            network_mode: NetworkMode::Traffic,
            rank: Rank::Cpu,
            range_minutes: 5,
            trend_cache: Default::default(),
            hover_sample: None,
            panel_height: DEFAULT_PANEL_HEIGHT,
            active_tab: MonitorTab::Overview,
            on_copy_ip,
            locale,
            poll_task: None,
            stale_task: None,
            polling: false,
            session_open: false,
            generation: 0,
            resize_origin: None,
            resize_focus: cx.focus_handle(),
            panel_focus: cx.focus_handle(),
        };
        archive::observe_changes(cx);
        if connected {
            view.start_polling(cx);
        } else {
            view.state.mark_disconnected();
        }
        view
    }

    /// A hidden or replaced connection must not retain a full hour of chart data.
    fn reset_samples(&mut self) {
        self.archive.close();
        self.state.reset_session();
        self.trend_cache = Default::default();
        self.hover_sample = None;
        self.network_mode = NetworkMode::Traffic;
        self.maximized = false;
    }

    /// Shows or hides the monitor bar.
    ///
    /// Hiding cancels polling, clears the history and releases the pooled
    /// session, so a host is not left collecting samples for a hidden bar.
    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        if visible {
            self.reset_samples();
            if !self.connected {
                self.state.mark_disconnected();
            }
            self.start_polling(cx);
        } else {
            self.cancel_polling();
            self.release_session(cx);
            self.reset_samples();
            self.panel_expanded = false;
        }
        cx.notify();
    }

    /// Pauses polling while the tab is out of view without releasing the
    /// session, and resumes it with fresh baselines when the tab returns.
    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active == active {
            return;
        }
        self.active = active;
        self.archive_visibility(cx);
        if active {
            if self.visible && self.connected {
                self.state.mark_resuming();
                self.start_polling(cx);
            }
        } else {
            self.cancel_polling();
        }
        cx.notify();
    }

    /// Stops polling and releases the session while disconnected, and starts
    /// fresh once the SSH session is back.
    pub fn set_connected(&mut self, connected: bool, cx: &mut Context<Self>) {
        if self.connected == connected {
            return;
        }
        self.connected = connected;
        if connected {
            if self.visible {
                self.reset_samples();
                self.start_polling(cx);
            }
        } else {
            self.cancel_polling();
            self.release_session(cx);
            self.reset_samples();
            self.state.mark_disconnected();
            self.panel_expanded = false;
        }
        cx.notify();
    }

    /// Follows an SSH reconnect: releases the old generation, clears every
    /// baseline and starts again on the new one.
    pub fn rebind_session(
        &mut self,
        session_nonce: u64,
        connection: TabConnection,
        connected: bool,
        cx: &mut Context<Self>,
    ) {
        let changed =
            self.target.session_nonce != session_nonce || self.target.connection != connection;
        if !changed {
            self.set_connected(connected, cx);
            return;
        }
        self.connected = connected;
        self.cancel_polling();
        self.release_session(cx);
        self.reset_samples();
        self.archive = archive::Archive::new(&connection);
        self.target = ServerMonitorTarget {
            session_nonce,
            connection,
            ..self.target.clone()
        };
        if !connected {
            self.state.mark_disconnected();
        } else if self.visible {
            self.start_polling(cx);
        }
        cx.notify();
    }

    /// Replaces the refresh interval and the bar's metric order in place.
    pub fn set_config(&mut self, config: ServerMonitorConfig, cx: &mut Context<Self>) {
        let interval_changed = self
            .state
            .set_interval(clamp_refresh_interval_ms(config.refresh_interval_secs));
        self.config = config;
        if interval_changed && !self.state.in_flight && !self.state.paused {
            if self.polling {
                self.cancel_polling();
                self.start_polling(cx);
            } else if let Some(sampled_at) = self.state.last_sample_at {
                self.arm_stale_watchdog(sampled_at, cx);
            }
        }
        cx.notify();
    }

    /// Repaints with a new palette without touching any sample.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        cx.notify();
    }

    /// Applies the window's saved blur, cell background switch and opacity.
    pub fn set_window_appearance(
        &mut self,
        window_blur: bool,
        window_blur_cells: bool,
        opacity_percent: u8,
        cx: &mut Context<Self>,
    ) {
        if self.window_blur == window_blur
            && self.window_blur_cells == window_blur_cells
            && self.window_opacity_percent == opacity_percent
        {
            return;
        }
        self.window_blur = window_blur;
        self.window_blur_cells = window_blur_cells;
        self.window_opacity_percent = opacity_percent;
        cx.notify();
    }

    /// Matches the lower edge of the terminal card without changing the bar height.
    pub(crate) fn set_bottom_radius(&mut self, radius: Pixels, cx: &mut Context<Self>) {
        if self.bottom_radius != radius {
            self.bottom_radius = radius;
            cx.notify();
        }
    }

    /// Whether the monitor bar is shown for this tab.
    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// Whether the detail panel is open.
    pub fn is_panel_expanded(&self) -> bool {
        self.panel_expanded
    }

    /// Whether the detail panel may be opened: the newest sample came from a
    /// host the monitor supports.
    pub fn can_expand(&self) -> bool {
        self.state.status == MonitorStatus::Ready
            && self
                .state
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.supported)
    }

    /// The newest polling status.
    pub fn status(&self) -> &MonitorStatus {
        &self.state.status
    }

    /// The newest sample, when one has arrived.
    pub fn snapshot(&self) -> Option<&ServerMetricsSnapshot> {
        self.state.snapshot.as_ref()
    }

    /// The CPU sparkline's history, oldest first.
    pub fn cpu_history(&self) -> &[f64] {
        &self.state.cpu_history
    }

    /// The network rate history, oldest first.
    pub fn network_history(&self) -> &[tterm_core::monitor::compute::NetworkRate] {
        &self.state.network_history
    }

    /// The interval the next sample is scheduled with, in milliseconds.
    pub fn refresh_interval_ms(&self) -> u64 {
        self.state.interval_ms
    }

    /// Reopens the detail panel on one of its tabs.
    pub fn set_active_tab(&mut self, tab: MonitorTab, cx: &mut Context<Self>) {
        if self.active_tab == tab {
            return;
        }
        self.active_tab = tab;
        self.archive_visibility(cx);
        self.request_details(cx);
        self.hover_sample = None;
        cx.notify();
    }

    /// Opens or closes the detail panel, when its sample supports it.
    pub fn toggle_panel(&mut self, cx: &mut Context<Self>) {
        if self.panel_expanded {
            self.set_panel_expanded(false, cx);
            return;
        }
        if !self.can_expand() {
            return;
        }
        self.set_panel_expanded(true, cx);
    }

    /// Sets whether the detail panel is open, ignoring the request when the
    /// newest sample does not support it.
    pub fn set_panel_expanded(&mut self, expanded: bool, cx: &mut Context<Self>) {
        if expanded && !self.can_expand() {
            return;
        }
        if self.panel_expanded == expanded {
            return;
        }
        self.panel_expanded = expanded;
        self.archive_visibility(cx);
        self.request_details(cx);
        self.hover_sample = None;
        self.maximized = false;
        cx.notify();
    }

    /// Sets the detail panel's height, clamped to the range the layout allows.
    pub fn set_panel_height(&mut self, height: f32, cx: &mut Context<Self>) {
        let height = height.clamp(MIN_PANEL_HEIGHT, MAX_PANEL_HEIGHT);
        if (self.panel_height - height).abs() < f32::EPSILON {
            return;
        }
        self.panel_height = height;
        cx.notify();
    }

    /// Moves the detail panel's height by `delta`, clamped to its range.
    pub fn nudge_panel_height(&mut self, delta: f32, cx: &mut Context<Self>) {
        self.set_panel_height(self.panel_height + delta, cx);
    }

    /// Retries after a failed sample: releases the refused session, clears the
    /// old baselines and polls again immediately.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        self.cancel_polling();
        self.release_session(cx);
        self.reset_samples();
        if self.connected {
            self.start_polling(cx);
        } else {
            self.state.mark_disconnected();
        }
        cx.notify();
    }

    /// Releases the backend's session and cancels every task this view owns,
    /// for a tab that is closing.
    pub fn shutdown(&mut self, cx: &mut Context<Self>) {
        self.cancel_polling();
        self.release_session(cx);
        self.reset_samples();
        self.panel_expanded = false;
        cx.notify();
    }

    /// Copies the host's address and lets the window's hook announce it.
    pub(super) fn copy_ip(&mut self, address: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(address.clone()));
        if let Some(hook) = self.on_copy_ip.clone() {
            hook(address, cx);
        }
    }

    /// Translates one label in the window's current language.
    pub(super) fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.text_with(cx, TranslationRequest::new(key))
    }

    /// Translates one request, falling back to the key when no catalogue
    /// entry could be read.
    pub(super) fn text_with(&self, cx: &App, request: TranslationRequest<'_>) -> String {
        self.locale
            .as_ref()
            .and_then(|locale| locale.read(cx).translate(request).ok())
            .unwrap_or_else(|| request.key.as_str().to_owned())
    }
}

impl ServerMonitorView {
    /// The detail panel, while it is open over a supported sample.
    fn panel_element(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.panel_expanded || !self.visible || !self.can_expand() {
            return None;
        }
        Some(panel::ServerMonitorPanel { view: self }.render(cx))
    }
}

impl Drop for ServerMonitorView {
    fn drop(&mut self) {
        // Dropping a GPUI task cancels it; the backend reaps the pooled
        // session after its idle timeout because no context is available here
        // to ask for an explicit release.
        self.poll_task.take();
        self.stale_task.take();
    }
}

impl Render for ServerMonitorView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.visible {
            return div().into_any_element();
        }
        let panel = self.panel_element(cx);
        let bar = bar::ServerMonitorBar { view: self }.render(cx);
        div()
            .flex_none()
            .when(self.maximized && panel.is_some(), |root| {
                root.absolute()
                    .inset_0()
                    .occlude()
                    .bg(hsla(self.theme.colors.background, 1.0))
                    .track_focus(&self.panel_focus)
                    .on_key_down(
                        cx.listener(|view, event: &gpui_kit::KeyDownEvent, window, cx| {
                            if event.keystroke.key == "escape" {
                                view.restore_panel(window, cx);
                                window.prevent_default();
                                cx.stop_propagation();
                            }
                        }),
                    )
            })
            .flex()
            .flex_col()
            .children(panel)
            .child(bar)
            .into_any_element()
    }
}

/// The shade a severity is drawn in.
pub(super) fn severity_color(severity: MetricSeverity, theme: Theme) -> Hsla {
    let colors = theme.colors;
    match severity {
        MetricSeverity::Muted => hsla(colors.muted_foreground, 1.0),
        MetricSeverity::Normal => hsla(colors.foreground, 1.0),
        MetricSeverity::Warning => hsla(colors.warning, 1.0),
        MetricSeverity::Critical => hsla(colors.destructive, 1.0),
    }
}

/// A percentage as the bar and panel print it, or a dash when it is unknown.
pub(super) fn rounded_percent(value: Option<f64>) -> String {
    match value.filter(|value| value.is_finite()) {
        Some(value) => format!("{}%", value.clamp(0.0, 100.0).round() as i64),
        None => "--".to_owned(),
    }
}
