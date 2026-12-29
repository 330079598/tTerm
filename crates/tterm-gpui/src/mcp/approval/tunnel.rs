//! Tunnel display values for the MCP approval dialog.

use serde_json::Value;
use tterm_core::events::mcp::McpApprovalRequest;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationRequest;
use tterm_core::mcp::{TOOL_START_TUNNEL, TOOL_STOP_TUNNEL};

use crate::locale::Locale;

use super::escape::visible_text;
use super::model::translate;

/// Whether this approval request is for one of the tunnel write tools.
pub(crate) fn is_tunnel_tool(prompt: &McpApprovalRequest) -> bool {
    matches!(
        prompt.tool_name.as_str(),
        TOOL_START_TUNNEL | TOOL_STOP_TUNNEL
    )
}

fn argument_str<'a>(prompt: &'a McpApprovalRequest, key: &str) -> Option<&'a str> {
    prompt
        .arguments
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// The tunnel name shown in the dialog, falling back to the id.
pub(crate) fn tunnel_name(prompt: &McpApprovalRequest) -> Option<String> {
    argument_str(prompt, "name")
        .or_else(|| argument_str(prompt, "id"))
        .map(str::to_string)
}

fn label(locale: &Locale, key: tterm_core::i18n::translate::TranslationKey) -> String {
    translate(locale, TranslationRequest::new(key))
}

/// Builds the tunnel rows rendered in the approval dialog's argument card.
pub(crate) fn argument_rows(locale: &Locale, prompt: &McpApprovalRequest) -> Vec<(String, String)> {
    if !is_tunnel_tool(prompt) {
        return Vec::new();
    }
    let mut rows = Vec::new();
    if let Some(name) = argument_str(prompt, "name") {
        rows.push((
            label(locale, keys::mcp::APPROVAL_TUNNEL_NAME),
            visible_text(name),
        ));
    }
    if let Some(id) = argument_str(prompt, "id") {
        rows.push((
            label(locale, keys::mcp::APPROVAL_TUNNEL_ID),
            visible_text(id),
        ));
    }
    if let Some(kind) = argument_str(prompt, "kind") {
        rows.push((
            label(locale, keys::mcp::APPROVAL_TUNNEL_KIND),
            visible_text(kind),
        ));
    }
    if let Some(address) = argument_str(prompt, "bind_address") {
        rows.push((
            label(locale, keys::mcp::APPROVAL_BIND_ADDRESS),
            visible_text(address),
        ));
    }
    if let Some(port) = prompt.arguments.get("bind_port").and_then(Value::as_u64) {
        rows.push((
            label(locale, keys::mcp::APPROVAL_BIND_PORT),
            port.to_string(),
        ));
    }
    let uses_destination = argument_str(prompt, "kind") != Some("dynamic");
    if uses_destination {
        if let Some(host) = argument_str(prompt, "target_host") {
            rows.push((
                label(locale, keys::mcp::APPROVAL_DESTINATION_HOST),
                visible_text(host),
            ));
        }
        if let Some(port) = prompt.arguments.get("target_port").and_then(Value::as_u64) {
            rows.push((
                label(locale, keys::mcp::APPROVAL_DESTINATION_PORT),
                port.to_string(),
            ));
        }
    }
    rows
}
