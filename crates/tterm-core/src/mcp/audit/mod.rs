//! Local-only MCP audit records: argument summarization, storage and
//! retention cleanup.
//!
//! Records are written to the device database and deliberately stay out of
//! backups and sync. Raw argument values that look like credentials are
//! replaced with `[redacted]`, and output bodies are not stored unless the
//! user enables an output prefix.

pub mod retention;
pub mod store;
#[cfg(test)]
mod tests;

use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::redact::REDACTED;

/// The maximum number of characters kept in the argument summary.
pub const ARGUMENT_SUMMARY_CHARS: usize = 200;
/// The maximum number of bytes kept in the full command text.
pub const COMMAND_TEXT_MAX_BYTES: usize = 4096;
/// The hard cap on captured output prefix bytes, regardless of settings.
pub const OUTPUT_PREFIX_MAX_BYTES: u64 = 65_536;
/// How many rows one audit query returns, newest first.
pub const PAGE_LIMIT: u32 = 200;
/// Milliseconds in one day, used by retention cleanup.
pub const DAY_MS: i64 = 86_400_000;

/// The authorization decision recorded for a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditAuthorization {
    /// Policy allowed the call without a dialog.
    Allowed,
    /// The user approved the call in the dialog.
    AllowedAfterApproval,
    /// Policy, the user or a failure denied the call.
    Denied,
    /// The approval dialog timed out.
    TimedOut,
}

impl AuditAuthorization {
    /// The stable string stored in the database.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Allowed => "allowed",
            Self::AllowedAfterApproval => "allowed_after_approval",
            Self::Denied => "denied",
            Self::TimedOut => "timed_out",
        }
    }

    fn from_db(value: &str) -> Option<Self> {
        match value {
            "allowed" => Some(Self::Allowed),
            "allowed_after_approval" => Some(Self::AllowedAfterApproval),
            "denied" => Some(Self::Denied),
            "timed_out" => Some(Self::TimedOut),
            _ => None,
        }
    }

    /// Whether the user approved the call in the approval dialog.
    pub fn approved(self) -> bool {
        self == Self::AllowedAfterApproval
    }
}

/// The result recorded for a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditResult {
    /// The tool completed successfully.
    Success,
    /// The tool failed or rejected its arguments.
    Failure,
    /// Authorization denied the call.
    Denied,
    /// The call timed out, either in approval or in `run_command`.
    TimedOut,
}

impl AuditResult {
    /// The stable string stored in the database.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Failure => "failure",
            Self::Denied => "denied",
            Self::TimedOut => "timed_out",
        }
    }

    fn from_db(value: &str) -> Option<Self> {
        match value {
            "success" => Some(Self::Success),
            "failure" => Some(Self::Failure),
            "denied" => Some(Self::Denied),
            "timed_out" => Some(Self::TimedOut),
            _ => None,
        }
    }
}

/// The raw facts of one tool call before storage-specific fields are built.
#[derive(Debug, Clone, PartialEq)]
pub struct AuditRecordInput {
    /// Unix time in milliseconds when the call completed.
    pub created_at_ms: i64,
    /// The accepted connection's id.
    pub connection_id: String,
    /// The self-reported client name.
    pub client_name: Option<String>,
    /// The self-reported client version.
    pub client_version: Option<String>,
    /// The self-reported parent process name.
    pub parent_name: Option<String>,
    /// Whether the call came from a remote HTTP/HTTPS MCP client.
    pub is_remote: bool,
    /// Peer socket address for remote calls, when available.
    pub remote_addr: Option<String>,
    /// The tool name.
    pub tool: String,
    /// The resolved host id, when the tool targeted one.
    pub host_id: Option<String>,
    /// The resolved host display name, when the tool targeted one.
    pub host_name: Option<String>,
    /// The raw arguments object passed to the tool.
    pub arguments: Value,
    /// The authorization outcome.
    pub authorization: AuditAuthorization,
    /// Why authorization denied or timed out, when applicable.
    pub deny_reason: Option<String>,
    /// The call result.
    pub result: AuditResult,
    /// The tool error text, when the call failed or was denied.
    pub error_text: Option<String>,
    /// The remote exit status for `run_command`, when reported.
    pub exit_status: Option<i64>,
    /// The tool's returned text content, used for its hash and optional prefix.
    pub output_text: Option<String>,
    /// The call duration in milliseconds.
    pub duration_ms: i64,
}

