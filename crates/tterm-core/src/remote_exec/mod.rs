//! One-off remote commands for MCP over their own SSH exec channels.
//!
//! Commands use a dedicated connection pool, never the user's terminal tabs,
//! SFTP drawer or monitor sessions. Authentication is non-interactive, host
//! keys must already be pinned, and each command is cancelled, timed out and
//! truncated independently.

pub(crate) mod connect;
pub(crate) mod pool;
mod run;
#[cfg(test)]
mod tests;
mod truncate;

use crate::ssh::context::ConnectionContext;
use crate::ssh::secret_store::types::SecretStoreState;
use std::sync::Arc;
use tokio::sync::watch;

/// Timeout used when the request does not name one.
pub const DEFAULT_TIMEOUT_SECS: u64 = 60;
/// Largest timeout a request may ask for.
pub const MAX_TIMEOUT_SECS: u64 = 600;
/// Per-stream output budget used when the request does not name one.
pub const DEFAULT_MAX_OUTPUT_BYTES: usize = 65_536;
/// Smallest per-stream output budget a request may ask for.
pub const MIN_MAX_OUTPUT_BYTES: usize = 1024;
/// Largest per-stream output budget a request may ask for.
pub const MAX_MAX_OUTPUT_BYTES: usize = 1_048_576;
/// Largest standard input a command may receive.
pub const MAX_STDIN_BYTES: usize = 65_536;

/// One command to run on a saved SSH host.
#[derive(Debug, Clone, Default)]
pub struct ExecRequest {
    /// Saved SSH profile id.
    pub host_id: String,
    /// Command line passed to the remote login shell.
    pub command: String,
    /// Directory to enter before running the command.
    pub cwd: Option<String>,
    /// Command timeout in seconds, clamped to 1..=600; defaults to 60.
    pub timeout_secs: Option<u64>,
    /// Maximum bytes retained for each of stdout and stderr, clamped to
    /// 1024..=1_048_576; defaults to 65_536.
    pub max_output_bytes: Option<usize>,
    /// Optional standard input, at most 64 KiB.
    pub stdin: Option<String>,
}

/// Result of one remote command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecOutcome {
    /// Exit status reported by the server, when it reported one.
    pub exit_status: Option<u32>,
    /// `ExitSignal` reported by the server, when the process was signalled.
    pub signal: Option<String>,
    /// Whether the local timeout closed the channel.
    pub timed_out: bool,
    /// Decoded standard output, truncated when it exceeded the limit.
    pub stdout: String,
    /// Decoded standard error, truncated when it exceeded the limit.
    pub stderr: String,
    /// Whether the middle of standard output was removed.
    pub stdout_truncated: bool,
    /// Whether the middle of standard error was removed.
    pub stderr_truncated: bool,
    /// Time spent starting and running the command.
    pub duration_ms: u64,
}

/// Runs MCP commands over a dedicated, non-interactive SSH connection pool.
#[derive(Clone)]
pub struct RemoteExecService {
    connection: ConnectionContext,
    secrets: SecretStoreState,
    pool: Arc<pool::ConnectionPool>,
}

impl RemoteExecService {
    /// Builds a service around the app's SSH context and saved-password vault.
    pub fn new(connection: ConnectionContext, secrets: SecretStoreState) -> Self {
        Self {
            connection,
            secrets,
            pool: Arc::new(pool::ConnectionPool::default()),
        }
    }

    /// Resolves `request.host_id`, opens or reuses its pooled connection and
    /// runs the command on its own exec channel.
    pub async fn run(
        &self,
        request: ExecRequest,
        cancel: watch::Receiver<bool>,
    ) -> Result<ExecOutcome, String> {
        let secrets = self.secrets.clone();
        let host_id = request.host_id.clone();
        // Profile and secret reads touch SQLite and keychain state; keep them
        // off the caller's async workers.
        let plan =
            crate::core::blocking::run_blocking(move || connect::resolve_plan(&host_id, &secrets))
                .await?;
        run::run_on_plan(&self.connection, &self.pool, &plan, request, cancel).await
    }

    /// Closes every pooled MCP connection immediately.
    pub async fn close_all(&self) {
        self.pool.close_all().await;
    }
}
