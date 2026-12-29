//! The session-write preview rendered in the MCP approval dialog.
//!
//! The tab's last lines and the text to type are shown together with control
//! characters escaped, so the user sees where the input will land before
//! allowing the write.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, div, px};
use tterm_core::events::mcp::{McpApprovalRequest, SessionReadMode};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_core::mcp::SessionWritePreview;
use tterm_ui::tokens::theme::Theme;

use crate::locale::Locale;

use super::dialog::code_section;
use super::escape::visible_text;
use super::model::translate;

/// Builds the last-lines and text-to-type sections for one session write.
pub(crate) fn session_preview_section(
    theme: Theme,
    locale: &Locale,
    preview: &SessionWritePreview,
) -> AnyElement {
    let tail_label = translate(
        locale,
        TranslationRequest::new(keys::mcp::APPROVAL_SESSION_LAST_LINES),
    );
    let text_label = translate(
        locale,
        TranslationRequest::new(keys::mcp::APPROVAL_SESSION_TEXT),
    );
    div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .w_full()
        .min_w_0()
        .child(code_section(
            theme,
            "mcp-approval-session-tail",
            &tail_label,
            &visible_text(&preview.tail),
        ))
        .child(code_section(
            theme,
            "mcp-approval-session-text",
            &text_label,
            &visible_text(&preview.text),
        ))
        .into_any_element()
}

fn label(locale: &Locale, key: tterm_core::i18n::translate::TranslationKey) -> String {
    translate(locale, TranslationRequest::new(key))
}

/// Builds the read-session rows rendered in the approval dialog's argument card.
pub(crate) fn argument_rows(locale: &Locale, prompt: &McpApprovalRequest) -> Vec<(String, String)> {
    let Some(preview) = &prompt.session_read_preview else {
        return Vec::new();
    };
    let raw_title = preview.title.replace(['\r', '\n'], " ");
    let title = visible_text(&raw_title);
    let id = visible_text(&preview.session_id);
    let tab = if raw_title.trim().is_empty() {
        id
    } else {
        format!("{title} ({id})")
    };
    let mode_key = match preview.mode {
        SessionReadMode::Screen => keys::mcp::APPROVAL_READ_MODE_SCREEN,
        SessionReadMode::Tail => keys::mcp::APPROVAL_READ_MODE_TAIL,
        SessionReadMode::LastCommand => keys::mcp::APPROVAL_READ_MODE_LAST_COMMAND,
    };
    let lines = preview.lines.to_string();
    let lines_args = [("lines", ArgumentValue::Text(&lines))];
    vec![
        (label(locale, keys::mcp::APPROVAL_SESSION_TAB), tab),
        (
            label(locale, keys::mcp::APPROVAL_READ_MODE),
            label(locale, mode_key),
        ),
        (
            label(locale, keys::mcp::APPROVAL_READ_LINES),
            translate(
                locale,
                TranslationRequest::new(keys::mcp::APPROVAL_READ_LINES_VALUE)
                    .arguments(&lines_args),
            ),
        ),
    ]
}
