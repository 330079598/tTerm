//! Application-side local MCP endpoint: naming, discovery and the listener.
//!
//! The endpoint lives in the application cache directory, like the
//! single-instance lock. Unix clients connect to a domain socket whose peer
//! user id is checked by the platform layer. Windows clients connect to a
//! loopback port and must present the token from their first hello frame.

pub mod activity;
pub mod discovery;
pub(crate) mod hello;
pub mod http;
pub mod registry;
mod server;
pub(crate) mod stream;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;
use tokio::sync::watch;
use tterm_core::config::mcp_file::McpLimits;
use tterm_platform::native::local_endpoint::{self, EndpointFileNames, LocalEndpoint};

use crate::backend::McpBackend;
use crate::protocol::messages::SERVER_NAME;
use activity::{ActivityClient, McpActivity, McpActivitySnapshot};
use registry::{ClientRegistry, ConnectedClient};

/// How long the first hello frame may take to arrive.
pub(crate) const HELLO_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);
/// Largest accepted hello frame in bytes.
pub(crate) const HELLO_MAX_BYTES: usize = 64 * 1024;
/// How often the accept loop checks for a shutdown signal.
const ACCEPT_INTERVAL: std::time::Duration = std::time::Duration::from_millis(25);

/// File names and socket name for one application identifier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EndpointNames {
    /// The name passed to the platform socket path shortening ladder.
    pub name: String,
    /// The endpoint files published by the platform listener.
    pub files: EndpointFileNames,
    /// The discovery file name inside the IPC folder.
    pub discovery: String,
}

impl EndpointNames {
    /// Derives every endpoint file name from the application identifier.
    pub fn for_identifier(identifier: &str) -> Self {
        Self {
            name: identifier.to_string(),
            files: EndpointFileNames::new(
                format!("{identifier}.mcp.sock"),
                format!("{identifier}.mcp.port"),
                format!("{identifier}.mcp.token"),
            ),
            discovery: format!("{identifier}.mcp.json"),
        }
    }

    /// The discovery file path inside `ipc_dir`.
    pub fn discovery_path(&self, ipc_dir: &Path) -> PathBuf {
        ipc_dir.join(&self.discovery)
    }
}

/// A running local MCP endpoint owned by this process.
pub struct EndpointServer {
    discovery_path: PathBuf,
    endpoint_path: PathBuf,
    endpoint: Option<LocalEndpoint>,
    shutdown: Option<watch::Sender<bool>>,
    worker: Option<JoinHandle<()>>,
    registry: Arc<ClientRegistry>,
    activity: Arc<McpActivity>,
}

impl EndpointServer {
    /// The discovery file the bridge finds this endpoint through.
    pub fn discovery_path(&self) -> &Path {
        &self.discovery_path
    }

    /// The socket, port file or token-protected loopback endpoint path.
    pub fn endpoint_path(&self) -> &Path {
        &self.endpoint_path
    }

    /// Whether the listener is currently running.
    pub fn is_listening(&self) -> bool {
        self.endpoint.is_some() && self.worker.is_some()
    }

    /// A snapshot of the clients currently connected to this endpoint.
    pub fn clients(&self) -> Vec<ConnectedClient> {
        self.registry.snapshot()
    }

    /// A UI-readable snapshot of the endpoint's clients, calls and grants.
    pub fn activity_snapshot(&self, enabled: bool) -> McpActivitySnapshot {
        let clients = self
            .registry
            .snapshot()
            .into_iter()
            .map(activity_client)
            .collect();
        self.activity
            .snapshot(enabled, self.is_listening(), clients)
    }

    /// Closes one client connection and leaves the listener running.
    ///
    /// Returns whether the connection id was registered.
    pub fn disconnect_client(&self, connection_id: &str) -> bool {
        self.registry.disconnect(connection_id)
    }

    /// Immediately notifies every connected client that the tool list changed.
    pub fn notify_tools_changed(&self) {
        self.registry.broadcast_tools_changed();
    }

    /// Sends a server log notification to every connected client.
    pub fn broadcast_log(&self, level: &str, message: &str) {
        self.registry.broadcast_log(level, SERVER_NAME, message);
    }

    /// Stops listening, cancels calls, drops every connection and removes the
    /// endpoint files.
    pub fn stop(&mut self) {
        self.activity.cancel_all_calls();
        self.broadcast_log("warning", "tTerm MCP endpoint is shutting down.");
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(true);
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        self.endpoint.take();
        self.registry.clear();
        self.activity.clear_calls();
        let _ = std::fs::remove_file(&self.discovery_path);
    }
}

impl Drop for EndpointServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Starts the local MCP endpoint and publishes its discovery file.
pub fn start(
    identifier: impl Into<String>,
    ipc_dir: impl Into<PathBuf>,
    backend: Arc<dyn McpBackend>,
    limits: McpLimits,
) -> Result<EndpointServer, String> {
    start_with_activity(
        identifier,
        ipc_dir,
        backend,
        limits,
        Arc::new(McpActivity::new()),
    )
}

/// Starts the local MCP endpoint over a shared activity state.
pub fn start_with_activity(
    identifier: impl Into<String>,
    ipc_dir: impl Into<PathBuf>,
    backend: Arc<dyn McpBackend>,
    limits: McpLimits,
    activity: Arc<McpActivity>,
) -> Result<EndpointServer, String> {
    let identifier = identifier.into();
    let ipc_dir = ipc_dir.into();
    let names = EndpointNames::for_identifier(&identifier);
    let mut endpoint = local_endpoint::listen(&ipc_dir, &names.name, &names.files)?;
    let discovery = discovery::Discovery::from_endpoint(&identifier, &endpoint)?;
    let discovery_path = names.discovery_path(&ipc_dir);
    discovery::write(&discovery_path, &discovery)?;
    let endpoint_path = endpoint.path().to_path_buf();
    let listener = match endpoint.take_listener() {
        Some(listener) => listener,
        None => {
            let _ = std::fs::remove_file(&discovery_path);
            return Err("The MCP endpoint listener was already started.".to_string());
        }
    };
    let token = endpoint.token().to_string();
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            let _ = std::fs::remove_file(&discovery_path);
            return Err(format!("Failed to start the MCP endpoint runtime: {error}"));
        }
    };
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let registry = Arc::new(ClientRegistry::new());
    let worker_registry = Arc::clone(&registry);
    let worker_activity = Arc::clone(&activity);
    let worker = match std::thread::Builder::new()
        .name("mcp-endpoint".to_string())
        .spawn(move || {
            server::run(
                runtime,
                listener,
                server::EndpointWorker {
                    token,
                    backend,
                    limits,
                    shutdown: shutdown_rx,
                    clients: worker_registry,
                    activity: worker_activity,
                },
            );
        }) {
        Ok(worker) => worker,
        Err(error) => {
            let _ = std::fs::remove_file(&discovery_path);
            return Err(format!(
                "Failed to start the MCP endpoint listener thread: {error}"
            ));
        }
    };
    Ok(EndpointServer {
        discovery_path,
        endpoint_path,
        endpoint: Some(endpoint),
        shutdown: Some(shutdown_tx),
        worker: Some(worker),
        registry,
        activity,
    })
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
