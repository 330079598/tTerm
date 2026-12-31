//! Tool registry, schemas, argument validation and backend calls.
//!
//! Tool results always carry both a readable text rendering in `content` and
//! the machine-readable `structuredContent` that matches the tool's
//! `outputSchema`. Argument and unknown-tool failures are protocol errors;
//! authorization and backend failures are tool errors with `isError: true`.

mod access;
pub mod exec;
pub mod exec_many;
pub mod handoff;
pub mod hosts;
pub mod jobs;
pub mod metrics;
pub mod registry;
pub mod session_logs;
pub mod sessions;
pub mod sftp;
pub mod sftp_transfer;
pub mod sftp_write;
pub mod snippets;
pub mod tunnels;

#[cfg(test)]
mod exec_sudo_tests;
#[cfg(test)]
mod tests;

use std::time::Instant;

use serde::Serialize;
use serde_json::{Map, Value, json};
use tterm_core::mcp::audit::{AuditAuthorization, AuditRecordInput, AuditResult, output_sha256};
use tterm_core::mcp::{
    SessionWritePreview, SftpTransferPreview, TOOL_CANCEL_JOB, TOOL_CURRENT_CONTEXT,
    TOOL_FOCUS_SESSION, TOOL_GET_HOST, TOOL_GET_JOB, TOOL_HOST_METRICS, TOOL_LIST_HOSTS,
    TOOL_LIST_SESSIONS, TOOL_LIST_SNIPPETS, TOOL_LIST_TUNNELS, TOOL_OPEN_MONITOR,
    TOOL_OPEN_SESSION, TOOL_OPEN_SFTP_PATH, TOOL_READ_SESSION, TOOL_RUN_COMMAND,
    TOOL_RUN_COMMAND_MANY, TOOL_RUN_SNIPPET, TOOL_SEARCH_SESSION_LOGS, TOOL_SEND_TO_SESSION,
    TOOL_SFTP_DOWNLOAD, TOOL_SFTP_LIST, TOOL_SFTP_MKDIR, TOOL_SFTP_READ, TOOL_SFTP_REMOVE,
    TOOL_SFTP_RENAME, TOOL_SFTP_STAT, TOOL_SFTP_UPLOAD, TOOL_SFTP_WRITE, TOOL_STAGE_COMMAND,
    TOOL_START_JOB, TOOL_START_TUNNEL, TOOL_STOP_TUNNEL, ToolClass, WritePreview,
};

use crate::backend::{
    Authorization, CancelToken, ConnectionInfo, McpBackend, ProgressReporter, ToolCallContext,
};
use crate::endpoint::activity::CallId;

/// A host id and display name returned in tool results.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct HostRef {
    /// The saved host profile id.
    pub id: String,
    /// The host display name.
    pub name: String,
}

/// MCP tool annotations, which are hints only and never authorization inputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolAnnotations {
    /// Whether the tool modifies no state.
    pub read_only_hint: bool,
    /// Whether the tool may cause destructive effects.
    pub destructive_hint: bool,
    /// Whether repeating the call with the same arguments is safe.
    pub idempotent_hint: bool,
    /// Whether the tool interacts with systems outside tterm.
    pub open_world_hint: bool,
}

/// One advertised MCP tool with its hand-written schemas.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolSpec {
    /// The un-prefixed tool name.
    pub name: &'static str,
    /// A full-sentence description of the tool.
    pub description: &'static str,
    /// The JSON Schema for the tool arguments.
    pub input_schema: Value,
    /// The JSON Schema for `structuredContent`.
    pub output_schema: Value,
    /// Hints for the client; authorization ignores them.
    pub annotations: ToolAnnotations,
    /// The internal tTerm authorization class.
    #[serde(skip)]
    pub class: ToolClass,
    /// Whether the tool needs a visible host to be advertised.
    #[serde(skip)]
    pub host_scoped: bool,
}

/// One text item in a tool result's `content` array.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolContent {
    /// The content type, always `text` for phase 1.
    pub kind: String,
    /// The readable text.
    pub text: String,
}

