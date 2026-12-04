//! The drawer's header: its name, the close button and the view controls.
//!
//! Every action here is a statement about the directory on screen, so a
//! disabled button is simply one the drawer could not act on: there is no
//! history to step through or no parent folder to open.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, FontWeight, Role, Stateful, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_ui::components::icons::{
    ARROW_LEFT, ARROW_RIGHT, ARROW_UP, EYE, EYE_OFF, FILE_UP, FOLDER_UP, LIST_CHECKS, PLUS,
    ROTATE_CCW, X, icon,
};
use tterm_ui::tokens::gpui::hsla;

use super::panel::{DrawerSnapshot, HEADER_HEIGHT, SftpDrawerView};

/// The drawer's own name, which also names the title-bar toggle.
pub const TITLE_ID: &str = "sftp-drawer-title";
/// The close button that also returns focus to the terminal.
pub const CLOSE_ID: &str = "sftp-drawer-close";
/// Back through the drawer's history.
pub const BACK_ID: &str = "sftp-nav-back";
/// Forward through the drawer's history.
pub const FORWARD_ID: &str = "sftp-nav-forward";
/// Up to the folder holding the current one.
pub const UP_ID: &str = "sftp-nav-up";
/// Fetches the current directory again.
pub const REFRESH_ID: &str = "sftp-nav-refresh";
/// Shows or hides dotfiles without fetching anything.
pub const HIDDEN_ID: &str = "sftp-toggle-hidden";
/// Opens the new-folder prompt.
pub const NEW_FOLDER_ID: &str = "sftp-action-new-folder";
/// Shows or hides the per-row checkboxes.
pub const SELECTION_MODE_ID: &str = "sftp-toggle-selection-mode";
/// Opens the file picker for an upload.
pub const UPLOAD_FILES_ID: &str = "sftp-action-upload-files";
/// Opens the folder picker for an upload.
pub const UPLOAD_FOLDER_ID: &str = "sftp-action-upload-folder";
/// Downloads every selected row.
pub const DOWNLOAD_SELECTED_ID: &str = "sftp-action-download-selected";
/// Deletes every selected row.
pub const DELETE_SELECTED_ID: &str = "sftp-action-delete-selected";
/// Clears the selection without deleting anything.
pub const CLEAR_SELECTION_ID: &str = "sftp-action-clear-selection";
/// The row that reports how many rows are selected.
pub const SELECTION_BAR_ID: &str = "sftp-selection-bar";
/// The subtle banner a running deletion shows.
pub const DELETING_ID: &str = "sftp-deleting-banner";

const BUTTON_SIZE: f32 = 22.0;
const BUTTON_ICON: f32 = 14.0;

