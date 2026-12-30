//! One-off remote commands for MCP over their own SSH exec channels.
//!
//! Commands use a dedicated connection pool, never the user's terminal tabs,
//! SFTP drawer or monitor sessions. Authentication is non-interactive, host
//! keys must already be pinned, and each command is cancelled, timed out and
//! truncated independently.

pub(crate) mod connect;
mod guard;
pub mod job_stream;
pub mod jobs;
pub(crate) mod pool;
mod run;
pub(crate) mod sudo;
#[cfg(test)]
mod tests;
mod truncate;

use crate::config::mcp_file::DEFAULT_MAX_CONCURRENT_PER_HOST;
use crate::ssh::context::ConnectionContext;
use crate::ssh::secret_store::types::SecretStoreState;
use std::sync::Arc;
use std::time::Duration;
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
    /// Run the command via sudo on the isolated exec channel.
    pub sudo: bool,
    /// Optional policy ceiling from McpLimits.max_output_bytes.
    pub policy_max_output_bytes: Option<u64>,
    /// Optional per-host concurrency cap from McpLimits.max_concurrent_per_host.
    pub max_concurrent_per_host: Option<u32>,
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

const IDLE_REAP_INTERVAL: Duration = Duration::from_secs(60);

struct IdleReaper {
    cancel: watch::Sender<bool>,
}

impl IdleReaper {
    fn spawn(pool: Arc<pool::ConnectionPool>) -> Option<Arc<Self>> {
        let runtime = tokio::runtime::Handle::try_current().ok()?;
        let (cancel, mut cancel_rx) = watch::channel(false);
        runtime.spawn(async move {
            let mut interval = tokio::time::interval(IDLE_REAP_INTERVAL);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    biased;
                    () = crate::sftp::internal::exec::cancelled(&mut cancel_rx) => break,
                    _ = interval.tick() => {
                        pool.reap_idle_async().await;
                    }
                }
            }
        });
        Some(Arc::new(Self { cancel }))
    }

    fn stop(&self) {
        let _ = self.cancel.send(true);
    }
}

impl Drop for IdleReaper {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Runs MCP commands over a dedicated, non-interactive SSH connection pool.
#[derive(Clone)]
pub struct RemoteExecService {
    connection: ConnectionContext,
    secrets: SecretStoreState,
    pool: Arc<pool::ConnectionPool>,
    jobs: Arc<jobs::JobRegistry>,
    host_limiter: Arc<guard::HostConcurrencyLimiter>,
    auth_cooldown: Arc<guard::AuthCooldownTracker>,
    idle_reaper: Option<Arc<IdleReaper>>,
}

impl RemoteExecService {
    /// Builds a service around the app's SSH context and saved-password vault.
    pub fn new(connection: ConnectionContext, secrets: SecretStoreState) -> Self {
        let pool = Arc::new(pool::ConnectionPool::default());
        let idle_reaper = IdleReaper::spawn(Arc::clone(&pool));
        Self {
            connection,
            secrets,
            pool,
            jobs: Arc::new(jobs::JobRegistry::new()),
            host_limiter: Arc::new(guard::HostConcurrencyLimiter::default()),
            auth_cooldown: Arc::new(guard::AuthCooldownTracker::default()),
            idle_reaper,
        }
    }

    /// Resolves `request.host_id`, opens or reuses its pooled connection and
    /// runs the command on its own exec channel.
    pub async fn run(
        &self,
        request: ExecRequest,
        cancel: watch::Receiver<bool>,
    ) -> Result<ExecOutcome, String> {
        if request.sudo && request.stdin.is_some() {
            return Err("Elevated sudo commands cannot also accept stdin input.".to_string());
        }
        let max_concurrent = request
            .max_concurrent_per_host
            .unwrap_or(DEFAULT_MAX_CONCURRENT_PER_HOST);
        let _permit = self
            .host_limiter
            .acquire(&request.host_id, max_concurrent, &cancel)
            .await?;
        self.auth_cooldown
            .check(&request.host_id, std::time::Instant::now())?;
        let secrets = self.secrets.clone();
        let host_id = request.host_id.clone();
        let sudo = request.sudo;
        // Profile and secret reads touch SQLite and keychain state; keep them
        // off the caller's async workers.
        let (plan, sudo_password) = crate::core::blocking::run_blocking(move || {
            let plan = connect::resolve_plan(&host_id, &secrets)?;
            let sudo_password = if sudo {
                sudo::resolve_mcp_sudo_password(
                    &secrets,
                    plan.profile_id.as_deref().unwrap_or(""),
                    &plan.profile_name,
                )?
            } else {
                None
            };
            Ok((plan, sudo_password))
        })
        .await?;
        run::run_on_plan(
            &self.connection,
            &self.pool,
            &self.auth_cooldown,
            &plan,
            request,
            sudo_password,
            cancel,
        )
        .await
    }

    /// Starts one background command and returns its job id.
    pub async fn start_job(
        &self,
        connection_id: &str,
        request: jobs::JobStartRequest,
        cancel: watch::Receiver<bool>,
    ) -> Result<String, String> {
        jobs::start_job(
            jobs::JobContext {
                connection: &self.connection,
                pool: &self.pool,
                secrets: &self.secrets,
                registry: &self.jobs,
                auth_cooldown: &self.auth_cooldown,
            },
            connection_id,
            request,
            cancel,
        )
        .await
    }

    /// Returns the host id of a job owned by this connection.
    pub fn job_host_id(&self, connection_id: &str, job_id: &str) -> Result<String, String> {
        self.jobs.host_id(connection_id, job_id)
    }

    /// Reads new output from a job owned by this connection.
    pub fn get_job(
        &self,
        connection_id: &str,
        request: &jobs::JobPollRequest,
    ) -> Result<jobs::JobPoll, String> {
        self.jobs.poll(connection_id, request)
    }

    /// Cancels a job owned by this connection and returns its status.
    pub async fn cancel_job(
        &self,
        connection_id: &str,
        job_id: &str,
    ) -> Result<jobs::JobSnapshot, String> {
        self.jobs.cancel(connection_id, job_id).await
    }

    /// Cancels and drops every job owned by one closed connection.
    pub fn connection_closed(&self, connection_id: &str) {
        self.jobs.cancel_connection(connection_id);
    }

    /// Cancels and drops every running job, for example when exec is disabled.
    pub fn cancel_all_jobs(&self) {
        self.jobs.cancel_all_jobs();
    }

    /// Cancels every job and closes every pooled MCP connection immediately.
    pub async fn close_all(&self) {
        if let Some(reaper) = &self.idle_reaper {
            reaper.stop();
        }
        let tasks = self.jobs.cancel_all_and_take_tasks();
        self.pool.close_all().await;
        for mut task in tasks {
            if tokio::time::timeout(std::time::Duration::from_secs(3), &mut task)
                .await
                .is_err()
            {
                task.abort();
                let _ = task.await;
            }
        }
    }
}
