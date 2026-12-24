//! The drawer's modal dialogs and the text field each one may hold.
//!
//! Every dialog is drawn as a full-window scrim with a centred card, mounted
//! by [`super::panel::SftpDrawerView::overlay`] at the window root so it is
//! never clipped by the drawer's width. The views live in the sibling
//! modules; this one owns the shell, the shared pieces and the mapping from
//! the controller's dialog state to the field and the view on screen.

pub(super) mod archive_dialog;
pub(super) mod conflict_dialog;
pub(super) mod conflict_rows;
pub(super) mod entry_dialogs;
pub(super) mod external_confirm_dialog;
pub(super) mod open_with_dialog;
pub(super) mod permissions_dialog;
pub(super) mod remote_edit_dialog;
pub(super) mod shell;

use gpui_kit::component::input::{EditorState, InputState, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, Entity, Stateful, Subscription, Window, div, px};
use tterm_core::workspace::editor_language::detect;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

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
/// The compress prompt.
pub const COMPRESS_DIALOG_ID: &str = "sftp-compress-dialog";
/// The extract prompt.
pub const EXTRACT_DIALOG_ID: &str = "sftp-extract-dialog";
/// The list of programs that could open one file.
pub const OPEN_WITH_DIALOG_ID: &str = "sftp-open-with-dialog";
/// The question raised before a file is opened elsewhere or a copy is
/// uploaded or dropped.
pub const EXTERNAL_CONFIRM_DIALOG_ID: &str = "sftp-external-confirm-dialog";
/// The built-in remote file editor.
pub const REMOTE_EDIT_DIALOG_ID: &str = "sftp-remote-edit-dialog";
/// The new-folder name field.
pub const CREATE_FOLDER_INPUT_ID: &str = "sftp-create-folder-input";
/// The rename field.
pub const RENAME_INPUT_ID: &str = "sftp-rename-input";
/// The command field.
pub const COMMAND_DELETE_INPUT_ID: &str = "sftp-command-delete-input";
/// The octal mode field.
pub const OCTAL_INPUT_ID: &str = "sftp-permissions-octal";
/// The archive name field.
pub const COMPRESS_INPUT_ID: &str = "sftp-compress-name-input";
/// The extract destination field.
pub const EXTRACT_INPUT_ID: &str = "sftp-extract-destination-input";
/// The remote editor's code field.
pub const REMOTE_EDIT_EDITOR_ID: &str = "sftp-remote-edit-editor";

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
    /// The name of the archive the compress prompt would make.
    ArchiveName,
    /// The folder the extract prompt would unpack into.
    ExtractDestination,
    /// The text of the file at `path` in the built-in editor.
    RemoteEditor { path: String },
}

/// The control one dialog edits its text in.
pub(super) enum DialogField {
    /// A single-line text field.
    Text(Entity<InputState>),
    /// A multiline command field.
    Textarea(Entity<TextareaState>),
    /// A source-code editor, and the text last written into it, so a frame
    /// that changed nothing copies nothing.
    Code {
        editor: Entity<EditorState>,
        synced: String,
    },
}

/// The field of the dialog on screen, kept while it is open.
pub(super) struct DialogInput {
    pub(super) kind: DialogInputKind,
    pub(super) field: DialogField,
    /// Dropping the subscription stops listening for edits.
    pub(super) _subscription: Subscription,
}

impl DialogInput {
    /// The labelled single-line field the dialog draws, when it has one.
    pub(super) fn text_field(
        &self,
        id: &'static str,
        theme: Theme,
        disabled: bool,
    ) -> Option<Stateful<Div>> {
        self.text_input()
            .map(|input| shell::field(id, shell::text_input(theme, input, disabled)))
    }

    /// The command-delete field, when the dialog edits a remote command.
    pub(super) fn command_field(
        &self,
        id: &'static str,
        theme: Theme,
        disabled: bool,
    ) -> Option<Stateful<Div>> {
        self.textarea_input()
            .map(|input| shell::field(id, command_textarea(theme, input, disabled)))
    }

    /// The single-line field, when the dialog edits text rather than code.
    pub(super) fn text_input(&self) -> Option<&Entity<InputState>> {
        match &self.field {
            DialogField::Text(input) => Some(input),
            DialogField::Textarea(_) | DialogField::Code { .. } => None,
        }
    }

    /// The multiline field, when the dialog edits a command.
    pub(super) fn textarea_input(&self) -> Option<&Entity<TextareaState>> {
        match &self.field {
            DialogField::Textarea(input) => Some(input),
            DialogField::Text(_) | DialogField::Code { .. } => None,
        }
    }