/// One persisted audit record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditRecord {
    /// The database row id.
    pub id: i64,
    /// Unix time in milliseconds.
    pub created_at_ms: i64,
    /// The connection that made the call.
    pub connection_id: String,
    /// The self-reported client name.
    pub client_name: Option<String>,
    /// The self-reported client version.
    pub client_version: Option<String>,
    /// The self-reported parent process name.
    pub parent_name: Option<String>,
    /// Whether the call came from a remote HTTP/HTTPS MCP client.
    #[serde(default)]
    pub is_remote: bool,
    /// Peer socket address for remote calls, when available.
    #[serde(default)]
    pub remote_addr: Option<String>,
    /// The tool name.
    pub tool: String,
    /// The resolved host id.
    pub host_id: Option<String>,
    /// The resolved host name.
    pub host_name: Option<String>,
    /// The summarized arguments.
    pub argument_summary: String,
    /// The full command for `run_command`, `run_command_many`, `start_job` or
    /// `run_snippet`, truncated to 4 KiB.
    pub command_text: Option<String>,
    /// The authorization decision.
    pub authorization: AuditAuthorization,
    /// Why authorization denied or timed out.
    pub deny_reason: Option<String>,
    /// Whether the user approved the call in the dialog.
    pub approved: bool,
    /// The call result.
    pub result: AuditResult,
    /// The error text, when any.
    pub error_text: Option<String>,
    /// The remote exit status, when reported.
    pub exit_status: Option<i64>,
    /// The returned text byte count on success.
    pub output_bytes: Option<i64>,
    /// The SHA-256 hex digest of the returned text on success.
    pub output_sha256: Option<String>,
    /// The captured output prefix when enabled.
    pub output_prefix: Option<String>,
    /// The call duration in milliseconds.
    pub duration_ms: i64,
}

/// The optional filters of an audit query.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuditFilter {
    /// Substring match on the host name or id.
    pub host: Option<String>,
    /// Substring match on the client name.
    pub client: Option<String>,
    /// Exact result match.
    pub result: Option<AuditResult>,
    /// When true, return only calls made over a remote MCP connection.
    pub remote_only: bool,
    /// Number of newest matching rows to skip for pagination.
    pub offset: u32,
}

/// One page of audit rows with the total matching count.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuditPage {
    /// The newest matching rows, limited to [`PAGE_LIMIT`].
    pub rows: Vec<AuditRecord>,
    /// How many rows match the filter in total.
    pub total: u64,
}

/// Builds a persisted record from a raw call input and an output-prefix limit.
pub fn build_record(input: &AuditRecordInput, output_prefix_bytes: u64) -> AuditRecord {
    let argument_summary = summarize_tool_arguments(&input.tool, &input.arguments);
    let command_text = command_text(&input.tool, &input.arguments);
    let (output_bytes, output_sha256, output_prefix) = output_fields(input, output_prefix_bytes);
    let remote_addr = input
        .remote_addr
        .as_deref()
        .map(str::trim)
        .filter(|address| !address.is_empty())
        .map(str::to_string);
    AuditRecord {
        id: 0,
        created_at_ms: input.created_at_ms,
        connection_id: input.connection_id.clone(),
        client_name: input.client_name.clone(),
        client_version: input.client_version.clone(),
        parent_name: input.parent_name.clone(),
        is_remote: input.is_remote,
        remote_addr,
        tool: input.tool.clone(),
        host_id: input.host_id.clone(),
        host_name: input.host_name.clone(),
        argument_summary,
        command_text,
        authorization: input.authorization,
        deny_reason: input.deny_reason.clone(),
        approved: input.authorization.approved(),
        result: input.result,
        error_text: input.error_text.clone(),
        exit_status: input.exit_status,
        output_bytes,
        output_sha256,
        output_prefix,
        duration_ms: input.duration_ms,
    }
}

/// The first 200 characters of `command`, or of the redacted compact arguments.
pub fn summarize_arguments(arguments: &Value) -> String {
    if let Some(command) = arguments
        .get("command")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
    {
        return truncate_chars(command, ARGUMENT_SUMMARY_CHARS);
    }
    let redacted = redact_secret_values(arguments);
    let compact = serde_json::to_string(&redacted).unwrap_or_default();
    truncate_chars(&compact, ARGUMENT_SUMMARY_CHARS)
}

