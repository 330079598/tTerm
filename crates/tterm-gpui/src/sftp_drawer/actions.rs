//! The actions the drawer performs on the active tab's directory.
//!
//! Every action reads the active tab, asks the controller to start a request
//! or change the arrangement, and repaints. None of them waits for a response;
//! the wake task in [`super::panel`] repaints when one arrives.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{Context, KeyDownEvent, ScrollStrategy, Window};
use tterm_core::events::sftp::SftpEvent;
use tterm_core::i18n::keys;
use tterm_core::keymap::actions::KeymapActionId;
use tterm_core::sftp::view::sort::SftpSortColumn;

use super::panel::SftpDrawerView;
use super::state::SftpStatusNotice;
use super::transfer_actions::clipboard_upload_paths;

impl SftpDrawerView {
    /// Runs one SFTP keymap action. The window decides which ones the drawer
    /// may take, because several are chords a terminal also uses.
    pub fn handle_action(
        &mut self,
        action: KeymapActionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match action {
            KeymapActionId::SftpToggle => {
                self.toggle_active(window, cx);
                true
            }
            KeymapActionId::SftpFocusPath => self.begin_path_edit(window, cx),
            KeymapActionId::SftpBack => self.go_back(cx),
            KeymapActionId::SftpForward => self.go_forward(cx),
            KeymapActionId::SftpUp => self.go_up(cx),
            KeymapActionId::SftpSelectAll => {
                self.select_all_rows(cx);
                true
            }
            KeymapActionId::SftpPasteUpload => self.paste_upload(cx),
            _ => false,
        }
    }

    /// Opens or closes the active tab's drawer with the connection it keeps.
    pub fn toggle_active(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((tab_id, connection)) = self.active_target() else {
            return false;
        };
        self.toggle(tab_id, connection, window, cx)
    }

