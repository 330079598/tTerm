//! Background job behavior for `FakeBackend`.

use std::collections::HashMap;

use tterm_core::mcp::policy;
use tterm_core::mcp::{TOOL_CANCEL_JOB, TOOL_GET_JOB, ToolClass};
use tterm_core::remote_exec::job_stream::StreamWindow;
use tterm_core::remote_exec::jobs::{
    DEFAULT_JOB_MAX_BYTES, JobPoll, JobPollRequest, JobSnapshot, JobStartRequest, JobStatus,
    MAX_COMPLETED_JOBS_PER_CONNECTION, MAX_RUNNING_JOBS, MAX_RUNNING_JOBS_PER_CONNECTION,
    MAX_RUNNING_JOBS_PER_HOST, decode_job_cursor, effective_max_bytes, encode_job_cursor,
    new_job_id, no_job_message,
};

use super::{FakeBackend, default_outcome, lock};
use crate::backend::{CancelToken, ConnectionInfo};
use crate::tools::HostRef;
use crate::tools::hosts::unavailable_host_message;

/// Configurable background job state for the fake backend.
#[derive(Default)]
pub(super) struct FakeJobs {
    entries: HashMap<String, FakeJob>,
    requests: Vec<JobStartRequest>,
    sequence: u64,
    hold: bool,
    start_error: Option<String>,
    cancelled_jobs: usize,
}

struct FakeJob {
    connection_id: String,
    host_id: String,
    sequence: u64,
    status: JobStatus,
    exit_status: Option<u32>,
    signal: Option<String>,
    timed_out: bool,
    stdout: StreamWindow,
    stderr: StreamWindow,
}

impl FakeJob {
    fn snapshot(&self) -> JobSnapshot {
        JobSnapshot {
            status: self.status,
            exit_status: self.exit_status,
            signal: self.signal.clone(),
            timed_out: self.timed_out,
        }
    }

    fn finish(&mut self, outcome: &tterm_core::remote_exec::ExecOutcome) {
        self.stdout.append(&outcome.stdout);
        self.stderr.append(&outcome.stderr);
        self.exit_status = outcome.exit_status;
        self.signal = outcome.signal.clone();
        self.timed_out = outcome.timed_out;
        self.status = if outcome.timed_out {
            JobStatus::TimedOut
        } else if outcome.signal.is_some() {
            JobStatus::Signaled
        } else {
            JobStatus::Exited
        };
    }
}

impl FakeJobs {
    fn running_counts(&self) -> (usize, HashMap<String, usize>, HashMap<String, usize>) {
        let mut total = 0;
        let mut per_host = HashMap::new();
        let mut per_connection = HashMap::new();
        for entry in self.entries.values() {
            if entry.status == JobStatus::Running {
                total += 1;
                *per_host.entry(entry.host_id.clone()).or_insert(0) += 1;
                *per_connection
                    .entry(entry.connection_id.clone())
                    .or_insert(0) += 1;
            }
        }
        (total, per_host, per_connection)
    }

    fn enforce_completed_cap(&mut self, connection_id: &str) {
        let mut completed: Vec<(u64, String)> = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.connection_id == connection_id)
            .filter(|(_, entry)| entry.status != JobStatus::Running)
            .map(|(id, entry)| (entry.sequence, id.clone()))
            .collect();
        if completed.len() <= MAX_COMPLETED_JOBS_PER_CONNECTION {
            return;
        }
        completed.sort_by_key(|(sequence, _)| *sequence);
        let remove = completed.len() - MAX_COMPLETED_JOBS_PER_CONNECTION;
        for (_, id) in completed.into_iter().take(remove) {
            self.entries.remove(&id);
        }
    }
}

impl FakeBackend {
    /// Makes new jobs stay running until released or cancelled.
    pub fn set_hold_jobs(&self, hold: bool) {
        lock(&self.inner.state).jobs.hold = hold;
    }

