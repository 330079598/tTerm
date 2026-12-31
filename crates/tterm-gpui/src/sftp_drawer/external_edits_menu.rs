//! The header's button for the files open in other programs, and the menu it
//! opens, from `SftpExternalEditsMenu.tsx`.
//!
//! The menu is mounted at the window root by
//! [`super::panel::SftpDrawerView::overlay`] rather than beside the drawer,
//! because the drawer clips what overflows it and the button sits near its
//! right edge. The controller still owns whether the menu is open, so an
//! outside click, Escape and a closed drawer all close the same thing.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, FontWeight, MouseButton, Role, Stateful, div, px, relative,
};
use tterm_core::events::sftp::external::{EditStatus, ExternalEdit};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey};
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::icons::{EXTERNAL_LINK, FILE_PEN, FOLDER_OPEN, UPLOAD, X};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::tokens::gpui::hsla;

use super::external_state::needs_attention;
use super::panel::{DrawerSnapshot, HEADER_HEIGHT, SftpDrawerView};

/// The button that opens the menu of files open in other programs.
pub const EXTERNAL_EDITS_TOGGLE_ID: &str = "sftp-external-edits-toggle";
/// The menu itself, above the drawer.
pub const EXTERNAL_EDITS_MENU_ID: &str = "sftp-external-edits-menu";
/// The layer behind the menu that closes it on a click outside it.
pub const EXTERNAL_EDITS_BACKDROP_ID: &str = "sftp-external-edits-backdrop";

const BADGE_SIZE: f32 = 14.0;
const MENU_WIDTH: f32 = 416.0;
const MENU_MAX_HEIGHT: f32 = 288.0;
const ROW_ACTION_SIZE: f32 = 20.0;

/// What one row of the menu can do with its copy.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RowAction {
    Upload,
    Reopen,
    Reveal,
    Stop,
}

impl RowAction {
    /// Every action a row offers, in the order the WebView lists them.
    const ALL: [RowAction; 4] = [
        RowAction::Upload,
        RowAction::Reopen,
        RowAction::Reveal,
        RowAction::Stop,
    ];

    /// The catalogue key of the action's label.
    fn label_key(self) -> TranslationKey {
        match self {
            RowAction::Upload => keys::sftp::EXTERNAL_EDIT_UPLOAD,
            RowAction::Reopen => keys::sftp::EXTERNAL_EDIT_REOPEN,
            RowAction::Reveal => keys::sftp::EXTERNAL_EDIT_REVEAL,
            RowAction::Stop => keys::sftp::EXTERNAL_EDIT_STOP,
        }
    }

    /// The icon the action draws.
    fn icon(self) -> &'static [u8] {
        match self {
            RowAction::Upload => UPLOAD,
            RowAction::Reopen => EXTERNAL_LINK,
            RowAction::Reveal => FOLDER_OPEN,
            RowAction::Stop => X,
        }
    }

    /// The selector of this action's button on one copy.
    fn id(self, edit_id: &str) -> String {
        let action = match self {
            RowAction::Upload => "upload",
            RowAction::Reopen => "reopen",
            RowAction::Reveal => "reveal",
            RowAction::Stop => "stop",
        };
        format!("sftp-external-edit-{edit_id}-{action}")
    }
}

