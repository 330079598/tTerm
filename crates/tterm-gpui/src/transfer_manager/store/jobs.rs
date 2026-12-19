//! Pure conversion between transfer rows and persisted transfer jobs.
//!
//! The store never opens a database. These helpers serialize only routing,
//! paths, retry policy and non-sensitive progress metadata, restore unfinished
//! jobs as paused rows without starting work, and queue [`TransferJobChange`]
//! values for the window to apply later.

use std::collections::HashSet;

use serde_json::{Value, json};
use tterm_core::sftp::view::transfer::{TransferDirection, TransferPriority, TransferStatus};
use tterm_core::transfer_jobs::{STATE_PAUSED, STATE_PENDING, STATE_TRANSFERRING, TransferJob};

use super::cancel::CancelTarget;
use super::{TransferRetry, TransferStore, TransferTask};

/// One persisted job change the window should apply to the database.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransferJobChange {
    /// Insert or replace the stored job row.
    Upsert(TransferJob),
    /// Update an existing stored job row.
    Update(TransferJob),
    /// Delete the stored job row, when present.
    Delete(String),
}

impl TransferJobChange {
    /// The transfer job id this change names.
    pub fn job_id(&self) -> &str {
        match self {
            Self::Upsert(job) | Self::Update(job) => &job.job_id,
            Self::Delete(job_id) => job_id,
        }
    }
}

const METADATA_KEYS: [&str; 13] = [
    "direction",
    "batch_id",
    "file_name",
    "file_size",
    "transferred",
    "size_unknown",
    "skipped",
    "resumed_from",
    "parallelism",
    "priority",
    "start_ms",
    "end_ms",
    "error",
];

impl TransferRetry {
    /// The stable payload kind of this retry shape.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::UploadFile { .. } => "upload_file",
            Self::UploadBatch { .. } => "upload_batch",
            Self::DownloadFile { .. } => "download_file",
            Self::DownloadBatch { .. } => "download_batch",
        }
    }

    /// The tab or connection reference that owns this retry.
    pub fn tab_id(&self) -> &str {
        match self {
            Self::UploadFile { tab_id, .. }
            | Self::UploadBatch { tab_id, .. }
            | Self::DownloadFile { tab_id, .. }
            | Self::DownloadBatch { tab_id, .. } => tab_id,
        }
    }

    /// The transfer direction this retry starts.
    pub fn direction(&self) -> TransferDirection {
        match self {
            Self::UploadFile { .. } | Self::UploadBatch { .. } => TransferDirection::Upload,
            Self::DownloadFile { .. } | Self::DownloadBatch { .. } => TransferDirection::Download,
        }
    }

    /// The secret-free JSON object stored for this retry.
    pub fn resume_payload(&self) -> Result<Value, String> {
        let value = serde_json::to_value(self)
            .map_err(|error| format!("Failed to serialize transfer resume payload: {error}"))?;
        validate_safe_payload(&value)?;
        Ok(value)
    }

    /// The secret-free JSON text stored for this retry.
    pub fn resume_payload_json(&self) -> Result<String, String> {
        let value = self.resume_payload()?;
        serde_json::to_string(&value)
            .map_err(|error| format!("Failed to encode transfer resume payload: {error}"))
    }

    /// Alias for [`Self::resume_payload_json`].
    pub fn to_resume_payload_json(&self) -> Result<String, String> {
        self.resume_payload_json()
    }

    /// Alias for [`Self::resume_payload_json`].
    pub fn to_payload_json(&self) -> Result<String, String> {
        self.resume_payload_json()
    }

    /// Parses a secret-free retry payload from JSON text.
    pub fn from_resume_payload_json(payload: &str) -> Result<Self, String> {
        let value: Value = serde_json::from_str(payload)
            .map_err(|error| format!("Failed to parse transfer resume payload: {error}"))?;
        Self::from_resume_payload_value(&value)
    }

    /// Alias for [`Self::from_resume_payload_json`].
    pub fn from_payload_json(payload: &str) -> Result<Self, String> {
        Self::from_resume_payload_json(payload)
    }

    /// Parses and validates a secret-free retry payload value.
    pub fn from_resume_payload_value(value: &Value) -> Result<Self, String> {
        validate_safe_payload(value)?;
        serde_json::from_value(value.clone())
            .map_err(|error| format!("Invalid transfer resume payload: {error}"))
    }

    /// Builds a pending transfer job from this retry alone.
    pub fn to_transfer_job(&self, job_id: &str, now_ms: u64) -> Result<TransferJob, String> {
        let payload = self.resume_payload()?;
        let timestamp = unix_ms_i64(now_ms);
        let mut job = TransferJob {
            job_id: job_id.to_owned(),
            kind: direction_kind(self.direction()).to_owned(),
            connection_ref: self.tab_id().to_owned(),
            host_label: String::new(),
            local_path: retry_local_path(self),
            remote_path: retry_remote_path(self),
            payload_json: "{}".to_owned(),
            state: STATE_PENDING.to_owned(),
            created_at: timestamp,
            updated_at: timestamp,
        };
        job.set_payload(&payload)?;
        Ok(job)
    }

    /// Alias for [`Self::to_transfer_job`].
    pub fn to_job(&self, job_id: &str, now_ms: u64) -> Result<TransferJob, String> {
        self.to_transfer_job(job_id, now_ms)
    }
}