impl ToolContent {
    /// Creates a text content item.
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            kind: "text".to_string(),
            text: text.into(),
        }
    }
}

/// The result of one tool call, either a success or a tool error.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCallResult {
    /// Readable content for clients that do not read structured content.
    pub content: Vec<ToolContent>,
    /// The source-of-truth structured result on success.
    pub structured_content: Option<Value>,
    /// Whether this is a tool error rather than a protocol error.
    pub is_error: bool,
}

impl ToolCallResult {
    /// Builds a successful result with both text and structured content.
    pub fn success(structured: Value, text: impl Into<String>) -> Self {
        Self {
            content: vec![ToolContent::text(text)],
            structured_content: Some(structured),
            is_error: false,
        }
    }

    /// Builds a tool error with `isError: true`.
    pub fn error(message: impl Into<String>) -> Self {
        Self {
            content: vec![ToolContent::text(message)],
            structured_content: None,
            is_error: true,
        }
    }

    /// Serializes the MCP `CallToolResult` object.
    pub fn to_value(&self) -> Value {
        let content: Vec<Value> = self
            .content
            .iter()
            .map(|item| json!({ "type": item.kind, "text": item.text }))
            .collect();
        let mut map = Map::new();
        map.insert("content".to_string(), Value::Array(content));
        if let Some(structured) = &self.structured_content {
            map.insert("structuredContent".to_string(), structured.clone());
        }
        if self.is_error {
            map.insert("isError".to_string(), Value::Bool(true));
        }
        Value::Object(map)
    }
}

/// A tool failure split into protocol errors and tool errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolCallError {
    /// Invalid arguments or an unknown tool: JSON-RPC `-32602`.
    InvalidParams(String),
    /// Authorization or backend failure: returned as `isError: true`.
    ToolError(String),
}

impl ToolCallError {
    /// Builds an invalid-params protocol error.
    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self::InvalidParams(message.into())
    }

    /// Builds a tool error returned in the result content.
    pub fn tool(message: impl Into<String>) -> Self {
        Self::ToolError(message.into())
    }
}

use registry::tool_class;

/// Dispatches one `tools/call` to the matching tool implementation.
///
/// Every understood call is recorded once, after its result is decided. An
/// audit write failure never changes the tool result.
pub async fn dispatch_tool(
    backend: &dyn McpBackend,
    connection: &ConnectionInfo,
    name: &str,
    arguments: Option<Value>,
    cancel: CancelToken,
    progress: ProgressReporter,
    call_id: Option<CallId>,
) -> Result<ToolCallResult, ToolCallError> {
    let started = Instant::now();
    let raw_arguments = arguments.clone().unwrap_or(Value::Null);
    let mut capture = AuditCapture {
        call_id,
        ..AuditCapture::default()
    };
    let result = call_tool(
        backend,
        connection,
        name,
        arguments,
        cancel,
        progress,
        &mut capture,
    )
    .await;
    if !capture.skip_outer_audit {
        let elapsed_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
        let record = audit_input(
            connection,
            name,
            raw_arguments,
            &capture,
            &result,
            elapsed_ms,
        );
        backend.record_audit(record).await;
    }
    result
}

