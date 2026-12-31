//! Pure text helpers for the approval dialog and its notification.

use tterm_core::events::mcp::McpApprovalRequest;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::mcp::{
    TOOL_SEARCH_SESSION_LOGS, TOOL_SFTP_DOWNLOAD, TOOL_SFTP_MKDIR, TOOL_SFTP_REMOVE,
    TOOL_SFTP_RENAME, TOOL_SFTP_UPLOAD, TOOL_START_TUNNEL, ToolClass,
};

use crate::locale::Locale;

/// A search without a host can include all visible SSH logs.
pub(super) fn fallback_target(locale: &Locale, prompt: &McpApprovalRequest) -> String {
    let key = if prompt.tool_name == TOOL_SEARCH_SESSION_LOGS {
        keys::mcp::APPROVAL_LOG_TARGET
    } else {
        keys::mcp::APPROVAL_LOCAL_TARGET
    };
    translate(locale, TranslationRequest::new(key))
}

/// Builds the plain-language action line for one approval request.
pub(crate) fn action_summary(locale: &Locale, prompt: &McpApprovalRequest) -> String {
    let local = fallback_target(locale, prompt);
    let target = prompt
        .host_name
        .clone()
        .or_else(|| prompt.host_id.clone())
        .unwrap_or(local);
    let target = super::escape::visible_text(&target);
    if super::tunnel::is_tunnel_tool(prompt) {
        let tunnel = super::tunnel::tunnel_name(prompt).unwrap_or_default();
        let tunnel = super::escape::visible_text(&tunnel);
        let id = prompt
            .arguments
            .get("id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(&tunnel);
        let id = super::escape::visible_text(id);
        let key = if prompt.tool_name == TOOL_START_TUNNEL {
            keys::mcp::APPROVAL_ACTION_START_TUNNEL
        } else {
            keys::mcp::APPROVAL_ACTION_STOP_TUNNEL
        };
        let arguments = [
            ("target", ArgumentValue::Text(&target)),
            ("tunnel", ArgumentValue::Text(&tunnel)),
            ("id", ArgumentValue::Text(&id)),
        ];
        return translate(locale, TranslationRequest::new(key).arguments(&arguments));
    }
    let key = match prompt.tool_name.as_str() {
        TOOL_SFTP_MKDIR => keys::mcp::APPROVAL_ACTION_MKDIR,
        TOOL_SFTP_REMOVE => keys::mcp::APPROVAL_ACTION_REMOVE,
        TOOL_SFTP_RENAME => keys::mcp::APPROVAL_ACTION_RENAME,
        TOOL_SFTP_DOWNLOAD => keys::mcp::APPROVAL_ACTION_DOWNLOAD,
        TOOL_SFTP_UPLOAD => keys::mcp::APPROVAL_ACTION_UPLOAD,
        TOOL_SEARCH_SESSION_LOGS => keys::mcp::APPROVAL_ACTION_SEARCH_LOGS,
        _ => action_key(prompt.tool_class),
    };
    let argument_name = if matches!(
        prompt.tool_name.as_str(),
        TOOL_SFTP_DOWNLOAD | TOOL_SFTP_UPLOAD
    ) {
        "host"
    } else {
        "target"
    };
    let arguments = [(argument_name, ArgumentValue::Text(&target))];
    translate(locale, TranslationRequest::new(key).arguments(&arguments))
}

fn action_key(tool_class: ToolClass) -> TranslationKey {
    match tool_class {
        ToolClass::Exec => keys::mcp::APPROVAL_ACTION_EXEC,
        ToolClass::Write => keys::mcp::APPROVAL_ACTION_WRITE,
        ToolClass::SessionRead => keys::mcp::APPROVAL_ACTION_SESSION_READ,
        ToolClass::SessionWrite => keys::mcp::APPROVAL_ACTION_SESSION_WRITE,
        ToolClass::Read => keys::mcp::APPROVAL_ACTION_READ,
        ToolClass::Inventory => keys::mcp::APPROVAL_ACTION_INVENTORY,
        ToolClass::UiHandoff => keys::mcp::APPROVAL_ACTION_GENERIC,
    }
}

/// Translates one request with the fallback used by the window's dialogs.
pub(crate) fn translate(locale: &Locale, request: TranslationRequest<'_>) -> String {
    locale.translate(request).unwrap_or_else(|error| {
        eprintln!("tterm-gpui: failed to translate an MCP approval label: {error}");
        request.key.as_str().to_string()
    })
}
