//! The SFTP transfer preview rendered in the MCP approval dialog.
//!
//! The preview shows both paths escaped for display, the transferred size and
//! whether the destination is created or overwritten before the transfer can
//! be approved.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Role, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_core::mcp::{SftpTransferDirection, SftpTransferPreview};
use tterm_ui::components::surface::{modal_destructive_badge_bg, modal_recessed_surface};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use crate::locale::Locale;

use super::dialog::info_card;
use super::escape::visible_text;
use super::model::translate;

/// Stable element id for the transfer preview block.
pub(crate) const APPROVAL_TRANSFER_PREVIEW_ID: &str = "mcp-approval-transfer-preview";

/// The destination status shown below the transfer paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TransferStatus {
    /// The localized overwrite or new-file label.
    pub label: String,
    /// Whether the destination exists and will be overwritten.
    pub overwrite: bool,
}

fn label(locale: &Locale, key: tterm_core::i18n::translate::TranslationKey) -> String {
    translate(locale, TranslationRequest::new(key))
}

/// Builds the escaped remote path, local path and size rows for a transfer.
pub(crate) fn transfer_rows(
    locale: &Locale,
    preview: &SftpTransferPreview,
) -> Vec<(String, String)> {
    let remote_label = label(locale, keys::mcp::APPROVAL_REMOTE_PATH);
    let local_label = label(locale, keys::mcp::APPROVAL_LOCAL_PATH);
    let size_label = label(locale, keys::mcp::APPROVAL_CONTENT_SIZE);
    let bytes = preview.size_bytes.to_string();
    let size_value = translate(
        locale,
        TranslationRequest::new(keys::mcp::APPROVAL_CONTENT_SIZE_BYTES)
            .arguments(&[("bytes", ArgumentValue::Text(&bytes))]),
    );
    vec![
        (remote_label, visible_text(&preview.remote_path)),
        (local_label, visible_text(&preview.local_path)),
        (size_label, size_value),
    ]
}

/// Resolves the overwrite or new-file status for the transfer direction.
pub(crate) fn transfer_status(locale: &Locale, preview: &SftpTransferPreview) -> TransferStatus {
    let (key, overwrite) = match (preview.direction, preview.destination_exists) {
        (SftpTransferDirection::Download, true) => {
            (keys::mcp::APPROVAL_TRANSFER_OVERWRITE_LOCAL, true)
        }
        (SftpTransferDirection::Download, false) => (keys::mcp::APPROVAL_TRANSFER_NEW_LOCAL, false),
        (SftpTransferDirection::Upload, true) => {
            (keys::mcp::APPROVAL_TRANSFER_OVERWRITE_REMOTE, true)
        }
        (SftpTransferDirection::Upload, false) => (keys::mcp::APPROVAL_TRANSFER_NEW_REMOTE, false),
    };
    TransferStatus {
        label: label(locale, key),
        overwrite,
    }
}

/// Builds the transfer-preview section appended to the dialog's arguments card.
pub(crate) fn transfer_preview_section(
    theme: Theme,
    locale: &Locale,
    preview: &SftpTransferPreview,
) -> AnyElement {
    let rows = transfer_rows(locale, preview);
    let status = transfer_status(locale, preview);
    let status_notice = if status.overwrite {
        div()
            .id("mcp-approval-transfer-status")
            .role(Role::Alert)
            .w_full()
            .min_w_0()
            .whitespace_normal()
            .px(px(12.0))
            .py(px(8.0))
            .rounded(px(6.0))
            .bg(modal_destructive_badge_bg(theme))
            .text_color(hsla(theme.colors.destructive, 1.0))
            .text_size(px(12.0))
            .line_height(px(19.0))
            .font_weight(gpui_kit::FontWeight(600.0))
            .child(status.label)
            .into_any_element()
    } else {
        div()
            .id("mcp-approval-transfer-status")
            .w_full()
            .min_w_0()
            .whitespace_normal()
            .px(px(12.0))
            .py(px(8.0))
            .rounded(px(6.0))
            .bg(modal_recessed_surface(theme))
            .text_size(px(12.0))
            .line_height(px(19.0))
            .child(status.label)
            .into_any_element()
    };
    div()
        .id(APPROVAL_TRANSFER_PREVIEW_ID)
        .debug_selector(|| APPROVAL_TRANSFER_PREVIEW_ID.to_string())
        .flex()
        .flex_col()
        .gap(px(10.0))
        .w_full()
        .min_w_0()
        .child(info_card(theme, "mcp-approval-transfer", "", &rows))
        .child(status_notice)
        .into_any_element()
}
