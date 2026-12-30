//! The file-write preview rendered in the MCP approval dialog.
//!
//! New files and files without a previous text show a bounded content preview
//! instead of a diff, so the user can see what will be written before allowing
//! the call.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, Role, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationRequest;
use tterm_core::mcp::WritePreview;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::tokens::theme::Theme;

use crate::locale::Locale;

use super::actions::ApprovalDialogActions;
use super::dialog::{code_section, notice};
use super::diff::diff_section;
use super::escape::visible_text;
use super::model::translate;
use super::state::McpApprovalModal;

/// Largest number of content lines shown before truncation.
pub(crate) const MAX_CONTENT_PREVIEW_LINES: usize = 2000;
/// Largest number of source bytes shown before truncation.
pub(crate) const MAX_CONTENT_PREVIEW_BYTES: usize = 64 * 1024;

/// The bounded prefix of a write preview's new content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BoundedContent {
    /// The prefix that is safe to display.
    pub text: String,
    /// Whether more content exists beyond the prefix.
    pub truncated: bool,
}

/// Returns a prefix of `input` limited by lines and source bytes.
///
/// The cut is made on a character boundary, and the input is never split into
/// an owned line collection so a multi-megabyte write stays cheap to inspect.
pub(crate) fn bound_content(input: &str) -> BoundedContent {
    let mut end = 0;
    let mut lines = 0;
    for segment in input.split_inclusive('\n') {
        if lines >= MAX_CONTENT_PREVIEW_LINES {
            return BoundedContent {
                text: input[..end].to_string(),
                truncated: true,
            };
        }
        let remaining = MAX_CONTENT_PREVIEW_BYTES.saturating_sub(end);
        if segment.len() <= remaining {
            end += segment.len();
            lines += 1;
            continue;
        }
        let mut take = remaining;
        while take > 0 && !input.is_char_boundary(end + take) {
            take -= 1;
        }
        end += take;
        return BoundedContent {
            text: input[..end].to_string(),
            truncated: true,
        };
    }
    BoundedContent {
        text: input[..end].to_string(),
        truncated: false,
    }
}

struct WritePreviewLabels {
    diff: String,
    show_diff: String,
    hide_diff: String,
    new_file: String,
    diff_unavailable: String,
    no_diff_lines: String,
    diff_truncated: String,
    file_content: String,
    file_content_empty: String,
    file_content_truncated: String,
}

fn label(locale: &Locale, key: tterm_core::i18n::translate::TranslationKey) -> String {
    translate(locale, TranslationRequest::new(key))
}

fn load_labels(locale: &Locale) -> WritePreviewLabels {
    WritePreviewLabels {
        diff: label(locale, keys::mcp::APPROVAL_DIFF),
        show_diff: label(locale, keys::mcp::APPROVAL_SHOW_DIFF),
        hide_diff: label(locale, keys::mcp::APPROVAL_HIDE_DIFF),
        new_file: label(locale, keys::mcp::APPROVAL_NEW_FILE),
        diff_unavailable: label(locale, keys::mcp::APPROVAL_DIFF_UNAVAILABLE),
        no_diff_lines: label(locale, keys::mcp::APPROVAL_NO_DIFF_LINES),
        diff_truncated: label(locale, keys::mcp::APPROVAL_DIFF_TRUNCATED),
        file_content: label(locale, keys::mcp::APPROVAL_FILE_CONTENT),
        file_content_empty: label(locale, keys::mcp::APPROVAL_FILE_CONTENT_EMPTY),
        file_content_truncated: label(locale, keys::mcp::APPROVAL_FILE_CONTENT_TRUNCATED),
    }
}

/// Builds the write-preview section appended to the dialog's arguments card.
pub(crate) fn write_preview_section<T: ApprovalDialogActions>(
    theme: Theme,
    locale: &Entity<Locale>,
    preview: &WritePreview,
    state: &McpApprovalModal,
    cx: &mut Context<T>,
) -> AnyElement {
    let labels = load_labels(locale.read(cx));
    if preview.is_new {
        return div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .w_full()
            .min_w_0()
            .child(notice(theme, "mcp-approval-new-file", &labels.new_file))
            .child(content_preview(theme, &labels, &preview.new_text))
            .into_any_element();
    }
    let Some(previous) = &preview.previous_text else {
        return div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .w_full()
            .min_w_0()
            .child(notice(
                theme,
                "mcp-approval-diff-unavailable",
                &labels.diff_unavailable,
            ))
            .child(content_preview(theme, &labels, &preview.new_text))
            .into_any_element();
    };
    let toggle_label = if state.diff_expanded {
        &labels.hide_diff
    } else {
        &labels.show_diff
    };
    let toggle = button(
        "mcp-approval-diff-toggle",
        toggle_label.clone(),
        Variant::Ghost,
        ButtonSize::Sm,
        ButtonState::default(),
        theme,
    )
    .debug_selector(|| "mcp-approval-diff-toggle".to_string())
    .role(Role::Button)
    .aria_label(toggle_label.clone())
    .on_click(cx.listener(|this, _, _, cx| this.toggle_mcp_approval_diff(cx)));
    let mut section = div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .w_full()
        .min_w_0()
        .child(toggle);
    if state.diff_expanded {
        section = section.child(diff_section(
            theme,
            &labels.diff,
            &labels.no_diff_lines,
            &labels.diff_truncated,
            previous,
            &preview.new_text,
        ));
    }
    section.into_any_element()
}

fn content_preview(theme: Theme, labels: &WritePreviewLabels, content: &str) -> AnyElement {
    let bounded = bound_content(content);
    if bounded.text.is_empty() {
        return notice(
            theme,
            "mcp-approval-file-content-empty",
            &labels.file_content_empty,
        );
    }
    let mut section = div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .w_full()
        .min_w_0()
        .child(code_section(
            theme,
            "mcp-approval-file-content",
            &labels.file_content,
            &visible_text(&bounded.text),
        ));
    if bounded.truncated {
        section = section.child(notice(
            theme,
            "mcp-approval-file-content-truncated",
            &labels.file_content_truncated,
        ));
    }
    section.into_any_element()
}