impl SftpDrawerView {
    /// The header button that reports how many files are open elsewhere.
    ///
    /// It shows no button at all while the list is empty, as the WebView's
    /// menu renders nothing then.
    pub(super) fn external_edits_trigger(
        &self,
        snapshot: &DrawerSnapshot,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        if snapshot.external_edits.is_empty() {
            return None;
        }
        let colors = self.theme.colors;
        let label = self.text_with(
            cx,
            keys::sftp::EXTERNAL_EDIT_MENU,
            Some(snapshot.external_edits.len()),
            &[],
        );
        let attention = needs_attention(&snapshot.external_edits);
        let open = snapshot.external_menu_open;
        let (badge_tint, badge_text) = if attention {
            (hsla(colors.warning, 1.0), hsla(colors.background, 1.0))
        } else {
            (
                hsla(colors.muted_foreground, 0.3),
                hsla(colors.foreground, 1.0),
            )
        };
        let count = snapshot.external_edits.len().to_string();
        Some(
            div()
                .id(EXTERNAL_EDITS_TOGGLE_ID)
                .debug_selector(|| EXTERNAL_EDITS_TOGGLE_ID.to_string())
                .relative()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .size(px(24.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .role(Role::Button)
                .aria_label(label)
                .aria_selected(open)
                .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
                .when(open, |button| button.bg(hsla(colors.secondary, 1.0)))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_external_edits_menu(cx);
                }))
                .action_icon(FILE_PEN, hsla(colors.foreground, 1.0), 14.0)
                .child(
                    div()
                        .absolute()
                        .top(px(0.0))
                        .right(px(0.0))
                        .min_w(px(BADGE_SIZE))
                        .h(px(BADGE_SIZE))
                        .px(px(2.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(7.0))
                        .bg(badge_tint)
                        .text_size(px(9.0))
                        .line_height(px(11.0))
                        .font_weight(FontWeight(600.0))
                        .text_color(badge_text)
                        .child(count),
                ),
        )
    }

