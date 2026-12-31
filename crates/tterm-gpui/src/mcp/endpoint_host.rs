//! Long-lived owner of the local MCP endpoint and its window snapshot pump.
//!
//! The controller keeps the pump alive for the window even while MCP is off,
//! starts and stops the listener off the UI thread, and exposes the state the
//! settings page and later activity UI need: listening state, last start
//! error, connected clients, activity snapshot, grant revocation, per-client
//! disconnect and disconnect all.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use gpui_kit::{App, Global};
use tterm_core::config::mcp_file::{
    McpLimits, McpRemoteAccess, load_mcp_settings_in, save_mcp_settings_in,
};
use tterm_core::mcp::ToolClass;
use tterm_core::mcp::remote_token::load_or_create_remote_token_in;
use tterm_core::services::AppServices;
use tterm_mcp::backend::McpBackend;
use tterm_mcp::endpoint::EndpointServer;
use tterm_mcp::endpoint::activity::{
    ActivityClient, ActivityGrant, McpActivity, McpActivitySnapshot,
};
use tterm_mcp::endpoint::http::HttpEndpointServer;
use tterm_mcp::endpoint::registry::ConnectedClient;
use tterm_platform::native::run_blocking;

use super::backend::GpuiMcpBackend;
use super::pump::PumpHandle;
use super::startup::RemoteEndpointStart;

struct HostState {
    server: Option<EndpointServer>,
    remote_server: Option<HttpEndpointServer>,
    remote_url: Option<String>,
    last_remote_error: Option<String>,
    backend: Option<Arc<GpuiMcpBackend>>,
    enabled: bool,
    last_start_error: Option<String>,
}

/// Snapshot of the optional loopback HTTP remote listener.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RemoteEndpointStatus {
    /// Whether the loopback HTTP listener is currently accepting requests.
    pub listening: bool,
    /// The listening URL, such as `http://127.0.0.1:3847/mcp`, when listening.
    pub url: Option<String>,
    /// The last start error for the remote listener, when one occurred.
    pub last_error: Option<String>,
}

