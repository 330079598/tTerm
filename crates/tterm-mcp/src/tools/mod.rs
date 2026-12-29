//! Phase 1 tool registry, schemas, argument validation and backend calls.
//!
//! Tool results always carry both a readable text rendering in `content` and
//! the machine-readable `structuredContent` that matches the tool's
//! `outputSchema`. Argument and unknown-tool failures are protocol errors;
//! authorization and backend failures are tool errors with `isError: true`.

pub mod exec;
pub mod hosts;
pub mod metrics;
pub mod sessions;
pub mod sftp;
pub mod tunnels;

#[cfg(test)]
mod tests;

use std::time::Instant;

use serde::Serialize;
use serde_json::{Map, Value, json};
use tterm_core::mcp::audit::{AuditAuthorization, AuditRecordInput, AuditResult};
use tterm_core::mcp::{
    TOOL_CURRENT_CONTEXT, TOOL_GET_HOST, TOOL_HOST_METRICS, TOOL_LIST_HOSTS, TOOL_LIST_SESSIONS,
    TOOL_LIST_TUNNELS, TOOL_READ_SESSION, TOOL_RUN_COMMAND, TOOL_SFTP_LIST, TOOL_SFTP_READ,
    TOOL_SFTP_STAT, ToolClass,
};

use crate::backend::{
    Authorization, CancelToken, ConnectionInfo, McpBackend, ProgressReporter, ToolCallContext,
    ToolsContext,
};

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

/// Returns every phase 1 tool specification in design order.
pub fn static_tool_specs() -> Vec<ToolSpec> {
    vec![
        hosts::list_hosts_spec(),
        hosts::get_host_spec(),
        exec::run_command_spec(),
        sessions::list_sessions_spec(),
        sessions::read_session_spec(),
        sftp::sftp_list_spec(),
        sftp::sftp_stat_spec(),
        sftp::sftp_read_spec(),
        metrics::host_metrics_spec(),
        tunnels::list_tunnels_spec(),
        tunnels::current_context_spec(),
    ]
}

/// Filters the tool list by capability toggles and visible-host tools.
///
/// Inventory tools that need no host stay listed while their capability
/// domain is on; host-scoped tools stay listed only when at least one visible
/// host allows them.
pub fn visible_tool_specs(context: &ToolsContext) -> Vec<ToolSpec> {
    static_tool_specs()
        .into_iter()
        .filter(|spec| {
            if !context.capabilities.allows_tool(spec.name) {
                return false;
            }
            if spec.host_scoped {
                context
                    .allowed_host_tools
                    .iter()
                    .any(|tool| tool == spec.name)
            } else {
                true
            }
        })
        .collect()
}

/// Returns the internal authorization class of a phase 1 tool name.
pub fn tool_class(tool_name: &str) -> Option<ToolClass> {
    match tool_name {
        TOOL_LIST_HOSTS | TOOL_GET_HOST | TOOL_LIST_SESSIONS | TOOL_LIST_TUNNELS
        | TOOL_CURRENT_CONTEXT => Some(ToolClass::Inventory),
        TOOL_SFTP_LIST | TOOL_SFTP_STAT | TOOL_SFTP_READ | TOOL_HOST_METRICS => {
            Some(ToolClass::Read)
        }
        TOOL_RUN_COMMAND => Some(ToolClass::Exec),
        TOOL_READ_SESSION => Some(ToolClass::SessionRead),
        _ => None,
    }
}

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
) -> Result<ToolCallResult, ToolCallError> {
    let started = Instant::now();
    let raw_arguments = arguments.clone().unwrap_or(Value::Null);
    let mut capture = AuditCapture::default();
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
        TOOL_HOST_METRICS => {
            metrics::call_host_metrics(backend, connection, &arguments, cancel, capture).await
        }
        TOOL_LIST_TUNNELS => {
            tunnels::call_list_tunnels(backend, connection, &arguments, &cancel, capture).await
        }
        TOOL_CURRENT_CONTEXT => {
            tunnels::call_current_context(backend, connection, &arguments, &cancel, capture).await
        }
        other => Err(ToolCallError::invalid_params(format!(
            "Unknown tool \"{other}\"."
        ))),
    }
}

/// The authorization decision and resolved host collected while one tool runs.
#[derive(Debug, Default)]
pub(crate) struct AuditCapture {
    authorization: Option<AuditAuthorization>,
    deny_reason: Option<String>,
    host_id: Option<String>,
    host_name: Option<String>,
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
}

fn audit_input(
    connection: &ConnectionInfo,
    tool: &str,
    arguments: Value,
    capture: &AuditCapture,
    result: &Result<ToolCallResult, ToolCallError>,
    elapsed_ms: i64,
) -> AuditRecordInput {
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
            let command_timed_out = tool == TOOL_RUN_COMMAND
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
            let exit_status = if tool == TOOL_RUN_COMMAND {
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
    let Some(class) = tool_class(tool_name) else {
        return Err(ToolCallError::invalid_params(format!(
            "Unknown tool \"{tool_name}\"."
        )));
    };
    capture.set_host(host);
    let call = ToolCallContext {
        tool_name: tool_name.to_string(),
        tool_class: class,
        host_id: host.map(|host| host.id.clone()),
        host_name: host.map(|host| host.name.clone()),
        arguments: Value::Object(arguments.clone()),
        connection: connection.clone(),
    };
    let decision = match backend.authorize(&call, cancel).await {
        Ok(decision) => decision,
        Err(message) => return Err(ToolCallError::tool(message)),
    };
    match decision {
        Authorization::Allow { approved } => {
            capture.set_authorization(
                if approved {
                    AuditAuthorization::AllowedAfterApproval
                } else {
                    AuditAuthorization::Allowed
                },
                None,
            );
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