    /// The code editor, when the dialog edits a file's text.
    pub(super) fn code_editor(&self) -> Option<&Entity<EditorState>> {
        match &self.field {
            DialogField::Code { editor, .. } => Some(editor),
            DialogField::Text(_) | DialogField::Textarea(_) => None,
        }
    }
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
        SftpDialogState::ArchiveCompress { .. } => Some(DialogInputKind::ArchiveName),
        SftpDialogState::ArchiveExtract { .. } => Some(DialogInputKind::ExtractDestination),
        // The editor is made once the file is read, so a load in flight owns
        // the keyboard through the card itself.
        SftpDialogState::RemoteFileEdit(edit) => {
            (!edit.loading).then(|| DialogInputKind::RemoteEditor {
                path: edit.path.clone(),
            })
        }
        SftpDialogState::None
        | SftpDialogState::Delete { .. }
        | SftpDialogState::Conflict { .. }
        | SftpDialogState::OpenWith(_)
        | SftpDialogState::ExternalEditConfirm { .. } => None,
    }
}

/// The value a freshly created field starts from, borrowed from the dialog.
fn input_value<'a>(dialog: &'a SftpDialogState, kind: &DialogInputKind) -> &'a str {
    match kind {
        DialogInputKind::FolderName => dialog.folder_name(),
        DialogInputKind::Rename { .. } => dialog.rename_new_name(),
        DialogInputKind::Command => dialog.command(),
        DialogInputKind::Octal => dialog.octal(),
        DialogInputKind::ArchiveName => dialog.archive_name(),
        DialogInputKind::ExtractDestination => dialog.extract_destination(),
        DialogInputKind::RemoteEditor { .. } => dialog
            .remote_edit()
            .map_or("", |edit| edit.content.as_str()),
    }
}

/// Keeps the dialog's field in step with the controller's dialog.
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
            let value = input_value(&snapshot.dialog, &kind).to_owned();
            let select_all = matches!(kind, DialogInputKind::Rename { .. });
            create_input(view, &snapshot.dialog, kind, value, select_all, window, cx);
        }
    } else {
        sync_value(view, &snapshot.dialog, window, cx);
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

/// Pushes a value the dialog changed by itself, such as the archive name a
/// new format rewrites, into the field the user sees.
fn sync_value(
    view: &mut SftpDrawerView,
    dialog: &SftpDialogState,
    window: &mut Window,
    cx: &mut Context<SftpDrawerView>,
) {
    let Some(kind) = view.dialog_input.as_ref().map(|held| held.kind.clone()) else {
        return;
    };
    let desired = input_value(dialog, &kind);
    let stale = match view.dialog_input.as_ref().map(|held| &held.field) {
        Some(DialogField::Text(input)) => input.read(cx).value() != desired,
        Some(DialogField::Textarea(input)) => input.read(cx).value() != desired,
        Some(DialogField::Code { synced, .. }) => synced.as_str() != desired,
        None => false,
    };
    if !stale {
        return;
    }
    let value = desired.to_owned();
    let Some(held) = view.dialog_input.as_mut() else {
        return;
    };
    match &mut held.field {
        DialogField::Text(input) => {
            input.update(cx, |input, cx| input.set_value(value, window, cx))
        }
        DialogField::Textarea(input) => {
            input.update(cx, |input, cx| input.set_value(value, window, cx))
        }
        DialogField::Code { editor, synced } => {
            *synced = value.clone();
            let language = dialog
                .remote_edit()
                .map_or("text", |edit| detect(&edit.path, &value));
            editor.update(cx, |editor, cx| {
                editor.set_value(value, window, cx);
                if editor.language_name().as_ref() != language {
                    editor.set_highlighter(language, cx);
                }
            });
        }
    }
}

fn create_input(
    view: &mut SftpDrawerView,
    dialog: &SftpDialogState,
    kind: DialogInputKind,
    value: String,
    select_all: bool,
    window: &mut Window,
    cx: &mut Context<SftpDrawerView>,
) {
    let (field, subscription) = match &kind {
        DialogInputKind::RemoteEditor { .. } => {
            super::syntax::ensure_registered();
            let language = dialog
                .remote_edit()
                .map_or("text", |edit| detect(&edit.path, &value));
            create_editor(language, value, window, cx)
        }
        DialogInputKind::Command => create_textarea(value, window, cx),
        _ => create_text_input(value, select_all, window, cx),
    };
    view.dialog_input = Some(DialogInput {
        kind,
        field,
        _subscription: subscription,
    });
    if let Some(held) = view.dialog_input.as_ref() {
        match &held.field {
            DialogField::Text(input) => input.update(cx, |input, cx| input.focus(window, cx)),
            DialogField::Textarea(input) => {
                input.update(cx, |input, cx| input.focus(window, cx));
            }
            DialogField::Code { .. } => {}
        }
    }
    cx.notify();
}

/// Builds one single-line field and the listener that keeps the dialog in
/// step with it.
fn create_text_input(
    value: String,
    select_all: bool,
    window: &mut Window,
    cx: &mut Context<SftpDrawerView>,
) -> (DialogField, Subscription) {
    let input = cx.new(|cx| InputState::new(window, cx));
    input.update(cx, |input, cx| {
        input.set_value(value, window, cx);
        if select_all {
            input.select_all(window, cx);
        }
    });
    let subscription = cx.subscribe_in(&input, window, |this, input, event, window, cx| {
        this.dialog_input_event(input, event, window, cx);
    });
    (DialogField::Text(input), subscription)
}

/// Builds the command textarea and the listener that keeps the dialog in step
/// with what is typed into it.
fn create_textarea(
    value: String,
    window: &mut Window,
    cx: &mut Context<SftpDrawerView>,
) -> (DialogField, Subscription) {
    let input = cx.new(|cx| TextareaState::new(window, cx).submit_on_enter(true));
    input.update(cx, |input, cx| {
        input.set_value(value, window, cx);
        input.focus(window, cx);
    });
    let subscription = cx.subscribe_in(&input, window, |this, input, event, _, cx| {
        this.dialog_textarea_event(input, event, cx);
    });
    (DialogField::Textarea(input), subscription)
}

/// The bordered monospace field the command-delete dialog reviews its command
/// in.
fn command_textarea(theme: Theme, state: &Entity<TextareaState>, disabled: bool) -> Div {
    let colors = theme.colors;
    div()
        .h(px(112.0))
        .w_full()
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.input, 1.0))
        .bg(hsla(
            colors.input,
            if theme.uses_dark_variant() { 0.3 } else { 0.0 },
        ))
        .opacity(if disabled { 0.5 } else { 1.0 })
        .child(
            Textarea::new(state)
                .appearance(false)
                .bordered(false)
                .disabled(disabled)
                .size_full()
                .p(px(8.0))
                .font_family("monospace")
                .text_size(px(12.0))
                .text_color(hsla(colors.foreground, 1.0)),
        )
}

