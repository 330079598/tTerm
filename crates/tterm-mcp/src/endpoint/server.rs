//! The endpoint accept loop, connection cap and hello handshake.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::io::BufReader;
use tokio::runtime::Runtime;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use tterm_core::config::mcp_file::McpLimits;
use tterm_platform::native::local_endpoint::{AcceptedStream, Listener};

use crate::backend::McpBackend;
use crate::endpoint::activity::McpActivity;
use crate::endpoint::registry::ClientRegistry;
use crate::endpoint::stream::TokioEndpointStream;
use crate::endpoint::{HELLO_MAX_BYTES, HELLO_TIMEOUT, hello, stream};
use crate::server::connection::{ReadLineOutcome, read_line_limited};
use crate::server::{ConnectionTracking, serve_connection_tracked};

/// Everything one endpoint worker thread needs to serve connections.
pub(crate) struct EndpointWorker {
    pub(crate) token: String,
    pub(crate) backend: Arc<dyn McpBackend>,
    pub(crate) limits: McpLimits,
    pub(crate) shutdown: watch::Receiver<bool>,
    pub(crate) clients: Arc<ClientRegistry>,
    pub(crate) activity: Arc<McpActivity>,
}

/// Runs the endpoint listener on its dedicated runtime until shutdown.
pub(crate) fn run(runtime: Runtime, listener: Listener, worker: EndpointWorker) {
    runtime.block_on(accept_loop(listener, worker));
}

async fn accept_loop(listener: Listener, worker: EndpointWorker) {
    let EndpointWorker {
        token,
        backend,
        limits,
        mut shutdown,
        clients,
        activity,
    } = worker;
    if let Err(error) = listener.set_nonblocking(true) {
        eprintln!("Failed to start the MCP endpoint accept loop: {error}");
        return;
    }
    let max_clients = limits.max_clients as usize;
    let active = Arc::new(AtomicUsize::new(0));
    let mut tasks = JoinSet::new();
    loop {
        if *shutdown.borrow() {
            break;
        }
        while let Some(result) = tasks.try_join_next() {
            if let Err(error) = result
                && error.is_panic()
            {
                eprintln!("An MCP connection task failed unexpectedly: {error}");
            }
        }
        match listener.accept() {
            Ok(stream) => {
                if let Err(error) = stream.verify_peer_uid() {
                    eprintln!("The MCP endpoint refused a connection: {error}");
                    continue;
                }
                if active.load(Ordering::SeqCst) >= max_clients {
                    eprintln!(
                        "The MCP endpoint refused a connection because {max_clients} clients are already connected."
                    );
                    drop(stream);
                    continue;
                }
                active.fetch_add(1, Ordering::SeqCst);
                let guard = ActiveGuard(Arc::clone(&active));
                let token = token.clone();
                let backend = Arc::clone(&backend);
                let limits = limits.clone();
                let clients = Arc::clone(&clients);
                let activity = Arc::clone(&activity);
                tasks.spawn(async move {
                    let _guard = guard;
                    serve(stream, &token, backend, limits, clients, activity).await;
                });
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(error) => {
                eprintln!("Failed to accept an MCP endpoint connection: {error}");
            }
        }
        tokio::select! {
            _ = shutdown.changed() => break,
            _ = tokio::time::sleep(crate::endpoint::ACCEPT_INTERVAL) => {}
        }
    }
    clients.disconnect_all();
    let drain = async {
        while let Some(result) = tasks.join_next().await {
            if let Err(error) = result
                && error.is_panic()
            {
                eprintln!("An MCP connection task failed unexpectedly: {error}");
            }
        }
    };
    if tokio::time::timeout(Duration::from_secs(2), drain)
        .await
        .is_err()
    {
        tasks.abort_all();
        while tasks.join_next().await.is_some() {}
    }
}

struct ActiveGuard(Arc<AtomicUsize>);

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

async fn serve(
    stream: AcceptedStream,
    token: &str,
    backend: Arc<dyn McpBackend>,
    limits: McpLimits,
    clients: Arc<ClientRegistry>,
    activity: Arc<McpActivity>,
) {
    let stream = match stream::into_tokio_stream(stream) {
        Ok(stream) => stream,
        Err(error) => {
            eprintln!("The MCP endpoint dropped a connection: {error}");
            return;
        }
    };
    let (read_half, write_half) = tokio::io::split(stream);
    let mut reader = BufReader::new(read_half);
    let hello_line = match read_hello(&mut reader).await {
        Ok(line) => line,
        Err(error) => {
            eprintln!("The MCP endpoint dropped a connection: {error}");
            return;
        }
    };
    let mut info = match hello::parse_hello(&hello_line, expected_token(token)) {
        Ok(info) => info,
        Err(error) => {
            eprintln!("The MCP endpoint dropped a connection: {error}");
            return;
        }
    };
    info.connection_id = crate::backend::next_connection_id();
    let (close, close_receiver) = watch::channel(false);
    let (outbound, outbound_receiver) = mpsc::unbounded_channel();
    clients.register_with_outbound(&info, close, outbound.clone());
    let tracking = ConnectionTracking {
        registry: clients,
        close: close_receiver,
        activity,
        outbound,
        outbound_receiver,
    };
    if let Err(error) =
        serve_connection_tracked(reader, write_half, backend, limits, info, tracking).await
    {
        eprintln!("The MCP connection ended with an error: {error}");
    }
}

async fn read_hello(
    reader: &mut BufReader<tokio::io::ReadHalf<TokioEndpointStream>>,
) -> Result<Vec<u8>, String> {
    let outcome = tokio::time::timeout(HELLO_TIMEOUT, read_line_limited(reader, HELLO_MAX_BYTES))
        .await
        .map_err(|_| "The MCP bridge did not send its hello frame in time.".to_string())??;
    match outcome {
        ReadLineOutcome::Line(bytes) => Ok(bytes),
        ReadLineOutcome::Oversized => Err("The MCP bridge hello frame is too large.".to_string()),
        ReadLineOutcome::Eof => {
            Err("The connection closed before the MCP bridge hello frame.".to_string())
        }
    }
}

#[cfg(windows)]
fn expected_token(token: &str) -> Option<&str> {
    Some(token)
}

#[cfg(not(windows))]
fn expected_token(_token: &str) -> Option<&str> {
    None
}
