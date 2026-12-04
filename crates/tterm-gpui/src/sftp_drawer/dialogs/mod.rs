//! The drawer's modal dialogs and the text field each one may hold.
//!
//! Every dialog is drawn as a full-window scrim with a centred card, mounted
//! by [`super::panel::SftpDrawerView::overlay`] at the window root so it is
//! never clipped by the drawer's width. The views live in the sibling
//! modules; this one owns the shell, the shared pieces and the mapping from
//! the controller's dialog state to the field and the view on screen.

pub(super) mod conflict_dialog;
pub(super) mod conflict_rows;
pub(super) mod entry_dialogs;
pub(super) mod permissions_dialog;
pub(super) mod shell;

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, Subscription, Window};

use super::dialog_state::SftpDialogState;
use super::panel::{DrawerSnapshot, SftpDrawerView};

/// The new-folder prompt.
pub const CREATE_FOLDER_DIALOG_ID: &str = "sftp-create-folder-dialog";
/// The rename prompt.
pub const RENAME_DIALOG_ID: &str = "sftp-rename-dialog";
/// The delete confirmation.
pub const DELETE_DIALOG_ID: &str = "sftp-delete-dialog";
/// The command-delete confirmation.
pub const COMMAND_DELETE_DIALOG_ID: &str = "sftp-command-delete-dialog";
/// The permission editor.
pub const PERMISSIONS_DIALOG_ID: &str = "sftp-permissions-dialog";
/// The transfer conflict prompt.
pub const CONFLICT_DIALOG_ID: &str = "sftp-conflict-dialog";
/// The new-folder name field.
pub const CREATE_FOLDER_INPUT_ID: &str = "sftp-create-folder-input";
/// The rename field.
pub const RENAME_INPUT_ID: &str = "sftp-rename-input";
/// The command field.
pub const COMMAND_DELETE_INPUT_ID: &str = "sftp-command-delete-input";
/// The octal mode field.
pub const OCTAL_INPUT_ID: &str = "sftp-permissions-octal";

/// Which field one dialog shows, and for which entry, when it shows one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum DialogInputKind {
    /// The new folder's name.
    FolderName,
    /// The new name for the entry at `entry_path`.
    Rename { entry_path: String },
    /// The remote delete command.
    Command,
    /// The three- or four-digit octal mode.
    Octal,
}

/// The text field of the dialog on screen, kept while it is open.
pub(super) struct DialogInput {
    pub(super) kind: DialogInputKind,
    pub(super) input: Entity<InputState>,
    /// Dropping the subscription stops listening for edits.
    pub(super) _subscription: Subscription,
}

/// The field a dialog shows, if any.
fn input_kind(dialog: &SftpDialogState) -> Option<DialogInputKind> {
    match dialog {
        SftpDialogState::CreateFolder { .. } => Some(DialogInputKind::FolderName),
        SftpDialogState::Rename { entry, .. } => Some(DialogInputKind::Rename {
            entry_path: entry.path.clone(),
        }),
        SftpDialogState::CommandDelete { .. } => Some(DialogInputKind::Command),
        SftpDialogState::Permissions { .. } => Some(DialogInputKind::Octal),
        SftpDialogState::None
        | SftpDialogState::Delete { .. }
        | SftpDialogState::Conflict { .. } => None,
    }
}

/// The value a freshly created field starts from.
fn input_value(dialog: &SftpDialogState, kind: &DialogInputKind) -> String {
    match kind {
        DialogInputKind::FolderName => dialog.folder_name().to_owned(),
        DialogInputKind::Rename { .. } => dialog.rename_new_name().to_owned(),
        DialogInputKind::Command => dialog.command().to_owned(),
        DialogInputKind::Octal => dialog.octal().to_owned(),
    }
}

/// Keeps the dialog's text field in step with the controller's dialog.
///
/// A dialog without a field closes the previous one and takes the keyboard
/// itself, so Delete and the conflict prompt stay operable without a field.
pub(super) fn sync_input(
    view: &mut SftpDrawerView,
    snapshot: &DrawerSnapshot,
    window: &mut Window,
    cx: &mut Context<SftpDrawerView>,
) {
    let desired = input_kind(&snapshot.dialog);
    let current = view.dialog_input.as_ref().map(|held| held.kind.clone());
    if current != desired {
        drop_input(view, window, cx);
        if let Some(kind) = desired {
            let value = input_value(&snapshot.dialog, &kind);
            let select_all = matches!(kind, DialogInputKind::Rename { .. });
            create_input(view, kind, value, select_all, window, cx);
        }
    }
    if !snapshot.dialog.is_none()
        && view.dialog_input.is_none()
        && !view.dialog_focus.is_focused(window)
    {
        view.dialog_focus.focus(window, cx);
    }
}

/// Drops the dialog's field and returns the keyboard to the drawer.
pub(super) fn drop_input(
    view: &mut SftpDrawerView,
    window: &mut Window,
    cx: &mut Context<SftpDrawerView>,
) {
    if view.dialog_input.take().is_some() {
        view.focus.focus(window, cx);
    }
}

fn create_input(
    view: &mut SftpDrawerView,
    kind: DialogInputKind,
    value: String,
    select_all: bool,
    window: &mut Window,
    cx: &mut Context<SftpDrawerView>,
) {
    let field = cx.new(|cx| InputState::new(window, cx));
    field.update(cx, |field, cx| {
        field.set_value(value, window, cx);
        if select_all {
            field.select_all(window, cx);
        }
    });
    let subscription = cx.subscribe_in(&field, window, |this, field, event, window, cx| {
        this.dialog_input_event(field, event, window, cx);
    });
    view.dialog_input = Some(DialogInput {
        kind,
        input: field.clone(),
        _subscription: subscription,
    });
    field.update(cx, |field, cx| field.focus(window, cx));
    cx.notify();
}

/// The dialog on screen, cloned out of the controller.
pub(super) fn current_dialog(view: &SftpDrawerView) -> Option<SftpDialogState> {
    let tab_id = view.active_tab_id.clone()?;
    view.controller
        .with_state(&tab_id, |state| state.dialog.clone())
}

/// Draws the dialog the drawer's state names, if any.
pub(super) fn overlay(
    view: &mut SftpDrawerView,
    snapshot: &DrawerSnapshot,
    cx: &mut Context<SftpDrawerView>,
) -> Option<AnyElement> {
    match &snapshot.dialog {
        SftpDialogState::None => None,
        SftpDialogState::CreateFolder { .. } => {
            Some(entry_dialogs::create_folder(view, snapshot, cx))
        }
        SftpDialogState::Rename { .. } => Some(entry_dialogs::rename(view, snapshot, cx)),
        SftpDialogState::Delete { .. } => Some(entry_dialogs::delete(view, snapshot, cx)),
        SftpDialogState::CommandDelete { .. } => {
            Some(entry_dialogs::command_delete(view, snapshot, cx))
        }
        SftpDialogState::Permissions { .. } => Some(permissions_dialog::render(view, snapshot, cx)),
        SftpDialogState::Conflict { .. } => Some(conflict_dialog::render(view, snapshot, cx)),
    }
}
