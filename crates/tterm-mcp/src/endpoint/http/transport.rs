//! TCP accept loop and per-request HTTP transport for the remote MCP endpoint.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::JoinSet;

use super::response::{HttpResponse, write_response};
use super::{ServerState, parse};

/// How long the accept loop waits before retrying a failed accept.
const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(25);
/// How long stopping the endpoint waits for request tasks to wind down.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(2);

/// Accepts TCP connections until the shutdown signal fires, then drains tasks.
pub(super) async fn accept_loop(
    listener: TcpListener,
    mut shutdown: watch::Receiver<bool>,
    state: Arc<ServerState>,
) {
    let mut tasks = JoinSet::new();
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
            accepted = listener.accept() => match accepted {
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
    let drain = async { while tasks.join_next().await.is_some() {} };
    if tokio::time::timeout(DRAIN_TIMEOUT, drain).await.is_err() {
        tasks.abort_all();
        while tasks.join_next().await.is_some() {}
    }
}

async fn serve_http(mut stream: TcpStream, peer: SocketAddr, state: Arc<ServerState>) {
    let response = match parse::read_request(&mut stream).await {
        Ok(request) => match parse::validate_request(&request, &state.bearer_token) {
            Ok(()) => state.handle(&request, &peer.to_string()).await,
            Err(failure) => HttpResponse::from_failure(failure),
        },
        Err(failure) => HttpResponse::from_failure(failure),
    };
    if let Err(error) = write_response(&mut stream, response).await {
        eprintln!("The remote MCP HTTP endpoint closed a connection: {error}");
    }
}