    /// The menu of files open in other programs, while it is open and no modal
    /// dialog covers it.
    pub(super) fn external_edits_menu(
        &self,
        snapshot: &DrawerSnapshot,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !snapshot.external_menu_open || snapshot.external_edits.is_empty() {
            return None;
        }
        if snapshot.dialog_open() {
            return None;
        }
        let colors = self.theme.colors;
        let mut rows = div()
            .id("sftp-external-edits-rows")
            .max_h(px(MENU_MAX_HEIGHT))
            .flex()
            .flex_col();
        for edit in &snapshot.external_edits {
            rows = rows.child(self.external_edit_row(edit, cx));
        }
        let rows =
            ScrollContainer::with_vertical_scrollbar("sftp-external-edits-rows-scroll", rows);
        let heading = self.text_with(
            cx,
            keys::sftp::EXTERNAL_EDIT_MENU,
            Some(snapshot.external_edits.len()),
            &[],
        );
        let card = div()
            .id(EXTERNAL_EDITS_MENU_ID)
            .debug_selector(|| EXTERNAL_EDITS_MENU_ID.to_string())
            .relative()
            .w(px(MENU_WIDTH))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .bg(hsla(colors.popover, 1.0))
            .text_color(hsla(colors.popover_foreground, 1.0))
            .p(px(4.0))
            .occlude()
            .child(
                div()
                    .px(px(8.0))
                    .py(px(4.0))
                    .text_size(px(11.0))
                    .line_height(px(14.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(heading),
            )
            .child(rows);
        // The backdrop covers the window so a click anywhere outside the menu
        // closes it, as a click on the document does in the WebView.
        Some(
            div()
                .absolute()
                .inset_0()
                .child(
                    div()
                        .id(EXTERNAL_EDITS_BACKDROP_ID)
                        .debug_selector(|| EXTERNAL_EDITS_BACKDROP_ID.to_string())
                        .absolute()
                        .inset_0()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.close_external_edits_menu(cx);
                            }),
                        ),
                )
                .child(
                    // The card sits under the header's button, right-aligned
                    // to the window's edge, and is never clipped by the drawer.
                    div()
                        .absolute()
                        .top(relative(0.05))
                        .left_0()
                        .right_0()
                        .pt(px(HEADER_HEIGHT + 2.0))
                        .pr(px(16.0))
                        .flex()
                        .justify_end()
                        .child(card),
                )
                .into_any_element(),
        )
    }

    /// One copy, its state and the four actions a row offers.
    fn external_edit_row(&self, edit: &ExternalEdit, cx: &mut Context<Self>) -> Div {
        let colors = self.theme.colors;
        let status = self.external_edit_status(edit, cx);
        let (status_tint, name_tint) = match edit.status {
            EditStatus::Failed => (hsla(colors.destructive, 1.0), hsla(colors.foreground, 1.0)),
            EditStatus::Modified => (hsla(colors.warning, 1.0), hsla(colors.foreground, 1.0)),
            EditStatus::Uploading | EditStatus::Synced => {
                let muted = hsla(colors.muted_foreground, 1.0);
                (muted, hsla(colors.foreground, 1.0))
            }
        };
        let mut actions = div().flex_none().flex().items_center().gap(px(1.0));
        for action in RowAction::ALL {
            actions = actions.child(self.external_edit_action(edit, action, cx));
        }
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(4.0))
            .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.0))
                            .line_height(px(16.0))
                            .font_weight(FontWeight(500.0))
                            .text_color(name_tint)
                            .child(edit.file_name.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(11.0))
                            .line_height(px(14.0))
                            .text_color(status_tint)
                            .child(status),
                    ),
            )
            .child(actions)
    }

    /// The sentence one copy's state reads as.
    fn external_edit_status(&self, edit: &ExternalEdit, cx: &App) -> String {
        match (&edit.status, &edit.error) {
            (EditStatus::Failed, Some(error)) => self.text_with(
                cx,
                keys::sftp::EXTERNAL_EDIT_STATUS_FAILED_WITH,
                None,
                &[("error", ArgumentValue::Text(error))],
            ),
            (EditStatus::Failed, None) => self.text(cx, keys::sftp::EXTERNAL_EDIT_STATUS_FAILED),
            (EditStatus::Modified, _) => self.text(cx, keys::sftp::EXTERNAL_EDIT_STATUS_MODIFIED),
            (EditStatus::Uploading, _) => self.text(cx, keys::sftp::EXTERNAL_EDIT_STATUS_UPLOADING),
            (EditStatus::Synced, _) => self.text(cx, keys::sftp::EXTERNAL_EDIT_STATUS_SYNCED),
        }
    }

    /// One action button of a row.
    fn external_edit_action(
        &self,
        edit: &ExternalEdit,
        action: RowAction,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let label = self.text(cx, action.label_key());
        let id = action.id(&edit.id);
        let edit_id = edit.id.clone();
        let enabled = !(action == RowAction::Upload && edit.status == EditStatus::Uploading);
        let selector = id.clone();
        let button = div()
            .id(id)
            .debug_selector(move || selector.clone())
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(px(ROW_ACTION_SIZE))
            .rounded(px(4.0))
            .role(Role::Button)
            .aria_label(label)
            .opacity(if enabled { 1.0 } else { 0.4 })
            .action_icon_if(
                enabled,
                action.icon(),
                hsla(self.theme.colors.muted_foreground, 1.0),
                13.0,
            );
        if !enabled {
            return button;
        }
        button
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.run_external_edit_action(&edit_id, action, cx);
            }))
    }

    /// Opens or closes the menu of files open in other programs.
    pub(super) fn toggle_external_edits_menu(&mut self, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        self.controller.toggle_external_edits_menu(&tab_id);
        let open = self
            .controller
            .with_state(&tab_id, |state| state.external.menu_open)
            .unwrap_or(false);
        if open {
            // The list the header shows belongs to the backend, whose watcher
            // may have reported while the menu was closed.
            self.controller.refresh_external_edits(&tab_id);
        }
        cx.notify();
    }

    /// Closes the menu without touching the files it lists.
    pub(super) fn close_external_edits_menu(&mut self, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        self.controller.close_external_edits_menu(&tab_id);
        cx.notify();
    }

    /// Runs the action of one row.
    fn run_external_edit_action(
        &mut self,
        edit_id: &str,
        action: RowAction,
        cx: &mut Context<Self>,
    ) {
        let Some((tab_id, connection)) = self.active_target() else {
            return;
        };
        match action {
            RowAction::Upload => {
                self.controller.upload_external_edit(
                    &tab_id,
                    connection,
                    edit_id.to_owned(),
                    false,
                );
            }
            RowAction::Reopen => {
                self.controller
                    .reopen_external_edit(&tab_id, connection, edit_id);
            }
            RowAction::Reveal => {
                self.controller.reveal_external_edit(&tab_id, edit_id);
            }
            RowAction::Stop => {
                self.controller.request_stop_external_edit(&tab_id, edit_id);
            }
        }
        cx.notify();
    }
}