impl TransferTask {
    /// Builds the persisted job for an unfinished, resumable task.
    ///
    /// Completed, failed and cancelled rows return `None`: a finished row is
    /// never written as a job to resume after restart.
    pub fn to_transfer_job(&self, now_ms: u64) -> Result<Option<TransferJob>, String> {
        if !self.status.is_unfinished() {
            return Ok(None);
        }
        let Some(retry) = &self.retry else {
            return Ok(None);
        };
        let Some(state) = job_state(self.status) else {
            return Ok(None);
        };
        let payload = task_payload(self, retry)?;
        let mut job = TransferJob {
            job_id: self.id.clone(),
            kind: direction_kind(self.direction).to_owned(),
            connection_ref: self.tab_id.clone(),
            host_label: String::new(),
            local_path: self.local_path.clone(),
            remote_path: self.remote_path.clone(),
            payload_json: "{}".to_owned(),
            state: state.to_owned(),
            created_at: unix_ms_i64(self.start_ms),
            updated_at: unix_ms_i64(now_ms),
        };
        job.set_payload(&payload)?;
        Ok(Some(job))
    }

    /// Alias for [`Self::to_transfer_job`].
    pub fn to_job(&self, now_ms: u64) -> Result<Option<TransferJob>, String> {
        self.to_transfer_job(now_ms)
    }
}

impl TransferStore {
    /// Restores unfinished persisted jobs as paused transfer rows.
    ///
    /// Pending, running, transferring and paused rows all come back paused,
    /// keeping their paths, direction, progress and retry metadata. Nothing
    /// is started or sent to the network; the caller decides later when the
    /// user resumes a row. The return value is how many rows were restored.
    pub fn restore_jobs(&mut self, jobs: &[TransferJob], now_ms: u64) -> usize {
        let mut restored = 0;
        for job in jobs {
            if !job.is_unfinished() || self.task(&job.job_id).is_some() {
                continue;
            }
            let Some(task) = transfer_task_from_job(job, now_ms) else {
                continue;
            };
            self.upsert(task);
            self.job_ids.insert(job.job_id.clone());
            restored += 1;
        }
        restored
    }

    /// The queued job changes without removing them.
    pub fn persistence_changes(&self) -> &[TransferJobChange] {
        &self.job_changes
    }

    /// Drains the queued job changes for the window to persist.
    pub fn take_persistence_changes(&mut self) -> Vec<TransferJobChange> {
        std::mem::take(&mut self.job_changes)
    }

    /// Alias for [`Self::take_persistence_changes`].
    pub fn take_job_changes(&mut self) -> Vec<TransferJobChange> {
        self.take_persistence_changes()
    }

    /// Alias for [`Self::take_persistence_changes`].
    pub fn take_persistence_plan(&mut self) -> Vec<TransferJobChange> {
        self.take_persistence_changes()
    }

    /// Records the current job state of one task after a lifecycle change.
    pub(super) fn record_job_change(&mut self, id: &str, now_ms: u64) {
        let Some(task) = self.task(id).cloned() else {
            return;
        };
        if task.retry.is_none() {
            if self.job_ids.remove(id) {
                self.job_changes
                    .push(TransferJobChange::Delete(id.to_owned()));
            }
            return;
        }
        if task.status.is_unfinished() {
            let Ok(Some(job)) = task.to_transfer_job(now_ms) else {
                return;
            };
            if self.job_ids.insert(id.to_owned()) {
                self.job_changes.push(TransferJobChange::Upsert(job));
            } else {
                self.job_changes.push(TransferJobChange::Update(job));
            }
        } else if self.job_ids.remove(id) {
            self.job_changes
                .push(TransferJobChange::Delete(id.to_owned()));
        }
    }