    /// Releases every held job and finishes future jobs immediately.
    pub fn release_jobs(&self) {
        let outcome = {
            let mut state = lock(&self.inner.state);
            state.jobs.hold = false;
            state.exec_outcome.clone().unwrap_or_else(default_outcome)
        };
        let mut state = lock(&self.inner.state);
        let ids: Vec<String> = state
            .jobs
            .entries
            .iter()
            .filter(|(_, job)| job.status == JobStatus::Running)
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            if let Some(job) = state.jobs.entries.get_mut(&id) {
                job.finish(&outcome);
            }
        }
    }

    /// Finishes one held job with the configured outcome.
    pub fn finish_job(&self, job_id: &str) {
        let outcome = lock(&self.inner.state)
            .exec_outcome
            .clone()
            .unwrap_or_else(default_outcome);
        let mut state = lock(&self.inner.state);
        if let Some(job) = state.jobs.entries.get_mut(job_id)
            && job.status == JobStatus::Running
        {
            job.finish(&outcome);
        }
    }

    /// Appends output to a running fake job.
    pub fn push_job_output(&self, job_id: &str, stdout: &str, stderr: &str) -> Result<(), String> {
        let mut state = lock(&self.inner.state);
        let job = state
            .jobs
            .entries
            .get_mut(job_id)
            .ok_or_else(|| no_job_message(job_id))?;
        job.stdout.append(stdout);
        job.stderr.append(stderr);
        Ok(())
    }

    /// Makes the next `start_job` calls fail with the given error.
    pub fn set_job_start_error(&self, error: Option<String>) {
        lock(&self.inner.state).jobs.start_error = error;
    }

    /// The `start_job` requests recorded so far.
    pub fn job_requests(&self) -> Vec<JobStartRequest> {
        lock(&self.inner.state).jobs.requests.clone()
    }

    /// How many running fake jobs were cancelled.
    pub fn cancelled_jobs(&self) -> usize {
        lock(&self.inner.state).jobs.cancelled_jobs
    }

    pub(super) fn handle_start_job(
        &self,
        request: JobStartRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<String, String> {
        if cancel.is_cancelled() {
            return Err("The command was cancelled.".to_string());
        }
        if request.command.trim().is_empty() {
            return Err("Command is required".to_string());
        }
        let mut state = lock(&self.inner.state);
        if let Some(error) = state
            .jobs
            .start_error
            .clone()
            .or_else(|| state.exec_error.clone())
        {
            return Err(error);
        }
        let (total, per_host, per_connection) = state.jobs.running_counts();
        if total >= MAX_RUNNING_JOBS {
            return Err(format!(
                "The MCP server already has {MAX_RUNNING_JOBS} running jobs. Wait for one to finish or cancel one with cancel_job before starting another."
            ));
        }
        let connection_id = connection.connection_id.clone();
        if per_connection.get(&connection_id).copied().unwrap_or(0)
            >= MAX_RUNNING_JOBS_PER_CONNECTION
        {
            return Err(format!(
                "This connection already has {MAX_RUNNING_JOBS_PER_CONNECTION} running jobs on {}. Wait for one to finish or cancel one with cancel_job before starting another.",
                request.host_id
            ));
        }
        if per_host.get(&request.host_id).copied().unwrap_or(0) >= MAX_RUNNING_JOBS_PER_HOST {
            return Err(format!(
                "Host {} already has {MAX_RUNNING_JOBS_PER_HOST} running jobs. Wait for one to finish or cancel one with cancel_job before starting another.",
                request.host_id
            ));
        }
        let hold = state.jobs.hold;
        let outcome = state.exec_outcome.clone().unwrap_or_else(default_outcome);
        state.jobs.requests.push(request.clone());
        let job_id = new_job_id();
        let sequence = state.jobs.sequence;
        state.jobs.sequence = state.jobs.sequence.saturating_add(1);
        let mut job = FakeJob {
            connection_id: connection_id.clone(),
            host_id: request.host_id,
            sequence,
            status: JobStatus::Running,
            exit_status: None,
            signal: None,
            timed_out: false,
            stdout: StreamWindow::new(),
            stderr: StreamWindow::new(),
        };
        if !hold {
            job.finish(&outcome);
        }
        state.jobs.entries.insert(job_id.clone(), job);
        state.jobs.enforce_completed_cap(&connection_id);
        Ok(job_id)
    }

    pub(super) fn handle_job_host(
        &self,
        job_id: &str,
        connection: &ConnectionInfo,
    ) -> Result<HostRef, String> {
        let host_id = {
            let state = lock(&self.inner.state);
            state
                .jobs
                .entries
                .get(job_id)
                .filter(|job| job.connection_id == connection.connection_id)
                .map(|job| job.host_id.clone())
                .ok_or_else(|| no_job_message(job_id))?
        };
        let (name, access) = {
            let state = lock(&self.inner.state);
            state
                .hosts
                .iter()
                .find(|host| host.summary.id == host_id)
                .map(|host| (host.summary.name.clone(), host.summary.access))
                .ok_or_else(|| unavailable_host_message(&host_id))?
        };
        let visible = self
            .visible_hosts(connection)
            .into_iter()
            .any(|host| host.summary.id == host_id);
        if !visible {
            return Err(unavailable_host_message(&host_id));
        }
        let capabilities = lock(&self.inner.state).capabilities;
        if !capabilities.exec {
            return Err("This MCP capability is turned off in the AI access settings.".to_string());
        }
        if !policy::permits(access, ToolClass::Exec) {
            return Err(
                "This host only has read-only MCP access, which does not allow running commands."
                    .to_string(),
            );
        }
        Ok(HostRef { id: host_id, name })
    }

    pub(super) fn handle_get_job(
        &self,
        request: JobPollRequest,
        connection: &ConnectionInfo,
    ) -> Result<JobPoll, String> {
        let (stdout_offset, stderr_offset) = match request.cursor.as_deref() {
            None => (0, 0),
            Some(cursor) => {
                let parsed = decode_job_cursor(cursor)?;
                if parsed.job_id != request.job_id {
                    return Err("The cursor belongs to another job.".to_string());
                }
                (parsed.stdout_offset, parsed.stderr_offset)
            }
        };
        let max_bytes = if request.max_bytes == 0 {
            DEFAULT_JOB_MAX_BYTES
        } else {
            effective_max_bytes(Some(request.max_bytes))
        };
        let state = lock(&self.inner.state);
        let job = state
            .jobs
            .entries
            .get(&request.job_id)
            .filter(|job| job.connection_id == connection.connection_id)
            .ok_or_else(|| no_job_message(&request.job_id))?;
        let stdout = job.stdout.read(stdout_offset, max_bytes)?;
        let stderr = job.stderr.read(stderr_offset, max_bytes)?;
        let snapshot = job.snapshot();
        Ok(JobPoll {
            job_id: request.job_id.clone(),
            stdout: stdout.text,
            stderr: stderr.text,
            next_cursor: encode_job_cursor(&request.job_id, stdout.next_offset, stderr.next_offset),
            status: snapshot.status,
            exit_status: snapshot.exit_status,
            signal: snapshot.signal,
            timed_out: snapshot.timed_out,
            stdout_truncated: stdout.truncated,
            stderr_truncated: stderr.truncated,
            stdout_dropped_bytes: stdout.dropped_bytes,
            stderr_dropped_bytes: stderr.dropped_bytes,
        })
    }

    pub(super) fn handle_cancel_job(
        &self,
        job_id: &str,
        connection: &ConnectionInfo,
    ) -> Result<JobSnapshot, String> {
        let mut state = lock(&self.inner.state);
        state.jobs.enforce_completed_cap(&connection.connection_id);
        let job = state
            .jobs
            .entries
            .get_mut(job_id)
            .filter(|job| job.connection_id == connection.connection_id)
            .ok_or_else(|| no_job_message(job_id))?;
        let cancelled = job.status == JobStatus::Running;
        if cancelled {
            job.status = JobStatus::Cancelled;
            job.timed_out = false;
        }
        let snapshot = job.snapshot();
        if cancelled {
            state.jobs.cancelled_jobs += 1;
        }
        Ok(snapshot)
    }

    pub(super) fn handle_jobs_connection_closed(&self, connection_id: &str) {
        let mut state = lock(&self.inner.state);
        let remove: Vec<String> = state
            .jobs
            .entries
            .iter()
            .filter(|(_, job)| job.connection_id == connection_id)
            .map(|(id, _)| id.clone())
            .collect();
        for job_id in remove {
            if let Some(job) = state.jobs.entries.remove(&job_id)
                && job.status == JobStatus::Running
            {
                state.jobs.cancelled_jobs += 1;
            }
        }
    }
}

pub(super) fn fake_job_tool(tool_name: &str) -> bool {
    tool_name == TOOL_GET_JOB || tool_name == TOOL_CANCEL_JOB
}
