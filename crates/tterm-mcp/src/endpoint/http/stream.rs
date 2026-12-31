//! One request per SSE response. A peer disconnect cancels just this request.

use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::task::JoinSet;
use tokio::time::{Instant, interval_at, timeout};

use super::response::{WRITE_TIMEOUT, outcome_to_response, write_response};
use super::{NewConnection, ServerState, dispatch};
use crate::protocol::jsonrpc::{self, RpcMessage};

const HEAD: &str = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nX-Accel-Buffering: no\r\nConnection: close\r\n\r\n";

pub(super) async fn serve<S: AsyncRead + AsyncWrite + Unpin>(
    state: &ServerState,
    addr: &str,
    message: RpcMessage,
    stream: &mut S,
) {
    let mut connection = state.create_connection(addr, false);
    let mut tasks = JoinSet::new();
    dispatch::handle_message(&connection.shared, message, &mut tasks);
    forward(stream, &mut connection, &mut tasks).await;
    connection.shared.close();
    // Let cancellation reach pending approvals and SSH channels before dropping tasks.
    let _ = timeout(Duration::from_secs(2), async {
        while tasks.join_next().await.is_some() {}
    })
    .await;
}

async fn forward<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    connection: &mut NewConnection,
    tasks: &mut JoinSet<()>,
) {
    let mut started = false;
    let heartbeat = Duration::from_secs(20);
    let mut ping = interval_at(Instant::now() + heartbeat, heartbeat);
    let mut byte = [0; 1];
    loop {
        if tasks.is_empty() && connection.receiver.is_empty() {
            return;
        }
        let (frame, done) = tokio::select! {
            biased;
            _ = stream.read(&mut byte) => return,
            message = connection.receiver.recv() => {
                let Some(message) = message else { return; };
                let done = message.get("id").is_some();
                if done && !started {
                    let _ = write_response(stream, outcome_to_response(Some(message))).await;
                    return;
                }
                let Ok(line) = jsonrpc::serialize_message(&message) else { return; };
                (Some(line), done)
            }
            _ = tasks.join_next(), if !tasks.is_empty() => continue,
            _ = ping.tick(), if started => (None, false),
        };
        let send = async {
            if !started {
                stream.write_all(HEAD.as_bytes()).await?;
            }
            if let Some(line) = frame {
                stream.write_all(b"data: ").await?;
                stream.write_all(line.as_bytes()).await?;
                stream.write_all(b"\n\n").await?;
            } else {
                stream.write_all(b": keep-alive\n\n").await?;
            }
            stream.flush().await
        };
        if !matches!(timeout(WRITE_TIMEOUT, send).await, Ok(Ok(()))) || done {
            return;
        }
        started = true;
    }
}
