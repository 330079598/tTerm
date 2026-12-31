//! Background remote-command jobs and their per-connection ownership.
//!
//! A job owns one SSH exec channel that keeps collecting output after
//! `start_job` returns. Jobs are owned by the MCP connection that started
//! them, capped per host, connection and process, and cancelled when their
//! connection closes or the endpoint shuts down.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use russh::Channel;
use russh::client::Msg;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::sftp::internal::exec::cancelled;
use crate::ssh::context::ConnectionContext;
use crate::ssh::secret_store::types::SecretStoreState;

use super::connect;
use super::guard::AuthCooldownTracker;
use super::job_stream::{CollectorInput, StreamWindow, collect_job, poll_shared};
use super::pool::{ConnectionKey, ConnectionPool};
use super::run::{compose_command, encode_stdin};

/// Default timeout for a background job, in seconds.
pub const DEFAULT_JOB_TIMEOUT_SECS: u64 = 600;
/// Largest timeout a background job may ask for.
pub const MAX_JOB_TIMEOUT_SECS: u64 = 3_600;
/// Default per-stream byte budget returned by one poll.
pub const DEFAULT_JOB_MAX_BYTES: usize = 65_536;
/// Smallest per-stream byte budget returned by one poll.
pub const MIN_JOB_MAX_BYTES: usize = 1_024;
/// Largest per-stream byte budget returned by one poll.
pub const MAX_JOB_MAX_BYTES: usize = 1_048_576;
/// Maximum bytes retained per output stream for a job.
pub const MAX_RETAINED_JOB_OUTPUT_BYTES: usize = 1_048_576;
/// Maximum running jobs on one host.
pub const MAX_RUNNING_JOBS_PER_HOST: usize = 4;
/// Maximum running jobs owned by one connection.
pub const MAX_RUNNING_JOBS_PER_CONNECTION: usize = 4;
/// Maximum running jobs in the process.
pub const MAX_RUNNING_JOBS: usize = 32;
/// Maximum completed jobs kept for one connection.
pub const MAX_COMPLETED_JOBS_PER_CONNECTION: usize = 16;

const OUTPUT_TTL: Duration = Duration::from_secs(15 * 60);
const CANCELLED: &str = "Command cancelled";
const CANCELLED_WAIT: Duration = Duration::from_secs(5);

/// The lifecycle state of a job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    /// The command is still running.
    Running,
    /// The command exited normally.
    Exited,
    /// The command was terminated by a signal.
    Signaled,
    /// The job timeout closed the channel.
    TimedOut,
    /// The job was cancelled with `cancel_job` or lifecycle cleanup.
    Cancelled,
}

impl JobStatus {
    /// The stable lowercase label used in MCP results.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Exited => "exited",
            Self::Signaled => "signaled",
            Self::TimedOut => "timed_out",
            Self::Cancelled => "cancelled",
        }
    }
}

/// One request to start a background job on a saved host.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobStartRequest {
    /// Saved SSH profile id.
    pub host_id: String,
    /// Command line passed to the remote login shell.
    pub command: String,
    /// Directory to enter before running the command.
    pub cwd: Option<String>,
    /// Job timeout in seconds, clamped to 1..=3600; defaults to 600.
    pub timeout_secs: Option<u64>,
    /// Optional standard input, at most 64 KiB.
    pub stdin: Option<String>,
}

/// One request to read new job output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobPollRequest {
    /// The job id from `start_job`.
    pub job_id: String,
    /// Opaque cursor from a previous poll, or `None` to read from the start.
    pub cursor: Option<String>,
    /// Maximum bytes returned for each of stdout and stderr.
    pub max_bytes: usize,
}

/// Decoded cursor positions for one job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobCursor {
    /// The job the cursor belongs to.
    pub job_id: String,
    /// Absolute byte offset in standard output.
    pub stdout_offset: u64,
    /// Absolute byte offset in standard error.
    pub stderr_offset: u64,
}

