//! Periodic status refresh while the AI access settings page is open.
//!
//! The endpoint also changes from the title bar and tray, so the page polls the
//! installed controller and reconciles the saved master switch with `mcp.json`
//! without ever copying the controller's transient enabled flag.

use std::time::Duration;

use gpui_kit::Context;
use tterm_core::config::mcp_file::load_mcp_settings_in;
use tterm_mcp::endpoint::activity::McpActivitySnapshot;
use tterm_mcp::endpoint::registry::ConnectedClient;
use tterm_platform::native::run_blocking;

use crate::mcp::endpoint_host::{McpEndpointHost, RemoteEndpointStatus};

use super::McpSetting;
use super::state::McpSettingState;

/// How often the open settings page refreshes the endpoint status.
pub(crate) const REFRESH_INTERVAL: Duration = Duration::from_secs(1);

/// The parts of the page state that come from the endpoint controller.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LiveStatus {
    pub(crate) endpoint_available: bool,
    pub(crate) listening: bool,
    pub(crate) last_start_error: Option<String>,
    pub(crate) clients: Vec<ConnectedClient>,
    pub(crate) activity: Option<McpActivitySnapshot>,
    pub(crate) remote_status: RemoteEndpointStatus,
}

impl LiveStatus {
    /// Reads one consistent view of the installed controller, if any.
    pub(crate) fn read(host: Option<&McpEndpointHost>) -> Self {
        match host {
            Some(host) => Self {
                endpoint_available: true,
                listening: host.is_listening(),
                last_start_error: host.last_start_error(),
                clients: host.clients(),
                activity: Some(host.activity_snapshot()),
                remote_status: host.remote_status(),
            },
            None => Self {
                endpoint_available: false,
                listening: false,
                last_start_error: None,
                clients: Vec::new(),
                activity: None,
                remote_status: RemoteEndpointStatus::default(),
            },
        }
    }

    /// The controller's own enabled flag, which can be transiently wrong.
    pub(crate) fn host_enabled(&self) -> Option<bool> {
        self.activity.as_ref().map(|activity| activity.enabled)
    }

    /// Copies the status into the page state and reports whether it changed.
    pub(crate) fn apply_if_changed(self, state: &mut McpSettingState) -> bool {
        let changed = state.endpoint_available != self.endpoint_available
            || state.listening != self.listening
            || state.last_start_error != self.last_start_error
            || state.clients != self.clients
            || state.activity != self.activity
            || state.remote_status != self.remote_status;
        if changed {
            state.endpoint_available = self.endpoint_available;
            state.listening = self.listening;
            state.last_start_error = self.last_start_error;
            state.clients = self.clients;
            state.activity = self.activity;
            state.remote_status = self.remote_status;
        }
        changed
    }
}

/// Whether this tick should reload `mcp.json` to reconcile the master switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EnabledSyncDecision {
    Skip,
    Reload,
}

/// Decides whether a disk reload is needed, never while saving or already busy.
pub(crate) fn enabled_sync_decision(
    saved_enabled: Option<bool>,
    host_enabled: Option<bool>,
    saving: bool,
    reload_in_flight: bool,
) -> EnabledSyncDecision {
    if saving || reload_in_flight {
        return EnabledSyncDecision::Skip;
    }
    match (saved_enabled, host_enabled) {
        (Some(saved), Some(host)) if saved != host => EnabledSyncDecision::Reload,
        _ => EnabledSyncDecision::Skip,
    }
}

/// Whether a completed reload is still safe to apply.
pub(crate) fn reload_result_is_current(
    result_generation: u64,
    current_generation: u64,
    result_revision: u64,
    current_revision: u64,
    saving: bool,
) -> bool {
    result_generation == current_generation && result_revision == current_revision && !saving
}

/// Applies only the reloaded master switch and reports whether it changed.
pub(crate) fn apply_reloaded_enabled(
    settings_enabled: Option<bool>,
    loaded_enabled: bool,
) -> Option<bool> {
    let saved = settings_enabled?;
    (saved != loaded_enabled).then_some(loaded_enabled)
}

impl McpSetting {
    /// Starts the once-a-second status loop for a freshly opened page.
    pub(super) fn start_live_status(&mut self, cx: &mut Context<Self>) {
        if self.live_task.is_some() {
            return;
        }
        let generation = self.generation;
        let task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(REFRESH_INTERVAL).await;
                let alive = this.update(cx, |this, cx| {
                    if !this.open || this.generation != generation {
                        return false;
                    }
                    this.live_tick(cx);
                    true
                });
                if !matches!(alive, Ok(true)) {
                    break;
                }
            }
        });
        self.live_task = Some(task);
    }

    /// Drops the status loop when the page closes.
    pub(super) fn stop_live_status(&mut self) {
        self.live_task = None;
    }

    fn live_tick(&mut self, cx: &mut Context<Self>) {
        let host = McpEndpointHost::from_app(cx);
        let status = LiveStatus::read(host.as_deref());
        let host_enabled = status.host_enabled();
        if status.apply_if_changed(&mut self.state) {
            cx.notify();
        }
        self.sync_enabled_from_disk(host_enabled, cx);
    }

    fn sync_enabled_from_disk(&mut self, host_enabled: Option<bool>, cx: &mut Context<Self>) {
        let saved_enabled = self
            .state
            .settings
            .as_ref()
            .map(|settings| settings.enabled);
        let decision = enabled_sync_decision(
            saved_enabled,
            host_enabled,
            self.state.saving,
            self.reload_in_flight,
        );
        if decision != EnabledSyncDecision::Reload {
            return;
        }
        self.reload_enabled_from_disk(cx);
    }

    fn reload_enabled_from_disk(&mut self, cx: &mut Context<Self>) {
        self.reload_in_flight = true;
        let generation = self.generation;
        let revision = self.revision;
        let config_dir = self.config_dir.clone();
        cx.spawn(async move |this, cx| {
            let result = run_blocking(move || load_mcp_settings_in(&config_dir)).await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation || !this.open {
                    return;
                }
                this.reload_in_flight = false;
                if !reload_result_is_current(
                    generation,
                    this.generation,
                    revision,
                    this.revision,
                    this.state.saving,
                ) {
                    return;
                }
                let Ok(loaded) = result else {
                    return;
                };
                let current = this
                    .state
                    .settings
                    .as_ref()
                    .map(|settings| (settings.enabled, settings.remote_access.enabled));
                let Some((saved_enabled, saved_remote)) = current else {
                    return;
                };
                let next_enabled = apply_reloaded_enabled(Some(saved_enabled), loaded.enabled);
                let next_remote = (loaded.remote_access.enabled != saved_remote)
                    .then_some(loaded.remote_access.enabled);
                if next_enabled.is_none() && next_remote.is_none() {
                    return;
                }
                if let Some(settings) = this.state.settings.as_mut() {
                    if let Some(next) = next_enabled {
                        settings.enabled = next;
                    }
                    if let Some(next) = next_remote {
                        settings.remote_access.enabled = next;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}
