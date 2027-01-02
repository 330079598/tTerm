//! System monitoring: the per-platform metric collectors, the snapshot
//! types the clients show, the pure calculations and formatting the monitor UI
//! shares, and the sessions that collect them.

pub mod archive;
mod cadence;
pub mod compute;
pub mod diagnostics;
pub mod history;
pub mod metrics;
pub mod prompts;
mod session;
pub(crate) mod shared;
pub mod types;

use crate::core::session::types::PtyConnectionOptions;
use crate::monitor::session::collect_metrics_snapshot;
use crate::monitor::session::get_or_open_monitor_session;
use crate::monitor::session::monitor_connection_fingerprint;
use crate::monitor::session::reap_idle_monitor_sessions;
use crate::monitor::session::release_monitor_session_inner;
use crate::monitor::types::MonitorSessionMap;
use crate::monitor::types::ServerMetricsSnapshot;
use crate::ssh::secret_store::types::SecretStoreState;
use crate::{core::session::normalize_connection, core::session::resolve_ssh_password};

pub struct GetServerMetricsSnapshotInput {
    pub details: diagnostics::Details,
    pub tab_id: String,
    pub session_nonce: u32,
    /// Only standalone clients supply credentials. A missing tab must never initiate a login.
    pub connection: Option<PtyConnectionOptions>,
    /// Dropping the sender cancels this sample without touching the shell.
    pub cancel: Option<tokio::sync::oneshot::Receiver<()>>,
}

pub async fn get_server_metrics_snapshot_service(
    app: crate::ssh::context::ConnectionContext,
    prompt_state: std::sync::Arc<crate::prompts::PromptBroker>,
    secret_state: SecretStoreState,
    monitor_sessions: MonitorSessionMap,
    registry: std::sync::Arc<prompts::PendingMonitorPrompts>,
    arguments: GetServerMetricsSnapshotInput,
) -> Result<ServerMetricsSnapshot, String> {
    let GetServerMetricsSnapshotInput {
        details,
        tab_id,
        session_nonce,
        connection,
        cancel,
    } = arguments;

    // A live terminal has already authenticated, including any jump hosts and OTP.
    if let Some(slot) = shared::lookup(&app, &tab_id, session_nonce).await? {
        return shared::sample(&app, &tab_id, session_nonce, slot, details, cancel).await;
    }
    if connection.is_none() {
        return Err("SSH terminal closed".into());
    }
    let mut plan = normalize_connection(connection)?;
    if !matches!(plan.kind, crate::core::state::SessionKind::Ssh) {
        return Err("Server monitoring requires an SSH connection".to_string());
    }
    resolve_ssh_password(&secret_state, &mut plan)?;
    reap_idle_monitor_sessions(monitor_sessions.clone()).await;

    let fingerprint = monitor_connection_fingerprint(&plan)?;
    let monitor_session = get_or_open_monitor_session(
        session::MonitorContext {
            connection: &app,
            registry: &registry,
        },
        &tab_id,
        session_nonce,
        &plan,
        &fingerprint,
        prompt_state.clone(),
        monitor_sessions.clone(),
    )
    .await?;

    let sample = tokio::time::timeout(
        std::time::Duration::from_secs(12),
        collect_metrics_snapshot(monitor_session, details),
    )
    .await
    .unwrap_or_else(|_| {
        Err("Monitor sample timed out. Check the SSH connection and remote mounts.".to_owned())
    });
    match sample {
        Ok(snapshot) => Ok(snapshot),
        Err(error) => {
            release_monitor_session_inner(
                monitor_sessions.clone(),
                &tab_id,
                Some(session_nonce),
                "monitor metrics failed",
            )
            .await;
            Err(error)
        }
    }
}

pub struct ReleaseServerMonitorSessionInput {
    pub tab_id: String,
    pub session_nonce: Option<u32>,
}

pub async fn release_server_monitor_session_service(
    app: crate::ssh::context::ConnectionContext,
    monitor_sessions: MonitorSessionMap,
    registry: std::sync::Arc<prompts::PendingMonitorPrompts>,
    arguments: ReleaseServerMonitorSessionInput,
) -> Result<(), String> {
    let ReleaseServerMonitorSessionInput {
        tab_id,
        session_nonce,
    } = arguments;

    registry.cancel(&app.prompts, &tab_id, session_nonce);
    reap_idle_monitor_sessions(monitor_sessions.clone()).await;
    release_monitor_session_inner(
        monitor_sessions.clone(),
        &tab_id,
        session_nonce,
        "monitor session released",
    )
    .await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::session::types::{JumpHostPlan, SessionPlan};
    use crate::core::state::SessionKind;

    fn ssh_plan(host: &str, username: &str, profile_name: &str) -> SessionPlan {
        SessionPlan {
            kind: SessionKind::Ssh,
            profile_id: None,
            profile_name: profile_name.to_string(),
            host: Some(host.to_string()),
            port: 22,
            username: Some(username.to_string()),
            password: None,
            ignore_saved_password: false,
            remember_password: false,
            keepalive_interval_secs: 15,
            keepalive_count_max: 3,
            reconnect_enabled: false,
            reconnect_max_attempts: 0,
            private_key_path: None,
            private_key_passphrase: None,
            certificate_path: None,
            use_agent: false,
            keyboard_interactive: false,
            auto_auth: false,
            agent_forward: false,
            terminal_shell: None,
            jump_hosts: Vec::new(),
            encoding: Default::default(),
            shell_integration: false,
            session_log: Default::default(),
            proxy_choice: Default::default(),
            proxy: None,
            serial: None,
            sftp_sudo: false,
        }
    }

    #[test]
    fn monitor_connection_fingerprint_distinguishes_embedded_separators() {
        let first = ssh_plan("b", "c", "a|");
        let second = ssh_plan("|b", "c", "a");

        assert_ne!(
            monitor_connection_fingerprint(&first).unwrap(),
            monitor_connection_fingerprint(&second).unwrap()
        );
    }

    #[test]
    fn monitor_connection_fingerprint_distinguishes_jump_host_boundaries() {
        let mut first = ssh_plan("target", "user", "profile");
        first.jump_hosts.push(JumpHostPlan {
            host: "a|b".to_string(),
            port: 22,
            username: "jump".to_string(),
            password: None,
            private_key_path: None,
            private_key_passphrase: None,
            certificate_path: None,
            use_agent: false,
            keyboard_interactive: false,
            auto_auth: false,
            profile_id: None,
        });

        let mut second = ssh_plan("target", "user", "profile");
        second.jump_hosts.push(JumpHostPlan {
            host: "a".to_string(),
            port: 22,
            username: "b|jump".to_string(),
            password: None,
            private_key_path: None,
            private_key_passphrase: None,
            certificate_path: None,
            use_agent: false,
            keyboard_interactive: false,
            auto_auth: false,
            profile_id: None,
        });

        assert_ne!(
            monitor_connection_fingerprint(&first).unwrap(),
            monitor_connection_fingerprint(&second).unwrap()
        );
    }
}
