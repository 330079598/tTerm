//! Desktop UI handoff tools: `open_session`, `stage_command`,
//! `open_sftp_path`, `focus_session` and `open_monitor`.
//!
//! These tools open or focus surfaces in the desktop application for the user
//! to review. They never execute a command or type into a terminal.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tterm_core::mcp::{
    TOOL_FOCUS_SESSION, TOOL_OPEN_MONITOR, TOOL_OPEN_SESSION, TOOL_OPEN_SFTP_PATH,
    TOOL_STAGE_COMMAND, ToolClass,
};

use super::hosts::{host_ref, resolve_host};
use super::{
    AuditCapture, HostRef, ToolAnnotations, ToolCallError, ToolCallResult, ToolSpec, authorize,
    optional_string, required_string, structured_value,
};
use crate::backend::{CancelToken, ConnectionInfo, McpBackend};

/// Arguments for `open_session`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenSessionRequest {
    /// The resolved host id.
    pub host_id: String,
    /// The host display name, for the UI notification.
    pub host_name: String,
}

/// Result of `open_session`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenSessionResult {
    /// The new tab's stable session id.
    pub session_id: String,
}

/// Which tab or host a staged command targets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StageTarget {
    /// A granted saved SSH host.
    Host {
        /// The resolved host id.
        host_id: String,
        /// The host display name.
        host_name: String,
    },
    /// A visible terminal tab.
    Session {
        /// Tab id, or `"current"`.
        session: String,
    },
}

/// Arguments for `stage_command`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageCommandRequest {
    /// The command to show in the composer without running it.
    pub command: String,
    /// The target host or tab.
    pub target: StageTarget,
}

/// Result of `stage_command`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageCommandResult {
    /// The tab the draft is bound to.
    pub session_id: String,
    /// Whether the draft was placed in the composer.
    pub staged: bool,
}

/// Arguments for `open_sftp_path`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenSftpPathRequest {
    /// The resolved host id.
    pub host_id: String,
    /// The host display name, for the UI notification.
    pub host_name: String,
    /// Remote directory or file path to show.
    pub path: String,
}

/// Result of `open_sftp_path`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenSftpPathResult {
    /// The tab whose drawer is showing the path.
    pub session_id: String,
    /// The requested remote path.
    pub path: String,
}

/// Arguments for `focus_session`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusSessionRequest {
    /// Tab id, or `"current"`.
    pub session: String,
}

/// Result of `focus_session`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusSessionResult {
    /// The focused tab's stable session id.
    pub session_id: String,
}

/// Arguments for `open_monitor`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenMonitorRequest {
    /// The resolved host id.
    pub host_id: String,
    /// The host display name, for the UI notification.
    pub host_name: String,
}

/// Result of `open_monitor`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenMonitorResult {
    /// The tab whose server monitor is shown.
    pub session_id: String,
}

fn handoff_annotations(idempotent: bool) -> ToolAnnotations {
    ToolAnnotations {
        read_only_hint: false,
        destructive_hint: false,
        idempotent_hint: idempotent,
        open_world_hint: false,
    }
}

/// The `open_session` tool specification.
pub fn open_session_spec() -> ToolSpec {
    ToolSpec {
        name: TOOL_OPEN_SESSION,
        description: "Opens a new terminal tab for a granted saved host in the desktop application. It types nothing into the session and runs no command afterwards.",
        input_schema: json!({
            "type": "object",
            "required": ["host"],
            "properties": {
                "host": { "type": "string", "minLength": 1, "description": "Host id, host name, or \"current\"" }
            }
        }),
        output_schema: json!({
            "type": "object",
            "required": ["session_id"],
            "properties": {
                "session_id": { "type": "string" }
            }
        }),
        annotations: handoff_annotations(false),
        class: ToolClass::UiHandoff,
        host_scoped: true,
    }
}

/// The `stage_command` tool specification.
pub fn stage_command_spec() -> ToolSpec {
    ToolSpec {
        name: TOOL_STAGE_COMMAND,
        description: "Places a command in the command composer for the user to review and run. It never executes the command, marks it as guarded, and binds the draft to a host or visible session.",
        input_schema: json!({
            "type": "object",
            "required": ["command"],
            "properties": {
                "command": { "type": "string", "minLength": 1, "description": "Command text to stage without running" },
                "host": { "type": "string", "description": "Host id, host name, or \"current\"" },
                "session": { "type": "string", "description": "Tab id, or \"current\"" }
            }
        }),
        output_schema: json!({
            "type": "object",
            "required": ["session_id", "staged"],
            "properties": {
                "session_id": { "type": "string" },
                "staged": { "type": "boolean" }
            }
        }),
        annotations: handoff_annotations(false),
        class: ToolClass::UiHandoff,
        host_scoped: true,
    }
}

