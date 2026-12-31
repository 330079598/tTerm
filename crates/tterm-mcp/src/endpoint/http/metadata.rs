//! Match routing headers to the authenticated JSON-RPC body before dispatch.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::Value;

use super::parse::HttpRequest;
use super::response::{HttpResponse, json_error_response};
use crate::protocol::jsonrpc::{RpcError, RpcMessage};
use crate::protocol::messages::{self, META_PROTOCOL_VERSION};

fn matches_name(header: &str, expected: &str) -> bool {
    match header
        .strip_prefix("=?base64?")
        .and_then(|s| s.strip_suffix("?="))
    {
        Some(encoded) => STANDARD
            .decode(encoded)
            .is_ok_and(|bytes| bytes == expected.as_bytes()),
        None => header.is_ascii() && header == expected,
    }
}

/// True selects an SSE response for subscriptions and progress-enabled requests.
pub(super) fn validate(http: &HttpRequest, message: &RpcMessage) -> Result<bool, HttpResponse> {
    let request = match message {
        RpcMessage::Request(request) => request,
        RpcMessage::Notification(_) => return Ok(false),
        RpcMessage::Response(_) => return Err(HttpResponse::new(400)),
    };
    let params = request.params.as_ref().unwrap_or(&Value::Null);
    let version = params
        .get("_meta")
        .and_then(|meta| meta.get(META_PROTOCOL_VERSION));
    let header = http.header("mcp-protocol-version");
    if version.is_none()
        && !header.is_some_and(messages::is_modern_version)
        && (request.method == "initialize" || http.header("mcp-session-id").is_some())
    {
        return Ok(false);
    }
    let mismatch = || {
        json_error_response(
            400,
            Some(&request.id),
            &RpcError::new(
                -32020,
                "Required MCP request headers are missing, duplicated or inconsistent with the body.",
            ),
        )
    };
    for key in ["mcp-protocol-version", "mcp-method", "mcp-name"] {
        if http
            .headers
            .iter()
            .filter(|(name, _)| name == key)
            .nth(1)
            .is_some()
        {
            return Err(mismatch());
        }
    }
    let Some(version) = version.and_then(Value::as_str) else {
        return Err(mismatch());
    };
    if header != Some(version)
        || http.header("mcp-method") != Some(&request.method)
        || http.header("mcp-session-id").is_some()
    {
        return Err(mismatch());
    }
    if !messages::is_modern_version(version) {
        return Err(json_error_response(
            400,
            Some(&request.id),
            &RpcError::unsupported_protocol_version(version),
        ));
    }
    let field = match request.method.as_str() {
        "resources/read" => Some("uri"),
        "tools/call" | "prompts/get" => Some("name"),
        _ => None,
    };
    if let Some(field) = field {
        let name = params
            .get(field)
            .and_then(Value::as_str)
            .ok_or_else(mismatch)?;
        if !http
            .header("mcp-name")
            .is_some_and(|header| matches_name(header, name))
        {
            return Err(mismatch());
        }
    } else if http.header("mcp-name").is_some() {
        return Err(mismatch());
    }
    let listen = request.method == "subscriptions/listen";
    let accepts_sse = http
        .headers
        .iter()
        .filter(|(key, _)| key == "accept")
        .flat_map(|(_, value)| value.split(','))
        .any(accepts_event_stream);
    if listen && !accepts_sse {
        return Err(HttpResponse::new(406));
    }
    Ok(listen
        || (accepts_sse
            && request.method == "tools/call"
            && params
                .get("_meta")
                .and_then(|meta| meta.get(messages::META_PROGRESS_TOKEN))
                .is_some()))
}

fn accepts_event_stream(media: &str) -> bool {
    let mut parts = media.split(';');
    if !parts
        .next()
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("text/event-stream"))
    {
        return false;
    }
    for part in parts {
        if let Some((name, value)) = part.split_once('=')
            && name.trim().eq_ignore_ascii_case("q")
        {
            return value
                .trim()
                .parse::<f32>()
                .is_ok_and(|q| q > 0.0 && q <= 1.0);
        }
    }
    true
}