struct StartedEndpoint {
    server: EndpointServer,
    backend: Arc<GpuiMcpBackend>,
    remote_server: Option<HttpEndpointServer>,
    remote_url: Option<String>,
    last_remote_error: Option<String>,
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
                remote_server: None,
                remote_url: None,
                last_remote_error: None,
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
            let local_activity = Arc::clone(&activity);
            let (server, backend) = crate::mcp::startup::start_endpoint(
                identifier,
                cache_dir,
                services,
                pump,
                settings.limits.clone(),
                local_activity,
            )?;
            let _ = super::audit::cleanup_for_config(&cleanup_dir);
            let mut remote_server = None;
            let mut remote_url = None;
            let mut last_remote_error = None;
            if settings.enabled && settings.remote_access.enabled {
                let trait_backend: Arc<dyn McpBackend> = backend.clone();
                match start_remote(
                    &config_dir,
                    &settings.remote_access,
                    trait_backend,
                    settings.limits,
                    activity,
                ) {
                    Ok(remote) => {
                        remote_url = Some(remote.url());
                        remote_server = Some(remote);
                    }
                    Err(error) => last_remote_error = Some(error),
                }
            }
            Ok((
                Some(StartedEndpoint {
                    server,
                    backend,
                    remote_server,
                    remote_url,
                    last_remote_error,
                }),
                settings.enabled,
            ))
        })
        .await;
        match started {
            Ok((Some(started), enabled)) => {
                let mut state = lock(&self.state);
                state.server = Some(started.server);
                state.backend = Some(started.backend);
                state.remote_server = started.remote_server;
                state.remote_url = started.remote_url;
                state.last_remote_error = started.last_remote_error;
                state.enabled = enabled;
                state.last_start_error = None;
                Ok(())
            }
            Ok((None, enabled)) => {
                let mut state = lock(&self.state);
                state.enabled = enabled;
                state.remote_url = None;
                state.last_remote_error = None;
                Ok(())
            }
            Err(error) => {
                lock(&self.state).last_start_error = Some(error.clone());
                Err(error)
            }
        }
    }

    /// Reconciles the loopback HTTP remote listener with the saved settings.
    pub(crate) async fn reconcile_remote(&self) -> Result<(), String> {
        let _operation = self.operation.lock().await;
        let old_remote = {
            let mut state = lock(&self.state);
            let old = state.remote_server.take();
            state.remote_url = None;
            state.last_remote_error = None;
            old
        };
        let config_dir = self.config_dir.clone();
        let settings = match run_blocking(move || {
            if let Some(mut server) = old_remote {
                server.stop();
            }
            load_mcp_settings_in(&config_dir)
        })
        .await
        {
            Ok(settings) => settings,
            Err(error) => {
                lock(&self.state).last_remote_error = Some(error.clone());
                return Err(error);
            }
        };
        if !settings.enabled || !settings.remote_access.enabled {
            return Ok(());
        }
        let backend = lock(&self.state).backend.clone();
        let Some(backend) = backend else {
            return Ok(());
        };
        let config_dir = self.config_dir.clone();
        let activity = Arc::clone(&self.activity);
        let trait_backend: Arc<dyn McpBackend> = backend;
        let limits = settings.limits;
        let started = run_blocking(move || {
            start_remote(
                &config_dir,
                &settings.remote_access,
                trait_backend,
                limits,
                activity,
            )
        })
        .await;
        match started {
            Ok(server) => {
                let mut state = lock(&self.state);
                state.remote_url = Some(server.url());
                state.remote_server = Some(server);
                state.last_remote_error = None;
                Ok(())
            }
            Err(error) => {
                lock(&self.state).last_remote_error = Some(error.clone());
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
        let (server, remote_server, backend) = {
            let mut state = lock(&self.state);
            let server = state.server.take();
            let remote_server = state.remote_server.take();
            state.remote_url = None;
            state.last_remote_error = None;
            let backend = state.backend.take();
            if persist_off || server.is_some() || remote_server.is_some() {
                state.enabled = false;
            }
            (server, remote_server, backend)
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
        if server.is_some() || remote_server.is_some() {
            run_blocking(move || {
                if let Some(mut remote) = remote_server {
                    remote.stop();
                }
                if let Some(mut server) = server {
                    server.stop();
                }
                Ok(())
            })
            .await?;
        }
        self.activity.clear_calls();
        if persist_off {
            let config_dir = self.config_dir.clone();
            run_blocking(move || {
                let mut settings = load_mcp_settings_in(&config_dir)?;
                settings.enabled = false;
                settings.remote_access.enabled = false;
                save_mcp_settings_in(&config_dir, &settings)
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

    /// A snapshot of the optional remote listener state.
    pub(crate) fn remote_status(&self) -> RemoteEndpointStatus {
        let state = lock(&self.state);
        RemoteEndpointStatus {
            listening: state.remote_server.is_some(),
            url: state.remote_url.clone(),
            last_error: state.last_remote_error.clone(),
        }
    }

    /// A snapshot of the clients currently connected to either endpoint.
    pub(crate) fn clients(&self) -> Vec<ConnectedClient> {
        let state = lock(&self.state);
        collect_clients(&state)
    }

    /// A UI-readable snapshot of enabled state, clients, active calls and
    /// active temporary grants.
    pub(crate) fn activity_snapshot(&self) -> McpActivitySnapshot {
        let state = lock(&self.state);
        let listening = state
            .server
            .as_ref()
            .is_some_and(EndpointServer::is_listening);
        let clients = collect_clients(&state)
            .into_iter()
            .map(activity_client)
            .collect();
        self.activity.snapshot(state.enabled, listening, clients)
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

    /// Publish settings changes to both local and remote subscribers.
    pub(crate) fn notify_tools_changed(&self) {
        let state = lock(&self.state);
        if let Some(server) = &state.server {
            server.notify_tools_changed();
        }
        if let Some(server) = &state.remote_server {
            server.notify_tools_changed();
        }
    }

    /// Closes one client connection and leaves the listener running.
    pub(crate) fn disconnect_client(&self, connection_id: &str) -> bool {
        for grant in self.active_grants() {
            if grant.connection_id == connection_id {
                self.revoke_grant(connection_id, &grant.host_id, grant.tool_class);
            }
        }
        let state = lock(&self.state);
        let local = match state.server.as_ref() {
            Some(server) => server.disconnect_client(connection_id),
            None => false,
        };
        let remote = match state.remote_server.as_ref() {
            Some(server) => server.disconnect_client(connection_id),
            None => false,
        };
        local || remote
    }

    #[cfg(test)]
    pub(crate) fn test_activity(&self) -> Arc<McpActivity> {
        Arc::clone(&self.activity)
    }
}

fn start_remote(
    config_dir: &Path,
    remote: &McpRemoteAccess,
    backend: Arc<dyn McpBackend>,
    limits: McpLimits,
    activity: Arc<McpActivity>,
) -> Result<HttpEndpointServer, String> {
    let token = load_or_create_remote_token_in(config_dir)?;
    super::startup::start_remote_endpoint(RemoteEndpointStart {
        config_dir,
        remote,
        bearer_token: token,
        backend,
        limits,
        activity,
    })
}

fn collect_clients(state: &HostState) -> Vec<ConnectedClient> {
    let mut clients = Vec::new();
    if let Some(server) = state.server.as_ref() {
        clients.extend(server.clients());
    }
    if let Some(remote) = state.remote_server.as_ref() {
        clients.extend(remote.clients());
    }
    clients.sort_by(|left, right| {
        left.connected_at
            .cmp(&right.connected_at)
            .then_with(|| left.connection_id.cmp(&right.connection_id))
    });
    clients
}

fn activity_client(client: ConnectedClient) -> ActivityClient {
    ActivityClient {
        connection_id: client.connection_id,
        client_name: client.client_name,
        client_version: client.client_version,
        parent_name: client.parent_name,
        connected_at: client.connected_at,
        call_count: client.call_count,
        is_remote: client.is_remote,
        remote_addr: client.remote_addr,
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}
