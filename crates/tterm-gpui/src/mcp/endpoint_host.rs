//! Long-lived owner of the local MCP endpoint and its window snapshot pump.
//!
//! The controller keeps the pump alive for the window even while MCP is off,
//! starts and stops the listener off the UI thread, and exposes the state the
//! settings page and later activity UI need: listening state, last start
//! error, connected clients, activity snapshot, grant revocation, per-client
//! disconnect and disconnect all.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use gpui_kit::{App, Global};
use tterm_core::config::mcp_file::load_mcp_settings_in;
use tterm_core::mcp::ToolClass;
use tterm_core::services::AppServices;
use tterm_mcp::endpoint::EndpointServer;
use tterm_mcp::endpoint::activity::{ActivityGrant, McpActivity, McpActivitySnapshot};
use tterm_mcp::endpoint::registry::ConnectedClient;
use tterm_platform::native::run_blocking;

use super::backend::GpuiMcpBackend;
use super::pump::PumpHandle;

struct HostState {
    server: Option<EndpointServer>,
    backend: Option<Arc<GpuiMcpBackend>>,
    enabled: bool,
    last_start_error: Option<String>,
}

/// Starts, stops and reports on the window's MCP endpoint.
pub(crate) struct McpEndpointHost {
    services: Arc<AppServices>,
    pump: PumpHandle,
    identifier: String,
    config_dir: PathBuf,
    cache_dir: PathBuf,
    activity: Arc<McpActivity>,
    operation: tokio::sync::Mutex<()>,
    state: Mutex<HostState>,
}

struct EndpointHostGlobal(Arc<McpEndpointHost>);

impl Global for EndpointHostGlobal {}

impl McpEndpointHost {
    /// Builds the controller around the window's services and snapshot pump.
    pub(crate) fn new(services: Arc<AppServices>, pump: PumpHandle) -> Self {
        let identifier = services.shared.identity.identifier.clone();
        let config_dir = services.shared.paths.config_dir.clone();
        let cache_dir = services.shared.paths.cache_dir.clone();
        Self {
            services,
            pump,
            identifier,
            config_dir,
            cache_dir,
            activity: Arc::new(McpActivity::new()),
            operation: tokio::sync::Mutex::new(()),
            state: Mutex::new(HostState {
                server: None,
                backend: None,
                enabled: false,
                last_start_error: None,
            }),
        }
    }

    /// Installs this controller in the app's global state.
    pub(crate) fn install(cx: &mut App, host: Arc<Self>) {
        cx.set_global(EndpointHostGlobal(host));
    }

    /// Returns the controller installed for this app, when startup installed one.
    pub(crate) fn from_app(cx: &App) -> Option<Arc<Self>> {
        cx.try_global::<EndpointHostGlobal>()
            .map(|global| Arc::clone(&global.0))
    }

    /// Starts the endpoint when the saved master switch is on.
    pub(crate) async fn start_if_enabled(&self) -> Result<(), String> {
        self.start_inner(true).await
    }

    /// Starts the endpoint using the current saved limits.
    ///
    /// Calling this while the endpoint is already listening keeps the running
    /// listener. Calling it is the settings page's master-switch action.
    pub(crate) async fn start(&self) -> Result<(), String> {
        self.start_inner(false).await
    }

    async fn start_inner(&self, require_enabled: bool) -> Result<(), String> {
        let _operation = self.operation.lock().await;
        if lock(&self.state).server.is_some() {
            return Ok(());
        }
        let identifier = self.identifier.clone();
        let config_dir = self.config_dir.clone();
        let cache_dir = self.cache_dir.clone();
        let services = Arc::clone(&self.services);
        let pump = self.pump.clone();
        let activity = Arc::clone(&self.activity);
        let started = run_blocking(move || {
            let settings = load_mcp_settings_in(&config_dir)?;
            if require_enabled && !settings.enabled {
                return Ok((None, false));
            }
            let cleanup_dir = config_dir.clone();
            let (server, backend) = crate::mcp::startup::start_endpoint(
                identifier,
                cache_dir,
                services,
                pump,
                settings.limits,
                activity,
            )?;
            let _ = super::audit::cleanup_for_config(&cleanup_dir);
            Ok((Some((server, backend)), settings.enabled))
        })
        .await;
        match started {
            Ok((Some((server, backend)), enabled)) => {
                let mut state = lock(&self.state);
                state.server = Some(server);
                state.backend = Some(backend);
                state.enabled = enabled;
                state.last_start_error = None;
                Ok(())
            }
            Ok((None, enabled)) => {
                lock(&self.state).enabled = enabled;
                Ok(())
            }
            Err(error) => {
                lock(&self.state).last_start_error = Some(error.clone());
                Err(error)
            }
        }
    }

