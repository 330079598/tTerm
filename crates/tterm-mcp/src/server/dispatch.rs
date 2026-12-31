//! Request dispatch, era selection, cancellation and tool call tasks.

use serde_json::{Value, json};
use std::sync::Arc;
use tokio::task::JoinSet;

use crate::backend::CancelToken;
use crate::endpoint::activity::ActiveCallGuard;
use crate::protocol::jsonrpc::{
    self, RequestId, RpcError, RpcMessage, RpcNotification, RpcRequest,
};
use crate::protocol::messages::{self, Era};
use crate::tools::{self, ToolCallError, ToolCallResult};
use crate::{prompts, resources};

use super::connection::{LogLevel, SharedConnection};
use super::subscriptions;

/// Dispatches one parsed message from the connection reader loop.
pub(crate) fn handle_message(
    shared: &Arc<SharedConnection>,
    message: RpcMessage,
    tasks: &mut JoinSet<()>,
) {
    match message {
        RpcMessage::Notification(notification) => handle_notification(shared, notification),
        RpcMessage::Request(request) => handle_request(shared, request, tasks),
        RpcMessage::Response(_) => {}
    }
}

fn handle_notification(shared: &Arc<SharedConnection>, notification: RpcNotification) {
    if notification.method != "notifications/cancelled" {
        return;
    }
    let Some(params) = notification.params.as_ref() else {
        return;
    };
    let Some(value) = params.get("requestId") else {
        return;
    };
    if let Ok(id) = RequestId::from_value(value) {
        shared.cancel_call(&id);
    }
}

fn handle_request(shared: &Arc<SharedConnection>, request: RpcRequest, tasks: &mut JoinSet<()>) {
    let modern_meta = match messages::parse_modern_meta(request.params.as_ref()) {
        Ok(meta) => meta,
        Err(error) => {
            send_error(shared, Some(&request.id), &error);
            return;
        }
    };
    if let Some(meta) = modern_meta {
        handle_modern_selected(
            shared,
            request,
            tasks,
            &meta.protocol_version,
            meta.client_name,
            meta.client_version,
        );
        return;
    }
    if request.method == "initialize" {
        if shared.current_era() == Era::Modern {
            let error = RpcError::invalid_request(
                "This connection already negotiated a modern protocol version.",
            );
            send_error(shared, Some(&request.id), &error);
            return;
        }
        handle_initialize(shared, request);
        return;
    }
    match shared.current_era() {
        Era::Unknown => {
            if request.method == "ping" {
                handle_ping(shared, request, Era::Unknown);
            } else {
                let error = messages::missing_protocol_version_error();
                send_error(shared, Some(&request.id), &error);
            }
        }
        Era::Modern => {
            if request.method == "ping" {
                handle_ping(shared, request, Era::Modern);
            } else {
                let error = modern_meta_required_error();
                send_error(shared, Some(&request.id), &error);
            }
        }
        Era::Legacy => dispatch_for_era(shared, request, tasks, Era::Legacy),
    }
}

fn handle_modern_selected(
    shared: &Arc<SharedConnection>,
    request: RpcRequest,
    tasks: &mut JoinSet<()>,
    protocol_version: &str,
    client_name: Option<String>,
    client_version: Option<String>,
) {
    if !messages::is_modern_version(protocol_version) {
        let error = RpcError::unsupported_protocol_version(protocol_version);
        send_error(shared, Some(&request.id), &error);
        return;
    }
    if shared.current_era() == Era::Legacy {
        let error = RpcError::invalid_request(
            "This connection already negotiated a legacy protocol version with initialize.",
        );
        send_error(shared, Some(&request.id), &error);
        return;
    }
    shared.set_modern_connection(protocol_version, client_name, client_version);
    dispatch_for_era(shared, request, tasks, Era::Modern);
}

fn modern_meta_required_error() -> RpcError {
    RpcError::invalid_request(format!(
        "Modern MCP requests must include _meta[{}]. Supported versions, newest first: {}.",
        messages::META_PROTOCOL_VERSION,
        messages::SUPPORTED_VERSIONS_TEXT.join(", ")
    ))
}