/// The `open_sftp_path` tool specification.
pub fn open_sftp_path_spec() -> ToolSpec {
    ToolSpec {
        name: TOOL_OPEN_SFTP_PATH,
        description: "Opens the desktop application's SFTP drawer for a granted host at a remote directory or file path for visual inspection. It does not use the isolated MCP SFTP connection.",
        input_schema: json!({
            "type": "object",
            "required": ["host", "path"],
            "properties": {
                "host": { "type": "string", "minLength": 1, "description": "Host id, host name, or \"current\"" },
                "path": { "type": "string", "minLength": 1, "description": "Remote directory or file path" }
            }
        }),
        output_schema: json!({
            "type": "object",
            "required": ["session_id", "path"],
            "properties": {
                "session_id": { "type": "string" },
                "path": { "type": "string" }
            }
        }),
        annotations: handoff_annotations(true),
        class: ToolClass::UiHandoff,
        host_scoped: true,
    }
}

/// The `focus_session` tool specification.
pub fn focus_session_spec() -> ToolSpec {
    ToolSpec {
        name: TOOL_FOCUS_SESSION,
        description: "Selects a visible terminal tab and brings the desktop window forward so the user can see it.",
        input_schema: json!({
            "type": "object",
            "required": ["session"],
            "properties": {
                "session": { "type": "string", "minLength": 1, "description": "Tab id, or \"current\"" }
            }
        }),
        output_schema: json!({
            "type": "object",
            "required": ["session_id"],
            "properties": {
                "session_id": { "type": "string" }
            }
        }),
        annotations: handoff_annotations(true),
        class: ToolClass::UiHandoff,
        host_scoped: true,
    }
}

/// The `open_monitor` tool specification.
pub fn open_monitor_spec() -> ToolSpec {
    ToolSpec {
        name: TOOL_OPEN_MONITOR,
        description: "Shows the server monitor panel for a granted host in a desktop tab, opening an SSH tab first when none is open.",
        input_schema: json!({
            "type": "object",
            "required": ["host"],
            "properties": {
                "host": { "type": "string", "minLength": 1, "description": "Host id, host name, or \"current\"" }
            }
        }),
        output_schema: json!({
            "type": "object",
            "required": ["session_id"],
            "properties": {
                "session_id": { "type": "string" }
            }
        }),
        annotations: handoff_annotations(true),
        class: ToolClass::UiHandoff,
        host_scoped: true,
    }
}

/// Runs the `open_session` tool.
pub(crate) async fn call_open_session(
    backend: &dyn McpBackend,
    connection: &ConnectionInfo,
    arguments: &Map<String, Value>,
    cancel: &CancelToken,
    capture: &mut AuditCapture,
) -> Result<ToolCallResult, ToolCallError> {
    let detail = resolve_host(backend, connection, arguments).await?;
    let host = host_ref(&detail);
    authorize(
        backend,
        connection,
        TOOL_OPEN_SESSION,
        Some(&host),
        arguments,
        cancel,
        capture,
    )
    .await?;
    let result = backend
        .open_session(
            OpenSessionRequest {
                host_id: host.id.clone(),
                host_name: host.name.clone(),
            },
            connection,
        )
        .await
        .map_err(ToolCallError::tool)?;
    let structured = structured_value(&result)?;
    let text = format!("Opened session {} for {}.", result.session_id, host.name);
    Ok(ToolCallResult::success(structured, text))
}

enum ResolvedStageTarget {
    Host(HostRef),
    Session(String),
}

async fn stage_target(
    backend: &dyn McpBackend,
    connection: &ConnectionInfo,
    arguments: &Map<String, Value>,
) -> Result<ResolvedStageTarget, ToolCallError> {
    let host = optional_string(arguments, "host")?;
    let session = optional_string(arguments, "session")?;
    match (host, session) {
        (Some(_), Some(_)) => Err(ToolCallError::invalid_params(
            "Specify either \"host\" or \"session\", not both.",
        )),
        (None, None) => Err(ToolCallError::invalid_params(
            "Missing required argument \"host\" or \"session\".",
        )),
        (Some(selector), None) => {
            if selector.trim().is_empty() {
                return Err(ToolCallError::invalid_params(
                    "Argument \"host\" must not be empty.",
                ));
            }
            let detail = backend
                .get_host(super::hosts::GetHostRequest { host: selector }, connection)
                .await
                .map_err(ToolCallError::tool)?;
            Ok(ResolvedStageTarget::Host(host_ref(&detail)))
        }
        (None, Some(session)) => {
            if session.trim().is_empty() {
                return Err(ToolCallError::invalid_params(
                    "Argument \"session\" must not be empty.",
                ));
            }
            Ok(ResolvedStageTarget::Session(session))
        }
    }
}

