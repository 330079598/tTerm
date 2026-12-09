//! The drawer's status notice, from the toast the WebView draws.
//!
//! The strip sits under the table, so a finished deletion or a copied path
//! never covers the entry it concerns. Transfer progress is not shown here:
//! the window-level transfer manager owns it, as the WebView's transfer list
//! does, so the drawer keeps only this per-tab notice.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Role, div, px};
use tterm_core::i18n::keys;
use tterm_ui::tokens::gpui::hsla;

use super::panel::{DrawerSnapshot, SftpDrawerView};

/// The strip that reports the newest finished action.
pub const STATUS_NOTICE_ID: &str = "sftp-status-notice";
/// The notice's close button.
pub const STATUS_NOTICE_DISMISS_ID: &str = "sftp-status-notice-dismiss";

impl SftpDrawerView {
    /// The newest report about a deletion, a copied path or a transfer.
    pub(super) fn status_notice(
        &self,
        snapshot: &DrawerSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(notice) = snapshot.status_notice.clone() else {
            return div().into_any_element();
        };
        let colors = self.theme.colors;
        let (tint, border) = if notice.is_error {
            (colors.destructive, colors.destructive)
        } else {
            (colors.muted, colors.border)
        };
        let dismiss = self.text(cx, keys::sftp::CLOSE);
        div()
            .id(STATUS_NOTICE_ID)
            .debug_selector(|| STATUS_NOTICE_ID.to_string())
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(8.0))
            .py(px(3.0))
            .bg(hsla(tint, if notice.is_error { 0.15 } else { 1.0 }))
            .border_b(px(1.0))
            .border_color(hsla(border, 0.4))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .truncate()
                    .text_size(px(11.0))
                    .text_color(hsla(colors.foreground, 1.0))
                    .child(notice.message),
            )
            .child(
                div()
                    .id(STATUS_NOTICE_DISMISS_ID)
                    .debug_selector(|| STATUS_NOTICE_DISMISS_ID.to_string())
                    .flex_none()
                    .size(px(16.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(3.0))
                    .cursor_pointer()
                    .role(Role::Button)
                    .aria_label(dismiss)
                    .hover(move |style| style.bg(hsla(colors.muted_foreground, 0.2)))
                    .on_click(cx.listener(|this, _, _, cx| this.dismiss_status_notice(cx)))
                    .child("×"),
            )
            .into_any_element()
    }
}