    /// Stops the endpoint and releases MCP resources off the UI thread.
    ///
    /// Calling this while the endpoint is already stopped succeeds.
    pub(crate) async fn stop(&self) -> Result<(), String> {
        self.shutdown_inner(false).await
    }

    /// Disconnects every client, cancels calls and approvals, clears grants,
    /// closes the MCP pools, stops the endpoint and writes the master switch
    /// off in `mcp.json`.
    pub(crate) async fn disconnect_all(&self) -> Result<(), String> {
        self.shutdown_inner(true).await
    }

    async fn shutdown_inner(&self, persist_off: bool) -> Result<(), String> {
        let _operation = self.operation.lock().await;
        let (server, backend) = {
            let mut state = lock(&self.state);
            let server = state.server.take();
            let backend = state.backend.take();
            if persist_off || server.is_some() {
                state.enabled = false;
            }
            (server, backend)
        };
        // Cancel every in-progress call first so a held command unwinds before
        // its connection is closed.
        self.activity.cancel_all_calls();
        if let Some(backend) = &backend {
            backend.cancel_pending_approvals();
            backend.clear_grants();
        } else {
            self.activity.clear_all_grants();
        }
        if let Some(backend) = &backend {
            let runtime = self.services.shared.runtime.clone();
            let backend = Arc::clone(backend);
            runtime
                .spawn(async move {
                    backend.close_pools().await;
                })
                .await
                .map_err(|error| format!("Failed to close the MCP pools: {error}"))?;
        }
        if let Some(server) = server {
            run_blocking(move || {
                let mut server = server;
                server.stop();
                Ok(())
            })
            .await?;
        }
        self.activity.clear_calls();
        if persist_off {
            let config_dir = self.config_dir.clone();
            run_blocking(move || {
                crate::settings::mcp::operations::save_enabled(&config_dir, false, false)?;
                Ok(())
            })
            .await?;
        }
        Ok(())
    }

    /// Whether the endpoint listener is currently running.
    pub(crate) fn is_listening(&self) -> bool {
        lock(&self.state)
            .server
            .as_ref()
            .is_some_and(EndpointServer::is_listening)
    }

    /// The error from the last failed start attempt, cleared on success.
    pub(crate) fn last_start_error(&self) -> Option<String> {
        lock(&self.state).last_start_error.clone()
    }

    /// A snapshot of the clients currently connected to the endpoint.
    pub(crate) fn clients(&self) -> Vec<ConnectedClient> {
        match lock(&self.state).server.as_ref() {
            Some(server) => server.clients(),
            None => Vec::new(),
        }
    }

    /// A UI-readable snapshot of enabled state, clients, active calls and
    /// active temporary grants.
    pub(crate) fn activity_snapshot(&self) -> McpActivitySnapshot {
        let state = lock(&self.state);
        match state.server.as_ref() {
            Some(server) => server.activity_snapshot(state.enabled),
            None => self.activity.snapshot(state.enabled, false, Vec::new()),
        }
    }

    /// Active temporary grants, with expired grants already pruned.
    pub(crate) fn active_grants(&self) -> Vec<ActivityGrant> {
        match lock(&self.state).backend.as_ref() {
            Some(backend) => backend.list_active_grants(),
            None => self.activity.list_active_grants(),
        }
    }

    /// Revokes one temporary grant identified by connection, host and class.
    pub(crate) fn revoke_grant(
        &self,
        connection_id: &str,
        host_id: &str,
        tool_class: ToolClass,
    ) -> bool {
        match lock(&self.state).backend.as_ref() {
            Some(backend) => backend.revoke_grant(connection_id, host_id, tool_class),
            None => self
                .activity
                .revoke_grant(connection_id, host_id, tool_class),
        }
    }

    /// Cancels every running background job, for example when exec is turned off.
    pub(crate) fn cancel_all_jobs(&self) {
        if let Some(backend) = lock(&self.state).backend.as_ref() {
            backend.cancel_all_jobs();
        }
    }

    /// Closes one client connection and leaves the listener running.
    pub(crate) fn disconnect_client(&self, connection_id: &str) -> bool {
        for grant in self.active_grants() {
            if grant.connection_id == connection_id {
                self.revoke_grant(connection_id, &grant.host_id, grant.tool_class);
            }
        }
        match lock(&self.state).server.as_ref() {
            Some(server) => server.disconnect_client(connection_id),
            None => false,
        }
    }

    #[cfg(test)]
    pub(crate) fn test_activity(&self) -> Arc<McpActivity> {
        Arc::clone(&self.activity)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}