async fn call_tool(
    backend: &dyn McpBackend,
    connection: &ConnectionInfo,
    name: &str,
    arguments: Option<Value>,
    cancel: CancelToken,
    progress: ProgressReporter,
    capture: &mut AuditCapture,
) -> Result<ToolCallResult, ToolCallError> {
    if !connection.supports_tool(name) {
        return Err(access::deny(
            capture,
            "Background jobs require stdio or a session-based HTTP connection.".into(),
        ));
    }
    let arguments = parse_arguments(arguments)?;
    match name {
        TOOL_LIST_HOSTS => {
            hosts::call_list_hosts(backend, connection, &arguments, &cancel, capture).await
        }
        TOOL_GET_HOST => {
            hosts::call_get_host(backend, connection, &arguments, &cancel, capture).await
        }
        TOOL_RUN_COMMAND => {
            exec::call_run_command(backend, connection, &arguments, cancel, progress, capture).await
        }
        TOOL_RUN_COMMAND_MANY => {
            exec_many::call_run_command_many(backend, connection, &arguments, cancel, capture).await
        }
        TOOL_SEARCH_SESSION_LOGS => {
            session_logs::call_search_session_logs(backend, connection, &arguments, cancel, capture)
                .await
        }
        TOOL_START_JOB | TOOL_GET_JOB | TOOL_CANCEL_JOB => {
            jobs::call_job_tool(backend, connection, name, &arguments, cancel, capture).await
        }
        TOOL_LIST_SESSIONS => {
            sessions::call_list_sessions(backend, connection, &arguments, &cancel, capture).await
        }
        TOOL_READ_SESSION => {
            sessions::call_read_session(backend, connection, &arguments, &cancel, capture).await
        }
        TOOL_SFTP_LIST => {
            sftp::call_sftp_list(backend, connection, &arguments, cancel, capture).await
        }
        TOOL_SFTP_STAT => {
            sftp::call_sftp_stat(backend, connection, &arguments, cancel, capture).await
        }
        TOOL_SFTP_READ => {
            sftp::call_sftp_read(backend, connection, &arguments, cancel, capture).await
        }
        TOOL_SFTP_WRITE => {
            sftp_write::call_sftp_write(backend, connection, &arguments, cancel, capture).await
        }
        TOOL_SFTP_MKDIR => {
            sftp_write::call_sftp_mkdir(backend, connection, &arguments, cancel, capture).await
        }
        TOOL_SFTP_REMOVE => {
            sftp_write::call_sftp_remove(backend, connection, &arguments, cancel, capture).await
        }
        TOOL_SFTP_RENAME => {
            sftp_write::call_sftp_rename(backend, connection, &arguments, cancel, capture).await
        }
        TOOL_SFTP_DOWNLOAD => {
            sftp_transfer::call_sftp_download(backend, connection, &arguments, cancel, capture)
                .await
        }
        TOOL_SFTP_UPLOAD => {
            sftp_transfer::call_sftp_upload(backend, connection, &arguments, cancel, capture).await
        }
        TOOL_HOST_METRICS => {
            metrics::call_host_metrics(backend, connection, &arguments, cancel, capture).await
        }
        TOOL_LIST_TUNNELS => {
            tunnels::call_list_tunnels(backend, connection, &arguments, &cancel, capture).await
        }
        TOOL_CURRENT_CONTEXT => {
            tunnels::call_current_context(backend, connection, &arguments, &cancel, capture).await
        }
        TOOL_START_TUNNEL => {
            tunnels::call_start_tunnel(backend, connection, &arguments, cancel, capture).await
        }
        TOOL_STOP_TUNNEL => {
            tunnels::call_stop_tunnel(backend, connection, &arguments, cancel, capture).await
        }
        TOOL_OPEN_SESSION => {
            handoff::call_open_session(backend, connection, &arguments, &cancel, capture).await
        }
        TOOL_STAGE_COMMAND => {
            handoff::call_stage_command(backend, connection, &arguments, &cancel, capture).await
        }
        TOOL_OPEN_SFTP_PATH => {
            handoff::call_open_sftp_path(backend, connection, &arguments, &cancel, capture).await
        }
        TOOL_FOCUS_SESSION => {
            handoff::call_focus_session(backend, connection, &arguments, &cancel, capture).await
        }
        TOOL_OPEN_MONITOR => {
            handoff::call_open_monitor(backend, connection, &arguments, &cancel, capture).await
        }
        TOOL_SEND_TO_SESSION => {
            sessions::call_send_to_session(backend, connection, &arguments, &cancel, capture).await
        }
        TOOL_LIST_SNIPPETS => {
            snippets::call_list_snippets(backend, connection, &arguments, &cancel, capture).await
        }
        TOOL_RUN_SNIPPET => {
            snippets::call_run_snippet(backend, connection, &arguments, cancel, capture).await
        }
        other => Err(ToolCallError::invalid_params(format!(
            "Unknown tool \"{other}\"."
        ))),
    }
}

