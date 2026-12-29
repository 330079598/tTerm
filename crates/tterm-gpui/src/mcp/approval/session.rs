//! The session-write preview rendered in the MCP approval dialog.
//!
//! The tab's last lines and the text to type are shown together with control
//! characters escaped, so the user sees where the input will land before
//! allowing the write.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationRequest;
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
