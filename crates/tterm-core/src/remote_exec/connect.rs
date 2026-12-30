//! Resolves saved hosts and opens the non-interactive SSH connections used by
//! MCP remote commands.

use crate::core::session::types::SessionPlan;
use crate::profiles::launch::{SavedSshLaunchError, load_saved_ssh_launch};
use crate::sftp::internal::connection::ensure_ssh_plan;
use crate::ssh::auth::AuthPrompter;
use crate::ssh::context::ConnectionContext;
use crate::ssh::jump::connect::{ConnectContext, SshTarget, open_target_ssh_session};
use crate::ssh::secret_store::types::SecretStoreState;
use crate::ssh::types::{ConnectionStatusOptions, HostKeyVerificationMode, SshConnectError};

use super::guard::AuthCooldownTracker;
use super::pool::PooledConnection;

const MCP_TAB_ID: &str = "mcp";

/// A mapped connection failure plus whether it was an authentication rejection.
pub(crate) struct ConnectFailure {
    /// The user-facing error message.
    pub(crate) message: String,
    /// Whether retries risk a remote authentication lockout.
    pub(crate) auth_failure: bool,
}

impl ConnectFailure {
    fn plain(message: String) -> Self {
        Self {
            message,
            auth_failure: false,
        }
    }
}
pub(crate) const VAULT_LOCKED_ERROR: &str = "tTerm is locked; unlock it in the application first";

/// Resolves a saved SSH host id to a connection plan with interactive or
/// privileged forwarding turned off.
pub(crate) fn resolve_plan(
    host_id: &str,
    secrets: &SecretStoreState,
) -> Result<SessionPlan, String> {
    let host_id = host_id.trim();
    if host_id.is_empty() {
        return Err("Host id is required".to_string());
    }
    let launch = load_saved_ssh_launch(host_id).map_err(|error| match error {
        SavedSshLaunchError::NotFound => format!("Saved SSH host '{host_id}' was not found"),
        SavedSshLaunchError::NotSsh => format!("Saved host '{host_id}' is not an SSH host"),
        SavedSshLaunchError::Unavailable(reason) => {
            format!("Failed to prepare saved host '{host_id}': {reason}")
        }
    })?;
    let mut connection = launch.connection;
    connection.agent_forward = false;
    connection.sftp_sudo = false;

    let mut plan = ensure_ssh_plan(secrets, Some(connection)).map_err(map_plan_error)?;
    // Normalization and secret loading must never turn either capability back on.
    plan.agent_forward = false;
    plan.sftp_sudo = false;
    Ok(plan)
}

/// MCP never answers host-key prompts, so every process policy is tightened to
/// pinned-only keys; an unknown or changed key then fails immediately.
pub(crate) fn enforce_host_key_policy(process: HostKeyVerificationMode) -> HostKeyVerificationMode {
    if process == HostKeyVerificationMode::RequirePinnedHostKey {
        return process;
    }
    HostKeyVerificationMode::RequirePinnedHostKey
}

/// Opens and authenticates one SSH session for a plan, routing through any
/// configured jump chain and proxy.
pub(crate) async fn connect_plan(
    connection: &ConnectionContext,
    plan: &SessionPlan,
    host_key_mode: HostKeyVerificationMode,
) -> Result<PooledConnection, String> {
    connect_plan_classified(connection, plan, host_key_mode)
        .await
        .map_err(|failure| failure.message)
}

/// Opens a session and keeps enough error detail to classify auth failures.
pub(crate) async fn connect_plan_classified(
    connection: &ConnectionContext,
    plan: &SessionPlan,
    host_key_mode: HostKeyVerificationMode,
) -> Result<PooledConnection, ConnectFailure> {
    let host = plan
        .host
        .as_deref()
        .ok_or_else(|| ConnectFailure::plain("SSH host is required".to_string()))?;
    let username = plan
        .username
        .as_deref()
        .ok_or_else(|| ConnectFailure::plain("SSH username is required".to_string()))?;

    // A standalone owner avoids the terminal tab map while keeping auth prompts
    // scoped to this connection attempt.
    let scope = crate::prompt_scope::PromptScope::new(connection.prompts.clone(), None).map_err(
        |error| ConnectFailure::plain(format!("Failed to prepare the SSH connection: {error}")),
    )?;
    let auth_prompter = AuthPrompter::Unavailable;
    let (jump_chain, handle) = open_target_ssh_session(
        ConnectContext {
            app: connection,
            tab_id: MCP_TAB_ID,
            prompts: &connection.prompts,
            status_options: ConnectionStatusOptions::QUIET,
            host_key_verification_mode: host_key_mode,
            prompt_owner: Some(&scope.owner),
            auth_prompter: &auth_prompter,
        },
        SshTarget::from_plan(plan, host, username),
    )
    .await
    .map_err(|error| {
        let auth_failure = AuthCooldownTracker::is_auth_failure(&error);
        ConnectFailure {
            message: map_connect_error(error, host),
            auth_failure,
        }
    })?;

    Ok(PooledConnection::new(handle, jump_chain))
}

pub(crate) fn map_plan_error(error: String) -> String {
    if error.contains("locked")
        || error.contains("Locked")
        || error.contains("master password")
        || error.contains("still being unlocked")
    {
        return VAULT_LOCKED_ERROR.to_string();
    }
    error
}

pub(crate) fn map_connect_error(error: SshConnectError, host: &str) -> String {
    match error {
        SshConnectError::HostKeyRejected => host_key_error(host),
        other => {
            let message = other.to_string();
            if message.contains("Unknown server key")
                || message.contains("SSH host key is not pinned")
                || message.contains("SSH host fingerprint changed")
            {
                return host_key_error(host);
            }
            if message.contains("authentication needs input from you") {
                return format!(
                    "{message}. Save this host's password in tTerm or use key \
                     authentication, then try again."
                );
            }
            message
        }
    }
}

fn host_key_error(host: &str) -> String {
    format!(
        "The SSH host key for {host} is unknown or has changed. Connect once in \
         tTerm and confirm the host key, then try again."
    )
}