fn handle_initialize(shared: &Arc<SharedConnection>, request: RpcRequest) {
    let params = match messages::parse_initialize_params(request.params.as_ref()) {
        Ok(params) => params,
        Err(error) => {
            send_error(shared, Some(&request.id), &error);
            return;
        }
    };
    let version = messages::negotiate_legacy_version(params.protocol_version.as_deref());
    shared.set_legacy_connection(version, params.client_name, params.client_version);
    let mut result = messages::legacy_initialize_result(version);
    if shared.connection_info().is_remote {
        result["capabilities"]["resources"]["subscribe"] = json!(false);
        result["capabilities"]["tools"]["listChanged"] = json!(false);
    }
    shared.send(jsonrpc::success_response(&request.id, result));
}

fn handle_ping(shared: &Arc<SharedConnection>, request: RpcRequest, era: Era) {
    let result = messages::add_result_type(era, messages::ping_result(era));
    shared.send(jsonrpc::success_response(&request.id, result));
}

fn dispatch_for_era(
    shared: &Arc<SharedConnection>,
    request: RpcRequest,
    tasks: &mut JoinSet<()>,
    era: Era,
) {
    if era == Era::Legacy
        && !shared.legacy_initialized()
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
        send_error(shared, Some(&request.id), &error);
        return;
    }
    match request.method.as_str() {
        "server/discover" => handle_discover(shared, request, era),
        "ping" => handle_ping(shared, request, era),
        "logging/setLevel" => handle_logging_set_level(shared, request, era),
        "tools/list" => {
            if let Err(error) = validate_cursor(request.params.as_ref()) {
                send_error(shared, Some(&request.id), &error);
                return;
            }
            let shared = Arc::clone(shared);
            tasks.spawn(async move {
                run_tools_list(shared, request, era).await;
            });
        }
        "tools/call" => start_tools_call(shared, request, tasks, era),
        "resources/list" => {
            let result = messages::resources_list_result(era, resources::static_resources());
            shared.send(jsonrpc::success_response(&request.id, result));
        }
        "resources/templates/list" => {
            let result =
                messages::resource_templates_list_result(era, resources::resource_templates());
            shared.send(jsonrpc::success_response(&request.id, result));
        }
        "resources/read" => start_resources_read(shared, request, tasks, era),
        "resources/subscribe" if era == Era::Legacy && !shared.connection_info().is_remote => {
            start_resources_subscribe(shared, request, tasks, era)
        }
        "resources/unsubscribe" if era == Era::Legacy && !shared.connection_info().is_remote => {
            handle_resources_unsubscribe(shared, request, era)
        }
        "prompts/list" => {
            let result = messages::prompts_list_result(era, prompts::static_prompts());
            shared.send(jsonrpc::success_response(&request.id, result));
        }
        "prompts/get" => match prompts::get_prompt(request.params.as_ref()) {
            Ok(result) => {
                let result = messages::add_result_type(era, result);
                shared.send(jsonrpc::success_response(&request.id, result));
            }
            Err(error) => send_error(shared, Some(&request.id), &error),
        },
        "subscriptions/listen" => {
            let error = RpcError::new(
                -32601,
                "subscriptions/listen is not implemented by this server.",
            );
            send_error(shared, Some(&request.id), &error);
        }
        "initialize" => {
            let error =
                RpcError::invalid_request("This connection already negotiated a protocol version.");
            send_error(shared, Some(&request.id), &error);
        }
        _ => {
            let error = RpcError::method_not_found(&request.method);
            send_error(shared, Some(&request.id), &error);
        }
    }
}

fn handle_discover(shared: &Arc<SharedConnection>, request: RpcRequest, era: Era) {
    if era != Era::Modern {
        let error = messages::missing_protocol_version_error();
        send_error(shared, Some(&request.id), &error);
        return;
    }
    let result = messages::discover_result();
    shared.send(jsonrpc::success_response(&request.id, result));
}

fn handle_logging_set_level(shared: &Arc<SharedConnection>, request: RpcRequest, era: Era) {
    let level = match parse_log_level(request.params.as_ref()) {
        Ok(level) => level,
        Err(error) => {
            send_error(shared, Some(&request.id), &error);
            return;
        }
    };
    shared.set_log_level(level);
    let result = messages::add_result_type(era, json!({}));
    shared.send(jsonrpc::success_response(&request.id, result));
}

