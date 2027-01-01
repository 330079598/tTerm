//! The drawer's dialog actions: opening, submitting and cancelling them.
//!
//! Each action reads the active tab, asks the controller to open or resolve
//! the dialog, and keeps the dialog's field in step with the state the
//! controller holds. None of them waits for a response: the controller applies
//! the answer on the runtime and the drawer's wake task repaints.

use gpui_kit::component::input::{EditorState, InputEvent, InputState, TextareaState};
use gpui_kit::{App, Context, Entity, KeyDownEvent, PathPromptOptions, Window};
use tterm_core::i18n::keys;
use tterm_core::sftp::entry::SftpDirectoryEntry;
use tterm_core::sftp::internal::api::archive::ArchiveFormat;
use tterm_core::sftp::internal::api::delete::DeleteOptions;
use tterm_core::sftp::internal::api::external::OpenIn;

use super::dialog_state::SftpDialogState;
use super::dialogs::{self, DialogField, DialogInput, DialogInputKind};
use super::external_state::ExternalEditConfirmKind;
use super::panel::{OpenRemoteFileRequest, SftpDrawerView};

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

    /// The entries the drawer's bulk dialogs act on.
    ///
    /// The whole selection answers while no row menu is open; otherwise the
    /// menu's row, or the focused row, is the target.
    fn bulk_targets(&self) -> Vec<SftpDirectoryEntry> {
        let Some(tab_id) = self.active_tab_id.as_deref() else {
            return Vec::new();
        };
        self.controller
            .with_state(tab_id, |state| {
                if state.context_menu.is_none() && !state.selection.is_empty() {
                    state.selection_entries()
                } else {
                    state.target_entries()
                }
            })
            .unwrap_or_default()
    }

    /// The one entry the drawer's single-entry dialogs act on.
    fn single_target(&self) -> Option<SftpDirectoryEntry> {
        match self.target_entries().as_slice() {
            [entry] => Some(entry.clone()),
            _ => None,
        }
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
        let targets = self.bulk_targets();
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

    /// Opens the compress prompt for the entries the drawer acts on.
    pub fn open_compress_dialog_for_targets(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        let targets = self.bulk_targets();
        if targets.is_empty() {
            return;
        }
        self.controller.open_compress_dialog(&tab_id, targets);
        self.sync_dialog_input(window, cx);
    }

    /// Opens the extract prompt for the one target entry, when its name names
    /// an archive this window can unpack.
    pub fn open_extract_dialog_for_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        let Some(entry) = self.single_target() else {
            return;
        };
        self.controller.open_extract_dialog(&tab_id, entry);
        self.sync_dialog_input(window, cx);
    }

    /// Switches the compress prompt to `format`, renaming the archive when its
    /// name still carries the previous format's suffix.
    pub fn set_archive_format(
        &mut self,
        format: ArchiveFormat,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        self.controller
            .update_dialog(&tab_id, |dialog| dialog.set_archive_format(format));
        self.sync_dialog_input(window, cx);
    }

    /// Sets or clears the extract prompt's replace-existing-files rule.
    pub fn set_extract_overwrite(&mut self, overwrite: bool, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        self.controller
            .update_dialog(&tab_id, |dialog| dialog.set_extract_overwrite(overwrite));
        cx.notify();
    }

    /// Starts packing the compress prompt's entries into its archive.
    pub fn submit_compress(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((tab_id, connection)) = self.active_target() else {
            return;
        };
        self.controller.submit_compress(&tab_id, connection);
        self.sync_dialog_input(window, cx);
    }

    /// Starts unpacking the extract prompt's archive into its destination.
    pub fn submit_extract(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((tab_id, connection)) = self.active_target() else {
            return;
        };
        self.controller.submit_extract(&tab_id, connection);
        self.sync_dialog_input(window, cx);
    }

    /// Opens the one target entry in the program this computer uses for its
    /// kind, asking first when the file is large enough to be slow.
    pub fn open_external_for_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((tab_id, connection)) = self.active_target() else {
            return;
        };
        let Some(entry) = self.single_target() else {
            return;
        };
        self.controller
            .open_external(&tab_id, connection, entry, OpenIn::Default, false);
        self.sync_dialog_input(window, cx);
    }

    /// Opens the list of programs that could open the one target entry.
    pub fn open_with_for_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        let Some(entry) = self.single_target() else {
            return;
        };
        self.controller.open_with_dialog(&tab_id, entry);
        self.sync_dialog_input(window, cx);
    }

    /// Opens the file the list names in `program`, and closes the list.
    ///
    /// Remembering the program as the external editor belongs to the settings
    /// page, which owns the configuration; the list only carries the choice.
    pub fn pick_open_with_app(
        &mut self,
        program: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((tab_id, connection)) = self.active_target() else {
            return;
        };
        let Some(entry) = dialogs::current_dialog(self).and_then(|dialog| match dialog {
            SftpDialogState::OpenWith(list) => Some(list.entry),
            _ => None,
        }) else {
            return;
        };
        self.controller.close_dialog(&tab_id);
        self.controller.open_external(
            &tab_id,
            connection,
            entry,
            OpenIn::Program { program },
            false,
        );
        self.sync_dialog_input(window, cx);
    }

    /// Asks the native file picker for a program to open the file in.
    pub fn pick_other_open_with_app(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = self.text(cx, keys::sftp::OPEN_WITH_CHOOSE_PROGRAM);
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let chosen = paths
                .await
                .ok()
                .and_then(|result| result.ok())
                .flatten()
                .and_then(|mut paths| (!paths.is_empty()).then(|| paths.remove(0)));
            let Some(program) = chosen else {
                return;
            };
            let program = program.to_string_lossy().to_string();
            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| {
                    this.pick_open_with_app(program, window, cx);
                });
            });
        })
        .detach();
    }

    /// Sets or clears the Open With list's editor choice.
    pub fn toggle_open_with_as_editor(&mut self, use_as_editor: bool, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        self.controller.update_dialog(&tab_id, |dialog| {
            dialog.set_open_with_use_as_editor(use_as_editor);
        });
        cx.notify();
    }

    /// Answers the external-edit question: the action it guards starts and the
    /// question closes.
    pub fn confirm_external_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((tab_id, connection)) = self.active_target() else {
            return;
        };
        let Some(kind) = dialogs::current_dialog(self).and_then(|dialog| match dialog {
            SftpDialogState::ExternalEditConfirm { kind, .. } => Some(kind),
            _ => None,
        }) else {
            return;
        };
        self.controller.close_dialog(&tab_id);
        match kind {
            ExternalEditConfirmKind::LargeFile { entry, open_in } => {
                self.controller
                    .open_external(&tab_id, connection, entry, open_in, true);
            }
            ExternalEditConfirmKind::UploadModified { edit } => {
                self.controller
                    .upload_external_edit(&tab_id, connection, edit.id, false);
            }
            ExternalEditConfirmKind::RemoteChanged { edit } => {
                self.controller
                    .upload_external_edit(&tab_id, connection, edit.id, true);
            }
            ExternalEditConfirmKind::StopUnsaved { edit } => {
                self.controller.stop_external_edit(&tab_id, &edit.id);
            }
        }
        self.sync_dialog_input(window, cx);
    }

    /// Opens the one target entry in the built-in editor.
    ///
    /// The workspace opens or focuses the tab that owns the file and drops any
    /// editor its drawer still showed, so the tab is what the user sees. A
    /// drawer without a window behind it, such as a preview, keeps the file in
    /// its own dialog instead.
    pub fn open_remote_file_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((tab_id, connection)) = self.active_target() else {
            return;
        };
        let Some(entry) = self.single_target() else {
            return;
        };
        let connection = self.controller.connection_for(&tab_id, &connection);
        let request = OpenRemoteFileRequest {
            source_tab_id: tab_id.clone(),
            connection: connection.clone(),
            entry: entry.clone(),
        };
        if self.request_remote_editor(request, window, cx) {
            // The tab keeps the file now, so a dialog left open here would
            // paint over it the next time this drawer is in sight.
            self.controller.force_close_remote_file_edit(&tab_id);
            self.sync_dialog_input(window, cx);
            return;
        }
        self.controller
            .open_remote_file_edit(&tab_id, connection, entry);
        self.sync_dialog_input(window, cx);
    }

    /// Writes the built-in editor's text over its remote file.
    pub fn save_remote_file_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((tab_id, connection)) = self.active_target() else {
            return;
        };
        self.controller.save_remote_file_edit(&tab_id, connection);
        self.sync_dialog_input(window, cx);
    }

    /// Reads the built-in editor's file again.
    pub fn reload_remote_file_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((tab_id, connection)) = self.active_target() else {
            return;
        };
        self.controller.reload_remote_file_edit(&tab_id, connection);
        self.sync_dialog_input(window, cx);
    }

    /// Asks to close the built-in editor.
    ///
    /// Changes the server does not have keep it open and raise the question
    /// below the code instead of being dropped.
    pub fn request_close_remote_file_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        let closed = self.controller.request_close_remote_file_edit(&tab_id);
        self.sync_dialog_input(window, cx);
        if closed {
            self.focus.focus(window, cx);
        }
    }

    /// Closes the built-in editor and drops the changes it held.
    pub fn confirm_close_remote_file_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        self.controller.force_close_remote_file_edit(&tab_id);
        self.sync_dialog_input(window, cx);
        self.focus.focus(window, cx);
    }

    /// Drops the question a close raised, so the editor and its changes stay.
    pub fn cancel_close_remote_file_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        self.controller.cancel_close_remote_file_edit(&tab_id);
        self.sync_dialog_input(window, cx);
    }

    /// Keeps the controller's dialog in step with its single-line field.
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
            DialogInputKind::ArchiveName => self
                .controller
                .update_dialog(&tab_id, |dialog| dialog.set_archive_name(&value)),
            DialogInputKind::ExtractDestination => self
                .controller
                .update_dialog(&tab_id, |dialog| dialog.set_extract_destination(&value)),
            DialogInputKind::RemoteEditor { .. } => {
                self.controller.update_dialog(&tab_id, |dialog| {
                    dialog.set_remote_edit_content(value.clone())
                })
            }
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

    /// Keeps the controller's command dialog in step with its textarea.
    pub(super) fn dialog_textarea_event(
        &mut self,
        field: &Entity<TextareaState>,
        event: &InputEvent,
        cx: &mut Context<Self>,
    ) {
        if !matches!(event, InputEvent::Change) {
            return;
        }
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        let value = field.read(cx).value().to_string();
        self.controller
            .update_dialog(&tab_id, |dialog| dialog.set_command(&value));
        cx.notify();
    }

    /// Keeps the controller's dialog in step with its code editor.
    pub(super) fn dialog_editor_event(
        &mut self,
        editor: &Entity<EditorState>,
        event: &InputEvent,
        cx: &mut Context<Self>,
    ) {
        if !matches!(event, InputEvent::Change) {
            return;
        }
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        let content = editor.read(cx).value().to_string();
        self.controller.update_dialog(&tab_id, |dialog| {
            dialog.set_remote_edit_content(content.clone())
        });
        // The editor holds the newest text, so the next frame pushes nothing
        // back into it and the caret stays where the user left it.
        if let Some(DialogInput {
            field: DialogField::Code { synced, .. },
            ..
        }) = self.dialog_input.as_mut()
        {
            synced.clone_from(&content);
        }
        cx.notify();
    }

    /// Escape cancels the dialog and Enter confirms it.
    ///
    /// Shift+Enter inserts a line in the command textarea, where Cmd/Ctrl+Enter
    /// also confirms. The remote editor owns every other key: Enter inserts a
    /// line there and Cmd/Ctrl+S writes the file, so only Escape is shared
    /// with the prompts.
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
        let editor = matches!(dialog, SftpDialogState::RemoteFileEdit(_));
        let command = matches!(dialog, SftpDialogState::CommandDelete { .. });
        match event.keystroke.key.as_str() {
            "escape" => {
                if !busy {
                    self.cancel_dialog(window, cx);
                }
            }
            key if editor
                && !busy
                && key.eq_ignore_ascii_case("s")
                && event.keystroke.modifiers.secondary(cx) =>
            {
                self.save_remote_file_edit(window, cx);
            }
            "enter" if !editor => {
                if command && event.keystroke.modifiers.shift {
                    return;
                }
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
        let entered = self.entered_text(cx);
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
            SftpDialogState::ArchiveCompress { .. } => {
                self.controller.submit_compress(&tab_id, connection);
            }
            SftpDialogState::ArchiveExtract { .. } => {
                self.controller.submit_extract(&tab_id, connection);
            }
            SftpDialogState::ExternalEditConfirm { .. } => {
                self.confirm_external_dialog(window, cx);
                return;
            }
            SftpDialogState::OpenWith(_)
            | SftpDialogState::RemoteFileEdit(_)
            | SftpDialogState::None => return,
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
        let command = self.entered_text(cx).trim().to_owned();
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
    /// conflict prompt drops the transfer it held back. The built-in editor
    /// only closes when nothing unsaved would be lost.
    pub(super) fn cancel_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        let dialog = dialogs::current_dialog(self);
        if matches!(dialog, Some(SftpDialogState::Conflict { .. })) {
            let Some((tab_id, connection)) = self.active_target() else {
                return;
            };
            self.controller
                .confirm_conflict_and_transfer(&tab_id, connection, None);
        } else if matches!(dialog, Some(SftpDialogState::RemoteFileEdit(_))) {
            self.request_close_remote_file_edit(window, cx);
            return;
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
        if let Some(input) = self
            .dialog_input
            .as_ref()
            .and_then(|held| held.text_input())
        {
            input.update(cx, |input, cx| {
                input.set_value(octal, window, cx);
                input.focus(window, cx);
            });
        }
        cx.notify();
    }

    /// The text the dialog's field holds, or an empty string.
    fn entered_text(&self, cx: &App) -> String {
        match self.dialog_input.as_ref().map(|held| &held.field) {
            Some(DialogField::Text(input)) => input.read(cx).value().to_string(),
            Some(DialogField::Textarea(input)) => input.read(cx).value().to_string(),
            Some(DialogField::Code { .. }) | None => String::new(),
        }
    }

    /// Rebuilds the dialog's field from the controller's dialog.
    fn sync_dialog_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(snapshot) = self.snapshot() {
            dialogs::sync_input(self, &snapshot, window, cx);
        }
        cx.notify();
    }
}