/// The result of one job poll.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobPoll {
    /// The job id.
    pub job_id: String,
    /// New decoded, redacted standard output since the cursor.
    pub stdout: String,
    /// New decoded, redacted standard error since the cursor.
    pub stderr: String,
    /// Cursor for the next poll.
    pub next_cursor: String,
    /// The current lifecycle state.
    pub status: JobStatus,
    /// Exit status when the server reported one.
    pub exit_status: Option<u32>,
    /// Exit signal when the server reported one.
    pub signal: Option<String>,
    /// Whether the job timeout closed the channel.
    pub timed_out: bool,
    /// Whether older stdout bytes had already been dropped before the cursor.
    pub stdout_truncated: bool,
    /// Whether older stderr bytes had already been dropped before the cursor.
    pub stderr_truncated: bool,
    /// Bytes dropped from stdout between the cursor and the retained start.
    pub stdout_dropped_bytes: u64,
    /// Bytes dropped from stderr between the cursor and the retained start.
    pub stderr_dropped_bytes: u64,
}

/// The final or current status summary of a job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobSnapshot {
    /// The lifecycle state.
    pub status: JobStatus,
    /// Exit status when reported.
    pub exit_status: Option<u32>,
    /// Exit signal when reported.
    pub signal: Option<String>,
    /// Whether the job timed out.
    pub timed_out: bool,
}

/// Generates an unguessable job id.
pub fn new_job_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Builds the shared unknown-or-foreign job error.
pub fn no_job_message(job_id: &str) -> String {
    format!("No available job is named \"{job_id}\".")
}

/// Encodes an opaque cursor for one job and pair of offsets.
pub fn encode_job_cursor(job_id: &str, stdout_offset: u64, stderr_offset: u64) -> String {
    URL_SAFE_NO_PAD.encode(format!("v1|{job_id}|{stdout_offset}|{stderr_offset}"))
}

/// Decodes a cursor, rejecting malformed tokens.
pub fn decode_job_cursor(cursor: &str) -> Result<JobCursor, String> {
    let invalid = || "The cursor is not valid.".to_string();
    let bytes = URL_SAFE_NO_PAD.decode(cursor).map_err(|_| invalid())?;
    let text = String::from_utf8(bytes).map_err(|_| invalid())?;
    let mut parts = text.split('|');
    if parts.next() != Some("v1") {
        return Err(invalid());
    }
    let job_id = parts
        .next()
        .filter(|id| !id.is_empty())
        .ok_or_else(invalid)?;
    let stdout_offset = parts
        .next()
        .ok_or_else(invalid)?
        .parse::<u64>()
        .map_err(|_| invalid())?;
    let stderr_offset = parts
        .next()
        .ok_or_else(invalid)?
        .parse::<u64>()
        .map_err(|_| invalid())?;
    if parts.next().is_some() {
        return Err(invalid());
    }
    Ok(JobCursor {
        job_id: job_id.to_string(),
        stdout_offset,
        stderr_offset,
    })
}

/// The effective job timeout after applying the default and bounds.
pub fn effective_job_timeout_secs(timeout_secs: Option<u64>) -> u64 {
    timeout_secs
        .unwrap_or(DEFAULT_JOB_TIMEOUT_SECS)
        .clamp(1, MAX_JOB_TIMEOUT_SECS)
}

/// The effective poll byte budget after applying the default and bounds.
pub fn effective_max_bytes(max_bytes: Option<usize>) -> usize {
    max_bytes
        .unwrap_or(DEFAULT_JOB_MAX_BYTES)
        .clamp(MIN_JOB_MAX_BYTES, MAX_JOB_MAX_BYTES)
}

pub(super) struct JobState {
    pub(super) status: JobStatus,
    pub(super) exit_status: Option<u32>,
    pub(super) signal: Option<String>,
    pub(super) timed_out: bool,
    pub(super) stdout: StreamWindow,
    pub(super) stderr: StreamWindow,
}

impl JobState {
    pub(super) fn snapshot(&self) -> JobSnapshot {
        JobSnapshot {
            status: self.status,
            exit_status: self.exit_status,
            signal: self.signal.clone(),
            timed_out: self.timed_out,
        }
    }
}