    /// Records a task and its current children, as pause and cancel do.
    pub(super) fn record_job_change_for_family(&mut self, id: &str, now_ms: u64) {
        let children = self.child_ids(id);
        self.record_job_change(id, now_ms);
        for child_id in children {
            self.record_job_change(&child_id, now_ms);
        }
    }

    /// Queues deletions for removed rows that had a persisted job.
    pub(super) fn record_jobs_removed(&mut self, removed: &HashSet<String>) {
        let mut ids: Vec<String> = removed
            .iter()
            .filter(|id| self.job_ids.contains(*id))
            .cloned()
            .collect();
        ids.sort();
        for id in ids {
            self.job_ids.remove(&id);
            self.job_changes.push(TransferJobChange::Delete(id));
        }
    }
}

fn task_payload(task: &TransferTask, retry: &TransferRetry) -> Result<Value, String> {
    let mut value = retry.resume_payload()?;
    let Some(object) = value.as_object_mut() else {
        return Err("Transfer resume payload must be a JSON object".to_owned());
    };
    object.insert(
        "direction".to_owned(),
        json!(direction_kind(task.direction)),
    );
    object.insert("batch_id".to_owned(), json!(task.batch_id));
    object.insert("file_name".to_owned(), json!(task.file_name));
    object.insert("file_size".to_owned(), json!(task.file_size));
    object.insert("transferred".to_owned(), json!(task.transferred));
    object.insert("size_unknown".to_owned(), json!(task.size_unknown));
    object.insert("skipped".to_owned(), json!(task.skipped));
    object.insert("resumed_from".to_owned(), json!(task.resumed_from));
    object.insert("parallelism".to_owned(), json!(task.parallelism));
    object.insert("priority".to_owned(), json!(priority_name(task.priority)));
    object.insert("start_ms".to_owned(), json!(task.start_ms));
    object.insert("end_ms".to_owned(), json!(task.end_ms));
    object.insert("error".to_owned(), json!(task.error));
    validate_safe_payload(&value)?;
    Ok(value)
}

fn transfer_task_from_job(job: &TransferJob, now_ms: u64) -> Option<TransferTask> {
    let payload = job.payload().ok()?;
    let parsed_retry = retry_from_payload(&payload);
    let direction = parsed_retry
        .as_ref()
        .map(TransferRetry::direction)
        .or_else(|| {
            payload_string(&payload, "direction").and_then(|value| parse_direction_kind(&value))
        })
        .or_else(|| parse_direction_kind(&job.kind))?;
    if !matches!(
        direction,
        TransferDirection::Upload | TransferDirection::Download
    ) {
        return None;
    }
    let retry = parsed_retry.or_else(|| synthesized_retry(job, direction))?;
    let retry_local = retry_local_path(&retry);
    let retry_remote = retry_remote_path(&retry);
    let local_path = if job.local_path.is_empty() {
        retry_local
    } else {
        job.local_path.clone()
    };
    let remote_path = if job.remote_path.is_empty() {
        retry_remote
    } else {
        job.remote_path.clone()
    };
    let file_name = payload_string(&payload, "file_name")
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| default_file_name(direction, &local_path, &remote_path, &job.job_id));
    let batch_id = payload_string(&payload, "batch_id").filter(|id| !id.is_empty());
    let start_ms = payload_u64(&payload, "start_ms")
        .unwrap_or_else(|| u64::try_from(job.created_at).unwrap_or(0));
    let tab_id = if retry.tab_id().is_empty() {
        job.connection_ref.clone()
    } else {
        retry.tab_id().to_owned()
    };
    Some(TransferTask {
        id: job.job_id.clone(),
        tab_id,
        batch_id,
        direction,
        file_name,
        local_path,
        remote_path,
        file_size: payload_u64(&payload, "file_size").unwrap_or(0),
        transferred: payload_u64(&payload, "transferred").unwrap_or(0),
        status: TransferStatus::Paused,
        start_ms,
        end_ms: payload_u64(&payload, "end_ms").or(Some(now_ms)),
        speed: 0.0,
        error: None,
        skipped: payload_bool(&payload, "skipped").unwrap_or(false),
        size_unknown: payload_bool(&payload, "size_unknown").unwrap_or(false),
        resumed_from: payload_u64(&payload, "resumed_from").unwrap_or(0),
        parallelism: payload_u64(&payload, "parallelism")
            .and_then(|value| u32::try_from(value).ok())
            .unwrap_or(0),
        priority: payload_string(&payload, "priority")
            .map_or(TransferPriority::Normal, |value| parse_priority(&value)),
        retry: Some(retry),
        cancel: CancelTarget::Sftp,
    })
}

