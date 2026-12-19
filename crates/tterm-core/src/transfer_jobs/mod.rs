//! Resumable SFTP transfer jobs persisted across restarts.
//!
//! A job keeps only the routing, paths, state and non-sensitive metadata
//! needed to resume it. Passwords, private keys and other secrets belong in
//! the secret store and are rejected from `payload_json`.

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub mod repository;

pub const STATE_PENDING: &str = "pending";
pub const STATE_RUNNING: &str = "running";
pub const STATE_TRANSFERRING: &str = "transferring";
pub const STATE_PAUSED: &str = "paused";
pub const STATE_COMPLETED: &str = "completed";
pub const STATE_FAILED: &str = "failed";
pub const STATE_CANCELLED: &str = "cancelled";

/// States that must not be loaded for resumption. A new unfinished state is
/// included automatically because the unfinished query excludes this list.
pub const FINISHED_STATES: &[&str] = &[
    "completed",
    "complete",
    "done",
    "finished",
    "succeeded",
    "success",
    "failed",
    "failure",
    "error",
    "cancelled",
    "canceled",
];

/// One saved transfer job row.
///
/// The fields mirror the `transfer_jobs` table one to one. `payload_json`
/// holds a JSON document with resume metadata only, never credentials.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferJob {
    pub job_id: String,
    pub kind: String,
    pub connection_ref: String,
    pub host_label: String,
    pub local_path: String,
    pub remote_path: String,
    pub payload_json: String,
    pub state: String,
    pub created_at: i64,
    pub updated_at: i64,
}

impl TransferJob {
    /// Creates a pending job with empty payload metadata and current times.
    pub fn new(
        job_id: impl Into<String>,
        kind: impl Into<String>,
        connection_ref: impl Into<String>,
        host_label: impl Into<String>,
        local_path: impl Into<String>,
        remote_path: impl Into<String>,
    ) -> Self {
        let now = now_unix_ms();
        Self {
            job_id: job_id.into(),
            kind: kind.into(),
            connection_ref: connection_ref.into(),
            host_label: host_label.into(),
            local_path: local_path.into(),
            remote_path: remote_path.into(),
            payload_json: "{}".to_string(),
            state: STATE_PENDING.to_string(),
            created_at: now,
            updated_at: now,
        }
    }

    /// Whether the job has not reached a terminal state yet.
    pub fn is_unfinished(&self) -> bool {
        is_unfinished_state(&self.state)
    }

    /// Parses and validates the stored payload document.
    pub fn payload(&self) -> Result<Value, String> {
        let value = serde_json::from_str(&self.payload_json)
            .map_err(|error| format!("Failed to parse transfer job payload: {error}"))?;
        validate_payload_value(&value)?;
        Ok(value)
    }

    /// Replaces `payload_json` with a validated, secret-free JSON document.
    pub fn set_payload(&mut self, payload: &Value) -> Result<(), String> {
        validate_payload_value(payload)?;
        self.payload_json = serde_json::to_string(payload)
            .map_err(|error| format!("Failed to encode transfer job payload: {error}"))?;
        Ok(())
    }

    /// Marks the job as changed at `now_ms`.
    pub fn touch(&mut self, now_ms: i64) {
        self.updated_at = now_ms;
    }
}

/// The current time in milliseconds since the Unix epoch.
pub fn now_unix_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Whether `state` still needs to be loaded for resumption.
pub fn is_unfinished_state(state: &str) -> bool {
    let normalized = state.trim().to_ascii_lowercase();
    !FINISHED_STATES.contains(&normalized.as_str())
}

/// Loads every job in creation order.
pub fn load(connection: &Connection) -> Result<Vec<TransferJob>, String> {
    repository::load(connection)
}

/// Loads only jobs that are not in a terminal state.
pub fn load_unfinished(connection: &Connection) -> Result<Vec<TransferJob>, String> {
    repository::load_unfinished(connection)
}

/// Reads one job by id, or `None` when it does not exist.
pub fn get(connection: &Connection, job_id: &str) -> Result<Option<TransferJob>, String> {
    repository::get(connection, job_id)
}

/// Inserts a job or updates it in place, keeping `created_at` on conflict.
pub fn upsert(connection: &Connection, job: &TransferJob) -> Result<(), String> {
    repository::upsert(connection, job)
}

/// Updates an existing job and fails when its id is not stored.
pub fn update(connection: &Connection, job: &TransferJob) -> Result<(), String> {
    repository::update(connection, job)
}

/// Deletes a job by id; deleting a missing id is not an error.
pub fn delete(connection: &Connection, job_id: &str) -> Result<(), String> {
    repository::delete(connection, job_id)
}

pub(super) fn validate_job(job: &TransferJob) -> Result<(), String> {
    if job.job_id.trim().is_empty() {
        return Err("Transfer job id is required".to_string());
    }
    if job.kind.trim().is_empty() {
        return Err("Transfer job kind is required".to_string());
    }
    if job.state.trim().is_empty() {
        return Err("Transfer job state is required".to_string());
    }
    let value: Value = serde_json::from_str(&job.payload_json)
        .map_err(|error| format!("Transfer job payload is not valid JSON: {error}"))?;
    validate_payload_value(&value)
}

fn validate_payload_value(value: &Value) -> Result<(), String> {
    if let Some(path) = sensitive_path(value, "$") {
        return Err(format!(
            "Transfer job payload field '{path}' must not contain passwords, private keys or secrets"
        ));
    }
    Ok(())
}

fn sensitive_path(value: &Value, path: &str) -> Option<String> {
    match value {
        Value::Object(object) => {
            for (key, child) in object {
                let child_path = format!("{path}.{key}");
                if is_sensitive_key(key) {
                    return Some(child_path);
                }
                if let Some(found) = sensitive_path(child, &child_path) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(items) => items
            .iter()
            .enumerate()
            .find_map(|(index, item)| sensitive_path(item, &format!("{path}[{index}]"))),
        Value::String(text) if contains_private_key_material(text) => Some(path.to_string()),
        _ => None,
    }
}

fn is_sensitive_key(key: &str) -> bool {
    let normalized: String = key
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .map(|character| character.to_ascii_lowercase())
        .collect();
    [
        "password",
        "passwd",
        "passphrase",
        "privatekey",
        "sshkey",
        "secret",
        "credential",
        "token",
        "apikey",
        "authorization",
    ]
    .iter()
    .any(|needle| normalized.contains(*needle))
}

fn contains_private_key_material(text: &str) -> bool {
    let uppercase = text.to_ascii_uppercase();
    uppercase.contains("PRIVATE KEY-----") || uppercase.contains("PRIVATE KEY BLOCK")
}

#[cfg(test)]
mod tests;
