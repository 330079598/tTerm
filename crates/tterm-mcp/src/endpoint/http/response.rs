//! HTTP response construction and serialization for the remote MCP endpoint.

use serde_json::Value;
use tokio::io::{AsyncWrite, AsyncWriteExt};

use crate::protocol::jsonrpc::{self, RequestId, RpcError, RpcMessage};

use super::parse;

/// Bound how long a non-reading peer can occupy a socket for one response or event.
pub(super) const WRITE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// One HTTP response ready to serialize onto a connection.
pub(super) struct HttpResponse {
    pub(super) status: u16,
    pub(super) headers: Vec<(String, String)>,
    pub(super) body: Vec<u8>,
}

impl HttpResponse {
    /// Builds an empty response with the given status.
    pub(super) fn new(status: u16) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    /// Builds a JSON response with the given status.
    pub(super) fn json(status: u16, body: Vec<u8>) -> Self {
        Self {
            status,
            headers: vec![("Content-Type".to_string(), "application/json".to_string())],
            body,
        }
    }

    /// Adds one response header.
    pub(super) fn with_header(mut self, name: &str, value: String) -> Self {
        self.headers.push((name.to_string(), value));
        self
    }

    /// Converts a pre-validation rejection into a response.
    pub(super) fn from_failure(failure: parse::HttpFailure) -> Self {
        Self {
            status: failure.status,
            headers: failure.headers,
            body: Vec::new(),
        }
    }
}

/// Parses a request body as exactly one JSON-RPC message.
pub(super) fn parse_message_body(body: &[u8]) -> Result<RpcMessage, HttpResponse> {
    let value: Value = serde_json::from_slice(body).map_err(|error| {
        let error = RpcError::parse_error(format!("Invalid JSON: {error}"));
        json_error_response(400, None, &error)
    })?;
    jsonrpc::parse_message_value(value).map_err(|error| json_error_response(400, None, &error))
}

/// Converts one dispatched response, or `202 Accepted` for notifications.
pub(super) fn outcome_to_response(outcome: Option<Value>) -> HttpResponse {
    match outcome {
        Some(value) => match jsonrpc::serialize_message(&value) {
            Ok(body) => {
                let status = match value.pointer("/error/code").and_then(Value::as_i64) {
                    Some(-32601) => 404,
                    Some(-32022 | -32020) => 400,
                    _ => 200,
                };
                HttpResponse::json(status, body.into_bytes())
            }
            Err(error) => json_error_response(500, None, &RpcError::internal(error)),
        },
        None => HttpResponse::new(202),
    }
}

/// Builds a JSON-RPC error response body.
pub(super) fn json_error_response(
    status: u16,
    id: Option<&RequestId>,
    error: &RpcError,
) -> HttpResponse {
    let value = jsonrpc::error_response(id, error);
    match jsonrpc::serialize_message(&value) {
        Ok(body) => HttpResponse::json(status, body.into_bytes()),
        Err(_) => HttpResponse::new(status),
    }
}

/// Serializes one response with no-store caching and `Connection: close`.
pub(super) async fn write_response<W: AsyncWrite + Unpin>(
    stream: &mut W,
    response: HttpResponse,
) -> Result<(), String> {
    let mut head = format!(
        "HTTP/1.1 {} {}\r\n",
        response.status,
        reason_phrase(response.status)
    );
    for (name, value) in &response.headers {
        head.push_str(name);
        head.push_str(": ");
        head.push_str(value);
        head.push_str("\r\n");
    }
    head.push_str("Cache-Control: no-store\r\n");
    head.push_str("Connection: close\r\n");
    head.push_str(&format!("Content-Length: {}\r\n\r\n", response.body.len()));
    let send = async {
        stream.write_all(head.as_bytes()).await?;
        stream.write_all(&response.body).await?;
        stream.flush().await
    };
    tokio::time::timeout(WRITE_TIMEOUT, send)
        .await
        .map_err(|_| "Writing the MCP HTTP response timed out.".to_string())?
        .map_err(|error| format!("Failed to write the MCP HTTP response: {error}"))
}

fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        202 => "Accepted",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        406 => "Not Acceptable",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        503 => "Service Unavailable",
        _ => "Internal Server Error",
    }
}