/// State shared between the job registry and its background collector.
pub(super) struct JobShared {
    finished: std::sync::OnceLock<Instant>,
    state: Mutex<JobState>,
    status: watch::Sender<JobStatus>,
}

impl JobShared {
    fn new() -> Self {
        let (status, _receiver) = watch::channel(JobStatus::Running);
        Self {
            finished: Default::default(),
            state: Mutex::new(JobState {
                status: JobStatus::Running,
                exit_status: None,
                signal: None,
                timed_out: false,
                stdout: StreamWindow::new(),
                stderr: StreamWindow::new(),
            }),
            status,
        }
    }

    pub(super) fn lock_state(&self) -> MutexGuard<'_, JobState> {
        lock(&self.state)
    }

    pub(super) fn append_stdout(&self, text: &str) {
        self.lock_state().stdout.append(text);
    }

    pub(super) fn append_stderr(&self, text: &str) {
        self.lock_state().stderr.append(text);
    }

    pub(super) fn finish(
        &self,
        status: JobStatus,
        exit_status: Option<u32>,
        signal: Option<String>,
        timed_out: bool,
    ) {
        {
            let mut state = self.lock_state();
            state.status = status;
            state.exit_status = exit_status;
            state.signal = signal;
            state.timed_out = timed_out;
        }
        self.finished.get_or_init(Instant::now);
        self.status.send_replace(status);
    }

    fn status(&self) -> JobStatus {
        self.lock_state().status
    }

    fn snapshot(&self) -> JobSnapshot {
        self.lock_state().snapshot()
    }

    fn discard_output(&self) {
        let mut state = self.lock_state();
        state.stdout = StreamWindow::new();
        state.stderr = StreamWindow::new();
    }
}

struct JobEntry {
    connection_id: String,
    host_id: String,
    sequence: u64,
    shared: Arc<JobShared>,
    cancel: watch::Sender<bool>,
}

struct RegistryState {
    jobs: HashMap<String, JobEntry>,
    tasks: Vec<JoinHandle<()>>,
    next_sequence: u64,
}

impl RegistryState {
    fn prune_tasks(&mut self) {
        self.tasks.retain(|task| !task.is_finished());
    }

    fn enforce_completed_cap(&mut self, connection_id: &str) {
        // Expire completed output lazily on access, without one timer per job.
        let now = Instant::now();
        let mut count = 0;
        self.jobs.retain(|_, entry| {
            let Some(end) = entry.shared.finished.get() else {
                return true;
            };
            if now.saturating_duration_since(*end) >= OUTPUT_TTL {
                return false;
            }
            count += usize::from(entry.connection_id == connection_id);
            true
        });
        if count <= MAX_COMPLETED_JOBS_PER_CONNECTION {
            return;
        }
        let mut completed: Vec<(u64, String)> = self
            .jobs
            .iter()
            .filter(|(_, entry)| entry.connection_id == connection_id)
            .filter(|(_, entry)| entry.shared.finished.get().is_some())
            .map(|(job_id, entry)| (entry.sequence, job_id.clone()))
            .collect();
        completed.sort_by_key(|(sequence, _)| *sequence);
        let remove = completed.len() - MAX_COMPLETED_JOBS_PER_CONNECTION;
        for (_, job_id) in completed.into_iter().take(remove) {
            self.jobs.remove(&job_id);
        }
    }

    fn running_counts(&self) -> (usize, HashMap<String, usize>, HashMap<String, usize>) {
        let mut total = 0;
        let mut per_host: HashMap<String, usize> = HashMap::new();
        let mut per_connection: HashMap<String, usize> = HashMap::new();
        for entry in self.jobs.values() {
            if entry.shared.status() == JobStatus::Running {
                total += 1;
                *per_host.entry(entry.host_id.clone()).or_insert(0) += 1;
                *per_connection
                    .entry(entry.connection_id.clone())
                    .or_insert(0) += 1;
            }
        }
        (total, per_host, per_connection)
    }
}

/// Registry of running and completed background jobs.
pub(crate) struct JobRegistry {
    state: Mutex<RegistryState>,
}

