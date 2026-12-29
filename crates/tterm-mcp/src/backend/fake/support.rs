//! Shared helpers for the fake backend and its submodules.

use tterm_core::mcp::host_view::group_path_matches;
use tterm_core::remote_exec::{ExecOutcome, ExecRequest};

use super::{ConnectionInfo, FakeBackend, HostDetail, lock};
use crate::backend::CancelToken;
use crate::tools::HostRef;
use crate::tools::exec::ExecToolResult;
use tokio::sync::watch;

pub(super) fn narrowing_allows(host: &HostDetail, connection: &ConnectionInfo) -> bool {
    let Some(narrowing) = &connection.narrowing else {
        return true;
    };
    narrowing.groups.is_empty()
        || narrowing
            .groups
            .iter()
            .any(|group| group_path_matches(host.summary.group_path.as_deref(), group))
}

pub(super) fn default_outcome() -> ExecOutcome {
    ExecOutcome {
        exit_status: Some(0),
        signal: None,
        timed_out: false,
        stdout: "ok\n".to_string(),
        stderr: String::new(),
        stdout_truncated: false,
        stderr_truncated: false,
        duration_ms: 1,
    }
}

pub(super) async fn wait_for_release(receiver: &mut watch::Receiver<bool>) {
    let _ = receiver.wait_for(|released| *released).await;
}

pub(super) fn check_cancelled(cancel: &CancelToken) -> Result<(), String> {
    if cancel.is_cancelled() {
        return Err("The operation was cancelled.".to_string());
    }
    Ok(())
}

pub(super) async fn handle_run_command(
    backend: &FakeBackend,
    request: ExecRequest,
    cancel: CancelToken,
) -> Result<ExecToolResult, String> {
    let hold = {
        let mut state = lock(&backend.inner.state);
        state.run_command_requests.push(request.clone());
        state.hold_run_command
    };
    let active = backend
        .inner
        .active_run_commands
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        + 1;
    backend
        .inner
        .max_active_run_commands
        .fetch_max(active, std::sync::atomic::Ordering::SeqCst);
    backend
        .inner
        .started_run_commands
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let mut cancelled = cancel.is_cancelled();
    if hold && !cancelled {
        let mut receiver = backend.inner.release.subscribe();
        if !*receiver.borrow() {
            tokio::select! {
                _ = cancel.cancelled() => { cancelled = true; }
                _ = wait_for_release(&mut receiver) => {}
            }
        }
    }
    backend
        .inner
        .active_run_commands
        .fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    if cancelled {
        backend
            .inner
            .cancelled_run_commands
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        return Err("The command was cancelled.".to_string());
    }
    let (outcome, error) = {
        let state = lock(&backend.inner.state);
        (state.exec_outcome.clone(), state.exec_error.clone())
    };
    if let Some(error) = error {
        return Err(error);
    }
    let name = lock(&backend.inner.state)
        .hosts
        .iter()
        .find(|host| host.summary.id == request.host_id)
        .map(|host| host.summary.name.clone())
        .unwrap_or_else(|| request.host_id.clone());
    Ok(ExecToolResult::from_outcome(
        HostRef {
            id: request.host_id,
            name,
        },
        outcome.unwrap_or_else(default_outcome),
    ))
}