fn parse_log_level(params: Option<&Value>) -> Result<LogLevel, RpcError> {
    let Some(params) = params else {
        return Err(RpcError::invalid_params(
            "logging/setLevel requires params with a level.",
        ));
    };
    let Some(params) = params.as_object() else {
        return Err(RpcError::invalid_params(
            "logging/setLevel params must be a JSON object.",
        ));
    };
    let Some(value) = params.get("level") else {
        return Err(RpcError::invalid_params(
            "logging/setLevel requires a level.",
        ));
    };
    let Some(name) = value.as_str() else {
        return Err(RpcError::invalid_params("The log level must be a string."));
    };
    LogLevel::parse(name).ok_or_else(|| {
        RpcError::invalid_params(format!(
            "Unsupported log level \"{name}\". Use debug, info, notice, warning, error, critical, alert or emergency."
        ))
    })
}

fn handle_resources_unsubscribe(shared: &Arc<SharedConnection>, request: RpcRequest, era: Era) {
    match parse_unsubscribe_uri(request.params.as_ref()) {
        Ok(uri) => {
            shared.unsubscribe(&uri);
            let result = messages::add_result_type(era, json!({}));
            shared.send(jsonrpc::success_response(&request.id, result));
        }
        Err(error) => send_error(shared, Some(&request.id), &error),
    }
}