/// Builds the code editor and the listener that keeps the dialog in step with
/// what is typed into it.
fn create_editor(
    language: &str,
    value: String,
    window: &mut Window,
    cx: &mut Context<SftpDrawerView>,
) -> (DialogField, Subscription) {
    let editor = cx.new(|cx| {
        EditorState::new(window, cx)
            .language(language)
            .default_value(value.clone())
    });
    let subscription = cx.subscribe_in(&editor, window, |this, editor, event, _, cx| {
        this.dialog_editor_event(editor, event, cx);
    });
    editor.update(cx, |editor, cx| editor.focus(window, cx));
    (
        DialogField::Code {
            editor,
            synced: value,
        },
        subscription,
    )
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
        SftpDialogState::ArchiveCompress { .. } => {
            Some(archive_dialog::compress(view, snapshot, cx))
        }
        SftpDialogState::ArchiveExtract { .. } => Some(archive_dialog::extract(view, snapshot, cx)),
        SftpDialogState::OpenWith(_) => Some(open_with_dialog::render(view, snapshot, cx)),
        SftpDialogState::ExternalEditConfirm { .. } => {
            Some(external_confirm_dialog::render(view, snapshot, cx))
        }
        SftpDialogState::RemoteFileEdit(_) => Some(remote_edit_dialog::render(view, snapshot, cx)),
    }
}

#[cfg(test)]
mod tests {
    use tterm_core::i18n::keys;
    use tterm_core::i18n::language::Language;
    use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
    use tterm_core::sftp::internal::api::archive::ArchiveFormat;

    use super::*;
    use crate::sftp_drawer::edit_state::{LoadedRemoteFile, RemoteFileEditState};
    use crate::sftp_drawer::external_state::ExternalEditConfirmKind;
    use crate::sftp_drawer::test_support::entry;
    use tterm_core::sftp::internal::api::external::OpenIn;

    #[test]
    fn the_compress_prompt_reads_the_name_its_format_rewrites() {
        let mut dialog = SftpDialogState::compress(
            Vec::new(),
            "/home/user".to_owned(),
            "photos.tar.gz".to_owned(),
            ArchiveFormat::TarGz,
        );
        assert_eq!(input_kind(&dialog), Some(DialogInputKind::ArchiveName));
        assert_eq!(
            input_value(&dialog, &DialogInputKind::ArchiveName),
            "photos.tar.gz"
        );

        dialog.set_archive_format(ArchiveFormat::Zip);
        assert_eq!(
            input_value(&dialog, &DialogInputKind::ArchiveName),
            "photos.zip",
            "the field follows the name the new format rewrote"
        );
    }

