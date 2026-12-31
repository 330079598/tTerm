//! The drawer's header: one row holding its name, the sudo switch, the
//! navigation buttons, the inline path bar and every control that acts on the
//! folder on screen, from `SftpDrawerHeader.tsx` and `SftpDrawerHeader.css`.
//!
//! The row is split the way the WebView splits it: what navigates sits on the
//! left beside the breadcrumbs, and what acts on the listing on the right.
//! Every action is a statement about the directory on screen, so a disabled
//! button is simply one the drawer could not act on: there is no history to
//! step through or no parent folder to open.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, FontWeight, Role, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::icons::{
    ARROW_DOWN_TO_LINE, ARROW_LEFT, ARROW_RIGHT, ARROW_UP, EYE, EYE_OFF, FILE_UP, FOLDER_PLUS,
    FOLDER_SYNC, FOLDER_UP, LIST_CHECKS, LIST_X, ROTATE_CCW, SHIELD, SHIELD_ALERT, SQUARE_TERMINAL,
    TRASH_2, X,
};
use tterm_ui::components::spinner::spinner;
use tterm_ui::tokens::gpui::hsla;

use super::panel::{DrawerSnapshot, HEADER_HEIGHT, SftpDrawerView};

/// The drawer's own name in the header, which starts its left-hand group.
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
/// The pill that reports how many rows are selected and acts on them.
pub const SELECTION_BAR_ID: &str = "sftp-selection-bar";
/// The subtle banner a running deletion shows.
pub const DELETING_ID: &str = "sftp-deleting-banner";
/// Switches the drawer between working as the user and as root.
pub const SUDO_TOGGLE_ID: &str = "sftp-sudo-toggle";
/// Follows the directory the terminal's shell reports.
pub const FOLLOW_ID: &str = "sftp-follow-toggle";
/// Takes the terminal's shell to the folder on screen.
pub const OPEN_IN_TERMINAL_ID: &str = "sftp-open-in-terminal";

const BUTTON_SIZE: f32 = 24.0;
const BUTTON_ICON: f32 = 14.0;
/// The smaller hit area the selection pill and the sudo switch use.
const COMPACT_SIZE: f32 = 22.0;
const COMPACT_ICON: f32 = 12.0;
const PILL_HEIGHT: f32 = 30.0;

impl SftpDrawerView {
    /// Applies the window's saved blur and content opacity to the drawer.
    pub fn set_window_appearance(
        &mut self,
        window_blur: bool,
        opacity_percent: u8,
        cx: &mut Context<Self>,
    ) {
        if self.window_blur == window_blur && self.window_opacity_percent == opacity_percent {
            return;
        }
        self.window_blur = window_blur;
        self.window_opacity_percent = opacity_percent;
        cx.notify();
    }