/// Summarizes arguments for one tool, omitting bodies from write summaries.
pub fn summarize_tool_arguments(tool: &str, arguments: &Value) -> String {
    if tool == super::TOOL_SFTP_WRITE {
        return summarize_write_arguments(arguments);
    }
    if tool == super::TOOL_SEND_TO_SESSION {
        return summarize_send_to_session_arguments(arguments);
    }
    if tool == super::TOOL_RUN_COMMAND || tool == super::TOOL_RUN_COMMAND_MANY {
        let summary = summarize_command_arguments(arguments);
        if tool == super::TOOL_RUN_COMMAND && sudo_requested(arguments) {
            return truncate_chars(&format!("[sudo] {summary}"), ARGUMENT_SUMMARY_CHARS);
        }
        return summary;
    }
    summarize_arguments(arguments)
}

/// Summarizes a command tool without ever keeping its standard input.
fn summarize_command_arguments(arguments: &Value) -> String {
    if let Some(command) = arguments
        .get("command")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
    {
        return truncate_chars(command, ARGUMENT_SUMMARY_CHARS);
    }
    let mut without_stdin = arguments.clone();
    if let Some(map) = without_stdin.as_object_mut() {
        map.remove("stdin");
    }
    summarize_arguments(&without_stdin)
}

fn summarize_write_arguments(arguments: &Value) -> String {
    let path = arguments
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let (bytes, sha256) = match arguments.get("content").and_then(Value::as_str) {
        Some(content) => (content.len() as u64, output_sha256(content)),
        None => (
            arguments
                .get("content_bytes")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            arguments
                .get("content_sha256")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        ),
    };
    let suffix = format!(" ({bytes} bytes, sha256 {sha256})");
    let prefix = "sftp_write ";
    let fixed = prefix.chars().count() + suffix.chars().count();
    let path_chars = ARGUMENT_SUMMARY_CHARS.saturating_sub(fixed);
    let shown_path = truncate_chars(path, path_chars);
    format!("{prefix}{shown_path}{suffix}")
}

fn summarize_send_to_session_arguments(arguments: &Value) -> String {
    let session = arguments
        .get("session")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let (bytes, sha256) = match arguments.get("text").and_then(Value::as_str) {
        Some(text) => (text.len() as u64, output_sha256(text)),
        None => (
            arguments
                .get("text_bytes")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            arguments
                .get("text_sha256")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        ),
    };
    let suffix = format!(" ({bytes} bytes, sha256 {sha256})");
    let prefix = "send_to_session ";
    let fixed = prefix.chars().count() + suffix.chars().count();
    let session_chars = ARGUMENT_SUMMARY_CHARS.saturating_sub(fixed);
    let shown_session = truncate_chars(session, session_chars);
    format!("{prefix}{shown_session}{suffix}")
}

fn command_text(tool: &str, arguments: &Value) -> Option<String> {
    if tool != super::TOOL_RUN_COMMAND
        && tool != super::TOOL_RUN_COMMAND_MANY
        && tool != super::TOOL_START_JOB
        && tool != super::TOOL_RUN_SNIPPET
    {
        return None;
    }
    let command = arguments.get("command").and_then(Value::as_str)?;
    let text = if tool == super::TOOL_RUN_COMMAND && sudo_requested(arguments) {
        format!("[sudo] {command}")
    } else {
        command.to_string()
    };
    Some(truncate_bytes(&text, COMMAND_TEXT_MAX_BYTES))
}

fn sudo_requested(arguments: &Value) -> bool {
    arguments.get("sudo") == Some(&Value::Bool(true))
}

fn output_fields(
    input: &AuditRecordInput,
    output_prefix_bytes: u64,
) -> (Option<i64>, Option<String>, Option<String>) {
    if input.result != AuditResult::Success {
        return (None, None, None);
    }
    let Some(text) = input.output_text.as_deref() else {
        return (None, None, None);
    };
    let prefix = if output_prefix_bytes > 0 {
        let limit = output_prefix_bytes.min(OUTPUT_PREFIX_MAX_BYTES) as usize;
        Some(truncate_bytes(text, limit))
    } else {
        None
    };
    (Some(text.len() as i64), Some(output_sha256(text)), prefix)
}

/// Returns the lowercase SHA-256 hex digest of the returned text.
pub fn output_sha256(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

fn redact_secret_values(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut redacted = serde_json::Map::with_capacity(map.len());
            for (key, value) in map {
                let replacement = if is_secret_key(key) {
                    Value::String(REDACTED.to_string())
                } else {
                    redact_secret_values(value)
                };
                redacted.insert(key.clone(), replacement);
            }
            Value::Object(redacted)
        }
        Value::Array(items) => Value::Array(items.iter().map(redact_secret_values).collect()),
        other => other.clone(),
    }
}

fn is_secret_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    ["password", "passphrase", "private_key", "token", "secret"]
        .iter()
        .any(|needle| lower.contains(needle))
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

fn truncate_bytes(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}
