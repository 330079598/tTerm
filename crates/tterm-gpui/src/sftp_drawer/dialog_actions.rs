//! The drawer's dialog actions: opening, submitting and cancelling them.
//!
//! Each action reads the active tab, asks the controller to open or resolve
//! the dialog, and keeps the dialog's text field in step with the state the
//! controller holds. None of them waits for a response: the controller applies
//! the answer on the runtime and the drawer's wake task repaints.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{Context, Entity, KeyDownEvent, Window};
use tterm_core::sftp::entry::SftpDirectoryEntry;
use tterm_core::sftp::internal::api::delete::DeleteOptions;

use super::dialog_state::SftpDialogState;
use super::dialogs::{self, DialogInputKind};
use super::panel::SftpDrawerView;

impl SftpDrawerView {
    /// The entries the open context menu or the focused row acts on.
    fn target_entries(&self) -> Vec<SftpDirectoryEntry> {
        self.active_tab_id
            .as_deref()
            .and_then(|tab_id| {
                self.controller
                    .with_state(tab_id, |state| state.target_entries())
            })
            .unwrap_or_default()
    }

    /// Opens the new-folder prompt.
    pub(super) fn open_create_folder_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        self.controller
            .open_dialog(&tab_id, SftpDialogState::create_folder());
        self.sync_dialog_input(window, cx);
    }

    /// Opens the rename prompt when exactly one entry is the target.
    pub(super) fn open_rename_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        let targets = self.target_entries();
        let [entry] = targets.as_slice() else {
            return;
        };
        self.controller
            .open_dialog(&tab_id, SftpDialogState::rename(entry.clone()));
        self.sync_dialog_input(window, cx);
    }

    /// Opens the delete confirmation.
    ///
    /// The tree is not scanned here: the pre-scan runs when the user
    /// confirms, so asking to delete never walks a large folder by itself.
    pub(super) fn open_delete_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        if self
            .controller
            .with_state(&tab_id, |state| state.is_deleting)
            .unwrap_or(true)
        {
            return;
        }
        let targets = self
            .controller
            .with_state(&tab_id, |state| {
                if state.context_menu.is_none() && !state.selection.is_empty() {
                    state.selection_entries()
                } else {
                    state.target_entries()
                }
            })
            .unwrap_or_default();
        if targets.is_empty() {
            return;
        }
        self.controller.open_delete_dialog(&tab_id, targets);
        self.sync_dialog_input(window, cx);
    }

    /// Opens the permission editor for every target entry.
    pub(super) fn open_permissions_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        let targets = self.target_entries();
        if targets.is_empty() {
            return;
        }
        self.controller
            .open_dialog(&tab_id, SftpDialogState::permissions(targets));
        self.sync_dialog_input(window, cx);
    }

    /// Keeps the controller's dialog in step with its text field.
    ///
    /// The octal field is rewritten from the filtered value, so a letter a
    /// paste brought in never reaches the mode the Apply button sends.
    pub(super) fn dialog_input_event(
        &mut self,
        field: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(event, InputEvent::Change) {
            return;
        }
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        let Some(kind) = self.dialog_input.as_ref().map(|held| held.kind.clone()) else {
            return;
        };
        let value = field.read(cx).value().to_string();
        match kind {
            DialogInputKind::FolderName => self
                .controller
                .update_dialog(&tab_id, |dialog| dialog.set_folder_name(&value)),
            DialogInputKind::Rename { .. } => self
                .controller
                .update_dialog(&tab_id, |dialog| dialog.set_rename_name(&value)),
            DialogInputKind::Command => self
                .controller
                .update_dialog(&tab_id, |dialog| dialog.set_command(&value)),
            DialogInputKind::Octal => {
                self.controller
                    .update_dialog(&tab_id, |dialog| dialog.set_octal(&value));
                let filtered = self
                    .controller
                    .with_state(&tab_id, |state| state.dialog.octal().to_owned())
                    .unwrap_or_default();
                if filtered != value {
                    field.update(cx, |field, cx| field.set_value(filtered, window, cx));
                }
            }
        }
        cx.notify();
    }

    /// Escape cancels the dialog and Enter confirms it.
    pub(super) fn dialog_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = dialogs::current_dialog(self) else {
            return;
        };
        let busy = dialog.is_busy();
        match event.keystroke.key.as_str() {
            "escape" => {
                if !busy {
                    self.cancel_dialog(window, cx);
                }
            }
            "enter" => {
                if !busy {
                    self.submit_dialog(window, cx);
                }
            }
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    /// Confirms the dialog on screen.
    pub(super) fn submit_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((tab_id, connection)) = self.active_target() else {
            return;
        };
        let Some(dialog) = dialogs::current_dialog(self) else {
            return;
        };
        if dialog.is_busy() {
            return;
        }
        let entered = self
            .dialog_input
            .as_ref()
            .map(|held| held.input.read(cx).value().to_string())
            .unwrap_or_default();
        let mode = dialog.parsed_mode();
        match dialog {
            SftpDialogState::CreateFolder { .. } => {
                self.controller
                    .create_directory(&tab_id, connection, &entered);
            }
            SftpDialogState::Rename { entry, .. } => {
                self.controller
                    .rename_entry(&tab_id, connection, entry, &entered);
            }
            SftpDialogState::Delete { .. } => {
                self.controller.confirm_delete(&tab_id, connection);
            }
            SftpDialogState::CommandDelete { entries, .. } => {
                let command = entered.trim();
                if command.is_empty() {
                    return;
                }
                self.controller.start_delete_batch(
                    &tab_id,
                    connection,
                    entries,
                    DeleteOptions {
                        command: Some(command.to_owned()),
                        use_command_delete: true,
                    },
                );
            }
            SftpDialogState::Permissions { entries, .. } => {
                if let Some(mode) = mode {
                    self.controller
                        .apply_permissions(&tab_id, connection, entries, mode);
                }
            }
            SftpDialogState::Conflict { policy, .. } => {
                self.controller
                    .confirm_conflict_and_transfer(&tab_id, connection, Some(policy));
            }
            SftpDialogState::None => return,
        }
        self.sync_dialog_input(window, cx);
    }

    /// Starts the command-delete confirmation with either method.
    pub(super) fn confirm_command_delete(
        &mut self,
        use_command: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((tab_id, connection)) = self.active_target() else {
            return;
        };
        let Some(SftpDialogState::CommandDelete { entries, .. }) = dialogs::current_dialog(self)
        else {
            return;
        };
        let command = self
            .dialog_input
            .as_ref()
            .map(|held| held.input.read(cx).value().trim().to_owned())
            .unwrap_or_default();
        if use_command && command.is_empty() {
            return;
        }
        self.controller.start_delete_batch(
            &tab_id,
            connection,
            entries,
            DeleteOptions {
                command: use_command.then_some(command),
                use_command_delete: use_command,
            },
        );
        self.sync_dialog_input(window, cx);
    }

    /// Closes the dialog without running its request.
    ///
    /// A cancelled delete confirmation was never scanned, and a cancelled
    /// conflict prompt drops the transfer it held back.
    pub(super) fn cancel_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        if matches!(
            dialogs::current_dialog(self),
            Some(SftpDialogState::Conflict { .. })
        ) {
            let Some((tab_id, connection)) = self.active_target() else {
                return;
            };
            self.controller
                .confirm_conflict_and_transfer(&tab_id, connection, None);
        } else {
            self.controller.close_dialog(&tab_id);
        }
        self.sync_dialog_input(window, cx);
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Highlights `policy` in the conflict prompt without remembering it yet.
    pub(super) fn choose_conflict_policy(
        &mut self,
        policy: tterm_core::sftp::conflict::ConflictPolicy,
        cx: &mut Context<Self>,
    ) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        self.controller
            .update_dialog(&tab_id, |dialog| dialog.set_conflict_policy(policy));
        cx.notify();
    }

    /// Sets or clears one rwx bit of the permission editor.
    pub(super) fn toggle_permission_bit(
        &mut self,
        bit: u32,
        checked: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        self.controller
            .update_dialog(&tab_id, |dialog| dialog.toggle_bit(bit, checked));
        let octal = self
            .controller
            .with_state(&tab_id, |state| state.dialog.octal().to_owned())
            .unwrap_or_default();
        if let Some(held) = &self.dialog_input {
            held.input.update(cx, |field, cx| {
                field.set_value(octal, window, cx);
                field.focus(window, cx);
            });
        }
        cx.notify();
    }

    /// Rebuilds the dialog's field from the controller's dialog.
    fn sync_dialog_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(snapshot) = self.snapshot() {
            dialogs::sync_input(self, &snapshot, window, cx);
        }
        cx.notify();
    }
}
