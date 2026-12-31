//! Read-only MCP resources over granted hosts, MCP-enabled snippets, host
//! metrics and visible terminal screens.
//!
//! Every read goes through the same tool dispatch path as `tools/call`, so
//! authorization, approval dialogs, hidden-host filtering, redaction and audit
//! records are identical to the corresponding tools.

use std::sync::Arc;

use serde_json::{Value, json};
use tterm_core::mcp::{TOOL_HOST_METRICS, TOOL_LIST_HOSTS, TOOL_LIST_SNIPPETS, TOOL_READ_SESSION};

use crate::backend::{CancelToken, ConnectionInfo, McpBackend, ProgressReporter};
use crate::protocol::jsonrpc::RpcError;
use crate::tools::{self, ToolCallError, ToolCallResult};

/// The MCP `-32002` error code for an unknown resource URI.
pub const RESOURCE_NOT_FOUND_CODE: i64 = -32002;

const RESOURCE_URI_PREFIX: &str = "tterm://";
const AUTHORIZATION_ERROR_CODE: i32 = -32000;

#[cfg(test)]
mod tests;

/// Returns the two static MCP resource definitions.
pub fn static_resources() -> Vec<Value> {
    vec![
        json!({
            "uri": "tterm://hosts",
            "name": "hosts",
            "title": "Granted SSH Hosts",
            "mimeType": "application/json",
            "description": "Lists only the saved SSH hosts this machine granted to MCP; hidden and ungranted hosts are never shown."
        }),
        json!({
            "uri": "tterm://snippets",
            "name": "snippets",
            "title": "MCP-Enabled Command Snippets",
            "mimeType": "application/json",
            "description": "Lists only the saved command snippets on this machine that the user marked as available for MCP calls."
        }),
    ]
}

/// Returns the two parameterized MCP resource template definitions.
pub fn resource_templates() -> Vec<Value> {
    vec![
        json!({
            "uriTemplate": "tterm://hosts/{id}/metrics",
            "name": "host-metrics",
            "title": "Host Resource Metrics Snapshot",
            "mimeType": "application/json",
            "description": "Collects one CPU, memory, disk, network, load and uptime snapshot from a granted host."
        }),
        json!({
            "uriTemplate": "tterm://sessions/{id}/screen",
            "name": "session-screen",
            "title": "Terminal Tab Screen Snapshot",
            "mimeType": "text/plain",
            "description": "Reads the visible screen text of one terminal tab visible to MCP as untrusted plain text."
        }),
    ]
}

/// Reads one MCP resource by URI.
pub async fn read_resource(
    backend: &Arc<dyn McpBackend>,
    params: Option<&Value>,
    connection: &ConnectionInfo,
    cancel: CancelToken,
    call_id: &str,
) -> Result<Value, RpcError> {
    let _ = call_id;
    let uri = parse_uri_param(params)?;
    match ResourceTarget::parse(&uri)? {
        ResourceTarget::Hosts => read_hosts(backend, connection, cancel, &uri).await,
        ResourceTarget::Snippets => read_snippets(backend, connection, cancel, &uri).await,
        ResourceTarget::HostMetrics(id) => {
            read_host_metrics(backend, connection, cancel, &uri, &id).await
        }
        ResourceTarget::SessionScreen(id) => {
            read_session_screen(backend, connection, cancel, &uri, &id).await
        }
    }
}

/// Parses params for a subscribable live session screen resource.
///
/// Only `tterm://sessions/{id}/screen` can be subscribed to; other
/// known resource URIs are rejected as invalid params and unknown URIs keep
/// the `-32002` not-found code.
pub fn parse_subscribable_session_uri(
    params: Option<&Value>,
) -> Result<(String, String), RpcError> {
    subscribable_session(parse_uri_param(params)?)
}

/// Validate an individual URI from a modern subscription filter.
pub(crate) fn subscribable_session(uri: String) -> Result<(String, String), RpcError> {
    match ResourceTarget::parse(&uri)? {
        ResourceTarget::SessionScreen(session_id) => Ok((uri, session_id)),
        _ => Err(RpcError::invalid_params(
            "Resource subscriptions are only supported for tterm://sessions/{id}/screen.",
        )),
    }
}

enum ResourceTarget {
    Hosts,
    Snippets,
    HostMetrics(String),
    SessionScreen(String),
}

impl ResourceTarget {
    fn parse(uri: &str) -> Result<Self, RpcError> {
        if uri == format!("{RESOURCE_URI_PREFIX}hosts") {
            return Ok(Self::Hosts);
        }
        if uri == format!("{RESOURCE_URI_PREFIX}snippets") {
            return Ok(Self::Snippets);
        }
        if let Some(rest) = uri
            .strip_prefix(&format!("{RESOURCE_URI_PREFIX}hosts/"))
            .and_then(|rest| rest.strip_suffix("/metrics"))
        {
            return Ok(Self::HostMetrics(decode_resource_id(rest)?));
        }
        if let Some(rest) = uri
            .strip_prefix(&format!("{RESOURCE_URI_PREFIX}sessions/"))
            .and_then(|rest| rest.strip_suffix("/screen"))
        {
            return Ok(Self::SessionScreen(decode_resource_id(rest)?));
        }
        Err(RpcError::new(
            RESOURCE_NOT_FOUND_CODE as i32,
            format!("Resource not found: {uri}"),
        ))
    }
}