    #[test]
    fn the_extract_prompt_reads_its_destination() {
        let dialog = SftpDialogState::extract(
            entry("/home/user", "photos.tar.gz", false),
            "/home/user/photos".to_owned(),
        );
        assert_eq!(
            input_kind(&dialog),
            Some(DialogInputKind::ExtractDestination)
        );
        assert_eq!(
            input_value(&dialog, &DialogInputKind::ExtractDestination),
            "/home/user/photos"
        );
    }

    #[test]
    fn the_editor_gets_a_field_only_once_its_file_is_read() {
        let loading = SftpDialogState::remote_file_edit(RemoteFileEditState::loading(
            "/home/user/main.rs".to_owned(),
            "main.rs".to_owned(),
            false,
        ));
        assert_eq!(
            input_kind(&loading),
            None,
            "the card owns the keyboard while the file loads"
        );

        let SftpDialogState::RemoteFileEdit(mut edit) = loading else {
            panic!("expected the remote editor");
        };
        edit.apply_loaded_file(LoadedRemoteFile {
            path: "/home/user/main.rs".to_owned(),
            file_name: "main.rs".to_owned(),
            content: "fn main() {}\n".to_owned(),
            modified_at: None,
            size: 13,
        });
        let loaded = SftpDialogState::remote_file_edit(edit);
        let kind = DialogInputKind::RemoteEditor {
            path: "/home/user/main.rs".to_owned(),
        };
        assert_eq!(input_kind(&loaded), Some(kind.clone()));
        assert_eq!(input_value(&loaded, &kind), "fn main() {}\n");
    }

    #[test]
    fn the_questions_without_a_field_ask_for_none() {
        let mut target = entry("/home/user", "big.iso", false);
        target.size = Some(64 * 1024 * 1024);
        let question = SftpDialogState::external_confirm(ExternalEditConfirmKind::LargeFile {
            entry: target,
            open_in: OpenIn::Default,
        });
        assert_eq!(input_kind(&question), None);
        assert_eq!(
            input_kind(&SftpDialogState::open_with(entry(
                "/home/user",
                "main.rs",
                false
            ))),
            None
        );
    }

    /// The wordings the new dialogs ask for, with the arguments they pass, so
    /// a placeholder the catalogue does not have fails here instead of in the
    /// window. A plain key is already covered by the catalogue's own test.
    #[test]
    fn the_dialog_wording_interpolates_every_argument_it_passes() {
        let locale = crate::locale::Locale::new(Language::En);
        let folder = ArgumentValue::Text("/home/user");
        let name = ArgumentValue::Text("report.txt");
        let path = ArgumentValue::Text("/home/user/report.txt");
        let size = ArgumentValue::Text("120 MB");
        let translate = |request: TranslationRequest<'_>| {
            let key = request.key;
            locale.translate(request).unwrap_or_else(|error| {
                panic!("{}: {error}", key.as_str());
            });
        };
        translate(
            TranslationRequest::new(keys::sftp::ARCHIVE_COMPRESS_DESCRIPTION)
                .count(2.0)
                .arguments(&[("folder", folder)]),
        );
        translate(
            TranslationRequest::new(keys::sftp::ARCHIVE_EXTRACT_TITLE).arguments(&[("name", name)]),
        );
        translate(
            TranslationRequest::new(keys::sftp::OPEN_WITH_TITLE).arguments(&[("name", name)]),
        );
        translate(
            TranslationRequest::new(keys::sftp::EXTERNAL_EDIT_LARGE_TITLE)
                .arguments(&[("name", name)]),
        );
        translate(
            TranslationRequest::new(keys::sftp::EXTERNAL_EDIT_LARGE_DESCRIPTION)
                .arguments(&[("size", size)]),
        );
        translate(
            TranslationRequest::new(keys::sftp::EXTERNAL_EDIT_REMOTE_CHANGED_TITLE)
                .arguments(&[("name", name)]),
        );
        translate(
            TranslationRequest::new(keys::sftp::EXTERNAL_EDIT_REMOTE_CHANGED_DESCRIPTION)
                .arguments(&[("path", path)]),
        );
        translate(
            TranslationRequest::new(keys::sftp::EXTERNAL_EDIT_STOP_TITLE)
                .arguments(&[("name", name)]),
        );
    }
}
