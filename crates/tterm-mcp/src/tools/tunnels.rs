//! Tunnel listing, start/stop and current-context tools.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tterm_core::mcp::{
    TOOL_CURRENT_CONTEXT, TOOL_LIST_TUNNELS, TOOL_START_TUNNEL, TOOL_STOP_TUNNEL, ToolClass,
};

use super::{
    AuditCapture, HostRef, ToolAnnotations, ToolCallError, ToolCallResult, ToolSpec, authorize,
    required_string, structured_value,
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

/// Arguments for a tunnel start or stop call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TunnelRequest {
    /// The saved tunnel rule id.
    pub id: String,
}

/// The safe display fields of one saved tunnel rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TunnelRuleView {
    /// The tunnel rule id.
    pub id: String,
    /// The tunnel display name.
    pub name: String,
    /// The forwarding kind: `local`, `remote` or `dynamic`.
    pub kind: String,
    /// The address the tunnel listens on.
    pub bind_address: String,
    /// The port the tunnel listens on.
    pub bind_port: u16,
    /// The target host when the kind uses one.
    pub target_host: Option<String>,
    /// The target port when the kind uses one.
    pub target_port: Option<u16>,
    /// The saved host id the tunnel belongs to.
    pub host_id: String,
}

/// A visible saved tunnel rule together with the host it belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TunnelTarget {
    /// The rule's display fields, resolved for authorization and the dialog.
    pub tunnel: TunnelRuleView,
    /// The visible host that owns the rule.
    pub host: HostRef,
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

fn tunnel_write_annotations() -> ToolAnnotations {
    ToolAnnotations {
        read_only_hint: false,
        destructive_hint: false,
        idempotent_hint: true,
        open_world_hint: true,
    }
}

fn tunnel_summary_schema() -> Value {
    json!({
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
    })
}

fn tunnel_action_input_schema() -> Value {
    json!({
        "type": "object",
        "required": ["id"],
        "properties": {
            "id": {
                "type": "string",
                "minLength": 1,
                "description": "Saved tunnel rule id from list_tunnels"
            }
        }
    })
}

/// The `start_tunnel` tool specification.
pub fn start_tunnel_spec() -> ToolSpec {
    ToolSpec {
        name: TOOL_START_TUNNEL,
        description: "Starts one existing saved port-forwarding rule and waits until it is running. It cannot create or edit rules; use list_tunnels to find the saved rule id.",
        input_schema: tunnel_action_input_schema(),
        output_schema: tunnel_summary_schema(),
        annotations: tunnel_write_annotations(),
        class: ToolClass::Write,
        host_scoped: true,
    }
}

/// The `stop_tunnel` tool specification.
pub fn stop_tunnel_spec() -> ToolSpec {
    ToolSpec {
        name: TOOL_STOP_TUNNEL,
        description: "Stops one existing saved port-forwarding rule. It cannot create, edit or delete rules; stopping a rule that is already stopped succeeds.",
        input_schema: tunnel_action_input_schema(),
        output_schema: tunnel_summary_schema(),
        annotations: tunnel_write_annotations(),
        class: ToolClass::Write,
        host_scoped: true,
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

fn tunnel_request(arguments: &Map<String, Value>) -> Result<TunnelRequest, ToolCallError> {
    let id = required_string(arguments, "id")?;
    let id = id.trim();
    if id.is_empty() {
        return Err(ToolCallError::invalid_params(
            "Argument \"id\" must not be blank.",
        ));
    }
    Ok(TunnelRequest { id: id.to_string() })
}

fn tunnel_approval_arguments(tunnel: &TunnelRuleView) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("id".to_string(), Value::String(tunnel.id.clone()));
    map.insert("name".to_string(), Value::String(tunnel.name.clone()));
    map.insert("kind".to_string(), Value::String(tunnel.kind.clone()));
    map.insert(
        "bind_address".to_string(),
        Value::String(tunnel.bind_address.clone()),
    );
    map.insert(
        "bind_port".to_string(),
        Value::Number(tunnel.bind_port.into()),
    );
    if let Some(target_host) = &tunnel.target_host {
        map.insert(
            "target_host".to_string(),
            Value::String(target_host.clone()),
        );
    }
    if let Some(target_port) = tunnel.target_port {
        map.insert("target_port".to_string(), Value::Number(target_port.into()));
    }
    map
}

async fn authorize_tunnel_action(
    backend: &dyn McpBackend,
    connection: &ConnectionInfo,
    tool_name: &str,
    request: &TunnelRequest,
    cancel: &CancelToken,
    capture: &mut AuditCapture,
) -> Result<(), ToolCallError> {
    let target = backend
        .resolve_tunnel(request.clone(), connection)
        .await
        .map_err(ToolCallError::tool)?;
    let arguments = tunnel_approval_arguments(&target.tunnel);
    authorize(
        backend,
        connection,
        tool_name,
        Some(&target.host),
        &arguments,
        cancel,
        capture,
    )
    .await
}

/// Runs the `start_tunnel` tool.
pub(crate) async fn call_start_tunnel(
    backend: &dyn McpBackend,
    connection: &ConnectionInfo,
    arguments: &Map<String, Value>,
    cancel: CancelToken,
    capture: &mut AuditCapture,
) -> Result<ToolCallResult, ToolCallError> {
    let request = tunnel_request(arguments)?;
    authorize_tunnel_action(
        backend,
        connection,
        TOOL_START_TUNNEL,
        &request,
        &cancel,
        capture,
    )
    .await?;
    let result = backend
        .start_tunnel(request, cancel, connection)
        .await
        .map_err(ToolCallError::tool)?;
    let structured = structured_value(&result)?;
    let text = format!("Tunnel \"{}\" ({}) is running.", result.name, result.id);
    Ok(ToolCallResult::success(structured, text))
}

/// Runs the `stop_tunnel` tool.
pub(crate) async fn call_stop_tunnel(
    backend: &dyn McpBackend,
    connection: &ConnectionInfo,
    arguments: &Map<String, Value>,
    cancel: CancelToken,
    capture: &mut AuditCapture,
) -> Result<ToolCallResult, ToolCallError> {
    let request = tunnel_request(arguments)?;
    authorize_tunnel_action(
        backend,
        connection,
        TOOL_STOP_TUNNEL,
        &request,
        &cancel,
        capture,
    )
    .await?;
    let result = backend
        .stop_tunnel(request, cancel, connection)
        .await
        .map_err(ToolCallError::tool)?;
    let structured = structured_value(&result)?;
    let text = format!("Tunnel \"{}\" ({}) is stopped.", result.name, result.id);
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
