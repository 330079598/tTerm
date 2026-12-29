//! Tunnel listing and current-context tools.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tterm_core::mcp::{TOOL_CURRENT_CONTEXT, TOOL_LIST_TUNNELS, ToolClass};

use super::{
    AuditCapture, HostRef, ToolAnnotations, ToolCallError, ToolCallResult, ToolSpec, authorize,
    structured_value,
};
use crate::backend::{CancelToken, ConnectionInfo, McpBackend};

/// One saved port-forwarding rule and its running state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TunnelSummary {
    /// The tunnel rule id.
    pub id: String,
    /// The tunnel display name.
    pub name: String,
    /// The forwarding kind: `local`, `remote` or `dynamic`.
    pub kind: String,
    /// Whether the rule is currently running.
    pub running: bool,
    /// The local bind address when running.
    pub bind_address: Option<String>,
    /// The local bind port when running.
    pub bind_port: Option<u16>,
    /// The target host when applicable.
    pub target_host: Option<String>,
    /// The target port when applicable.
    pub target_port: Option<u16>,
    /// The saved host id the tunnel belongs to.
    pub host_id: Option<String>,
    /// Bytes received through the tunnel.
    pub bytes_in: Option<u64>,
    /// Bytes sent through the tunnel.
    pub bytes_out: Option<u64>,
}

/// The caller's tab context resolved by the backend.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CurrentContext {
    /// Whether the tab id the bridge carried is still valid.
    pub tab_valid: bool,
    /// The tab id from the bridge hello.
    pub tab_id: Option<String>,
    /// The host the tab is connected to, when it is a saved host.
    pub host: Option<HostRef>,
    /// The working directory when shell integration reports one.
    pub working_directory: Option<String>,
    /// The session nonce of the tab.
    pub session_nonce: Option<u64>,
}

/// The `list_tunnels` tool specification.
pub fn list_tunnels_spec() -> ToolSpec {
    ToolSpec {
        name: TOOL_LIST_TUNNELS,
        description: "Lists saved port-forwarding rules with their running state and traffic.",
        input_schema: json!({
            "type": "object",
            "properties": {}
        }),
        output_schema: json!({
            "type": "object",
            "required": ["tunnels"],
            "properties": {
                "tunnels": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "required": [
                            "id", "name", "kind", "running", "bind_address", "bind_port",
                            "target_host", "target_port", "host_id", "bytes_in", "bytes_out"
                        ],
                        "properties": {
                            "id": { "type": "string" },
                            "name": { "type": "string" },
                            "kind": { "type": "string" },
                            "running": { "type": "boolean" },
                            "bind_address": { "type": ["string", "null"] },
                            "bind_port": { "type": ["integer", "null"] },
                            "target_host": { "type": ["string", "null"] },
                            "target_port": { "type": ["integer", "null"] },
                            "host_id": { "type": ["string", "null"] },
                            "bytes_in": { "type": ["integer", "null"] },
                            "bytes_out": { "type": ["integer", "null"] }
                        }
                    }
                }
            }
        }),
        annotations: ToolAnnotations {
            read_only_hint: true,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: false,
        },
        class: ToolClass::Inventory,
        host_scoped: false,
    }
}

/// The `current_context` tool specification.
pub fn current_context_spec() -> ToolSpec {
    ToolSpec {
        name: TOOL_CURRENT_CONTEXT,
        description: "Returns the caller's tab context, including whether the bridge tab is valid, its host and its working directory.",
        input_schema: json!({
            "type": "object",
            "properties": {}
        }),
        output_schema: json!({
            "type": "object",
            "required": ["tab_valid", "tab_id", "host", "working_directory", "session_nonce"],
            "properties": {
                "tab_valid": { "type": "boolean" },
                "tab_id": { "type": ["string", "null"] },
                "host": {
                    "type": ["object", "null"],
                    "required": ["id", "name"],
                    "properties": {
                        "id": { "type": "string" },
                        "name": { "type": "string" }
                    }
                },
                "working_directory": { "type": ["string", "null"] },
                "session_nonce": { "type": ["integer", "null"] }
            }
        }),
        annotations: ToolAnnotations {
            read_only_hint: true,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: false,
        },
        class: ToolClass::Inventory,
        host_scoped: false,
    }
}

/// Runs the `list_tunnels` tool.
pub(crate) async fn call_list_tunnels(
    backend: &dyn McpBackend,
    connection: &ConnectionInfo,
    arguments: &Map<String, Value>,
    cancel: &CancelToken,
    capture: &mut AuditCapture,
) -> Result<ToolCallResult, ToolCallError> {
    authorize(
        backend,
        connection,
        TOOL_LIST_TUNNELS,
        None,
        arguments,
        cancel,
        capture,
    )
    .await?;
    let tunnels = backend
        .list_tunnels(connection)
        .await
        .map_err(ToolCallError::tool)?;
    let structured = structured_value(&json!({ "tunnels": tunnels }))?;
    let text = if tunnels.is_empty() {
        "No saved tunnels.".to_string()
    } else {
        let lines: Vec<String> = tunnels
            .iter()
            .map(|tunnel| {
                format!(
                    "{} ({}), {}, {}",
                    tunnel.name,
                    tunnel.id,
                    tunnel.kind,
                    if tunnel.running { "running" } else { "stopped" }
                )
            })
            .collect();
        lines.join("\n")
    };
    Ok(ToolCallResult::success(structured, text))
}

/// Runs the `current_context` tool.
pub(crate) async fn call_current_context(
    backend: &dyn McpBackend,
    connection: &ConnectionInfo,
    arguments: &Map<String, Value>,
    cancel: &CancelToken,
    capture: &mut AuditCapture,
) -> Result<ToolCallResult, ToolCallError> {
    authorize(
        backend,
        connection,
        TOOL_CURRENT_CONTEXT,
        None,
        arguments,
        cancel,
        capture,
    )
    .await?;
    let context = backend
        .current_context(connection)
        .await
        .map_err(ToolCallError::tool)?;
    let structured = structured_value(&context)?;
    let text = if !context.tab_valid {
        "No valid caller tab context.".to_string()
    } else {
        let host = context
            .host
            .as_ref()
            .map(|host| format!("{} ({})", host.name, host.id))
            .unwrap_or_else(|| "no saved host".to_string());
        let directory = context.working_directory.as_deref().unwrap_or("unknown");
        format!("Caller tab is connected to {host} in {directory}.")
    };
    Ok(ToolCallResult::success(structured, text))
}
