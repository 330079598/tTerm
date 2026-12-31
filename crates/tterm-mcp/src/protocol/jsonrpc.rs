//! JSON-RPC 2.0 framing, parsing and response construction.
//!
//! Messages are single-line UTF-8 JSON objects. Batches, embedded newlines
//! and null request ids are rejected because they are invalid or unsafe on
//! the newline-delimited transport.

use serde_json::{Map, Value, json};
use std::fmt;
use std::hash::{Hash, Hasher};

use super::MAX_LINE_BYTES;
use super::messages::SUPPORTED_VERSIONS_TEXT;

/// The only JSON-RPC version this server speaks.
pub const JSONRPC_VERSION: &str = "2.0";

/// A JSON-RPC request id, which is always a string or a number, never null.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestId {
    /// A string id.
    String(String),
    /// A numeric id.
    Number(serde_json::Number),
}

impl RequestId {
    /// Parses a request id from JSON, rejecting null and structured values.
    pub fn from_value(value: &Value) -> Result<Self, RpcError> {
        match value {
            Value::String(id) => Ok(Self::String(id.clone())),
            Value::Number(number) => Ok(Self::Number(number.clone())),
            Value::Null => Err(RpcError::invalid_request(
                "A JSON-RPC request id must be a string or a number, never null.",
            )),
            _ => Err(RpcError::invalid_request(
                "A JSON-RPC request id must be a string or a number.",
            )),
        }
    }

    /// Serializes the id back to JSON.
    pub fn to_value(&self) -> Value {
        match self {
            Self::String(id) => Value::String(id.clone()),
            Self::Number(number) => Value::Number(number.clone()),
        }
    }
}

impl fmt::Display for RequestId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::String(id) => formatter.write_str(id),
            Self::Number(number) => write!(formatter, "{number}"),
        }
    }
}

impl Hash for RequestId {
    fn hash<H: Hasher>(&self, state: &mut H) {
        match self {
            Self::String(id) => {
                0u8.hash(state);
                id.hash(state);
            }
            Self::Number(number) => {
                1u8.hash(state);
                number.to_string().hash(state);
            }
        }
    }
}

/// A JSON-RPC error object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RpcError {
    /// The numeric JSON-RPC or MCP error code.
    pub code: i32,
    /// The human-readable error message.
    pub message: String,
    /// Optional structured details.
    pub data: Option<Value>,
}

impl RpcError {
    /// Builds an error with no structured data.
    pub fn new(code: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }

    /// Attaches structured data to the error.
    pub fn with_data(mut self, data: Value) -> Self {
        self.data = Some(data);
        self
    }

    /// A parse error (`-32700`) for malformed JSON.
    pub fn parse_error(message: impl Into<String>) -> Self {
        Self::new(-32700, message)
    }

    /// An invalid request error (`-32600`).
    pub fn invalid_request(message: impl Into<String>) -> Self {
        Self::new(-32600, message)
    }

    /// A method-not-found error (`-32601`).
    pub fn method_not_found(method: &str) -> Self {
        Self::new(-32601, format!("Unknown method \"{method}\"."))
    }

    /// An invalid params error (`-32602`).
    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self::new(-32602, message)
    }

    /// An internal error (`-32603`).
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(-32603, message)
    }

    /// The modern unsupported-version error (`-32022`).
    pub fn unsupported_protocol_version(requested: &str) -> Self {
        Self::new(-32022, "Unsupported protocol version.").with_data(json!({
            "supported": SUPPORTED_VERSIONS_TEXT,
            "requested": requested,
        }))
    }

    /// Serializes the error object.
    pub fn to_value(&self) -> Value {
        let mut map = Map::new();
        map.insert("code".to_string(), Value::from(self.code));
        map.insert("message".to_string(), Value::String(self.message.clone()));
        if let Some(data) = &self.data {
            map.insert("data".to_string(), data.clone());
        }
        Value::Object(map)
    }
}

/// A JSON-RPC request that expects a response.
#[derive(Debug, Clone, PartialEq)]
pub struct RpcRequest {
    /// The request id.
    pub id: RequestId,
    /// The method name.
    pub method: String,
    /// Optional method parameters.
    pub params: Option<Value>,
}

/// A JSON-RPC notification that expects no response.
#[derive(Debug, Clone, PartialEq)]
pub struct RpcNotification {
    /// The method name.
    pub method: String,
    /// Optional method parameters.
    pub params: Option<Value>,
}

/// A JSON-RPC response to a request.
#[derive(Debug, Clone, PartialEq)]
pub struct RpcResponse {
    /// The id of the request being answered.
    pub id: RequestId,
    /// The successful result, when present.
    pub result: Option<Value>,
    /// The error, when present.
    pub error: Option<RpcError>,
}

/// Any parsed JSON-RPC message.
#[derive(Debug, Clone, PartialEq)]
pub enum RpcMessage {
    /// A request that expects a response.
    Request(RpcRequest),
    /// A notification that expects no response.
    Notification(RpcNotification),
    /// A response to a request; the server ignores inbound responses.
    Response(RpcResponse),
}

/// Parses one newline-free UTF-8 line into a JSON-RPC message.
pub fn parse_message_line(line: &[u8]) -> Result<RpcMessage, RpcError> {
    if line.len() > MAX_LINE_BYTES {
        return Err(oversized_message_error());
    }
    let text = std::str::from_utf8(line)
        .map_err(|_| RpcError::parse_error("MCP messages must be valid UTF-8."))?;
    if text.contains('\n') || text.contains('\r') {
        return Err(RpcError::invalid_request(
            "MCP messages must not contain embedded newlines.",
        ));
    }
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(RpcError::parse_error("MCP message is empty."));
    }
    let value: Value = serde_json::from_str(trimmed)
        .map_err(|error| RpcError::parse_error(format!("Invalid JSON: {error}")))?;
    parse_message_value(value)
}