impl SftpDrawerView {
    /// Builds the header for one snapshot of the active tab's drawer.
    pub(super) fn header(
        &self,
        snapshot: &DrawerSnapshot,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let title = self.text(cx, keys::sftp::TITLE);
        let top = div()
            .h(px(HEADER_HEIGHT))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(4.0))
            .px(px(8.0))
            .bg(hsla(colors.background, 1.0))
            .border_b(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .child(
                div()
                    .id(TITLE_ID)
                    .debug_selector(|| TITLE_ID.to_string())
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(11.0))
                    .line_height(px(14.0))
                    .font_weight(FontWeight(700.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(title),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .child(self.nav_controls(snapshot, cx))
                    .child(self.view_controls(snapshot, cx)),
            );
        let mut header = div()
            .id("sftp-drawer-header")
            .flex_none()
            .flex()
            .flex_col()
            .w_full()
            .child(top);
        if snapshot.selection_count() > 0 {
            header = header.child(self.selection_bar(snapshot, cx));
        }
        if snapshot.is_deleting {
            header = header.child(self.deleting_banner(snapshot, cx));
        }
        header
    }

    /// The back, forward and up buttons.
    fn nav_controls(&self, snapshot: &DrawerSnapshot, cx: &mut Context<Self>) -> Div {
        let busy = snapshot.loading;
        let back_enabled = snapshot.can_go_back && !busy;
        let back = self.header_button(
            BACK_ID,
            keys::sftp::BACK,
            ARROW_LEFT,
            back_enabled,
            false,
            cx,
        );
        let back = if back_enabled {
            back.on_click(cx.listener(|this, _, _, cx| {
                this.go_back(cx);
            }))
        } else {
            back
        };
        let forward_enabled = snapshot.can_go_forward && !busy;
        let forward = self.header_button(
            FORWARD_ID,
            keys::sftp::FORWARD,
            ARROW_RIGHT,
            forward_enabled,
            false,
            cx,
        );
        let forward = if forward_enabled {
            forward.on_click(cx.listener(|this, _, _, cx| {
                this.go_forward(cx);
            }))
        } else {
            forward
        };
        let up_enabled = snapshot.can_go_up && !busy;
        let up = self.header_button(UP_ID, keys::sftp::UP, ARROW_UP, up_enabled, false, cx);
        let up = if up_enabled {
            up.on_click(cx.listener(|this, _, _, cx| {
                this.go_up(cx);
            }))
        } else {
            up
        };
        div()
            .flex()
            .items_center()
            .gap(px(2.0))
            .child(back)
            .child(forward)
            .child(up)
    }

    /// The view and entry buttons beside the navigation.
    fn view_controls(&self, snapshot: &DrawerSnapshot, cx: &mut Context<Self>) -> Div {
        let busy = snapshot.loading;
        let hidden = if snapshot.preferences.show_hidden {
            keys::sftp::HIDE_HIDDEN
        } else {
            keys::sftp::SHOW_HIDDEN
        };
        let refresh = self.header_button(
            REFRESH_ID,
            keys::sftp::REFRESH,
            ROTATE_CCW,
            !busy,
            false,
            cx,
        );
        let refresh = if busy {
            refresh
        } else {
            refresh.on_click(cx.listener(|this, _, _, cx| this.refresh(cx)))
        };
        let new_folder = self.header_button(
            NEW_FOLDER_ID,
            keys::sftp::NEW_FOLDER,
            PLUS,
            !busy,
            false,
            cx,
        );
        let new_folder = if busy {
            new_folder
        } else {
            new_folder.on_click(
                cx.listener(|this, _, window, cx| this.open_create_folder_dialog(window, cx)),
            )
        };
        let hidden_button = self
            .header_button(
                HIDDEN_ID,
                hidden,
                if snapshot.preferences.show_hidden {
                    EYE
                } else {
                    EYE_OFF
                },
                true,
                snapshot.preferences.show_hidden,
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| this.toggle_show_hidden(cx)));
        let selection_mode_enabled = !busy && snapshot.has_listing;
        let selection_mode = self.header_button(
            SELECTION_MODE_ID,
            keys::sftp::SELECTION_MODE,
            LIST_CHECKS,
            selection_mode_enabled,
            snapshot.selection_mode,
            cx,
        );
        let selection_mode = if selection_mode_enabled {
            selection_mode.on_click(cx.listener(|this, _, _, cx| this.toggle_selection_mode(cx)))
        } else {
            selection_mode
        };
        // An upload waits for the directory it lands in, and a running
        // conflict check already holds a transfer of its own.
        let upload_enabled = !busy && !snapshot.checking_conflicts;
        let upload_files = self.header_button(
            UPLOAD_FILES_ID,
            keys::sftp::UPLOAD_FILES,
            FILE_UP,
            upload_enabled,
            false,
            cx,
        );
        let upload_files = if upload_enabled {
            upload_files
                .on_click(cx.listener(|this, _, window, cx| this.prompt_upload_files(window, cx)))
        } else {
            upload_files
        };
        let upload_folder = self.header_button(
            UPLOAD_FOLDER_ID,
            keys::sftp::UPLOAD_FOLDER,
            FOLDER_UP,
            upload_enabled,
            false,
            cx,
        );
        let upload_folder = if upload_enabled {
            upload_folder
                .on_click(cx.listener(|this, _, window, cx| this.prompt_upload_folders(window, cx)))
        } else {
            upload_folder
        };
        let close = self
            .header_button(CLOSE_ID, keys::sftp::CLOSE, X, true, false, cx)
            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        div()
            .flex()
            .items_center()
            .gap(px(2.0))
            .child(selection_mode)
            .child(upload_files)
            .child(upload_folder)
            .child(new_folder)
            .child(refresh)
            .child(hidden_button)
            .child(close)
    }

