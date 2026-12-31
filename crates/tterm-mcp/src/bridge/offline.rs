//! Offline Option 1 behavior when tTerm is not reachable.
//!
//! The bridge still speaks MCP on stdio, answers initialization and discovery,
//! advertises the static tool schemas and returns an actionable tool error for
//! every call. It never starts the application.

use std::path::Path;

use serde_json::{Value, json};
use tterm_platform::native::single_instance;

use crate::protocol::jsonrpc::{self, RpcError, RpcMessage, RpcRequest};
use crate::protocol::messages::{self, Era};
use crate::tools::ToolCallResult;
use crate::tools::registry::static_tool_specs;
use crate::{prompts, resources};

/// Message used when the application process is not running.
pub(crate) const NOT_RUNNING_MESSAGE: &str = "tTerm is not running. Ask the user to start tTerm and try again. The window may stay in the background, but the process must be running.";
/// Message used when the application is running but the MCP master switch is off.
pub(crate) const DISABLED_MESSAGE: &str = "tTerm's MCP server is disabled. Ask the user to turn it on under \"AI access\" in tTerm's settings.";

/// What the bridge should do after handling one offline stdio line.
pub(crate) enum OfflineAction {
    /// The line needs no reply, such as a notification or blank line.
    Ignore,
    /// Send this JSON response to stdout.
    Reply(Value),
    /// Retry connecting, then either forward the call or send the failure.
    ToolCall { failure: Value },
}

/// Offline protocol state recorded across stdio messages.
#[derive(Debug, Default)]
pub(crate) struct OfflineState {
    era: Era,
    legacy_initialized: bool,
    legacy_initialize: Option<Vec<u8>>,
}

impl OfflineState {
    pub(super) fn is_legacy(&self) -> bool {
        self.era == Era::Legacy
    }

    /// Creates a state with no negotiated era.
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// The legacy initialize request to replay when a connection appears.
    pub(crate) fn legacy_initialize(&self) -> Option<Vec<u8>> {
        self.legacy_initialize.clone()
    }

    /// Forgets the replay request after it reached an endpoint.
    pub(crate) fn clear_legacy_initialize(&mut self) {
        self.legacy_initialize = None;
    }
}

/// Chooses the actionable offline message from the available signals.
pub(crate) fn choose_message(
    ipc_dir: &Path,
    identifier: &str,
    discovery_present: bool,
) -> &'static str {
    if discovery_present {
        return NOT_RUNNING_MESSAGE;
    }
    let single_instance = single_instance::endpoint_path_for(identifier, ipc_dir);
    if single_instance.exists() {
        DISABLED_MESSAGE
    } else {
        NOT_RUNNING_MESSAGE
    }
}

/// Handles one newline-free stdio line while offline.
pub(crate) fn handle_line(state: &mut OfflineState, line: &[u8], message: &str) -> OfflineAction {
    if line.iter().all(|byte| byte.is_ascii_whitespace()) {
        return OfflineAction::Ignore;
    }
    let parsed = match jsonrpc::parse_message_line(line) {
        Ok(message) => message,
        Err(error) => return OfflineAction::Reply(jsonrpc::error_response(None, &error)),
    };
    match parsed {
        RpcMessage::Request(request) => handle_request(state, request, line, message),
        RpcMessage::Notification(_) | RpcMessage::Response(_) => OfflineAction::Ignore,
    }
}

fn handle_request(
    state: &mut OfflineState,
    request: RpcRequest,
    line: &[u8],
    message: &str,
) -> OfflineAction {
    let modern_meta = match messages::parse_modern_meta(request.params.as_ref()) {
        Ok(meta) => meta,
        Err(error) => return reply_error(&request, &error),
    };
    if let Some(meta) = modern_meta {
        if !messages::is_modern_version(&meta.protocol_version) {
            let error = RpcError::unsupported_protocol_version(&meta.protocol_version);
            return reply_error(&request, &error);
        }
        if state.era == Era::Legacy {
            let error = RpcError::invalid_request(
                "This connection already negotiated a legacy protocol version with initialize.",
            );
            return reply_error(&request, &error);
        }
        state.era = Era::Modern;
        return dispatch(state, request, message, Era::Modern);
    }
    if request.method == "initialize" {
        if state.era == Era::Modern {
            let error = RpcError::invalid_request(
                "This connection already negotiated a modern protocol version.",
            );
            return reply_error(&request, &error);
        }
        let params = match messages::parse_initialize_params(request.params.as_ref()) {
            Ok(params) => params,
            Err(error) => return reply_error(&request, &error),
        };
        let version = messages::negotiate_legacy_version(params.protocol_version.as_deref());
        state.era = Era::Legacy;
        state.legacy_initialized = true;
        state.legacy_initialize = Some(line.to_vec());
        let mut result = messages::legacy_initialize_result(version);
        result["instructions"] = Value::String(message.to_string());
        return OfflineAction::Reply(jsonrpc::success_response(&request.id, result));
    }
    match state.era {
        Era::Unknown => {
            if request.method == "ping" {
                let result =
                    messages::add_result_type(Era::Unknown, messages::ping_result(Era::Unknown));
                OfflineAction::Reply(jsonrpc::success_response(&request.id, result))
            } else {
                let error = messages::missing_protocol_version_error();
                reply_error(&request, &error)
            }
        }
        Era::Modern => {
            if request.method == "ping" {
                let result =
                    messages::add_result_type(Era::Modern, messages::ping_result(Era::Modern));
                OfflineAction::Reply(jsonrpc::success_response(&request.id, result))
            } else {
                reply_error(&request, &modern_meta_required_error())
            }
        }
        Era::Legacy => {
            if !state.legacy_initialized
                && matches!(
                    request.method.as_str(),
                    "tools/list"
                        | "tools/call"
                        | "resources/list"
                        | "resources/templates/list"
                        | "resources/read"
                        | "resources/subscribe"
                        | "resources/unsubscribe"
                        | "prompts/list"
                        | "prompts/get"
                )
            {
                let error = RpcError::invalid_request(
                    "This connection has not completed the legacy initialize handshake.",
                );
                reply_error(&request, &error)
            } else {
                dispatch(state, request, message, Era::Legacy)
            }
        }
    }
}

