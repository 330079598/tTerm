//! Connection lifecycle: reader loop, writer task, dispatch and shutdown.
//!
//! The server object can serve several connections later; each connection
//! owns its era, cancellation map, concurrency semaphore and rate limiter.

pub mod connection;
pub(crate) mod dispatch;
pub(crate) mod subscriptions;

#[cfg(test)]
mod tests;

use std::sync::Arc;
use tokio::io::{AsyncBufRead, AsyncWrite};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use tterm_core::config::mcp_file::McpLimits;

use crate::backend::{ConnectionInfo, McpBackend, next_connection_id};
use crate::endpoint::activity::McpActivity;
use crate::endpoint::registry::ClientRegistry;
use serde_json::Value;

use crate::protocol::MAX_LINE_BYTES;
use crate::protocol::jsonrpc;

use connection::{ReadLineOutcome, SharedConnection};

/// Serves MCP connections over async streams with shared backend and limits.
#[derive(Clone)]
pub struct McpServer {
    backend: Arc<dyn McpBackend>,
    limits: McpLimits,
}

impl McpServer {
    /// Builds a server around a backend and the configured limits.
    pub fn new(backend: Arc<dyn McpBackend>, limits: McpLimits) -> Self {
        Self { backend, limits }
    }

    /// Serves one connection until its input closes.
    pub async fn serve_connection<R, W>(&self, reader: R, writer: W) -> Result<(), String>
    where
        R: AsyncBufRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        serve_connection(
            reader,
            writer,
            Arc::clone(&self.backend),
            self.limits.clone(),
        )
        .await
    }

    /// Serves one connection with the metadata consumed from the bridge hello.
    pub async fn serve_connection_with_info<R, W>(
        &self,
        reader: R,
        writer: W,
        info: ConnectionInfo,
    ) -> Result<(), String>
    where
        R: AsyncBufRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        serve_connection_with_info(
            reader,
            writer,
            Arc::clone(&self.backend),
            self.limits.clone(),
            info,
        )
        .await
    }
}

/// Serves one newline-delimited JSON-RPC connection over async streams.
pub async fn serve_connection<R, W>(
    reader: R,
    writer: W,
    backend: Arc<dyn McpBackend>,
    limits: McpLimits,
) -> Result<(), String>
where
    R: AsyncBufRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send + 'static,
{
    serve_connection_with_info(reader, writer, backend, limits, ConnectionInfo::default()).await
}

/// Endpoint-owned registry and per-connection close signal.
pub(crate) struct ConnectionTracking {
    /// The registry that holds this connection's record.
    pub(crate) registry: Arc<ClientRegistry>,
    /// The signal that wakes the connection reader when the client is closed.
    pub(crate) close: watch::Receiver<bool>,
    /// The shared activity state that receives calls from this connection.
    pub(crate) activity: Arc<McpActivity>,
    /// The outbound sender already registered for endpoint broadcast notifications.
    pub(crate) outbound: mpsc::UnboundedSender<Value>,
    /// The matching receiver drained by this connection's writer task.
    pub(crate) outbound_receiver: mpsc::UnboundedReceiver<Value>,
}

/// Serves one connection with metadata from the bridge hello.
pub async fn serve_connection_with_info<R, W>(
    reader: R,
    writer: W,
    backend: Arc<dyn McpBackend>,
    limits: McpLimits,
    info: ConnectionInfo,
) -> Result<(), String>
where
    R: AsyncBufRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send + 'static,
{
    serve_connection_inner(reader, writer, backend, limits, info, None).await
}

/// Serves one endpoint connection whose lifecycle is tracked by the registry.
pub(crate) async fn serve_connection_tracked<R, W>(
    reader: R,
    writer: W,
    backend: Arc<dyn McpBackend>,
    limits: McpLimits,
    info: ConnectionInfo,
    tracking: ConnectionTracking,
) -> Result<(), String>
where
    R: AsyncBufRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send + 'static,
{
    serve_connection_inner(reader, writer, backend, limits, info, Some(tracking)).await
}

async fn serve_connection_inner<R, W>(
    mut reader: R,
    writer: W,
    backend: Arc<dyn McpBackend>,
    limits: McpLimits,
    mut info: ConnectionInfo,
    tracking: Option<ConnectionTracking>,
) -> Result<(), String>
where
    R: AsyncBufRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send + 'static,
{
    if info.connection_id.is_empty() {
        info.connection_id = next_connection_id();
    }
    let connection_id = info.connection_id.clone();
    let (registry, mut close, activity, tracked_channel) = match tracking {
        Some(tracking) => (
            Some(tracking.registry),
            Some(tracking.close),
            Some(tracking.activity),
            Some((tracking.outbound, tracking.outbound_receiver)),
        ),
        None => (None, None, None, None),
    };
    let (outbound, outbound_receiver) = match tracked_channel {
        Some((outbound, receiver)) => (outbound, receiver),
        None => mpsc::unbounded_channel(),
    };
    let writer_task = tokio::spawn(connection::writer_loop(writer, outbound_receiver));
    let shared = Arc::new(SharedConnection::new_with_info(
        Arc::clone(&backend),
        limits,
        outbound,
        info,
        registry.clone(),
        activity,
    ));
    let cleanup = ConnectionClosedGuard {
        backend,
        connection_id,
        registry,
    };
    let mut tasks = JoinSet::new();
    loop {
        let outcome = match close.as_mut() {
            Some(close) => {
                if *close.borrow() {
                    break;
                }
                tokio::select! {
                    biased;
                    _ = close.changed() => break,
                    outcome = connection::read_line_limited(&mut reader, MAX_LINE_BYTES) => outcome?,
                }
            }
            None => connection::read_line_limited(&mut reader, MAX_LINE_BYTES).await?,
        };
        match outcome {
            ReadLineOutcome::Eof => break,
            ReadLineOutcome::Oversized => {
                let error = jsonrpc::oversized_message_error();
                shared.send(jsonrpc::error_response(None, &error));
            }
            ReadLineOutcome::Line(bytes) => {
                if bytes.iter().all(|byte| byte.is_ascii_whitespace()) {
                    continue;
                }
                match jsonrpc::parse_message_line(&bytes) {
                    Ok(message) => dispatch::handle_message(&shared, message, &mut tasks),
                    Err(error) => {
                        shared.send(jsonrpc::error_response(None, &error));
                    }
                }
            }
        }
    }
    drop(cleanup);
    shared.cancel_all();
    while tasks.join_next().await.is_some() {}
    drop(shared);
    let writer_result = writer_task
        .await
        .map_err(|error| format!("The MCP writer task failed: {error}"))?;
    writer_result?;
    Ok(())
}

/// Notifies the backend when a connection ends, including on read errors.
struct ConnectionClosedGuard {
    backend: Arc<dyn McpBackend>,
    connection_id: String,
    registry: Option<Arc<ClientRegistry>>,
}

impl Drop for ConnectionClosedGuard {
    fn drop(&mut self) {
        self.backend.connection_closed(&self.connection_id);
        if let Some(registry) = &self.registry {
            registry.unregister(&self.connection_id);
        }
    }
}