    /// The compact bar above the path that acts on the selected rows.
    fn selection_bar(&self, snapshot: &DrawerSnapshot, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let count = snapshot.selection_count();
        let summary = self.text_with(cx, keys::sftp::SELECTION_COUNT, Some(count), &[]);
        let clear = self.text(cx, keys::sftp::SELECTION_CLEAR);
        let download = self.text(cx, keys::sftp::DOWNLOAD_SELECTED);
        let delete = self.text(cx, keys::sftp::DELETE_SELECTED);
        div()
            .id(SELECTION_BAR_ID)
            .debug_selector(|| SELECTION_BAR_ID.to_string())
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(8.0))
            .py(px(4.0))
            .bg(hsla(colors.accent, 0.35))
            .border_b(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .truncate()
                    .text_size(px(11.0))
                    .text_color(hsla(colors.foreground, 1.0))
                    .child(summary),
            )
            .child(self.selection_action(CLEAR_SELECTION_ID, &clear, false, cx))
            .child(self.selection_action(
                DOWNLOAD_SELECTED_ID,
                &download,
                snapshot.checking_conflicts,
                cx,
            ))
            .child(self.selection_action(DELETE_SELECTED_ID, &delete, snapshot.is_deleting, cx))
    }

    /// One small text button of the selection bar.
    fn selection_action(
        &self,
        id: &'static str,
        label: &str,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let button = div()
            .id(id)
            .debug_selector(move || id.to_string())
            .h(px(18.0))
            .px(px(6.0))
            .flex()
            .items_center()
            .rounded(px(4.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .role(Role::Button)
            .aria_label(label.to_owned())
            .opacity(if disabled { 0.4 } else { 1.0 })
            .text_size(px(11.0))
            .text_color(hsla(colors.foreground, 1.0))
            .child(label.to_owned());
        if disabled {
            return button;
        }
        let button = button.hover(move |style| style.bg(hsla(colors.muted, 1.0)));
        match id {
            CLEAR_SELECTION_ID => button.on_click(cx.listener(|this, _, _, cx| {
                this.clear_selection_rows(cx);
            })),
            DOWNLOAD_SELECTED_ID => button.on_click(cx.listener(|this, _, window, cx| {
                this.download_selection(window, cx);
            })),
            _ => button
                .on_click(cx.listener(|this, _, window, cx| this.open_delete_dialog(window, cx))),
        }
    }

    /// The subtle status line a running deletion shows.
    fn deleting_banner(&self, snapshot: &DrawerSnapshot, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let label = self.text(cx, keys::sftp::DELETE_PROGRESS);
        let progress = snapshot.delete_progress.as_ref().map(|sample| {
            let done = sample.deleted_files + sample.deleted_directories;
            format!("{done}/{} ", sample.total_entries)
        });
        div()
            .id(DELETING_ID)
            .debug_selector(|| DELETING_ID.to_string())
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(8.0))
            .py(px(3.0))
            .bg(hsla(colors.warning, 0.12))
            .border_b(px(1.0))
            .border_color(hsla(colors.warning, 0.35))
            .text_size(px(11.0))
            .text_color(hsla(colors.warning, 1.0))
            .children(progress)
            .child(label)
    }

    /// One icon button: a fixed hit area, a muted icon, and a fill under the
    /// pointer. A disabled button carries no click handler at all.
    fn header_button(
        &self,
        id: &'static str,
        label: TranslationKey,
        data: &'static [u8],
        enabled: bool,
        active: bool,
        cx: &App,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let text = self.text(cx, label);
        let foreground = if active {
            hsla(colors.foreground, 1.0)
        } else {
            hsla(colors.muted_foreground, 1.0)
        };
        let button = div()
            .id(id)
            .debug_selector(move || id.to_string())
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(px(BUTTON_SIZE))
            .rounded(px(4.0))
            .role(Role::Button)
            .aria_label(text)
            .opacity(if enabled { 1.0 } else { 0.4 })
            .when(enabled, |button| {
                button.cursor_pointer().hover(move |style| {
                    style.bg(hsla(if active { colors.accent } else { colors.muted }, 1.0))
                })
            })
            .child(icon(data, foreground, BUTTON_ICON));
        if active {
            button.bg(hsla(colors.muted, 1.0))
        } else {
            button
        }
    }
}