fn parse_unsubscribe_uri(params: Option<&Value>) -> Result<String, RpcError> {
    let Some(params) = params else {
        return Err(RpcError::invalid_params(
            "resources/unsubscribe requires params with a uri.",
        ));
    };
    let Some(params) = params.as_object() else {
        return Err(RpcError::invalid_params(
            "resources/unsubscribe params must be a JSON object.",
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
        None => Err(RpcError::invalid_params(
            "resources/unsubscribe requires a uri.",
        )),
    }
}

fn validate_cursor(params: Option<&Value>) -> Result<(), RpcError> {
    let Some(params) = params else {
        return Ok(());
    };
    let Some(params) = params.as_object() else {
        return Err(RpcError::invalid_params(
            "tools/list params must be a JSON object.",
        ));
    };
    match params.get("cursor") {
        None | Some(Value::Null) | Some(Value::String(_)) => Ok(()),
        Some(_) => Err(RpcError::invalid_params("The cursor must be a string.")),
    }
}

fn start_tools_call(
    shared: &Arc<SharedConnection>,
    request: RpcRequest,
    tasks: &mut JoinSet<()>,
    era: Era,
) {
    if !shared.try_allow_call() {
        let result = ToolCallResult::error("Too many calls; try again shortly.");
        let value = messages::add_result_type(era, result.to_value());
        shared.send(jsonrpc::success_response(&request.id, value));
        return;
    }
    shared.record_call();
    let cancel = shared.register_call(request.id.clone());
    let shared = Arc::clone(shared);
    tasks.spawn(async move {
        run_tools_call(shared, request, era, cancel).await;
    });
}

async fn run_tools_call(
    shared: Arc<SharedConnection>,
    request: RpcRequest,
    era: Era,
    cancel: CancelToken,
) {
    let semaphore = Arc::clone(&shared.call_permits);
    let permit = tokio::select! {
        acquired = semaphore.acquire_owned() => acquired.ok(),
        _ = cancel.cancelled() => None,
    };
    let Some(_permit) = permit else {
        shared.complete_call(&request.id, &cancel);
        return;
    };
    if cancel.is_cancelled() {
        shared.complete_call(&request.id, &cancel);
        return;
    }
    let (name, arguments) = match parse_tool_call(&request) {
        Ok(parts) => parts,
        Err(error) => {
            finish_with_error(&shared, &request.id, &cancel, &error);
            return;
        }
    };
    let connection = shared.connection_info();
    let progress = shared.progress_reporter(messages::progress_token(request.params.as_ref()));
    let (call_activity, call_id) = match shared.activity.as_ref() {
        Some(activity) => {
            let (guard, call_id) = ActiveCallGuard::new(
                Arc::clone(activity),
                &connection.connection_id,
                connection.client_name.clone(),
                &name,
                cancel.clone(),
            );
            (Some(guard), Some(call_id))
        }
        None => (None, None),
    };
    let result = tools::dispatch_tool(
        shared.backend.as_ref(),
        &connection,
        &name,
        arguments,
        cancel.clone(),
        progress,
        call_id,
    )
    .await;
    drop(call_activity);
    refresh_tool_list(&shared).await;
    let outcome = match result {
        Ok(tool_result) => Ok(messages::add_result_type(era, tool_result.to_value())),
        Err(ToolCallError::InvalidParams(message)) => Err(RpcError::invalid_params(message)),
        Err(ToolCallError::ToolError(message)) => Ok(messages::add_result_type(
            era,
            ToolCallResult::error(message).to_value(),
        )),
    };
    if !shared.complete_call(&request.id, &cancel) {
        return;
    }
    match outcome {
        Ok(result) => shared.send(jsonrpc::success_response(&request.id, result)),
        Err(error) => shared.send(jsonrpc::error_response(Some(&request.id), &error)),
    }
}

fn start_resources_read(
    shared: &Arc<SharedConnection>,
    request: RpcRequest,
    tasks: &mut JoinSet<()>,
    era: Era,
) {
    if !shared.try_allow_call() {
        send_error(
            shared,
            Some(&request.id),
            &RpcError::new(-32000, "Too many calls; try again shortly."),
        );
        return;
    }
    shared.record_call();
    let cancel = shared.register_call(request.id.clone());
    let shared = Arc::clone(shared);
    tasks.spawn(async move {
        run_resources_read(shared, request, era, cancel).await;
    });
}

async fn run_resources_read(
    shared: Arc<SharedConnection>,
    request: RpcRequest,
    era: Era,
    cancel: CancelToken,
) {
    let semaphore = Arc::clone(&shared.call_permits);
    let permit = tokio::select! {
        acquired = semaphore.acquire_owned() => acquired.ok(),
        _ = cancel.cancelled() => None,
    };
    let Some(_permit) = permit else {
        shared.complete_call(&request.id, &cancel);
        return;
    };
    if cancel.is_cancelled() {
        shared.complete_call(&request.id, &cancel);
        return;
    }
    let connection = shared.connection_info();
    let call_label = request.id.to_string();
    let (call_activity, _call_id) = match shared.activity.as_ref() {
        Some(activity) => {
            let (guard, call_id) = ActiveCallGuard::new(
                Arc::clone(activity),
                &connection.connection_id,
                connection.client_name.clone(),
                "resources/read",
                cancel.clone(),
            );
            (Some(guard), Some(call_id))
        }
        None => (None, None),
    };
    let result = resources::read_resource(
        &shared.backend,
        request.params.as_ref(),
        &connection,
        cancel.clone(),
        &call_label,
    )
    .await;
    drop(call_activity);
    if !shared.complete_call(&request.id, &cancel) {
        return;
    }
    match result {
        Ok(result) => {
            let result = messages::add_result_type(era, result);
            shared.send(jsonrpc::success_response(&request.id, result));
        }
        Err(error) => shared.send(jsonrpc::error_response(Some(&request.id), &error)),
    }
}

fn start_resources_subscribe(
    shared: &Arc<SharedConnection>,
    request: RpcRequest,
    tasks: &mut JoinSet<()>,
    era: Era,
) {
    if !shared.try_allow_call() {
        send_error(
            shared,
            Some(&request.id),
            &RpcError::new(-32000, "Too many calls; try again shortly."),
        );
        return;
    }
    shared.record_call();
    let cancel = shared.register_call(request.id.clone());
    let shared = Arc::clone(shared);
    tasks.spawn(async move {
        run_resources_subscribe(shared, request, era, cancel).await;
    });
}

async fn run_resources_subscribe(
    shared: Arc<SharedConnection>,
    request: RpcRequest,
    era: Era,
    cancel: CancelToken,
) {
    let semaphore = Arc::clone(&shared.call_permits);
    let permit = tokio::select! {
        acquired = semaphore.acquire_owned() => acquired.ok(),
        _ = cancel.cancelled() => None,
    };
    let Some(_permit) = permit else {
        shared.complete_call(&request.id, &cancel);
        return;
    };
    if cancel.is_cancelled() {
        shared.complete_call(&request.id, &cancel);
        return;
    }
    let connection = shared.connection_info();
    let call_label = request.id.to_string();
    let (call_activity, _call_id) = match shared.activity.as_ref() {
        Some(activity) => {
            let (guard, call_id) = ActiveCallGuard::new(
                Arc::clone(activity),
                &connection.connection_id,
                connection.client_name.clone(),
                "resources/subscribe",
                cancel.clone(),
            );
            (Some(guard), Some(call_id))
        }
        None => (None, None),
    };
    let result = match resources::parse_subscribable_session_uri(request.params.as_ref()) {
        Ok((uri, session_id)) => resources::read_resource(
            &shared.backend,
            request.params.as_ref(),
            &connection,
            cancel.clone(),
            &call_label,
        )
        .await
        .map(|value| (uri, session_id, value)),
        Err(error) => Err(error),
    };
    drop(call_activity);
    if !shared.complete_call(&request.id, &cancel) {
        return;
    }
    match result {
        Ok((uri, session_id, value)) => {
            let initial_text = match session_text_from_resource(&value) {
                Ok(text) => text,
                Err(error) => {
                    shared.send(jsonrpc::error_response(Some(&request.id), &error));
                    return;
                }
            };
            subscriptions::start_session_subscription(
                Arc::clone(&shared),
                uri,
                session_id,
                initial_text,
                subscriptions::SESSION_POLL_INTERVAL,
            );
            let result = messages::add_result_type(era, json!({}));
            shared.send(jsonrpc::success_response(&request.id, result));
        }
        Err(error) => shared.send(jsonrpc::error_response(Some(&request.id), &error)),
    }
}

fn session_text_from_resource(value: &Value) -> Result<String, RpcError> {
    value
        .pointer("/contents/0/text")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| RpcError::internal("The session screen resource is missing text."))
}

fn finish_with_error(
    shared: &SharedConnection,
    id: &RequestId,
    cancel: &CancelToken,
    error: &RpcError,
) {
    if shared.complete_call(id, cancel) {
        shared.send(jsonrpc::error_response(Some(id), error));
    }
}

fn parse_tool_call(request: &RpcRequest) -> Result<(String, Option<Value>), RpcError> {
    let params = request
        .params
        .as_ref()
        .ok_or_else(|| RpcError::invalid_params("tools/call requires params with a tool name."))?;
    let params = params
        .as_object()
        .ok_or_else(|| RpcError::invalid_params("tools/call params must be a JSON object."))?;
    let name = match params.get("name") {
        Some(Value::String(name)) if !name.is_empty() => name.clone(),
        Some(Value::String(_)) => {
            return Err(RpcError::invalid_params("The tool name must not be empty."));
        }
        Some(_) => {
            return Err(RpcError::invalid_params("The tool name must be a string."));
        }
        None => {
            return Err(RpcError::invalid_params("tools/call requires a tool name."));
        }
    };
    Ok((name, params.get("arguments").cloned()))
}

async fn run_tools_list(shared: Arc<SharedConnection>, request: RpcRequest, era: Era) {
    let connection = shared.connection_info();
    let context = match shared.backend.list_tools_context(&connection).await {
        Ok(context) => context,
        Err(error) => {
            send_error(&shared, Some(&request.id), &RpcError::internal(error));
            return;
        }
    };
    let mut specs = crate::tools::registry::visible_tool_specs(&context);
    specs.retain(|spec| connection.supports_tool(spec.name));
    let names: Vec<String> = specs.iter().map(|spec| spec.name.to_string()).collect();
    shared.note_visible_tools(names);
    let mut tools = Vec::with_capacity(specs.len());
    for spec in &specs {
        match serde_json::to_value(spec) {
            Ok(value) => tools.push(value),
            Err(error) => {
                send_error(
                    &shared,
                    Some(&request.id),
                    &RpcError::internal(format!("Failed to encode a tool schema: {error}")),
                );
                return;
            }
        }
    }
    let result = messages::tools_list_result(era, tools);
    shared.send(jsonrpc::success_response(&request.id, result));
}

async fn refresh_tool_list(shared: &Arc<SharedConnection>) {
    let connection = shared.connection_info();
    if connection.era != Era::Legacy || connection.is_remote {
        return;
    }
    let Ok(context) = shared.backend.list_tools_context(&connection).await else {
        return;
    };
    let names: Vec<String> = crate::tools::registry::visible_tool_specs(&context)
        .into_iter()
        .map(|spec| spec.name.to_string())
        .collect();
    shared.note_visible_tools(names);
}

fn send_error(shared: &Arc<SharedConnection>, id: Option<&RequestId>, error: &RpcError) {
    shared.send(jsonrpc::error_response(id, error));
}