fn parse_uri_param(params: Option<&Value>) -> Result<String, RpcError> {
    let Some(params) = params else {
        return Err(RpcError::invalid_params(
            "resources/read requires params with a uri.",
        ));
    };
    let Some(params) = params.as_object() else {
        return Err(RpcError::invalid_params(
            "resources/read params must be a JSON object.",
        ));
    };
    match params.get("uri") {
        Some(Value::String(uri)) if !uri.is_empty() => Ok(uri.clone()),
        Some(Value::String(_)) => Err(RpcError::invalid_params(
            "The resource URI must not be empty.",
        )),
        Some(_) => Err(RpcError::invalid_params(
            "The resource URI must be a string.",
        )),
        None => Err(RpcError::invalid_params("resources/read requires a uri.")),
    }
}

fn decode_resource_id(encoded: &str) -> Result<String, RpcError> {
    let id = percent_decode(encoded)?;
    if id.is_empty() {
        return Err(RpcError::invalid_params(
            "The resource id must not be empty.",
        ));
    }
    if id.contains('/') {
        return Err(RpcError::invalid_params(
            "The resource id must not contain '/'.",
        ));
    }
    if id.chars().any(char::is_control) {
        return Err(RpcError::invalid_params(
            "The resource id must not contain control characters.",
        ));
    }
    Ok(id)
}

fn percent_decode(input: &str) -> Result<String, RpcError> {
    let bytes = input.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return Err(RpcError::invalid_params(
                    "The resource id has an incomplete percent escape.",
                ));
            }
            let high = hex_value(bytes[index + 1])?;
            let low = hex_value(bytes[index + 2])?;
            decoded.push((high << 4) | low);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).map_err(|_| {
        RpcError::invalid_params("The resource id percent escapes must decode to UTF-8.")
    })
}

fn hex_value(byte: u8) -> Result<u8, RpcError> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => Err(RpcError::invalid_params(
            "The resource id has an invalid percent escape.",
        )),
    }
}

async fn read_hosts(
    backend: &Arc<dyn McpBackend>,
    connection: &ConnectionInfo,
    cancel: CancelToken,
    uri: &str,
) -> Result<Value, RpcError> {
    let result = run_tool(backend, connection, cancel, TOOL_LIST_HOSTS, json!({})).await?;
    let structured = require_structured(result)?;
    let text = pretty_json(&structured)?;
    Ok(json_resource_contents(uri, text))
}

async fn read_snippets(
    backend: &Arc<dyn McpBackend>,
    connection: &ConnectionInfo,
    cancel: CancelToken,
    uri: &str,
) -> Result<Value, RpcError> {
    let result = run_tool(backend, connection, cancel, TOOL_LIST_SNIPPETS, json!({})).await?;
    let structured = require_structured(result)?;
    let text = pretty_json(&structured)?;
    Ok(json_resource_contents(uri, text))
}

async fn read_host_metrics(
    backend: &Arc<dyn McpBackend>,
    connection: &ConnectionInfo,
    cancel: CancelToken,
    uri: &str,
    id: &str,
) -> Result<Value, RpcError> {
    let result = run_tool(
        backend,
        connection,
        cancel,
        TOOL_HOST_METRICS,
        json!({ "host": id }),
    )
    .await?;
    let structured = require_structured(result)?;
    let text = pretty_json(&structured)?;
    Ok(json_resource_contents(uri, text))
}

/// Subscriptions use the same authorized and audited read as resources/read.
pub(crate) async fn read_session_screen(
    backend: &Arc<dyn McpBackend>,
    connection: &ConnectionInfo,
    cancel: CancelToken,
    uri: &str,
    id: &str,
) -> Result<Value, RpcError> {
    let result = run_tool(
        backend,
        connection,
        cancel,
        TOOL_READ_SESSION,
        json!({ "session": id, "mode": "screen" }),
    )
    .await?;
    let structured = require_structured(result)?;
    let text = structured
        .get("text")
        .and_then(Value::as_str)
        .ok_or_else(|| RpcError::internal("The session screen result is missing text."))?;
    Ok(json!({
        "contents": [{
            "uri": uri,
            "mimeType": "text/plain",
            "text": text,
        }]
    }))
}

async fn run_tool(
    backend: &Arc<dyn McpBackend>,
    connection: &ConnectionInfo,
    cancel: CancelToken,
    tool: &str,
    arguments: Value,
) -> Result<ToolCallResult, RpcError> {
    tools::dispatch_tool(
        backend.as_ref(),
        connection,
        tool,
        Some(arguments),
        cancel,
        ProgressReporter::disabled(),
        None,
    )
    .await
    .map_err(map_tool_error)
}

fn map_tool_error(error: ToolCallError) -> RpcError {
    match error {
        ToolCallError::InvalidParams(message) => RpcError::invalid_params(message),
        ToolCallError::ToolError(message) => RpcError::new(AUTHORIZATION_ERROR_CODE, message),
    }
}

fn require_structured(result: ToolCallResult) -> Result<Value, RpcError> {
    if result.is_error {
        let message = result
            .content
            .first()
            .map(|content| content.text.clone())
            .unwrap_or_else(|| "Resource read failed.".to_string());
        return Err(RpcError::new(AUTHORIZATION_ERROR_CODE, message));
    }
    result
        .structured_content
        .ok_or_else(|| RpcError::internal("The resource result is missing structured content."))
}

fn pretty_json(value: &Value) -> Result<String, RpcError> {
    serde_json::to_string_pretty(value)
        .map_err(|error| RpcError::internal(format!("Failed to encode the resource: {error}")))
}

fn json_resource_contents(uri: &str, text: String) -> Value {
    json!({
        "contents": [{
            "uri": uri,
            "mimeType": "application/json",
            "text": text,
        }]
    })
}
