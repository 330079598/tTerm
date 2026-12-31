//! TCP accept loop and per-request HTTP transport for the remote MCP endpoint.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;
use tterm_core::mcp::cidr::ip_in_cidrs;

use super::response::{HttpResponse, parse_message_body, write_response};
use super::{ServerState, parse};

/// How long the accept loop waits before retrying a failed accept.
const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(25);
/// How long stopping the endpoint waits for request tasks to wind down.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(2);
/// How long a LAN TLS handshake may take before the connection is closed.
const TLS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);

/// Accepts TCP connections until the shutdown signal fires, then drains tasks.
pub(super) async fn accept_loop(listener: TcpListener, state: Arc<ServerState>) {
    let mut shutdown = state.shutdown.clone();
    let mut tasks = JoinSet::new();
    let socket_limit = (state.limits.max_clients.clamp(1, 32)
        + state.limits.max_concurrent_calls_per_client.clamp(1, 32)
        + 1) as usize;
    loop {
        while let Some(result) = tasks.try_join_next() {
            if let Err(error) = result
                && error.is_panic()
            {
                eprintln!("An MCP HTTP connection task failed unexpectedly: {error}");
            }
        }
        if *shutdown.borrow() {
            break;
        }
        tokio::select! {
            biased;
            _ = shutdown.changed() => break,
            // Leave excess sockets in the OS backlog, before TLS and body allocation.
            _ = tasks.join_next(), if tasks.len() >= socket_limit => {}
            accepted = listener.accept(), if tasks.len() < socket_limit => match accepted {
                Ok((stream, peer)) => {
                    let state = Arc::clone(&state);
                    tasks.spawn(async move {
                        serve_http(stream, peer, state).await;
                    });
                }
                Err(error) => {
                    eprintln!("Failed to accept an MCP HTTP connection: {error}");
                    tokio::time::sleep(ACCEPT_RETRY_DELAY).await;
                }
            }
        }
    }
    state.close_clients();
    let drain = async { while tasks.join_next().await.is_some() {} };
    if tokio::time::timeout(DRAIN_TIMEOUT, drain).await.is_err() {
        tasks.abort_all();
        while tasks.join_next().await.is_some() {}
    }
}

async fn serve_http(stream: TcpStream, peer: SocketAddr, state: Arc<ServerState>) {
    if let Some(cidrs) = state.allowed_cidrs.as_deref()
        && !ip_in_cidrs(peer.ip(), cidrs)
    {
        return;
    }
    if let Some(acceptor) = state.tls_acceptor.as_ref() {
        let tls_stream =
            match tokio::time::timeout(TLS_HANDSHAKE_TIMEOUT, acceptor.accept(stream)).await {
                Ok(Ok(stream)) => stream,
                Ok(Err(error)) => {
                    eprintln!("The remote MCP HTTPS endpoint failed a TLS handshake: {error}");
                    return;
                }
                Err(_) => {
                    eprintln!("The remote MCP HTTPS endpoint timed out during a TLS handshake.");
                    return;
                }
            };
        serve_stream(tls_stream, peer, &state).await;
        return;
    }
    serve_stream(stream, peer, &state).await;
}

async fn serve_stream<S>(mut stream: S, peer: SocketAddr, state: &Arc<ServerState>)
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let response = async {
        let mut request = parse::read_request(&mut stream)
            .await
            .map_err(HttpResponse::from_failure)?;
        if *state.shutdown.borrow() {
            return Err(HttpResponse::new(503));
        }
        parse::validate_request(&request, &state.bearer_token, state.allowed_host)
            .map_err(HttpResponse::from_failure)?;
        if request.method == "DELETE" {
            return Err(state.handle_delete(&request));
        }
        let message = parse_message_body(&std::mem::take(&mut request.body))?;
        let stream_response = super::metadata::validate(&request, &message)?;
        let addr = peer.to_string();
        if stream_response {
            drop(request);
            super::stream::serve(state, &addr, message, &mut stream).await;
            return Ok(());
        }
        Err(state.handle(&request, &addr, message).await)
    }
    .await;
    if let Err(response) = response
        && let Err(error) = write_response(&mut stream, response).await
    {
        eprintln!("The remote MCP HTTP endpoint closed a connection: {error}");
    }
}
