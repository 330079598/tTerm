//! Streamable HTTP MCP endpoint for loopback forwarding and direct LAN HTTPS.
//!
//! Every request is authenticated with the remote bearer token and checked for
//! an allowed Host and absent Origin headers. LAN listeners additionally filter
//! source addresses by CIDR before completing the TLS handshake. Modern
//! `2026-07-28` requests are stateless; legacy `initialize` requests create a
//! session that later requests reuse. All connections are marked remote and
//! tracked in the shared registry.

mod parse;
mod response;
mod transport;

#[cfg(test)]
mod tests;

use self::parse::AllowedHost;
use self::response::{HttpResponse, json_error_response, outcome_to_response, parse_message_body};
use serde_json::Value;
use std::collections::HashMap;
use std::fmt;
use std::net::{IpAddr, SocketAddr, TcpListener as StdTcpListener};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use tokio_rustls::TlsAcceptor;
use tterm_core::config::mcp_file::McpLimits;
use tterm_core::mcp::cidr::CidrBlock;
use tterm_core::mcp::remote_token::generate_remote_token;

use crate::backend::{ConnectionInfo, McpBackend, next_connection_id};
use crate::endpoint::activity::McpActivity;
use crate::endpoint::registry::{ClientRegistry, ConnectedClient};
use crate::protocol::jsonrpc::{RpcError, RpcMessage};
use crate::server::connection::SharedConnection;
use crate::server::dispatch;

/// How long a legacy HTTP session may stay idle before it is expired.
const SESSION_IDLE_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// Transport mode for the remote Streamable HTTP MCP endpoint.
#[derive(Clone)]
pub enum HttpEndpointMode {
    /// Plain HTTP bound strictly to `127.0.0.1` for SSH port forwarding.
    LoopbackHttp {
        /// The loopback TCP port; `0` lets the operating system pick one.
        port: u16,
    },
    /// Direct LAN HTTPS bound to an explicit non-wildcard IP with TLS and source CIDR filtering.
    LanHttps {
        /// Explicit local interface IP to bind (never `0.0.0.0` or `::`).
        bind_addr: IpAddr,
        /// TCP port to listen on; `0` lets the operating system pick one.
        port: u16,
        /// Verified rustls server configuration loaded from the local MCP TLS store.
        tls_config: Arc<rustls::ServerConfig>,
        /// Non-empty allowlist of source CIDRs permitted before TLS handshake.
        allowed_cidrs: Vec<CidrBlock>,
    },
}

impl fmt::Debug for HttpEndpointMode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LoopbackHttp { port } => formatter
                .debug_struct("LoopbackHttp")
                .field("port", port)
                .finish(),
            Self::LanHttps {
                bind_addr,
                port,
                tls_config: _,
                allowed_cidrs,
            } => formatter
                .debug_struct("LanHttps")
                .field("bind_addr", bind_addr)
                .field("port", port)
                .field("allowed_cidrs", allowed_cidrs)
                .finish_non_exhaustive(),
        }
    }
}

/// Settings for starting the remote MCP HTTP endpoint.
#[derive(Debug, Clone)]
pub struct HttpEndpointConfig {
    /// The transport mode and bind parameters for the listener.
    pub mode: HttpEndpointMode,
    /// The bearer token every request must present.
    pub bearer_token: String,
    /// Connection, concurrency and output limits shared with the local endpoint.
    pub limits: McpLimits,
}

/// A running remote HTTP MCP endpoint.
pub struct HttpEndpointServer {
    listen_addr: SocketAddr,
    scheme: &'static str,
    state: Arc<ServerState>,
    shutdown: Option<watch::Sender<bool>>,
    worker: Option<JoinHandle<()>>,
}