    /// Builds the header band that sits above the table.
    ///
    /// A drawer working as root carries the destructive color along its top
    /// edge, as `.sftp-drawer.is-sudo .sftp-drawer-header` does, so a drawer
    /// that changes files as root never looks like one that does not.
    pub(super) fn header(
        &self,
        snapshot: &DrawerSnapshot,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = self.theme.colors;
        let bar = div()
            .id("sftp-drawer-header")
            .debug_selector(|| "sftp-drawer-header".to_string())
            .flex_none()
            .flex()
            .items_center()
            .gap(px(12.0))
            .h(px(HEADER_HEIGHT))
            .px(px(14.0))
            .bg(hsla(colors.card, if self.window_blur { 0.32 } else { 1.0 }))
            .when(snapshot.sudo_mode, |bar| {
                bar.border_t(px(2.0))
                    .border_color(hsla(colors.destructive, 1.0))
            })
            .child(self.header_left(snapshot, window, cx))
            .child(self.header_actions(snapshot, window, cx));
        let mut header = div()
            .flex_none()
            .flex()
            .flex_col()
            .w_full()
            .border_b(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .child(bar);
        if snapshot.is_deleting {
            header = header.child(self.deleting_banner(snapshot, cx));
        }
        header
    }

    /// The name, the sudo switch, the history buttons and the path bar.
    fn header_left(
        &self,
        snapshot: &DrawerSnapshot,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = self.theme.colors;
        let title = self.text(cx, keys::sftp::TITLE);
        div()
            .flex()
            .flex_1()
            .min_w(px(0.0))
            .items_center()
            .gap(px(10.0))
            .child(
                div()
                    .id(TITLE_ID)
                    .debug_selector(|| TITLE_ID.to_string())
                    .flex_none()
                    .text_size(px(11.0))
                    .line_height(px(14.0))
                    .font_weight(FontWeight(600.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(title),
            )
            .child(self.sudo_toggle(snapshot, cx))
            .child(self.nav_controls(snapshot, cx))
            .child(self.path_bar(snapshot, window, cx))
    }

    /// Everything the header offers besides navigation and the path bar.
    fn header_actions(
        &self,
        snapshot: &DrawerSnapshot,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.0))
            .children(self.external_edits_trigger(snapshot, cx))
            .child(self.terminal_actions(snapshot, cx))
            .child(self.divider())
            .child(self.search_bar(snapshot, window, cx))
            .child(self.divider())
            .child(self.selection_mode_button(snapshot, cx))
            .children(self.selection_pill(snapshot, cx))
            .child(self.divider())
            .child(self.action_controls(snapshot, cx))
    }

    /// The compact switch that turns working as root on and off.
    ///
    /// Switched on it reads "root" in the destructive color, so the drawer
    /// never looks like it works as the user while it does not.
    fn sudo_toggle(&self, snapshot: &DrawerSnapshot, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let enabled = snapshot.sudo_mode;
        let disabled = snapshot.loading;
        let label = if enabled {
            self.text(cx, keys::sftp::SUDO_DISABLE)
        } else {
            self.text(cx, keys::sftp::SUDO_ENABLE)
        };
        let tooltip_label = label.clone();
        let text = if enabled {
            self.text(cx, keys::sftp::SUDO_ROOT)
        } else {
            self.text(cx, keys::sftp::SUDO_LABEL)
        };
        let foreground = if enabled {
            hsla(colors.destructive, 1.0)
        } else {
            hsla(colors.muted_foreground, 1.0)
        };
        let button = div()
            .id(SUDO_TOGGLE_ID)
            .debug_selector(|| SUDO_TOGGLE_ID.to_string())
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.0))
            .h(px(COMPACT_SIZE))
            .px(px(6.0))
            .rounded(px(4.0))
            .role(Role::Button)
            .aria_label(label)
            .aria_selected(enabled)
            .tooltip(move |window, cx| Tooltip::new(tooltip_label.clone()).build(window, cx))
            .opacity(if disabled { 0.4 } else { 1.0 })
            .when(enabled, |button| button.bg(hsla(colors.destructive, 0.15)))
            .when(!disabled, |button| {
                button.cursor_pointer().hover(move |style| {
                    let tint = if enabled {
                        colors.destructive
                    } else {
                        colors.muted
                    };
                    style.bg(hsla(tint, 0.25))
                })
            })
            .action_icon_if(
                !disabled,
                if enabled { SHIELD_ALERT } else { SHIELD },
                foreground,
                COMPACT_ICON,
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .line_height(px(14.0))
                    .text_color(foreground)
                    .child(text),
            );
        if disabled {
            return button;
        }
        button.on_click(cx.listener(|this, _, _, cx| {
            this.toggle_sudo_mode(cx);
        }))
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
            .flex_none()
            .flex()
            .items_center()
            .gap(px(2.0))
            .child(back)
            .child(forward)
            .child(up)
    }

    /// The drawer's two links to its terminal.
    fn terminal_actions(&self, snapshot: &DrawerSnapshot, cx: &mut Context<Self>) -> Div {
        let colors = self.theme.colors;
        let follows = snapshot.follows_terminal;
        // Following waits for a report that may never come; the dot says so.
        let waiting = follows && snapshot.terminal_cwd.is_none();
        let follow_label = self.text(cx, keys::sftp::FOLLOW_LABEL);
        let follow_tooltip = follow_label.clone();
        let follow = div()
            .id(FOLLOW_ID)
            .debug_selector(|| FOLLOW_ID.to_string())
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(px(BUTTON_SIZE))
            .rounded(px(4.0))
            .role(Role::Button)
            .aria_label(follow_label)
            .aria_selected(follows)
            .tooltip(move |window, cx| Tooltip::new(follow_tooltip.clone()).build(window, cx))
            .cursor_pointer()
            .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
            .when(follows, |button| button.bg(hsla(colors.secondary, 1.0)))
            .on_click(cx.listener(|this, _, _, cx| {
                this.toggle_follow_terminal(cx);
            }))
            .action_icon(
                FOLDER_SYNC,
                hsla(
                    if follows {
                        colors.foreground
                    } else {
                        colors.muted_foreground
                    },
                    1.0,
                ),
                BUTTON_ICON,
            )
            .when(waiting, |button| {
                button.child(
                    div()
                        .absolute()
                        .top(px(1.0))
                        .right(px(1.0))
                        .size(px(6.0))
                        .rounded(px(3.0))
                        .bg(hsla(colors.warning, 1.0)),
                )
            });
        let open_label = self.text(cx, keys::sftp::OPEN_CURRENT_IN_TERMINAL);
        let path = snapshot.current_path.clone();
        let open_enabled = snapshot.has_listing && !snapshot.loading;
        let open = self.icon_button(
            OPEN_IN_TERMINAL_ID,
            open_label,
            SQUARE_TERMINAL,
            open_enabled,
            false,
        );
        let open = if open_enabled {
            open.on_click(cx.listener(move |this, _, window, cx| {
                this.cd_in_terminal(path.clone(), window, cx);
            }))
        } else {
            open
        };
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(2.0))
            .child(follow)
            .child(open)
    }

    /// The per-row checkbox switch, highlighted while selection mode is on.
    fn selection_mode_button(
        &self,
        snapshot: &DrawerSnapshot,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let busy = snapshot.loading;
        let enabled = !busy && snapshot.has_listing;
        let button = self.header_button(
            SELECTION_MODE_ID,
            keys::sftp::SELECTION_MODE,
            LIST_CHECKS,
            enabled,
            snapshot.selection_mode,
            cx,
        );
        if !enabled {
            return button;
        }
        button.on_click(cx.listener(|this, _, _, cx| this.toggle_selection_mode(cx)))
    }

    /// The count and the actions of the selection, inside the header.
    ///
    /// The WebView shows the same pill in its header row, so selecting rows
    /// never pushes the table down.
    fn selection_pill(
        &self,
        snapshot: &DrawerSnapshot,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let colors = self.theme.colors;
        let count = snapshot.selection_count();
        if count == 0 {
            return None;
        }
        let summary = self.text_with(cx, keys::sftp::SELECTION_COUNT, Some(count), &[]);
        let clear = self.text(cx, keys::sftp::SELECTION_CLEAR);
        let download = self.text(cx, keys::sftp::DOWNLOAD_SELECTED);
        let delete = self.text(cx, keys::sftp::DELETE_SELECTED);
        Some(
            div()
                .id(SELECTION_BAR_ID)
                .debug_selector(|| SELECTION_BAR_ID.to_string())
                .flex_none()
                .flex()
                .items_center()
                .gap(px(1.0))
                .h(px(PILL_HEIGHT))
                .px(px(2.0))
                .ml(px(2.0))
                .rounded(px(6.0))
                .border(px(1.0))
                .border_color(hsla(colors.border, 1.0))
                .bg(hsla(colors.muted, 0.35))
                .child(
                    div()
                        .flex_none()
                        .max_w(px(120.0))
                        .px(px(6.0))
                        .truncate()
                        .text_size(px(12.0))
                        .line_height(px(16.0))
                        .text_color(hsla(colors.foreground, 1.0))
                        .child(summary),
                )
                .child(self.selection_action(CLEAR_SELECTION_ID, &clear, LIST_X, false, cx))
                .child(self.selection_action(
                    DOWNLOAD_SELECTED_ID,
                    &download,
                    ARROW_DOWN_TO_LINE,
                    snapshot.checking_conflicts,
                    cx,
                ))
                .child(self.selection_action(
                    DELETE_SELECTED_ID,
                    &delete,
                    TRASH_2,
                    snapshot.is_deleting,
                    cx,
                )),
        )
    }

    /// One icon button of the selection pill.
    fn selection_action(
        &self,
        id: &'static str,
        label: &str,
        data: &'static [u8],
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let button = self.icon_button(id, label.to_owned(), data, !disabled, false);
        if disabled {
            return button;
        }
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

    /// The buttons that change the folder or how it is shown.
    fn action_controls(&self, snapshot: &DrawerSnapshot, cx: &mut Context<Self>) -> Div {
        let busy = snapshot.loading;
        let hidden = if snapshot.preferences.show_hidden {
            keys::sftp::HIDE_HIDDEN
        } else {
            keys::sftp::SHOW_HIDDEN
        };
        // A refresh spins while the directory it asked for arrives, the way
        // the WebView swaps its icon for a spinner.
        let refresh = self.refresh_button(snapshot, cx);
        let new_folder_enabled = !busy && snapshot.has_listing;
        let new_folder = self.header_button(
            NEW_FOLDER_ID,
            keys::sftp::NEW_FOLDER,
            FOLDER_PLUS,
            new_folder_enabled,
            false,
            cx,
        );
        let new_folder = if new_folder_enabled {
            new_folder.on_click(
                cx.listener(|this, _, window, cx| this.open_create_folder_dialog(window, cx)),
            )
        } else {
            new_folder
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
        // An upload waits for the directory it lands in, and a running
        // conflict check already holds a transfer of its own.
        let upload_enabled = !busy && !snapshot.checking_conflicts && snapshot.has_listing;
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
            .flex_none()
            .flex()
            .items_center()
            .gap(px(2.0))
            .child(upload_files)
            .child(upload_folder)
            .child(new_folder)
            .child(hidden_button)
            .child(refresh)
            .child(close)
    }

    /// The refresh button: a spinner while the directory is on its way, and
    /// the usual icon when it can be pressed again.
    fn refresh_button(&self, snapshot: &DrawerSnapshot, cx: &mut Context<Self>) -> Stateful<Div> {
        if snapshot.loading {
            let colors = self.theme.colors;
            let label = self.text(cx, keys::sftp::REFRESH);
            let tooltip_label = label.clone();
            return div()
                .id(REFRESH_ID)
                .debug_selector(|| REFRESH_ID.to_string())
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .size(px(BUTTON_SIZE))
                .rounded(px(4.0))
                .role(Role::Button)
                .aria_label(label)
                .tooltip(move |window, cx| Tooltip::new(tooltip_label.clone()).build(window, cx))
                .child(spinner(
                    format!("sftp-refresh-spinner-{}", snapshot.tab_id),
                    self.working_style,
                    BUTTON_ICON,
                    hsla(colors.muted_foreground, 1.0),
                ));
        }
        self.header_button(REFRESH_ID, keys::sftp::REFRESH, ROTATE_CCW, true, false, cx)
            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)))
    }

    /// The one-pixel rule between two groups of header controls.
    fn divider(&self) -> Div {
        let colors = self.theme.colors;
        div()
            .flex_none()
            .w(px(1.0))
            .h(px(20.0))
            .mx(px(2.0))
            .bg(hsla(colors.border, 0.7))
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

    /// One header button whose label is one catalogue key.
    pub(super) fn header_button(
        &self,
        id: &'static str,
        label: TranslationKey,
        data: &'static [u8],
        enabled: bool,
        active: bool,
        cx: &App,
    ) -> Stateful<Div> {
        let text = self.text(cx, label);
        self.icon_button(id, text, data, enabled, active)
    }

    /// One icon button: a fixed hit area, a muted icon, and a fill under the
    /// pointer. A disabled button carries no click handler at all.
    pub(super) fn icon_button(
        &self,
        id: &'static str,
        label: String,
        data: &'static [u8],
        enabled: bool,
        active: bool,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let foreground = if active {
            hsla(colors.foreground, 1.0)
        } else {
            hsla(colors.muted_foreground, 1.0)
        };
        let tooltip_label = label.clone();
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
            .aria_label(label)
            .aria_selected(active)
            .tooltip(move |window, cx| Tooltip::new(tooltip_label.clone()).build(window, cx))
            .opacity(if enabled { 1.0 } else { 0.4 })
            .when(enabled, |button| {
                button.cursor_pointer().hover(move |style| {
                    style.bg(hsla(if active { colors.accent } else { colors.muted }, 1.0))
                })
            });
        let button = button.action_icon_if(enabled, data, foreground, BUTTON_ICON);
        if active {
            button.bg(hsla(colors.muted, 1.0))
        } else {
            button
        }
    }
}
