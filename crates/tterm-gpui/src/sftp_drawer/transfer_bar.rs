//! The status notice and the compact transfer progress bar, from the toast
//! and transfer list the WebView draws.
//!
//! Both strips sit under the table, so a finished deletion or transfer never
//! covers the entry it concerns. The bar scrolls within a fixed height: a
//! folder dropped on the drawer can start hundreds of transfers, and the rows
//! are deliberately thin enough that a handful stay readable.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, Role, Stateful, div, px, relative};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::sftp::view::format::format_bytes;
use tterm_ui::tokens::color::Hsl;
use tterm_ui::tokens::gpui::hsla;

use super::panel::{DrawerSnapshot, SftpDrawerView};
use super::transfers::{SftpTransferDirection, SftpTransferItem, SftpTransferStatus};

/// The strip that reports the newest finished action.
pub const STATUS_NOTICE_ID: &str = "sftp-status-notice";
/// The notice's close button.
pub const STATUS_NOTICE_DISMISS_ID: &str = "sftp-status-notice-dismiss";
/// The progress bar under the table.
pub const TRANSFER_BAR_ID: &str = "sftp-transfer-bar";
/// The button that drops every finished transfer.
pub const TRANSFER_CLEAR_ID: &str = "sftp-transfer-clear";
/// The prefix of one running transfer's cancel button.
pub const TRANSFER_CANCEL_PREFIX: &str = "sftp-transfer-cancel-";

const BAR_MAX_HEIGHT: f32 = 140.0;
const CELL_TEXT: f32 = 10.0;
const PROGRESS_HEIGHT: f32 = 3.0;
const BADGE_SIZE: f32 = 9.0;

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

    /// The compact progress bar, empty when nothing is moving or waiting.
    pub(super) fn transfer_bar(
        &self,
        snapshot: &DrawerSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if snapshot.transfers.is_empty() && !snapshot.checking_conflicts {
            return div().into_any_element();
        }
        let colors = self.theme.colors;
        let mut bar = div()
            .id(TRANSFER_BAR_ID)
            .debug_selector(|| TRANSFER_BAR_ID.to_string())
            .flex_none()
            .flex()
            .flex_col()
            .w_full()
            .max_h(px(BAR_MAX_HEIGHT))
            .overflow_y_scroll()
            .bg(hsla(colors.background, 1.0))
            .border_t(px(1.0))
            .border_color(hsla(colors.border, 1.0));
        if snapshot.checking_conflicts {
            bar = bar.child(self.checking_row(cx));
        }
        for (index, item) in snapshot.transfers.iter().enumerate() {
            bar = bar.child(self.transfer_row(index, item, cx));
        }
        if snapshot.has_finished_transfers() {
            bar = bar.child(self.clear_finished_button(cx));
        }
        bar.into_any_element()
    }

    /// The line a conflict pre-flight shows while it inspects the destination.
    fn checking_row(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let label = self.text(cx, keys::sftp::CONFLICT_CHECKING);
        div()
            .id("sftp-transfer-checking")
            .debug_selector(|| "sftp-transfer-checking".to_string())
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(8.0))
            .py(px(5.0))
            .text_size(px(11.0))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .child(label)
    }

    /// One transfer: its direction, name, bytes, progress and cancel button.
    fn transfer_row(
        &self,
        index: usize,
        item: &SftpTransferItem,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let direction = self.text(cx, direction_key(item.direction));
        let status = transfer_status_text(self, item, cx);
        let active = item.status.is_active();
        let tint = match item.status {
            SftpTransferStatus::Failed => colors.destructive,
            SftpTransferStatus::Canceled => colors.muted_foreground,
            _ => colors.primary,
        };
        let id = item.id.clone();
        let mut row = div()
            .id(("sftp-transfer", index))
            .debug_selector(move || format!("sftp-transfer-row-{index}"))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(3.0))
            .px(px(8.0))
            .py(px(4.0))
            .border_b(px(1.0))
            .border_color(hsla(colors.border, 0.6))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex_none()
                            .px(px(4.0))
                            .rounded(px(3.0))
                            .bg(hsla(tint, 0.18))
                            .text_size(px(BADGE_SIZE))
                            .text_color(hsla(tint, 1.0))
                            .child(direction),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .truncate()
                            .text_size(px(11.0))
                            .text_color(hsla(colors.foreground, 1.0))
                            .child(item.file_name.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(CELL_TEXT))
                            .text_color(hsla(colors.muted_foreground, 1.0))
                            .child(status),
                    )
                    .when(active, |row| {
                        row.child(self.cancel_transfer_button(&id, cx))
                    }),
            )
            .child(progress_line(colors.muted, tint, progress_fraction(item)));
        if let Some(error) = item.error.clone() {
            row = row.child(
                div()
                    .text_size(px(CELL_TEXT))
                    .text_color(hsla(colors.destructive, 1.0))
                    .child(error),
            );
        }
        row
    }

    /// The small Cancel button one running transfer offers.
    fn cancel_transfer_button(&self, transfer_id: &str, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let label = self.text(cx, keys::sftp::TRANSFER_CANCEL);
        let id = format!("{TRANSFER_CANCEL_PREFIX}{transfer_id}");
        let selector = id.clone();
        let transfer_id = transfer_id.to_owned();
        div()
            .id(id)
            .debug_selector(move || selector.clone())
            .flex_none()
            .px(px(4.0))
            .rounded(px(3.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label.clone())
            .text_size(px(BADGE_SIZE))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.cancel_transfer(transfer_id.clone(), cx);
            }))
            .child(label)
    }

    /// The button that drops every finished transfer.
    fn clear_finished_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let label = self.text(cx, keys::sftp::TRANSFER_CLEAR_FINISHED);
        div()
            .id(TRANSFER_CLEAR_ID)
            .debug_selector(|| TRANSFER_CLEAR_ID.to_string())
            .flex_none()
            .h(px(18.0))
            .mx(px(8.0))
            .my(px(3.0))
            .px(px(6.0))
            .flex()
            .items_center()
            .rounded(px(3.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label.clone())
            .text_size(px(CELL_TEXT))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
            .on_click(cx.listener(|this, _, _, cx| this.clear_finished_transfers(cx)))
            .child(label)
    }
}

