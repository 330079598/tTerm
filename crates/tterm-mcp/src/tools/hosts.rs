//! Host inventory tools: `list_hosts` and `get_host`.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tterm_core::mcp::host_view::{HostSummary, filter_hosts};
use tterm_core::mcp::{TOOL_GET_HOST, TOOL_LIST_HOSTS, ToolClass};

use super::{
    AuditCapture, HostRef, ToolAnnotations, ToolCallError, ToolCallResult, ToolSpec, authorize,
    bounded_integer, optional_string, structured_value,
};
use crate::backend::{CancelToken, ConnectionInfo, McpBackend};

/// The default page size for `list_hosts`.
pub const DEFAULT_LIST_HOSTS_LIMIT: u32 = 100;
/// The largest page size `list_hosts` accepts.
pub const MAX_LIST_HOSTS_LIMIT: u32 = 500;

/// Arguments for `list_hosts`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListHostsRequest {
    /// Substring match on name, address and group path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    /// Group path to filter by, such as `prod/web`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// Maximum number of hosts to return.
    pub limit: u32,
    /// Opaque pagination cursor from a previous result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

/// One page of granted hosts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListHostsResult {
    /// The granted hosts in this page.
    pub hosts: Vec<HostSummary>,
    /// The cursor for the next page, or null when there is no next page.
    pub next_cursor: Option<String>,
}

/// Arguments for `get_host`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetHostRequest {
    /// A host id, host name or `"current"`.
    pub host: String,
}

/// One host's safe summary plus detail fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostDetail {
    /// The outward host summary.
    #[serde(flatten)]
    pub summary: HostSummary,
    /// Unix time of the last connection, when known.
    pub last_connected_at: Option<u64>,
    /// Whether monitoring metrics can be collected for this host.
    pub monitoring_available: bool,
}

/// Builds the host-not-found message shared by the backend and tests.
pub fn unavailable_host_message(name: &str) -> String {
    format!("No available host is named \"{name}\". Use list_hosts to see the granted hosts.")
}

/// Builds the duplicate-host-name message listing candidate ids.
pub fn duplicate_host_message(name: &str, candidates: &[HostDetail]) -> String {
    let listed: Vec<String> = candidates
        .iter()
        .map(|host| {
            let group = host.summary.group_path.as_deref().unwrap_or("ungrouped");
            format!("id {} ({})", host.summary.id, group)
        })
        .collect();
    format!(
        "{} hosts are named \"{}\": {}. Specify one by id.",
        candidates.len(),
        name,
        listed.join(", ")
    )
}

/// The `list_hosts` tool specification.
pub fn list_hosts_spec() -> ToolSpec {
    ToolSpec {
        name: TOOL_LIST_HOSTS,
        description: "Lists the SSH hosts the user granted to MCP, hiding every other host completely.",
        input_schema: json!({
            "type": "object",
            "properties": {
                "query": { "type": "string", "description": "Substring match on name, address and group path" },
                "group": { "type": "string", "description": "Group path, such as prod/web" },
                "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIST_HOSTS_LIMIT, "default": DEFAULT_LIST_HOSTS_LIMIT },
                "cursor": { "type": "string" }
            }
        }),
        output_schema: json!({
            "type": "object",
            "required": ["hosts", "next_cursor"],
            "properties": {
                "hosts": {
                    "type": "array",
                    "items": host_summary_schema(),
                },
                "next_cursor": { "type": ["string", "null"] }
            }
        }),
        annotations: read_only_local_annotations(),
        class: ToolClass::Inventory,
        host_scoped: false,
    }
}

/// The `get_host` tool specification.
pub fn get_host_spec() -> ToolSpec {
    ToolSpec {
        name: TOOL_GET_HOST,
        description: "Returns the safe summary, last connection time and monitoring availability for one granted host.",
        input_schema: json!({
            "type": "object",
            "required": ["host"],
            "properties": {
                "host": { "type": "string", "description": "Host id, host name, or \"current\"" }
            }
        }),
        output_schema: {
            let mut schema = host_summary_schema();
            if let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut) {
                properties.insert(
                    "last_connected_at".to_string(),
                    json!({ "type": ["integer", "null"] }),
                );
                properties.insert(
                    "monitoring_available".to_string(),
                    json!({ "type": "boolean" }),
                );
            }
            if let Some(required) = schema.get_mut("required").and_then(Value::as_array_mut) {
                required.push(Value::String("last_connected_at".to_string()));
                required.push(Value::String("monitoring_available".to_string()));
            }
            schema
        },
        annotations: read_only_local_annotations(),
        class: ToolClass::Inventory,
        host_scoped: true,
    }
}

fn read_only_local_annotations() -> ToolAnnotations {
    ToolAnnotations {
        read_only_hint: true,
        destructive_hint: false,
        idempotent_hint: true,
        open_world_hint: false,
    }
}

