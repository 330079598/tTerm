//! MCP-started tunnels: launch under the non-interactive policy and wait until
//! the shared tunnel manager reports Running or a terminal failure.

use std::time::Duration;

use crate::events::tunnel::TunnelState;
use crate::sftp::internal::exec::cancelled;
use crate::tunnel::credentials::TunnelCredentials;
use crate::tunnel::manager::{
    LaunchOutcome, LaunchRequest, TunnelContext, TunnelManager, launch_rule,
};
use crate::tunnel::policy::TunnelConnectionPolicy;
use tokio::sync::watch;

/// Error used when MCP cannot resolve a password or key passphrase.
///
/// It deliberately omits the UI credential labels because those contain
/// `user@host:port` and the host address may be hidden from the agent.
pub(crate) const MISSING_CREDENTIALS: &str =
    "This tunnel needs a saved password or passphrase. Save it in tTerm and try again.";

const START_TIMEOUT: Duration = Duration::from_secs(60);
const POLL_INTERVAL: Duration = Duration::from_millis(25);
const TIMEOUT_MESSAGE: &str = "The tunnel did not become running before the timeout.";
const STOPPED_MESSAGE: &str = "The tunnel stopped before it became running.";
const CANCELLED_MESSAGE: &str = "The tunnel start was cancelled.";

/// Starts one saved rule under MCP's policy and waits for Running.
///
/// If this call spawned the task and it does not reach Running before the
/// timeout or a terminal failure, the tunnel it started is stopped again.
pub async fn start_tunnel_mcp(
    context: &TunnelContext,
    manager: &TunnelManager,
    id: &str,
    mut cancel: watch::Receiver<bool>,
) -> Result<(), String> {
    let outcome = launch_rule(LaunchRequest {
        context,
        manager,
        id,
        credentials: &TunnelCredentials::default(),
        auto: false,
        policy: TunnelConnectionPolicy::Mcp,
    })
    .await?;
    let spawned = match outcome {
        LaunchOutcome::Spawned => true,
        LaunchOutcome::AlreadyActive => false,
        LaunchOutcome::NeedsCredentials(_) => return Err(MISSING_CREDENTIALS.to_string()),
    };
    if !spawned
        && manager
            .live_status(id)
            .is_some_and(|status| status.state == TunnelState::Running)
    {
        return Ok(());
    }
    let deadline = tokio::time::Instant::now() + START_TIMEOUT;
    loop {
        if *cancel.borrow() {
            if spawned {
                manager.stop(id).await;
            }
            return Err(CANCELLED_MESSAGE.to_string());
        }
        if let Some(status) = manager.live_status(id) {
            match status.state {
                TunnelState::Running => return Ok(()),
                TunnelState::Error => {
                    let message = status
                        .message
                        .filter(|message| !message.trim().is_empty())
                        .unwrap_or_else(|| "The tunnel failed to start.".to_string());
                    if spawned {
                        manager.stop(id).await;
                    }
                    return Err(message);
                }
                TunnelState::NeedsCredentials => {
                    if spawned {
                        manager.stop(id).await;
                    }
                    return Err(MISSING_CREDENTIALS.to_string());
                }
                TunnelState::Stopped if manager.has_active_task(id).await => {}
                TunnelState::Stopped => {
                    let message = status
                        .message
                        .filter(|message| !message.trim().is_empty())
                        .unwrap_or_else(|| STOPPED_MESSAGE.to_string());
                    if spawned {
                        manager.stop(id).await;
                    }
                    return Err(message);
                }
                TunnelState::Starting | TunnelState::Reconnecting => {}
            }
        }
        if tokio::time::Instant::now() >= deadline {
            let message = manager
                .live_status(id)
                .and_then(|status| status.message)
                .filter(|message| !message.trim().is_empty())
                .unwrap_or_else(|| TIMEOUT_MESSAGE.to_string());
            if spawned {
                manager.stop(id).await;
            }
            return Err(message);
        }
        tokio::select! {
            _ = cancelled(&mut cancel) => {
                if spawned {
                    manager.stop(id).await;
                }
                return Err(CANCELLED_MESSAGE.to_string());
            }
            _ = tokio::time::sleep(POLL_INTERVAL) => {}
        }
    }
}