/// The direction badge's text.
fn direction_key(direction: SftpTransferDirection) -> TranslationKey {
    match direction {
        SftpTransferDirection::Upload => keys::sftp::TRANSFER_DIRECTION_UPLOAD,
        SftpTransferDirection::Download => keys::sftp::TRANSFER_DIRECTION_DOWNLOAD,
    }
}

/// What one row reports: its bytes while moving, its state when it stops.
fn transfer_status_text(view: &SftpDrawerView, item: &SftpTransferItem, cx: &App) -> String {
    match item.status {
        SftpTransferStatus::Pending => view.text(cx, keys::sftp::TRANSFER_STATUS_PENDING),
        SftpTransferStatus::Transferring => {
            if item.total > 0 {
                format!(
                    "{} / {}",
                    format_bytes(Some(item.transferred)),
                    format_bytes(Some(item.total))
                )
            } else {
                format_bytes(Some(item.transferred))
            }
        }
        SftpTransferStatus::Completed => view.text(cx, keys::sftp::TRANSFER_STATUS_COMPLETED),
        SftpTransferStatus::Failed => view.text(cx, keys::sftp::TRANSFER_STATUS_FAILED),
        SftpTransferStatus::Canceled => view.text(cx, keys::sftp::TRANSFER_STATUS_CANCELLED),
    }
}

/// How much of the planned size has moved, as a fraction between zero and one.
fn progress_fraction(item: &SftpTransferItem) -> f32 {
    if item.total == 0 {
        return if item.status == SftpTransferStatus::Completed {
            1.0
        } else {
            0.0
        };
    }
    (item.transferred as f64 / item.total as f64).clamp(0.0, 1.0) as f32
}

/// A thin track with a filled portion, or a full bar for a finished transfer.
fn progress_line(track: Hsl, fill: Hsl, fraction: f32) -> Div {
    div()
        .h(px(PROGRESS_HEIGHT))
        .w_full()
        .rounded(px(2.0))
        .bg(hsla(track, 1.0))
        .child(
            div()
                .h_full()
                .w(relative(fraction))
                .rounded(px(2.0))
                .bg(hsla(fill, 1.0)),
        )
}