fn host_summary_schema() -> Value {
    json!({
        "type": "object",
        "required": [
            "id", "name", "port", "via_jump_hosts", "via_proxy", "access", "allowed_tools"
        ],
        "properties": {
            "id": { "type": "string" },
            "name": { "type": "string" },
            "group_path": { "type": "string" },
            "address": { "type": "string" },
            "port": { "type": "integer" },
            "username": { "type": "string" },
            "distro": { "type": "string" },
            "via_jump_hosts": { "type": "integer" },
            "via_proxy": { "type": "boolean" },
            "access": {
                "type": "string",
                "enum": ["hidden", "readOnly", "confirm", "trusted", "fullyTrusted"]
            },
            "allowed_tools": {
                "type": "array",
                "items": { "type": "string" }
            }
        }
    })
}

/// Resolves the `host` argument through the backend's safe host lookup.
pub(crate) async fn resolve_host(
    backend: &dyn McpBackend,
    connection: &ConnectionInfo,
    arguments: &Map<String, Value>,
) -> Result<HostDetail, ToolCallError> {
    let selector = super::required_string(arguments, "host")?;
    backend
        .get_host(GetHostRequest { host: selector }, connection)
        .await
        .map_err(ToolCallError::tool)
}

/// Converts a host detail into the id/name reference used by other tools.
pub(crate) fn host_ref(detail: &HostDetail) -> HostRef {
    HostRef {
        id: detail.summary.id.clone(),
        name: detail.summary.name.clone(),
    }
}

/// Runs the `list_hosts` tool.
pub(crate) async fn call_list_hosts(
    backend: &dyn McpBackend,
    connection: &ConnectionInfo,
    arguments: &Map<String, Value>,
    cancel: &CancelToken,
    capture: &mut AuditCapture,
) -> Result<ToolCallResult, ToolCallError> {
    let query = optional_string(arguments, "query")?;
    let group = optional_string(arguments, "group")?;
    let limit = bounded_integer(
        arguments,
        "limit",
        u64::from(DEFAULT_LIST_HOSTS_LIMIT),
        1,
        u64::from(MAX_LIST_HOSTS_LIMIT),
    )? as u32;
    let cursor = optional_string(arguments, "cursor")?;
    authorize(
        backend,
        connection,
        TOOL_LIST_HOSTS,
        None,
        arguments,
        cancel,
        capture,
    )
    .await?;
    let request = ListHostsRequest {
        query,
        group,
        limit,
        cursor,
    };
    let result = backend
        .list_hosts(request.clone(), connection)
        .await
        .map_err(ToolCallError::tool)?;
    // Filter defensively so a backend that forgets a filter can never leak a
    // hidden host or an out-of-group host.
    let hosts = filter_hosts(
        &result.hosts,
        request.query.as_deref(),
        request.group.as_deref(),
    );
    let result = ListHostsResult {
        hosts,
        next_cursor: result.next_cursor,
    };
    let structured = structured_value(&result)?;
    let text = render_host_list(&result);
    Ok(ToolCallResult::success(structured, text))
}

/// Runs the `get_host` tool.
pub(crate) async fn call_get_host(
    backend: &dyn McpBackend,
    connection: &ConnectionInfo,
    arguments: &Map<String, Value>,
    cancel: &CancelToken,
    capture: &mut AuditCapture,
) -> Result<ToolCallResult, ToolCallError> {
    let detail = resolve_host(backend, connection, arguments).await?;
    let reference = host_ref(&detail);
    authorize(
        backend,
        connection,
        TOOL_GET_HOST,
        Some(&reference),
        arguments,
        cancel,
        capture,
    )
    .await?;
    let structured = structured_value(&detail)?;
    let text = render_host_detail(&detail);
    Ok(ToolCallResult::success(structured, text))
}

fn render_host_list(result: &ListHostsResult) -> String {
    if result.hosts.is_empty() {
        return "No granted hosts match the request.".to_string();
    }
    let mut lines = vec![format!("{} granted host(s):", result.hosts.len())];
    for host in &result.hosts {
        lines.push(render_host_line(host));
    }
    if let Some(cursor) = &result.next_cursor {
        lines.push(format!(
            "More hosts are available; pass cursor \"{cursor}\"."
        ));
    }
    lines.join("\n")
}

fn render_host_line(host: &HostSummary) -> String {
    let mut line = format!(
        "{} ({}), access {}",
        host.name,
        host.id,
        host.access.as_str()
    );
    if let Some(group) = &host.group_path {
        line.push_str(&format!(", group {group}"));
    }
    if let Some(address) = &host.address {
        line.push_str(&format!(", address {address}:{}", host.port));
    }
    line
}

fn render_host_detail(detail: &HostDetail) -> String {
    let mut lines = vec![render_host_line(&detail.summary)];
    lines.push(format!(
        "Monitoring available: {}",
        if detail.monitoring_available {
            "yes"
        } else {
            "no"
        }
    ));
    if let Some(last) = detail.last_connected_at {
        lines.push(format!("Last connected at Unix time {last}."));
    }
    lines.join("\n")
}