impl HttpEndpointServer {
    /// Binds the configured address and starts the single-threaded HTTP worker.
    pub fn start(
        config: HttpEndpointConfig,
        backend: Arc<dyn McpBackend>,
        activity: Arc<McpActivity>,
    ) -> Result<Self, String> {
        let HttpEndpointConfig {
            mode,
            bearer_token,
            limits,
        } = config;
        if bearer_token.is_empty() {
            return Err("The remote MCP bearer token must not be empty.".to_string());
        }
        let (address, scheme, allowed_host, tls_acceptor, allowed_cidrs) = match mode {
            HttpEndpointMode::LoopbackHttp { port } => (
                SocketAddr::from(([127, 0, 0, 1], port)),
                "http",
                AllowedHost::Loopback,
                None,
                None,
            ),
            HttpEndpointMode::LanHttps {
                bind_addr,
                port,
                tls_config,
                allowed_cidrs,
            } => {
                if bind_addr.is_unspecified() {
                    return Err(format!(
                        "The remote MCP LAN bind address '{bind_addr}' listens on every interface and is not allowed; enter a specific interface address."
                    ));
                }
                if allowed_cidrs.is_empty() {
                    return Err(
                        "At least one allowed source network must be configured for the remote MCP LAN endpoint."
                            .to_string(),
                    );
                }
                (
                    SocketAddr::new(bind_addr, port),
                    "https",
                    AllowedHost::LanBind(bind_addr),
                    Some(TlsAcceptor::from(tls_config)),
                    Some(allowed_cidrs),
                )
            }
        };
        let listener = StdTcpListener::bind(address).map_err(|error| {
            format!("Failed to bind the remote MCP endpoint on {address}: {error}")
        })?;
        let listen_addr = listener
            .local_addr()
            .map_err(|error| format!("Failed to read the remote MCP listen address: {error}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|error| format!("Failed to prepare the remote MCP listener: {error}"))?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| format!("Failed to start the remote MCP HTTP runtime: {error}"))?;
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let state = Arc::new(ServerState {
            job_owner: next_connection_id(),
            bearer_token,
            limits,
            allowed_host,
            tls_acceptor,
            allowed_cidrs,
            backend,
            activity,
            registry: Arc::new(ClientRegistry::new()),
            sessions: Mutex::new(HashMap::new()),
        });
        let worker_state = Arc::clone(&state);
        let worker = std::thread::Builder::new()
            .name("mcp-http".to_string())
            .spawn(move || {
                runtime.block_on(async move {
                    match TcpListener::from_std(listener) {
                        Ok(listener) => {
                            transport::accept_loop(listener, shutdown_rx, worker_state).await
                        }
                        Err(error) => {
                            eprintln!("Failed to register the remote MCP listener: {error}");
                        }
                    }
                });
            })
            .map_err(|error| {
                format!("Failed to start the remote MCP HTTP listener thread: {error}")
            })?;
        Ok(Self {
            listen_addr,
            scheme,
            state,
            shutdown: Some(shutdown_tx),
            worker: Some(worker),
        })
    }

    /// The address the listener is bound to.
    pub fn listen_addr(&self) -> SocketAddr {
        self.listen_addr
    }

    /// The URL clients point at for loopback or direct LAN access.
    pub fn url(&self) -> String {
        match self.listen_addr.ip() {
            IpAddr::V4(ip) => {
                format!("{}://{ip}:{}/mcp", self.scheme, self.listen_addr.port())
            }
            IpAddr::V6(ip) => {
                format!("{}://[{ip}]:{}/mcp", self.scheme, self.listen_addr.port())
            }
        }
    }

    /// A snapshot of the remote clients currently registered.
    pub fn clients(&self) -> Vec<ConnectedClient> {
        self.state.registry.snapshot()
    }

    /// Closes one remote client and cancels its in-flight calls.
    pub fn disconnect_client(&self, connection_id: &str) -> bool {
        let removed = self.state.registry.disconnect(connection_id);
        let session = {
            let mut sessions = lock(&self.state.sessions);
            let key = sessions
                .iter()
                .find(|(_, session)| session.connection_id == connection_id)
                .map(|(key, _)| key.clone());
            key.and_then(|key| sessions.remove(&key))
        };
        if let Some(session) = session {
            self.state.close_session(&session);
            return true;
        }
        removed
    }

    /// Stops accepting requests, cancels calls and clears remote clients.
    pub fn stop(&mut self) {
        let clients = self.state.registry.snapshot();
        for client in &clients {
            self.state
                .activity
                .cancel_connection_calls(&client.connection_id);
        }
        let sessions: Vec<Arc<LegacySession>> = {
            let mut guard = lock(&self.state.sessions);
            guard.drain().map(|(_, session)| session).collect()
        };
        for session in &sessions {
            self.state.close_session(session);
        }
        let remaining: Vec<String> = self
            .state
            .registry
            .snapshot()
            .into_iter()
            .map(|client| client.connection_id)
            .collect();
        self.state.registry.disconnect_all();
        for connection_id in remaining {
            self.state.backend.connection_closed(&connection_id);
        }
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(true);
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
            self.state.backend.connection_closed(&self.state.job_owner);
        }
        self.state.registry.clear();
    }
}

impl Drop for HttpEndpointServer {
    fn drop(&mut self) {
        self.stop();
    }
}

struct ServerState {
    job_owner: String,
    bearer_token: String,
    limits: McpLimits,
    allowed_host: AllowedHost,
    tls_acceptor: Option<TlsAcceptor>,
    allowed_cidrs: Option<Vec<CidrBlock>>,
    backend: Arc<dyn McpBackend>,
    activity: Arc<McpActivity>,
    registry: Arc<ClientRegistry>,
    sessions: Mutex<HashMap<String, Arc<LegacySession>>>,
}

struct LegacySession {
    connection_id: String,
    shared: Arc<SharedConnection>,
    receiver: tokio::sync::Mutex<mpsc::UnboundedReceiver<Value>>,
    exchange: tokio::sync::Mutex<()>,
    last_used: Mutex<Instant>,
}

impl LegacySession {
    fn touch(&self) {
        *lock(&self.last_used) = Instant::now();
    }