impl JobRegistry {
    pub(crate) fn new() -> Self {
        Self {
            state: Mutex::new(RegistryState {
                jobs: HashMap::new(),
                tasks: Vec::new(),
                next_sequence: 0,
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, RegistryState> {
        lock(&self.state)
    }

    fn reserve(
        &self,
        connection_id: &str,
        host_id: &str,
    ) -> Result<(String, Arc<JobShared>, watch::Receiver<bool>), String> {
        let mut state = self.lock();
        state.prune_tasks();
        state.enforce_completed_cap(connection_id);
        let (total, per_host, per_connection) = state.running_counts();
        if total >= MAX_RUNNING_JOBS {
            return Err(format!(
                "The MCP server already has {MAX_RUNNING_JOBS} running jobs. Wait for one to finish or cancel one with cancel_job before starting another."
            ));
        }
        if per_connection.get(connection_id).copied().unwrap_or(0)
            >= MAX_RUNNING_JOBS_PER_CONNECTION
        {
            return Err(format!(
                "This connection already has {MAX_RUNNING_JOBS_PER_CONNECTION} running jobs. Wait for one to finish or cancel one with cancel_job before starting another."
            ));
        }
        if per_host.get(host_id).copied().unwrap_or(0) >= MAX_RUNNING_JOBS_PER_HOST {
            return Err(format!(
                "Host {host_id} already has {MAX_RUNNING_JOBS_PER_HOST} running jobs. Wait for one to finish or cancel one with cancel_job before starting another."
            ));
        }
        let job_id = new_job_id();
        let shared = Arc::new(JobShared::new());
        let (cancel, cancel_rx) = watch::channel(false);
        let sequence = state.next_sequence;
        state.next_sequence = state.next_sequence.saturating_add(1);
        state.jobs.insert(
            job_id.clone(),
            JobEntry {
                connection_id: connection_id.to_string(),
                host_id: host_id.to_string(),
                sequence,
                shared: Arc::clone(&shared),
                cancel,
            },
        );
        Ok((job_id, shared, cancel_rx))
    }

    fn remove_reservation(&self, job_id: &str) {
        let mut state = self.lock();
        state.jobs.remove(job_id);
    }

    fn attach_task(&self, job_id: &str, task: JoinHandle<()>) -> Result<(), String> {
        let mut state = self.lock();
        let Some(entry) = state.jobs.get(job_id) else {
            task.abort();
            return Err(CANCELLED.to_string());
        };
        if *entry.cancel.borrow() {
            task.abort();
            return Err(CANCELLED.to_string());
        }
        state.tasks.push(task);
        Ok(())
    }

    fn lookup(&self, connection_id: &str, job_id: &str) -> Result<Arc<JobShared>, String> {
        let mut state = self.lock();
        state.enforce_completed_cap(connection_id);
        state
            .jobs
            .get(job_id)
            .filter(|entry| entry.connection_id == connection_id)
            .map(|entry| Arc::clone(&entry.shared))
            .ok_or_else(|| no_job_message(job_id))
    }

    pub(crate) fn host_id(&self, connection_id: &str, job_id: &str) -> Result<String, String> {
        let mut state = self.lock();
        state.enforce_completed_cap(connection_id);
        state
            .jobs
            .get(job_id)
            .filter(|entry| entry.connection_id == connection_id)
            .map(|entry| entry.host_id.clone())
            .ok_or_else(|| no_job_message(job_id))
    }

    pub(crate) fn poll(
        &self,
        connection_id: &str,
        request: &JobPollRequest,
    ) -> Result<JobPoll, String> {
        let shared = self.lookup(connection_id, &request.job_id)?;
        poll_shared(
            &request.job_id,
            &shared,
            request.cursor.as_deref(),
            request.max_bytes,
        )
    }

    pub(crate) async fn cancel(
        &self,
        connection_id: &str,
        job_id: &str,
    ) -> Result<JobSnapshot, String> {
        let (shared, cancel) = {
            let mut state = self.lock();
            state.enforce_completed_cap(connection_id);
            let Some(entry) = state
                .jobs
                .get(job_id)
                .filter(|entry| entry.connection_id == connection_id)
            else {
                return Err(no_job_message(job_id));
            };
            (Arc::clone(&entry.shared), entry.cancel.clone())
        };
        if shared.status() != JobStatus::Running {
            return Ok(shared.snapshot());
        }
        let mut status = shared.status.subscribe();
        let _ = cancel.send_replace(true);
        let _ = tokio::time::timeout(
            CANCELLED_WAIT,
            status.wait_for(|value| *value != JobStatus::Running),
        )
        .await;
        Ok(shared.snapshot())
    }

    pub(crate) fn cancel_connection(&self, connection_id: &str) {
        let mut state = self.lock();
        let remove: Vec<String> = state
            .jobs
            .iter()
            .filter(|(_, entry)| entry.connection_id == connection_id)
            .map(|(job_id, _)| job_id.clone())
            .collect();
        for job_id in remove {
            if let Some(entry) = state.jobs.remove(&job_id) {
                let _ = entry.cancel.send_replace(true);
                entry.shared.discard_output();
            }
        }
        state.prune_tasks();
    }

    pub(crate) fn cancel_all_jobs(&self) {
        let mut state = self.lock();
        let jobs: Vec<JobEntry> = state.jobs.drain().map(|(_, entry)| entry).collect();
        for entry in jobs {
            let _ = entry.cancel.send_replace(true);
            entry.shared.discard_output();
        }
    }

    pub(crate) fn cancel_all_and_take_tasks(&self) -> Vec<JoinHandle<()>> {
        let mut state = self.lock();
        let jobs: Vec<JobEntry> = state.jobs.drain().map(|(_, entry)| entry).collect();
        for entry in jobs {
            let _ = entry.cancel.send_replace(true);
            entry.shared.discard_output();
        }
        std::mem::take(&mut state.tasks)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Connection, pool, vault and registry handles needed to start a job.
#[derive(Clone, Copy)]
pub(crate) struct JobContext<'a> {
    pub(crate) connection: &'a ConnectionContext,
    pub(crate) pool: &'a ConnectionPool,
    pub(crate) secrets: &'a SecretStoreState,
    pub(crate) registry: &'a JobRegistry,
    pub(super) auth_cooldown: &'a AuthCooldownTracker,
}

/// Starts one command on a second SSH channel and returns its job id only
/// after the channel has started and standard input has been sent.
pub(crate) async fn start_job(
    context: JobContext<'_>,
    connection_id: &str,
    request: JobStartRequest,
    cancel: watch::Receiver<bool>,
) -> Result<String, String> {
    if request.command.trim().is_empty() {
        return Err("Command is required".to_string());
    }
    let (job_id, shared, job_cancel) = context.registry.reserve(connection_id, &request.host_id)?;
    let result = start_reserved(context, &job_id, shared, job_cancel, request, cancel).await;
    if result.is_err() {
        context.registry.remove_reservation(&job_id);
    }
    result.map(|()| job_id)
}

async fn start_reserved(
    context: JobContext<'_>,
    job_id: &str,
    shared: Arc<JobShared>,
    mut job_cancel: watch::Receiver<bool>,
    request: JobStartRequest,
    mut cancel: watch::Receiver<bool>,
) -> Result<(), String> {
    if *cancel.borrow() || *job_cancel.borrow() {
        return Err(CANCELLED.to_string());
    }
    context
        .auth_cooldown
        .check(&request.host_id, std::time::Instant::now())?;
    let host_id = request.host_id.clone();
    let secrets_state = context.secrets.clone();
    let (plan, secrets) = run_cancellable(&mut cancel, &mut job_cancel, async move {
        crate::core::blocking::run_blocking(move || {
            let plan = connect::resolve_plan(&host_id, &secrets_state)?;
            let secrets = collect_secret_values(&secrets_state);
            Ok((plan, secrets))
        })
        .await
    })
    .await?;
    let command = compose_command(&request.command, request.cwd.as_deref());
    let stdin = encode_stdin(request.stdin.as_deref(), plan.encoding)?;
    let timeout = Duration::from_secs(effective_job_timeout_secs(request.timeout_secs));
    let key = ConnectionKey::for_plan(&plan);
    let mode = connect::enforce_host_key_policy(crate::ssh::host_key_policy::current());
    let auth_host_id = request.host_id.clone();
    let auth_cooldown = context.auth_cooldown;
    let pooled = run_cancellable(&mut cancel, &mut job_cancel, async {
        context
            .pool
            .acquire(key, || async {
                match connect::connect_plan_classified(context.connection, &plan, mode).await {
                    Ok(connection) => Ok(connection),
                    Err(error) => {
                        if error.auth_failure {
                            auth_cooldown
                                .record_auth_failure(&auth_host_id, std::time::Instant::now());
                        }
                        Err(error.message)
                    }
                }
            })
            .await
    })
    .await?;
    context.auth_cooldown.record_success(&auth_host_id);
    let channel = start_channel(
        pooled.handle().as_ref(),
        &command,
        &stdin,
        &mut cancel,
        &mut job_cancel,
    )
    .await?;
    let deadline = Instant::now() + timeout;
    let input = CollectorInput {
        channel,
        encoding: plan.encoding,
        secrets,
        deadline,
        shared,
        cancel: job_cancel,
    };
    let task = tokio::spawn(collect_job(input));
    context.registry.attach_task(job_id, task)
}

fn collect_secret_values(state: &SecretStoreState) -> Vec<String> {
    let keys = match state.saved_keys() {
        Ok(keys) => keys,
        Err(_) => return Vec::new(),
    };
    let mut values = Vec::new();
    for key in keys {
        if let Ok(Some(value)) = state.get_password(&key)
            && !value.is_empty()
        {
            values.push(value);
        }
    }
    values
}

async fn run_cancellable<T, F>(
    cancel: &mut watch::Receiver<bool>,
    job_cancel: &mut watch::Receiver<bool>,
    future: F,
) -> Result<T, String>
where
    F: Future<Output = Result<T, String>>,
{
    let mut future = std::pin::pin!(future);
    tokio::select! {
        biased;
        () = cancelled(cancel) => Err(CANCELLED.to_string()),
        () = cancelled(job_cancel) => Err(CANCELLED.to_string()),
        result = &mut future => result,
    }
}

async fn start_channel(
    handle: &russh::client::Handle<crate::ssh::types::SshClientHandler>,
    command: &str,
    stdin: &[u8],
    cancel: &mut watch::Receiver<bool>,
    job_cancel: &mut watch::Receiver<bool>,
) -> Result<Channel<Msg>, String> {
    let channel = run_cancellable(cancel, job_cancel, async {
        handle
            .channel_open_session()
            .await
            .map_err(|error| format!("Failed to open SSH channel: {error}"))
    })
    .await?;
    let channel = channel;
    let exec = run_cancellable(cancel, job_cancel, async {
        channel
            .exec(true, command)
            .await
            .map_err(|error| format!("Failed to run the command on the server: {error}"))
    })
    .await;
    if let Err(error) = exec {
        let _ = channel.close().await;
        return Err(error);
    }
    let feed = run_cancellable(cancel, job_cancel, async {
        if !stdin.is_empty() {
            channel
                .data(stdin)
                .await
                .map_err(|error| format!("Failed to send standard input: {error}"))?;
        }
        channel
            .eof()
            .await
            .map_err(|error| format!("Failed to send standard input: {error}"))
    })
    .await;
    if let Err(error) = feed {
        let _ = channel.close().await;
        return Err(error);
    }
    Ok(channel)
}

#[cfg(test)]
mod retention_tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn expiry_only_applies_to_finished_jobs() {
        let registry = JobRegistry::new();
        let (done, shared, _) = registry.reserve("owner", "host").unwrap();
        let (live, _, _) = registry.reserve("owner", "host").unwrap();
        shared.finish(JobStatus::Exited, Some(0), None, false);
        tokio::time::advance(Duration::from_secs(899)).await;
        assert!(registry.host_id("owner", &done).is_ok());
        tokio::time::advance(Duration::from_secs(1)).await;
        assert!(registry.host_id("owner", &done).is_err());
        assert!(registry.host_id("owner", &live).is_ok());
    }
}
