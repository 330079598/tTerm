//! Shared helpers for the fake backend and its submodules.

use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use super::{Authorization, ConnectionInfo, FakeBackend, HostDetail};
use crate::backend::{CancelToken, ScreenProbe};
use crate::tools::HostRef;
use crate::tools::exec::ExecToolResult;
use tokio::sync::watch;
use tterm_core::mcp::host_view::{allowed_tools, group_path_matches};
use tterm_core::mcp::{CapabilityToggles, McpAccessLevel};
use tterm_core::remote_exec::{ExecOutcome, ExecRequest};

pub(super) fn screen_probes(
    backend: &FakeBackend,
    sessions: &[&str],
) -> Result<Vec<ScreenProbe>, String> {
    let state = lock(&backend.inner.state);
    sessions
        .iter()
        .map(|session| {
            let tab = state
                .sessions
                .iter()
                .find(|tab| tab.id == *session)
                .ok_or("Tab closed")?;
            let id = tab.id.clone();
            let inner = backend.inner.clone();
            Ok(ScreenProbe {
                generation: None,
                host_id: tab.host_id.clone(),
                version: Box::new(move || {
                    Some(
                        lock(&inner.state)
                            .screen_versions
                            .get(&id)
                            .copied()
                            .unwrap_or_default(),
                    )
                }),
            })
        })
        .collect()
}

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

pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

impl FakeBackend {
    /// Overrides the authorization decision for one host id.
    pub fn set_host_authorization(&self, host_id: &str, authorization: Authorization) {
        lock(&self.inner.state)
            .host_authorizations
            .insert(host_id.to_string(), authorization);
    }
}

/// Builds a granted host summary for tests.
pub fn test_host(
    id: &str,
    name: &str,
    access: McpAccessLevel,
) -> tterm_core::mcp::host_view::HostSummary {
    let capabilities = CapabilityToggles::default();
    tterm_core::mcp::host_view::HostSummary {
        id: id.to_string(),
        name: name.to_string(),
        group_path: Some("prod/web".to_string()),
        address: Some("10.0.1.21".to_string()),
        port: 22,
        username: Some("deploy".to_string()),
        distro: Some("ubuntu".to_string()),
        via_jump_hosts: 0,
        via_proxy: false,
        access,
        allowed_tools: allowed_tools(access, &capabilities),
    }
}

/// Reads a JSON value without panicking on test timeouts.
pub async fn wait_until<F: Fn() -> bool>(condition: F, timeout: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if condition() {
            return true;
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}