/// Parses an already-decoded JSON value into a JSON-RPC message.
pub fn parse_message_value(value: Value) -> Result<RpcMessage, RpcError> {
    match value {
        Value::Array(_) => Err(RpcError::invalid_request(
            "JSON-RPC batches are not supported; send one message per line.",
        )),
        Value::Object(map) => parse_object(map),
        _ => Err(RpcError::invalid_request(
            "A JSON-RPC message must be a JSON object.",
        )),
    }
}

/// The error returned when a line exceeds the maximum frame size.
pub fn oversized_message_error() -> RpcError {
    RpcError::invalid_request(format!(
        "The message exceeds the maximum line size of {MAX_LINE_BYTES} bytes."
    ))
}

fn parse_object(mut map: Map<String, Value>) -> Result<RpcMessage, RpcError> {
    match map.get("jsonrpc") {
        Some(Value::String(version)) if version == JSONRPC_VERSION => {}
        Some(_) => {
            return Err(RpcError::invalid_request(
                "The jsonrpc field must be \"2.0\".",
            ));
        }
        None => {
            return Err(RpcError::invalid_request(
                "The message is missing the jsonrpc field.",
            ));
        }
    }
    let method = match map.remove("method") {
        Some(Value::String(method)) => Some(method),
        Some(_) => {
            return Err(RpcError::invalid_request(
                "The method field must be a string.",
            ));
        }
        None => None,
    };
    let id = map.remove("id");
    if let Some(Value::Null) = &id {
        return Err(RpcError::invalid_request(
            "A JSON-RPC request id must be a string or a number, never null.",
        ));
    }
    if let Some(method) = method {
        let params = map.remove("params").filter(|value| !value.is_null());
        return match id {
            Some(id) => Ok(RpcMessage::Request(RpcRequest {
                id: RequestId::from_value(&id)?,
                method,
                params,
            })),
            None => Ok(RpcMessage::Notification(RpcNotification { method, params })),
        };
    }
    parse_response(id, map)
}

fn parse_response(id: Option<Value>, mut map: Map<String, Value>) -> Result<RpcMessage, RpcError> {
    let Some(id) = id else {
        return Err(RpcError::invalid_request(
            "A JSON-RPC response must include an id.",
        ));
    };
    let id = RequestId::from_value(&id)?;
    let result = map.remove("result");
    let error = map.remove("error");
    match (result, error) {
        (Some(result), None) => Ok(RpcMessage::Response(RpcResponse {
            id,
            result: Some(result),
            error: None,
        })),
        (None, Some(error)) => Ok(RpcMessage::Response(RpcResponse {
            id,
            result: None,
            error: Some(parse_error_object(error)?),
        })),
        (Some(_), Some(_)) => Err(RpcError::invalid_request(
            "A JSON-RPC response cannot contain both result and error.",
        )),
        (None, None) => Err(RpcError::invalid_request(
            "A JSON-RPC response must contain result or error.",
        )),
    }
}

fn parse_error_object(value: Value) -> Result<RpcError, RpcError> {
    let Value::Object(mut map) = value else {
        return Err(RpcError::invalid_request(
            "The error field must be an object.",
        ));
    };
    let code = match map.remove("code") {
        Some(Value::Number(number)) => number
            .as_i64()
            .and_then(|code| i32::try_from(code).ok())
            .ok_or_else(|| RpcError::invalid_request("The error code must be a 32-bit integer."))?,
        _ => {
            return Err(RpcError::invalid_request(
                "The error object must contain an integer code.",
            ));
        }
    };
    let message = match map.remove("message") {
        Some(Value::String(message)) => message,
        _ => {
            return Err(RpcError::invalid_request(
                "The error object must contain a string message.",
            ));
        }
    };
    Ok(RpcError {
        code,
        message,
        data: map.remove("data"),
    })
}

/// Builds a successful JSON-RPC response value.
pub fn success_response(id: &RequestId, result: Value) -> Value {
    json!({
        "jsonrpc": JSONRPC_VERSION,
        "id": id.to_value(),
        "result": result,
    })
}

/// Builds an error JSON-RPC response value; a null id means the request id
/// could not be recovered.
pub fn error_response(id: Option<&RequestId>, error: &RpcError) -> Value {
    json!({
        "jsonrpc": JSONRPC_VERSION,
        "id": id.map(RequestId::to_value).unwrap_or(Value::Null),
        "error": error.to_value(),
    })
}

/// Builds a server-initiated notification value.
pub fn notification_message(method: &str, params: Value) -> Value {
    json!({
        "jsonrpc": JSONRPC_VERSION,
        "method": method,
        "params": params,
    })
}

/// Serializes one outbound message to a single compact line without newlines.
pub fn serialize_message(message: &Value) -> Result<String, String> {
    let line = serde_json::to_string(message)
        .map_err(|error| format!("Failed to serialize an MCP message: {error}"))?;
    if line.len() <= super::MAX_RESPONSE_BYTES {
        return Ok(line);
    }
    let id = message
        .get("id")
        .and_then(|value| RequestId::from_value(value).ok());
    Ok(oversized_response(id.as_ref()).to_string())
}

/// The operation may have completed before its result exceeded the wire budget.
pub(crate) fn oversized_response(id: Option<&RequestId>) -> Value {
    error_response(
        id,
        &RpcError::new(
            -32000,
            "The MCP response exceeded 16 MiB. Check the operation status before retrying a write. Request fewer results or a smaller output limit.",
        ),
    )
}