fn dispatch(
    _state: &mut OfflineState,
    request: RpcRequest,
    message: &str,
    era: Era,
) -> OfflineAction {
    match request.method.as_str() {
        "server/discover" => {
            if era != Era::Modern {
                let error = messages::missing_protocol_version_error();
                return reply_error(&request, &error);
            }
            let mut result = messages::discover_result();
            result["capabilities"]["tools"]["listChanged"] = json!(false);
            result["capabilities"]["resources"]["subscribe"] = json!(false);
            result["instructions"] = Value::String(message.to_string());
            OfflineAction::Reply(jsonrpc::success_response(&request.id, result))
        }
        "ping" => {
            let result = messages::add_result_type(era, messages::ping_result(era));
            OfflineAction::Reply(jsonrpc::success_response(&request.id, result))
        }
        "logging/setLevel" => {
            let result = messages::add_result_type(era, json!({}));
            OfflineAction::Reply(jsonrpc::success_response(&request.id, result))
        }
        "tools/list" => match static_tools_result(era) {
            Ok(result) => OfflineAction::Reply(jsonrpc::success_response(&request.id, result)),
            Err(error) => reply_error(&request, &error),
        },
        "tools/call" => {
            let result = messages::add_result_type(era, ToolCallResult::error(message).to_value());
            OfflineAction::ToolCall {
                failure: jsonrpc::success_response(&request.id, result),
            }
        }
        "resources/list" => {
            let result = messages::resources_list_result(era, resources::static_resources());
            OfflineAction::Reply(jsonrpc::success_response(&request.id, result))
        }
        "resources/templates/list" => {
            let result =
                messages::resource_templates_list_result(era, resources::resource_templates());
            OfflineAction::Reply(jsonrpc::success_response(&request.id, result))
        }
        "resources/subscribe" | "resources/unsubscribe" if era == Era::Modern => {
            OfflineAction::Reply(jsonrpc::error_response(
                Some(&request.id),
                &RpcError::method_not_found(&request.method),
            ))
        }
        "resources/read" | "resources/subscribe" | "resources/unsubscribe" => {
            let result = messages::add_result_type(era, ToolCallResult::error(message).to_value());
            OfflineAction::ToolCall {
                failure: jsonrpc::success_response(&request.id, result),
            }
        }
        "prompts/list" => {
            let result = messages::prompts_list_result(era, prompts::static_prompts());
            OfflineAction::Reply(jsonrpc::success_response(&request.id, result))
        }
        "prompts/get" => match prompts::get_prompt(request.params.as_ref()) {
            Ok(result) => {
                let result = messages::add_result_type(era, result);
                OfflineAction::Reply(jsonrpc::success_response(&request.id, result))
            }
            Err(error) => reply_error(&request, &error),
        },
        "initialize" => {
            let error =
                RpcError::invalid_request("This connection already negotiated a protocol version.");
            reply_error(&request, &error)
        }
        other => {
            let error = RpcError::method_not_found(other);
            reply_error(&request, &error)
        }
    }
}

fn static_tools_result(era: Era) -> Result<Value, RpcError> {
    let specs = static_tool_specs();
    let mut tools = Vec::with_capacity(specs.len());
    for spec in specs {
        let value = serde_json::to_value(&spec).map_err(|error| {
            RpcError::internal(format!("Failed to encode a tool schema: {error}"))
        })?;
        tools.push(value);
    }
    Ok(messages::tools_list_result(era, tools))
}

fn modern_meta_required_error() -> RpcError {
    RpcError::invalid_request(format!(
        "Modern MCP requests must include _meta[{}]. Supported versions, newest first: {}.",
        messages::META_PROTOCOL_VERSION,
        messages::SUPPORTED_VERSIONS_TEXT.join(", ")
    ))
}

fn reply_error(request: &RpcRequest, error: &RpcError) -> OfflineAction {
    OfflineAction::Reply(jsonrpc::error_response(Some(&request.id), error))
}