/// Runs the `stage_command` tool.
pub(crate) async fn call_stage_command(
    backend: &dyn McpBackend,
    connection: &ConnectionInfo,
    arguments: &Map<String, Value>,
    cancel: &CancelToken,
    capture: &mut AuditCapture,
) -> Result<ToolCallResult, ToolCallError> {
    let command = required_string(arguments, "command")?;
    if command.trim().is_empty() {
        return Err(ToolCallError::invalid_params(
            "Argument \"command\" must not be empty.",
        ));
    }
    let resolved = stage_target(backend, connection, arguments).await?;
    let host = match &resolved {
        ResolvedStageTarget::Host(host) => Some(host.clone()),
        ResolvedStageTarget::Session(session) => backend.session_host(session, connection).await,
    };
    authorize(
        backend,
        connection,
        TOOL_STAGE_COMMAND,
        host.as_ref(),
        arguments,
        cancel,
        capture,
    )
    .await?;
    let target = match resolved {
        ResolvedStageTarget::Host(host) => StageTarget::Host {
            host_id: host.id,
            host_name: host.name,
        },
        ResolvedStageTarget::Session(session) => StageTarget::Session { session },
    };
    let request = StageCommandRequest { command, target };
    let result = backend
        .stage_command(request, connection)
        .await
        .map_err(ToolCallError::tool)?;
    let structured = structured_value(&result)?;
    let text = format!(
        "Staged the command in session {} for the user to review; it was not run.",
        result.session_id
    );
    Ok(ToolCallResult::success(structured, text))
}

/// Runs the `open_sftp_path` tool.
pub(crate) async fn call_open_sftp_path(
    backend: &dyn McpBackend,
    connection: &ConnectionInfo,
    arguments: &Map<String, Value>,
    cancel: &CancelToken,
    capture: &mut AuditCapture,
) -> Result<ToolCallResult, ToolCallError> {
    let path = required_string(arguments, "path")?;
    if path.trim().is_empty() {
        return Err(ToolCallError::invalid_params(
            "Argument \"path\" must not be empty.",
        ));
    }
    let detail = resolve_host(backend, connection, arguments).await?;
    let host = host_ref(&detail);
    authorize(
        backend,
        connection,
        TOOL_OPEN_SFTP_PATH,
        Some(&host),
        arguments,
        cancel,
        capture,
    )
    .await?;
    let result = backend
        .open_sftp_path(
            OpenSftpPathRequest {
                host_id: host.id.clone(),
                host_name: host.name.clone(),
                path,
            },
            connection,
        )
        .await
        .map_err(ToolCallError::tool)?;
    let structured = structured_value(&result)?;
    let text = format!(
        "Opened the SFTP drawer for {} at {}.",
        host.name, result.path
    );
    Ok(ToolCallResult::success(structured, text))
}

/// Runs the `focus_session` tool.
pub(crate) async fn call_focus_session(
    backend: &dyn McpBackend,
    connection: &ConnectionInfo,
    arguments: &Map<String, Value>,
    cancel: &CancelToken,
    capture: &mut AuditCapture,
) -> Result<ToolCallResult, ToolCallError> {
    let session = required_string(arguments, "session")?;
    if session.trim().is_empty() {
        return Err(ToolCallError::invalid_params(
            "Argument \"session\" must not be empty.",
        ));
    }
    let host = backend.session_host(&session, connection).await;
    authorize(
        backend,
        connection,
        TOOL_FOCUS_SESSION,
        host.as_ref(),
        arguments,
        cancel,
        capture,
    )
    .await?;
    let result = backend
        .focus_session(FocusSessionRequest { session }, connection)
        .await
        .map_err(ToolCallError::tool)?;
    let structured = structured_value(&result)?;
    let text = format!("Focused session {}.", result.session_id);
    Ok(ToolCallResult::success(structured, text))
}

/// Runs the `open_monitor` tool.
pub(crate) async fn call_open_monitor(
    backend: &dyn McpBackend,
    connection: &ConnectionInfo,
    arguments: &Map<String, Value>,
    cancel: &CancelToken,
    capture: &mut AuditCapture,
) -> Result<ToolCallResult, ToolCallError> {
    let detail = resolve_host(backend, connection, arguments).await?;
    let host = host_ref(&detail);
    authorize(
        backend,
        connection,
        TOOL_OPEN_MONITOR,
        Some(&host),
        arguments,
        cancel,
        capture,
    )
    .await?;
    let result = backend
        .open_monitor(
            OpenMonitorRequest {
                host_id: host.id.clone(),
                host_name: host.name.clone(),
            },
            connection,
        )
        .await
        .map_err(ToolCallError::tool)?;
    let structured = structured_value(&result)?;
    let text = format!(
        "Opened the server monitor for {} in session {}.",
        host.name, result.session_id
    );
    Ok(ToolCallResult::success(structured, text))
}