/// The authorization decision and resolved host collected while one tool runs.
#[derive(Default)]
pub(crate) struct AuditCapture {
    authorization: Option<AuditAuthorization>,
    deny_reason: Option<String>,
    host_id: Option<String>,
    host_name: Option<String>,
    arguments: Option<Value>,
    call_id: Option<CallId>,
    preview: Option<access::CheckedCall>,
    pub(super) skip_outer_audit: bool,
}

impl AuditCapture {
    fn set_host(&mut self, host: Option<&HostRef>) {
        if let Some(host) = host {
            self.host_id = Some(host.id.clone());
            self.host_name = Some(host.name.clone());
        }
    }

    fn set_authorization(&mut self, authorization: AuditAuthorization, reason: Option<String>) {
        self.authorization = Some(authorization);
        self.deny_reason = reason;
    }

    pub(crate) fn set_arguments(&mut self, arguments: Value) {
        self.arguments = Some(arguments);
    }

    pub(crate) fn call_id(&self) -> Option<CallId> {
        self.call_id
    }
}

fn audit_input(
    connection: &ConnectionInfo,
    tool: &str,
    arguments: Value,
    capture: &AuditCapture,
    result: &Result<ToolCallResult, ToolCallError>,
    elapsed_ms: i64,
) -> AuditRecordInput {
    let arguments = capture.arguments.clone().unwrap_or(arguments);
    let arguments = sanitize_audit_arguments(tool, arguments);
    let error_text = match result {
        Ok(tool_result) if tool_result.is_error => Some(tool_result_text(tool_result)),
        Ok(_) => None,
        Err(ToolCallError::InvalidParams(message)) | Err(ToolCallError::ToolError(message)) => {
            Some(message.clone())
        }
    };
    let (audit_result, exit_status, output_text) = match result {
        Ok(tool_result) => {
            let structured = tool_result.structured_content.as_ref();
            let is_command = tool == TOOL_RUN_COMMAND || tool == TOOL_RUN_SNIPPET;
            let command_timed_out = is_command
                && structured
                    .and_then(|value| value.get("timed_out"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
            let result_kind = if tool_result.is_error {
                AuditResult::Failure
            } else if command_timed_out {
                AuditResult::TimedOut
            } else {
                AuditResult::Success
            };
            let exit_status = if is_command {
                structured
                    .and_then(|value| value.get("exit_status"))
                    .and_then(Value::as_i64)
            } else {
                None
            };
            let output_text = if tool_result.is_error {
                None
            } else {
                Some(tool_result_text(tool_result))
            };
            (result_kind, exit_status, output_text)
        }
        Err(ToolCallError::InvalidParams(_)) => (AuditResult::Failure, None, None),
        Err(ToolCallError::ToolError(_)) => {
            let kind = match capture.authorization {
                Some(AuditAuthorization::TimedOut) => AuditResult::TimedOut,
                Some(AuditAuthorization::Denied) => AuditResult::Denied,
                _ => AuditResult::Failure,
            };
            (kind, None, None)
        }
    };
    let authorization = capture.authorization.unwrap_or(AuditAuthorization::Denied);
    let deny_reason = capture.deny_reason.clone().or_else(|| {
        if capture.authorization.is_none() {
            error_text.clone()
        } else {
            None
        }
    });
    let host_id = capture.host_id.clone().or_else(|| {
        arguments
            .get("host_id")
            .and_then(Value::as_str)
            .map(str::to_string)
    });
    AuditRecordInput {
        created_at_ms: tterm_core::ssh::store::now_unix_ms(),
        connection_id: connection.connection_id.clone(),
        client_name: connection.client_name.clone(),
        client_version: connection.client_version.clone(),
        parent_name: connection.parent_name.clone(),
        is_remote: connection.is_remote,
        remote_addr: connection.remote_addr.clone(),
        tool: tool.to_string(),
        host_id,
        host_name: capture.host_name.clone(),
        arguments,
        authorization,
        deny_reason,
        result: audit_result,
        error_text,
        exit_status,
        output_text,
        duration_ms: elapsed_ms,
    }
}

fn sanitize_audit_arguments(tool: &str, arguments: Value) -> Value {
    if let Some(sanitized) = sessions::sanitize_audit_arguments(tool, &arguments) {
        return sanitized;
    }
    if let Some(sanitized) = jobs::sanitize_audit_arguments(tool, &arguments) {
        return sanitized;
    }
    if tool != TOOL_SFTP_WRITE {
        return arguments;
    }
    let Some(map) = arguments.as_object() else {
        return arguments;
    };
    let Some(content) = map.get("content").and_then(Value::as_str) else {
        return arguments;
    };
    let mut sanitized = map.clone();
    sanitized.remove("content");
    sanitized.insert(
        "content_bytes".to_string(),
        Value::from(content.len() as u64),
    );
    sanitized.insert(
        "content_sha256".to_string(),
        Value::String(output_sha256(content)),
    );
    Value::Object(sanitized)
}

fn tool_result_text(result: &ToolCallResult) -> String {
    result
        .content
        .iter()
        .map(|item| item.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Parses tool arguments into a JSON object, treating missing arguments as
/// an empty object.
pub(crate) fn parse_arguments(
    arguments: Option<Value>,
) -> Result<Map<String, Value>, ToolCallError> {
    match arguments {
        None | Some(Value::Null) => Ok(Map::new()),
        Some(Value::Object(map)) => Ok(map),
        Some(_) => Err(ToolCallError::invalid_params(
            "Tool arguments must be a JSON object.",
        )),
    }
}

/// One tool call's authorization request, including an optional unaudited preview.
pub(crate) struct AuthorizeRequest<'a> {
    pub tool_name: &'a str,
    pub host: Option<&'a HostRef>,
    pub arguments: &'a Map<String, Value>,
    pub write_preview: Option<&'a WritePreview>,
    pub session_preview: Option<&'a SessionWritePreview>,
    pub transfer_preview: Option<&'a SftpTransferPreview>,
    pub sudo_requested: bool,
}

/// Asks the backend to authorize one tool call and converts its answer.
pub(crate) async fn authorize(
    backend: &dyn McpBackend,
    connection: &ConnectionInfo,
    tool_name: &str,
    host: Option<&HostRef>,
    arguments: &Map<String, Value>,
    cancel: &CancelToken,
    capture: &mut AuditCapture,
) -> Result<(), ToolCallError> {
    authorize_request(
        backend,
        connection,
        AuthorizeRequest {
            tool_name,
            host,
            arguments,
            write_preview: None,
            session_preview: None,
            transfer_preview: None,
            sudo_requested: false,
        },
        cancel,
        capture,
    )
    .await
}

/// Asks the backend to authorize a call that carries an approval-only preview.
pub(crate) async fn authorize_request(
    backend: &dyn McpBackend,
    connection: &ConnectionInfo,
    request: AuthorizeRequest<'_>,
    cancel: &CancelToken,
    capture: &mut AuditCapture,
) -> Result<(), ToolCallError> {
    let tool_name = request.tool_name;
    let Some(class) = tool_class(tool_name) else {
        return Err(ToolCallError::invalid_params(format!(
            "Unknown tool \"{tool_name}\"."
        )));
    };
    capture.set_host(request.host);
    let call = ToolCallContext {
        tool_name: tool_name.to_string(),
        tool_class: class,
        host_id: request.host.map(|host| host.id.clone()),
        host_name: request.host.map(|host| host.name.clone()),
        arguments: Value::Object(request.arguments.clone()),
        connection: connection.clone(),
        write_preview: request.write_preview.cloned(),
        session_preview: request.session_preview.cloned(),
        transfer_preview: request.transfer_preview.cloned(),
        sudo_requested: request.sudo_requested,
        call_id: capture.call_id,
    };
    let decision = match backend.authorize(&call, cancel).await {
        Ok(decision) => decision,
        Err(message) => return Err(ToolCallError::tool(message)),
    };
    match decision {
        Authorization::Allow { approved } => {
            if let Some(preview) = capture.preview.take()
                && let Err(message) = preview.verify(backend, approved).await
            {
                return Err(access::deny(capture, message));
            }
            capture.set_authorization(
                if approved {
                    AuditAuthorization::AllowedAfterApproval
                } else {
                    AuditAuthorization::Allowed
                },
                None,
            );
            if cancel.is_cancelled() {
                return Err(ToolCallError::tool(if class == ToolClass::Exec {
                    "The command was cancelled."
                } else {
                    "The operation was cancelled."
                }));
            }
            Ok(())
        }
        Authorization::Deny(message) => {
            capture.set_authorization(AuditAuthorization::Denied, Some(message.clone()));
            Err(ToolCallError::tool(message))
        }
        Authorization::TimedOut(message) => {
            capture.set_authorization(AuditAuthorization::TimedOut, Some(message.clone()));
            Err(ToolCallError::tool(message))
        }
        Authorization::NeedsConfirm(message) => {
            let message = if message.trim().is_empty() {
                "This operation needs the user's confirmation in tTerm, which is not available on this connection.".to_string()
            } else {
                message
            };
            capture.set_authorization(AuditAuthorization::Denied, Some(message.clone()));
            Err(ToolCallError::tool(message))
        }
    }
}

/// Serializes a structured result or reports an internal encoding failure.
pub(crate) fn structured_value<T: Serialize>(value: &T) -> Result<Value, ToolCallError> {
    serde_json::to_value(value)
        .map_err(|error| ToolCallError::tool(format!("Failed to encode the tool result: {error}")))
}

/// Reads a required string argument.
pub(crate) fn required_string(
    arguments: &Map<String, Value>,
    key: &str,
) -> Result<String, ToolCallError> {
    match arguments.get(key) {
        None | Some(Value::Null) => Err(ToolCallError::invalid_params(format!(
            "Missing required argument \"{key}\"."
        ))),
        Some(Value::String(text)) => Ok(text.clone()),
        Some(_) => Err(ToolCallError::invalid_params(format!(
            "Argument \"{key}\" must be a string."
        ))),
    }
}

/// Reads an optional string argument.
pub(crate) fn optional_string(
    arguments: &Map<String, Value>,
    key: &str,
) -> Result<Option<String>, ToolCallError> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(ToolCallError::invalid_params(format!(
            "Argument \"{key}\" must be a string."
        ))),
    }
}

/// Reads a bounded integer argument with a default.
pub(crate) fn bounded_integer(
    arguments: &Map<String, Value>,
    key: &str,
    default: u64,
    minimum: u64,
    maximum: u64,
) -> Result<u64, ToolCallError> {
    let value = match arguments.get(key) {
        None | Some(Value::Null) => default,
        Some(value) => match value.as_u64() {
            Some(number) => number,
            None => {
                return Err(ToolCallError::invalid_params(format!(
                    "Argument \"{key}\" must be an integer between {minimum} and {maximum}."
                )));
            }
        },
    };
    if value < minimum || value > maximum {
        return Err(ToolCallError::invalid_params(format!(
            "Argument \"{key}\" must be between {minimum} and {maximum}."
        )));
    }
    Ok(value)
}

/// Reads an optional bounded integer argument.
pub(crate) fn optional_integer(
    arguments: &Map<String, Value>,
    key: &str,
    minimum: u64,
    maximum: u64,
) -> Result<Option<u64>, ToolCallError> {
    let value = match arguments.get(key) {
        None | Some(Value::Null) => return Ok(None),
        Some(value) => match value.as_u64() {
            Some(number) => number,
            None => {
                return Err(ToolCallError::invalid_params(format!(
                    "Argument \"{key}\" must be an integer between {minimum} and {maximum}."
                )));
            }
        },
    };
    if value < minimum || value > maximum {
        return Err(ToolCallError::invalid_params(format!(
            "Argument \"{key}\" must be between {minimum} and {maximum}."
        )));
    }
    Ok(Some(value))
}

/// Reads an optional boolean argument with a default.
pub(crate) fn boolean_arg(
    arguments: &Map<String, Value>,
    key: &str,
    default: bool,
) -> Result<bool, ToolCallError> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err(ToolCallError::invalid_params(format!(
            "Argument \"{key}\" must be a boolean."
        ))),
    }
}
