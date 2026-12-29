//! Long-lived owner of the local MCP endpoint and its window snapshot pump.
//!
//! The controller keeps the pump alive for the window even while MCP is off,
//! starts and stops the listener off the UI thread, and exposes the state the
//! upcoming settings page needs: listening state, last start error, connected
//! clients and per-client disconnect.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use gpui_kit::{App, Global};
use tterm_core::config::mcp_file::load_mcp_settings_in;
use tterm_core::services::AppServices;
use tterm_mcp::endpoint::EndpointServer;
use tterm_mcp::endpoint::registry::ConnectedClient;
use tterm_platform::native::run_blocking;

use super::pump::PumpHandle;

struct HostState {
    server: Option<EndpointServer>,
    last_start_error: Option<String>,
}

/// Starts, stops and reports on the window's MCP endpoint.
pub(crate) struct McpEndpointHost {
    services: Arc<AppServices>,
    pump: PumpHandle,
    identifier: String,
    config_dir: PathBuf,
    cache_dir: PathBuf,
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
            operation: tokio::sync::Mutex::new(()),
            state: Mutex::new(HostState {
                server: None,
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
        let started = run_blocking(move || {
            let settings = load_mcp_settings_in(&config_dir)?;
            if require_enabled && !settings.enabled {
                return Ok(None);
            }
            let server = crate::mcp::startup::start_endpoint(
                identifier,
                cache_dir,
                services,
                pump,
                settings.limits,
            )?;
            let _ = super::audit::cleanup_for_config(&config_dir);
            Ok(Some(server))
        })
        .await;
        match started {
            Ok(Some(server)) => {
                let mut state = lock(&self.state);
                state.server = Some(server);
                state.last_start_error = None;
                Ok(())
            }
            Ok(None) => Ok(()),
            Err(error) => {
                lock(&self.state).last_start_error = Some(error.clone());
                Err(error)
            }
        }
    }

    /// Stops the endpoint off the UI thread.
    ///
    /// Calling this while the endpoint is already stopped succeeds.
    pub(crate) async fn stop(&self) -> Result<(), String> {
        let _operation = self.operation.lock().await;
        let server = lock(&self.state).server.take();
        let Some(server) = server else {
            return Ok(());
        };
        run_blocking(move || {
            let mut server = server;
            server.stop();
            Ok(())
        })
        .await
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

    /// Closes one client connection and leaves the listener running.
    pub(crate) fn disconnect_client(&self, connection_id: &str) -> bool {
        match lock(&self.state).server.as_ref() {
            Some(server) => server.disconnect_client(connection_id),
            None => false,
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}