    fn idle_for(&self, now: Instant) -> Duration {
        now.saturating_duration_since(*lock(&self.last_used))
    }
}

struct NewConnection {
    shared: Arc<SharedConnection>,
    receiver: mpsc::UnboundedReceiver<Value>,
    connection_id: String,
}

impl ServerState {
    fn close_session(&self, session: &LegacySession) {
        session.shared.cancel_all();
        self.registry.unregister(&session.connection_id);
        self.backend.connection_closed(&session.connection_id);
        self.activity
            .clear_grants_for_connection(&session.connection_id);
    }

    fn purge_expired(&self) {
        let now = Instant::now();
        let expired: Vec<Arc<LegacySession>> = {
            let mut sessions = lock(&self.sessions);
            let keys: Vec<String> = sessions
                .iter()
                .filter(|(_, session)| session.idle_for(now) >= SESSION_IDLE_TIMEOUT)
                .map(|(key, _)| key.clone())
                .collect();
            keys.into_iter()
                .filter_map(|key| sessions.remove(&key))
                .collect()
        };
        for session in expired {
            self.close_session(&session);
        }
    }

    fn create_connection(&self, remote_addr: &str, legacy: bool) -> NewConnection {
        let connection_id = next_connection_id();
        let info = ConnectionInfo {
            connection_id: connection_id.clone(),
            http_job_owner: (!legacy).then(|| self.job_owner.clone()),
            is_remote: true,
            remote_addr: Some(remote_addr.to_string()),
            ..ConnectionInfo::default()
        };
        let (sender, receiver) = mpsc::unbounded_channel();
        let shared = Arc::new(SharedConnection::new_with_info(
            Arc::clone(&self.backend),
            self.limits.clone(),
            sender.clone(),
            info.clone(),
            Some(Arc::clone(&self.registry)),
            Some(Arc::clone(&self.activity)),
        ));
        let (close_tx, mut close_rx) = watch::channel(false);
        if legacy {
            self.registry
                .register_with_outbound(&info, close_tx, sender);
        } else {
            self.registry.register(&info, close_tx);
        }
        let watcher_shared = Arc::clone(&shared);
        tokio::spawn(async move {
            if close_rx.wait_for(|closed| *closed).await.is_ok() {
                watcher_shared.cancel_all();
            }
        });
        NewConnection {
            shared,
            receiver,
            connection_id,
        }
    }

    async fn handle(
        self: &Arc<Self>,
        request: &parse::HttpRequest,
        remote_addr: &str,
    ) -> HttpResponse {
        if request.method == "DELETE" {
            return self.handle_delete(request);
        }
        let message = match parse_message_body(&request.body) {
            Ok(message) => message,
            Err(response) => return response,
        };
        let session_id = request
            .header("mcp-session-id")
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        self.purge_expired();
        if let Some(session_id) = session_id {
            let session = lock(&self.sessions).get(&session_id).cloned();
            let Some(session) = session else {
                let error = RpcError::new(-32001, "Unknown MCP session.");
                return json_error_response(404, None, &error);
            };
            return handle_session_message(session, message).await;
        }
        let is_initialize =
            matches!(&message, RpcMessage::Request(request) if request.method == "initialize");
        if is_initialize {
            return handle_initialize_session(self, remote_addr, message).await;
        }
        handle_stateless(self, remote_addr, message).await
    }