fn retry_from_payload(payload: &Value) -> Option<TransferRetry> {
    let source = payload
        .get("resume")
        .or_else(|| payload.get("retry"))
        .unwrap_or(payload);
    let mut retry_value = source.clone();
    if let Some(object) = retry_value.as_object_mut() {
        for key in METADATA_KEYS {
            object.remove(key);
        }
    }
    TransferRetry::from_resume_payload_value(&retry_value).ok()
}

fn synthesized_retry(job: &TransferJob, direction: TransferDirection) -> Option<TransferRetry> {
    let tab_id = job.connection_ref.clone();
    match direction {
        TransferDirection::Upload => Some(TransferRetry::UploadFile {
            tab_id,
            local_path: job.local_path.clone(),
            remote_path: job.remote_path.clone(),
        }),
        TransferDirection::Download => Some(TransferRetry::DownloadFile {
            tab_id,
            remote_path: job.remote_path.clone(),
            local_path: job.local_path.clone(),
        }),
        TransferDirection::Delete | TransferDirection::Compress | TransferDirection::Extract => {
            None
        }
    }
}

fn validate_safe_payload(value: &Value) -> Result<(), String> {
    let mut probe = TransferJob::new("payload", "resume", "", "", "", "");
    probe.set_payload(value)
}

fn job_state(status: TransferStatus) -> Option<&'static str> {
    match status {
        TransferStatus::Pending => Some(STATE_PENDING),
        TransferStatus::Transferring => Some(STATE_TRANSFERRING),
        TransferStatus::Paused => Some(STATE_PAUSED),
        TransferStatus::Completed | TransferStatus::Failed | TransferStatus::Cancelled => None,
    }
}

fn direction_kind(direction: TransferDirection) -> &'static str {
    match direction {
        TransferDirection::Upload => "upload",
        TransferDirection::Download => "download",
        TransferDirection::Delete => "delete",
        TransferDirection::Compress => "compress",
        TransferDirection::Extract => "extract",
    }
}

fn parse_direction_kind(value: &str) -> Option<TransferDirection> {
    let normalized = value.trim().to_ascii_lowercase();
    if normalized.contains("upload") {
        return Some(TransferDirection::Upload);
    }
    if normalized.contains("download") {
        return Some(TransferDirection::Download);
    }
    match normalized.as_str() {
        "delete" => Some(TransferDirection::Delete),
        "compress" | "archive" => Some(TransferDirection::Compress),
        "extract" => Some(TransferDirection::Extract),
        _ => None,
    }
}

fn priority_name(priority: TransferPriority) -> &'static str {
    match priority {
        TransferPriority::Normal => "normal",
        TransferPriority::High => "high",
    }
}

fn parse_priority(value: &str) -> TransferPriority {
    if value.trim().eq_ignore_ascii_case("high") {
        TransferPriority::High
    } else {
        TransferPriority::Normal
    }
}

fn retry_local_path(retry: &TransferRetry) -> String {
    match retry {
        TransferRetry::UploadFile { local_path, .. }
        | TransferRetry::DownloadFile { local_path, .. } => local_path.clone(),
        TransferRetry::UploadBatch { local_paths, .. } => local_paths.join(", "),
        TransferRetry::DownloadBatch {
            local_parent_path, ..
        } => local_parent_path.clone(),
    }
}

fn retry_remote_path(retry: &TransferRetry) -> String {
    match retry {
        TransferRetry::UploadFile { remote_path, .. }
        | TransferRetry::DownloadFile { remote_path, .. } => remote_path.clone(),
        TransferRetry::UploadBatch {
            remote_base_path, ..
        } => remote_base_path.clone(),
        TransferRetry::DownloadBatch { remote_paths, .. } => remote_paths.join(", "),
    }
}

fn default_file_name(
    direction: TransferDirection,
    local_path: &str,
    remote_path: &str,
    job_id: &str,
) -> String {
    let path = if direction == TransferDirection::Download {
        remote_path
    } else {
        local_path
    };
    path.rsplit(['/', '\\'])
        .find(|part| !part.is_empty())
        .map_or_else(|| job_id.to_owned(), str::to_owned)
}

fn payload_string(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn payload_u64(value: &Value, key: &str) -> Option<u64> {
    value.get(key).and_then(Value::as_u64)
}

fn payload_bool(value: &Value, key: &str) -> Option<bool> {
    value.get(key).and_then(Value::as_bool)
}

fn unix_ms_i64(now_ms: u64) -> i64 {
    i64::try_from(now_ms).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests;