    /// Shows the path field, filled with the directory on screen.
    pub fn begin_path_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return false;
        };
        let current = self
            .snapshot()
            .filter(|snapshot| snapshot.open && !snapshot.loading)
            .map(|snapshot| snapshot.current_path);
        let Some(current) = current else {
            return false;
        };
        self.controller.set_path_editing(&tab_id, true);
        let placeholder = self.text(cx, keys::sftp::PATH_PLACEHOLDER);
        let input = cx.new(|cx| InputState::new(window, cx));
        input.update(cx, |input, cx| {
            input.set_value(current, window, cx);
            input.set_placeholder(placeholder, window, cx);
            // The bar opens on the current directory, so typing replaces it
            // instead of appending to it, as the WebView's editor does.
            input.select_all(window, cx);
        });
        let subscription = cx.subscribe_in(&input, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.submit_path(window, cx);
            }
        });
        self.path_input = Some(input.clone());
        self.path_subscription = Some(subscription);
        input.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
        true
    }

    /// Leaves the path field without navigating and returns the keyboard to
    /// the table, which the field was covering.
    pub fn cancel_path_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab_id) = self.active_tab_id.clone() {
            self.controller.set_path_editing(&tab_id, false);
        }
        self.discard_path_input();
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Opens the directory the path field holds.
    pub(super) fn submit_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.path_input.clone() else {
            return;
        };
        let path = input.read(cx).value().trim().to_string();
        if let Some(tab_id) = self.active_tab_id.clone() {
            self.controller.set_path_editing(&tab_id, false);
        }
        self.discard_path_input();
        if !path.is_empty() {
            self.navigate_to(path, cx);
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Opens one directory in the active drawer. The highlighted row belonged
    /// to the folder being left, so it is cleared before the request starts.
    pub(super) fn navigate_to(&mut self, path: String, cx: &mut Context<Self>) -> bool {
        let Some((tab_id, connection)) = self.active_target() else {
            return false;
        };
        self.controller.select(&tab_id, None);
        self.controller.navigate(&tab_id, connection, Some(path));
        cx.notify();
        true
    }

    pub(super) fn go_back(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((tab_id, connection)) = self.active_target() else {
            return false;
        };
        self.controller.select(&tab_id, None);
        if !self.controller.go_back(&tab_id, connection) {
            return false;
        }
        cx.notify();
        true
    }

    pub(super) fn go_forward(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((tab_id, connection)) = self.active_target() else {
            return false;
        };
        self.controller.select(&tab_id, None);
        if !self.controller.go_forward(&tab_id, connection) {
            return false;
        }
        cx.notify();
        true
    }

    pub(super) fn go_up(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((tab_id, connection)) = self.active_target() else {
            return false;
        };
        self.controller.select(&tab_id, None);
        if !self.controller.go_up(&tab_id, connection) {
            return false;
        }
        cx.notify();
        true
    }

    /// Routes one SFTP event to the drawer of the tab it names.
    ///
    /// A finished deletion lists the directory again, whether it succeeded or
    /// left rows behind, and so does a finished upload batch. Only the tab on
    /// screen refreshes here, because the drawer keeps no connection for a
    /// tab it is not showing.
    pub fn handle_sftp_event(&mut self, event: &SftpEvent, cx: &mut Context<Self>) -> bool {
        let effect = self.controller.handle_sftp_event(event);
        if effect.needs_refresh
            && let Some(tab_id) = event_tab_id(event)
            && self.active_tab_id.as_deref() == Some(tab_id)
            && let Some(connection) = self.active_connection.clone()
        {
            self.controller.refresh(tab_id, connection);
        }
        if effect.handled || effect.needs_refresh {
            cx.notify();
        }
        effect.handled
    }

    /// Fetches the current directory again. A drawer that failed its first
    /// request has no history yet, so its retry asks for the start directory
    /// the same way the first open did.
    pub(super) fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some((tab_id, connection)) = self.active_target() else {
            return;
        };
        let retry_start = self
            .controller
            .with_state(&tab_id, |state| state.history.index < 0)
            .unwrap_or(false);
        let started = if retry_start {
            self.controller.navigate(&tab_id, connection, None);
            true
        } else {
            self.controller.refresh(&tab_id, connection)
        };
        if started {
            cx.notify();
        }
    }

    pub(super) fn toggle_sort(&mut self, column: SftpSortColumn, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        self.controller.toggle_sort(&tab_id, column);
        cx.notify();
    }

    pub(super) fn toggle_show_hidden(&mut self, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        self.controller.toggle_show_hidden(&tab_id);
        cx.notify();
    }

    /// Switches the drawer between working as the user and as root.
    ///
    /// Either way the folder on screen is listed again, so the table shows
    /// what the new identity sees; a refusal turns sudo back off.
    pub(super) fn toggle_sudo_mode(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((tab_id, connection)) = self.active_target() else {
            return false;
        };
        let started = self.controller.toggle_sudo_mode(&tab_id, connection);
        cx.notify();
        started
    }

    /// Switches the drawer to root and reopens the folder that was refused.
    pub(super) fn open_as_root(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((tab_id, connection)) = self.active_target() else {
            return false;
        };
        let started = self.controller.open_as_root(&tab_id, connection);
        cx.notify();
        started
    }

    /// Starts or stops following the directory the terminal's shell reports.
    pub(super) fn toggle_follow_terminal(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((tab_id, connection)) = self.active_target() else {
            return false;
        };
        self.controller
            .toggle_follow_terminal(&tab_id, connection, self.terminal_cwd.clone());
        cx.notify();
        true
    }

    /// Writes `cd <path>` into the terminal's shell and closes the drawer.
    ///
    /// The hook owns the session and refuses while a command holds it; the
    /// drawer closes itself once the line is written, so the keyboard returns
    /// to the terminal that is about to change directory. A refusal stays
    /// in the drawer as its newest notice.
    pub(super) fn cd_in_terminal(
        &mut self,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(hook) = self.cd_hook.clone() else {
            return false;
        };
        if let Err(error) = hook(&path, window, cx) {
            if let Some(tab_id) = self.active_tab_id.clone() {
                self.controller
                    .set_status_notice(&tab_id, Some(SftpStatusNotice::error(error)));
            }
            cx.notify();
            return false;
        }
        self.close(window, cx);
        true
    }

    pub(super) fn select(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        self.controller.select_row(&tab_id, &path);
        cx.notify();
    }

    /// Moves the focus to `path` without changing what is selected, as the
    /// press of a pointer sweep does before its click decides the selection.
    pub(super) fn activate_row(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        self.controller.activate_row(&tab_id, &path);
        cx.notify();
    }

    /// Adds or removes one row, as a Cmd- or Ctrl-click does.
    pub(super) fn toggle_row_selection(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        self.controller.toggle_row(&tab_id, &path);
        cx.notify();
    }

    /// Toggles the focused row, as Enter and Space do in selection mode.
    pub(super) fn toggle_active_row(&mut self, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        let path = self
            .controller
            .with_state(&tab_id, |state| state.selection.active_path.clone())
            .flatten();
        if let Some(path) = path {
            self.toggle_row_selection(path, cx);
        }
    }

    /// Selects the range from the anchor to one row, as a Shift-click does.
    pub(super) fn select_range_to_row(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        self.controller.select_range(&tab_id, &path);
        cx.notify();
    }

    /// Selects the range from an explicit anchor, as a pointer sweep does.
    pub(super) fn select_range_from_anchor(
        &mut self,
        anchor: String,
        path: String,
        cx: &mut Context<Self>,
    ) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        self.controller.select_range_from(&tab_id, &anchor, &path);
        cx.notify();
    }

    /// Selects every visible row, entering selection mode.
    pub(super) fn select_all_rows(&mut self, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        self.controller.select_all(&tab_id);
        cx.notify();
    }

    /// Enters selection mode, where a plain row click toggles.
    pub(super) fn enter_selection_mode(&mut self, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        self.controller.enter_selection_mode(&tab_id);
        cx.notify();
    }

    /// Leaves selection mode, dropping what it had selected and reporting
    /// whether it was on. Escape keeps focus in the drawer after this.
    pub(crate) fn exit_selection_mode(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return false;
        };
        let was_on = self
            .controller
            .with_state(&tab_id, |state| state.selection_mode)
            .unwrap_or(false);
        if !was_on {
            return false;
        }
        self.controller.exit_selection_mode(&tab_id);
        cx.notify();
        true
    }

    /// Enters selection mode, or leaves it when it is already on.
    pub(super) fn toggle_selection_mode(&mut self, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        self.controller.toggle_selection_mode(&tab_id);
        cx.notify();
    }

    /// Clears the selection after a click that missed every row, and takes
    /// the keyboard so the next chord reaches the drawer.
    pub(super) fn clear_selection_from_blank(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus.focus(window, cx);
        self.clear_blank_press_selection(cx);
    }

    /// Leaves selection mode and drops what it held, without moving the
    /// keyboard; a blank press clears the selection on release this way.
    pub(super) fn clear_blank_press_selection(&mut self, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        let changed = self
            .controller
            .with_state(&tab_id, |state| {
                state.selection_mode || !state.selection.is_empty()
            })
            .unwrap_or(false);
        if changed {
            self.controller.exit_selection_mode(&tab_id);
            cx.notify();
        }
    }

    /// Uploads the local paths the clipboard holds, if it holds any.
    ///
    /// A clipboard with text that names no absolute path is a no-op, so
    /// pasting prose never starts a transfer.
    pub(super) fn paste_upload(&mut self, cx: &mut Context<Self>) -> bool {
        let paths = clipboard_upload_paths(cx);
        if paths.is_empty() {
            return false;
        }
        self.start_upload_paths(paths, cx)
    }

    /// Asks the service to stop one running transfer.
    pub(super) fn cancel_transfer(&mut self, transfer_id: String, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        if self.controller.cancel_transfer(&tab_id, &transfer_id) {
            cx.notify();
        }
    }

    /// Drops every finished transfer from the progress bar.
    pub(super) fn clear_finished_transfers(&mut self, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        self.controller.clear_finished_transfers(&tab_id);
        cx.notify();
    }

    /// Closes the status notice above the transfer bar.
    pub(super) fn dismiss_status_notice(&mut self, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        self.controller.set_status_notice(&tab_id, None);
        cx.notify();
    }

    /// Clears the selection without deleting anything.
    pub(super) fn clear_selection_rows(&mut self, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        self.controller.clear_selection(&tab_id);
        cx.notify();
    }

    /// Opens the focused row: a folder becomes the drawer's directory and a
    /// file opens in the built-in editor, exactly as a double click does.
    pub(super) fn open_active_entry(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return false;
        };
        let entry = self
            .controller
            .with_state(&tab_id, |state| state.selected_entry().cloned())
            .flatten();
        let Some(entry) = entry else {
            return false;
        };
        if entry.is_dir {
            self.navigate_to(entry.path, cx)
        } else {
            // The editor reads the one entry the drawer targets, which is the
            // focused row while no context menu names another.
            self.open_remote_file_edit(window, cx);
            true
        }
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        let selected = self.controller.move_selection_to(&tab_id, delta);
        if let Some(index) = selected {
            self.list_scroll
                .scroll_to_item(index, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    /// Handles the keys the table owns: rows, folders, entry actions and
    /// leaving the drawer. A modal dialog takes Escape and Enter first, and
    /// while it is open the table behind it does not move.
    pub(super) fn list_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keys = &event.keystroke;
        // A search field holding the keyboard owns its own keys: its Escape
        // closes the box and its arrows move the caret, not the table.
        if self.is_editing_search(window, cx) {
            return;
        }
        let Some(snapshot) = self.snapshot() else {
            return;
        };
        if snapshot.dialog_open() {
            let handled = match keys.key.as_str() {
                "escape" => {
                    self.cancel_dialog(window, cx);
                    true
                }
                "enter" => {
                    self.submit_dialog(window, cx);
                    true
                }
                _ => false,
            };
            if handled {
                window.prevent_default();
                cx.stop_propagation();
            }
            return;
        }
        let command = keys.modifiers.platform || keys.modifiers.control;
        if command && keys.key == "a" && !snapshot.path_editing {
            self.select_all_rows(cx);
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if command || keys.modifiers.alt {
            return;
        }
        let handled = match keys.key.as_str() {
            "escape" if snapshot.path_editing => {
                self.cancel_path_edit(window, cx);
                true
            }
            "up" if !snapshot.path_editing => {
                self.move_selection(-1, cx);
                true
            }
            "down" if !snapshot.path_editing => {
                self.move_selection(1, cx);
                true
            }
            "enter" if !snapshot.path_editing => {
                if snapshot.selection_mode {
                    self.toggle_active_row(cx);
                    true
                } else {
                    self.open_active_entry(window, cx)
                }
            }
            "space" if !snapshot.path_editing && snapshot.selection_mode => {
                self.toggle_active_row(cx);
                true
            }
            "backspace" if !snapshot.path_editing => self.go_up(cx),
            "f2" if !snapshot.path_editing => {
                self.open_rename_dialog(window, cx);
                true
            }
            "delete" if !snapshot.path_editing => {
                self.open_delete_dialog(window, cx);
                true
            }
            _ => false,
        };
        if handled {
            window.prevent_default();
            cx.stop_propagation();
        }
    }
}

/// The tab an event names, for the events the drawer follows.
fn event_tab_id(event: &SftpEvent) -> Option<&str> {
    match event {
        SftpEvent::UploadBatchStart { tab_id, .. }
        | SftpEvent::UploadBatchComplete { tab_id, .. }
        | SftpEvent::UploadItemStart { tab_id, .. }
        | SftpEvent::UploadItemComplete { tab_id, .. }
        | SftpEvent::UploadProgress { tab_id, .. }
        | SftpEvent::DownloadProgress { tab_id, .. }
        | SftpEvent::DownloadItemStart { tab_id, .. }
        | SftpEvent::DownloadItemComplete { tab_id, .. }
        | SftpEvent::DownloadBatchComplete { tab_id, .. }
        | SftpEvent::DeleteBatchStart { tab_id, .. }
        | SftpEvent::DeleteProgress { tab_id, .. }
        | SftpEvent::DeleteBatchComplete { tab_id, .. } => Some(tab_id),
        SftpEvent::ExternalEditChanged(_) => None,
    }
}