    fn handle_delete(&self, request: &parse::HttpRequest) -> HttpResponse {
        let Some(session_id) = request
            .header("mcp-session-id")
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            return HttpResponse::new(400);
        };
        let session = lock(&self.sessions).remove(session_id);
        match session {
            Some(session) => {
                self.close_session(&session);
                HttpResponse::new(204)
            }
            None => HttpResponse::new(404),
        }
    }
}

async fn handle_stateless(
    state: &Arc<ServerState>,
    remote_addr: &str,
    message: RpcMessage,
) -> HttpResponse {
    let mut connection = state.create_connection(remote_addr, false);
    let outcome = exchange(&connection.shared, message, &mut connection.receiver).await;
    connection.shared.cancel_all();
    state.registry.unregister(&connection.connection_id);
    state.backend.connection_closed(&connection.connection_id);
    state
        .activity
        .clear_grants_for_connection(&connection.connection_id);
    outcome_to_response(outcome)
}

async fn handle_initialize_session(
    state: &Arc<ServerState>,
    remote_addr: &str,
    message: RpcMessage,
) -> HttpResponse {
    let max_clients = state.limits.max_clients as usize;
    state.purge_expired();
    if lock(&state.sessions).len() >= max_clients {
        let error = RpcError::new(-32000, "Too many connected MCP clients.");
        return json_error_response(503, None, &error);
    }
    let connection = state.create_connection(remote_addr, true);
    let session = Arc::new(LegacySession {
        connection_id: connection.connection_id,
        shared: Arc::clone(&connection.shared),
        receiver: tokio::sync::Mutex::new(connection.receiver),
        exchange: tokio::sync::Mutex::new(()),
        last_used: Mutex::new(Instant::now()),
    });
    let session_id = generate_remote_token();
    lock(&state.sessions).insert(session_id.clone(), Arc::clone(&session));
    let outcome = {
        let _exchange = session.exchange.lock().await;
        let mut receiver = session.receiver.lock().await;
        exchange(&session.shared, message, &mut receiver).await
    };
    session.touch();
    let mut response = outcome_to_response(outcome);
    response = response.with_header("Mcp-Session-Id", session_id);
    response
}

async fn handle_session_message(session: Arc<LegacySession>, message: RpcMessage) -> HttpResponse {
    session.touch();
    if matches!(message, RpcMessage::Request(_)) {
        let outcome = {
            let _exchange = session.exchange.lock().await;
            let mut receiver = session.receiver.lock().await;
            exchange(&session.shared, message, &mut receiver).await
        };
        return outcome_to_response(outcome);
    }
    let mut tasks = JoinSet::new();
    dispatch::handle_message(&session.shared, message, &mut tasks);
    while tasks.join_next().await.is_some() {}
    HttpResponse::new(202)
}

async fn exchange(
    shared: &Arc<SharedConnection>,
    message: RpcMessage,
    receiver: &mut mpsc::UnboundedReceiver<Value>,
) -> Option<Value> {
    let request_id = match &message {
        RpcMessage::Request(request) => Some(request.id.clone()),
        _ => None,
    };
    while receiver.try_recv().is_ok() {}
    let mut tasks = JoinSet::new();
    dispatch::handle_message(shared, message, &mut tasks);
    while let Some(result) = tasks.join_next().await {
        if let Err(error) = result
            && error.is_panic()
        {
            eprintln!("An MCP HTTP request task failed unexpectedly: {error}");
        }
    }
    let Some(request_id) = request_id else {
        while receiver.try_recv().is_ok() {}
        return None;
    };
    let expected_id = request_id.to_value();
    let mut response = None;
    while let Ok(message) = receiver.try_recv() {
        let matches_id = message.get("id") == Some(&expected_id);
        let is_response = message.get("result").is_some() || message.get("error").is_some();
        if matches_id && is_response {
            response = Some(message);
        }
    }
    response
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}
