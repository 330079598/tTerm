//! The create-folder, rename, delete and command-delete dialogs.
//!
//! Each view is a pure function of the controller's dialog state, so the
//! prompt on screen and the request the footer confirms can never disagree
//! about their target.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;
use tterm_ui::components::button::Variant;
use tterm_ui::tokens::gpui::hsla;

use super::super::dialog_state::SftpDialogState;
use super::super::panel::{DrawerSnapshot, SftpDrawerView};
use super::shell::{
    ConfirmParts, ModalParts, alert, confirm_modal, field_label, footer_button, modal,
};
use super::{
    COMMAND_DELETE_DIALOG_ID, COMMAND_DELETE_INPUT_ID, CREATE_FOLDER_DIALOG_ID,
    CREATE_FOLDER_INPUT_ID, DELETE_DIALOG_ID, RENAME_DIALOG_ID, RENAME_INPUT_ID,
};

/// The new-folder prompt.
pub(super) fn create_folder(
    view: &mut SftpDrawerView,
    snapshot: &DrawerSnapshot,
    cx: &mut Context<SftpDrawerView>,
) -> AnyElement {
    let SftpDialogState::CreateFolder {
        folder_name,
        submitting,
        error,
    } = &snapshot.dialog
    else {
        return div().into_any_element();
    };
    let theme = view.theme;
    let busy = *submitting;
    let error = error.clone();
    let disabled = busy || folder_name.trim().is_empty();
    let title = view.text(cx, keys::sftp::CREATE_FOLDER_TITLE);
    let description = view.text(cx, keys::sftp::CREATE_FOLDER_DESCRIPTION);
    let label = view.text(cx, keys::sftp::FOLDER_NAME_LABEL);
    let confirm = view.text(cx, keys::sftp::CONFIRM_CREATE);
    let body = div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(field_label(theme, label))
        .children(
            view.dialog_input
                .as_ref()
                .and_then(|held| held.text_field(CREATE_FOLDER_INPUT_ID, theme, busy)),
        )
        .children(
            error.map(|error| alert(theme, format!("{CREATE_FOLDER_DIALOG_ID}-error"), &error)),
        )
        .into_any_element();
    let footer = confirm_footer(view, "sftp-create-folder-confirm", &confirm, disabled, cx);
    modal(
        theme,
        ModalParts {
            id: CREATE_FOLDER_DIALOG_ID,
            trap: false,
            trap_id: "sftp-create-folder-trap",
            title,
            description,
            body,
            footer,
            focus: &view.dialog_focus,
        },
        cx,
        SftpDrawerView::dialog_key,
    )
}

/// The rename prompt, prefilled with the entry's current name.
pub(super) fn rename(
    view: &mut SftpDrawerView,
    snapshot: &DrawerSnapshot,
    cx: &mut Context<SftpDrawerView>,
) -> AnyElement {
    let SftpDialogState::Rename {
        new_name,
        submitting,
        error,
        ..
    } = &snapshot.dialog
    else {
        return div().into_any_element();
    };
    let theme = view.theme;
    let busy = *submitting;
    let error = error.clone();
    let disabled = busy || new_name.trim().is_empty();
    let title = view.text(cx, keys::sftp::RENAME_TITLE);
    let description = view.text(cx, keys::sftp::RENAME_DESCRIPTION);
    let label = view.text(cx, keys::sftp::NAME_LABEL);
    let confirm = view.text(cx, keys::sftp::CONFIRM_RENAME);
    let body = div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(field_label(theme, label))
        .children(
            view.dialog_input
                .as_ref()
                .and_then(|held| held.text_field(RENAME_INPUT_ID, theme, busy)),
        )
        .children(error.map(|error| alert(theme, format!("{RENAME_DIALOG_ID}-error"), &error)))
        .into_any_element();
    let footer = confirm_footer(view, "sftp-rename-confirm", &confirm, disabled, cx);
    modal(
        theme,
        ModalParts {
            id: RENAME_DIALOG_ID,
            trap: false,
            trap_id: "sftp-rename-trap",
            title,
            description,
            body,
            footer,
            focus: &view.dialog_focus,
        },
        cx,
        SftpDrawerView::dialog_key,
    )
}

/// The delete confirmation, worded for one entry or for the whole selection.
pub(super) fn delete(
    view: &mut SftpDrawerView,
    snapshot: &DrawerSnapshot,
    cx: &mut Context<SftpDrawerView>,
) -> AnyElement {
    let SftpDialogState::Delete {
        entries,
        previewing,
        error,
    } = &snapshot.dialog
    else {
        return div().into_any_element();
    };
    let theme = view.theme;
    let count = entries.len();
    let folders = entries.iter().filter(|entry| entry.is_dir).count();
    let busy = *previewing || snapshot.is_deleting;
    let error = error.clone();
    let title = view.text_with(cx, keys::sftp::DELETE_TITLE, Some(count), &[]);
    let description = if count > 1 {
        let folder_count = folders.to_string();
        view.text_with(
            cx,
            keys::sftp::DELETE_DESCRIPTION_MULTIPLE,
            Some(count),
            &[("folderCount", ArgumentValue::Text(&folder_count))],
        )
    } else {
        let name = entries
            .first()
            .map(|entry| entry.name.as_str())
            .unwrap_or("");
        view.text_with(
            cx,
            keys::sftp::DELETE_DESCRIPTION,
            None,
            &[("name", ArgumentValue::Text(name))],
        )
    };
    let close_label = view.text(cx, keys::COMMON_CLOSE);
    let body = error
        .map(|error| alert(theme, format!("{DELETE_DIALOG_ID}-error"), &error).into_any_element());
    let footer = delete_footer(view, busy, cx);
    confirm_modal(
        theme,
        ConfirmParts {
            id: DELETE_DIALOG_ID,
            trap: true,
            trap_id: "sftp-delete-trap",
            title,
            description,
            body,
            footer,
            focus: &view.dialog_focus,
            destructive: true,
            close_label,
            busy,
        },
        cx,
        SftpDrawerView::dialog_key,
        SftpDrawerView::cancel_dialog,
    )
}

/// The command-delete confirmation with the pre-scan's totals and command.
pub(super) fn command_delete(
    view: &mut SftpDrawerView,
    snapshot: &DrawerSnapshot,
    cx: &mut Context<SftpDrawerView>,
) -> AnyElement {
    let SftpDialogState::CommandDelete {
        total_entries,
        total_files,
        total_directories,
        total_truncated,
        submitting,
        error,
        ..
    } = &snapshot.dialog
    else {
        return div().into_any_element();
    };
    let theme = view.theme;
    let busy = *submitting;
    let error = error.clone();
    let suffix = if *total_truncated { "+" } else { "" };
    let items = format!("{total_entries}{suffix}");
    let files = format!("{total_files}{suffix}");
    let folders = format!("{total_directories}{suffix}");
    let title = view.text(cx, keys::sftp::COMMAND_DELETE_TITLE);
    let description = view.text_with(
        cx,
        keys::sftp::COMMAND_DELETE_DESCRIPTION,
        None,
        &[("count", ArgumentValue::Text(&items))],
    );
    let counts = view.text_with(
        cx,
        keys::sftp::COMMAND_DELETE_COUNT,
        None,
        &[
            ("items", ArgumentValue::Text(&items)),
            ("files", ArgumentValue::Text(&files)),
            ("folders", ArgumentValue::Text(&folders)),
        ],
    );
    let close_label = view.text(cx, keys::COMMON_CLOSE);
    let body = Some(
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(hsla(theme.colors.muted_foreground, 1.0))
                    .child(counts),
            )
            .children(
                view.dialog_input
                    .as_ref()
                    .and_then(|held| held.command_field(COMMAND_DELETE_INPUT_ID, theme, busy)),
            )
            .children(
                error
                    .map(|error| alert(theme, format!("{COMMAND_DELETE_DIALOG_ID}-error"), &error)),
            )
            .into_any_element(),
    );
    let footer = command_footer(view, busy, cx);
    confirm_modal(
        theme,
        ConfirmParts {
            id: COMMAND_DELETE_DIALOG_ID,
            trap: false,
            trap_id: "sftp-command-delete-trap",
            title,
            description,
            body,
            footer,
            focus: &view.dialog_focus,
            destructive: true,
            close_label,
            busy,
        },
        cx,
        SftpDrawerView::dialog_key,
        SftpDrawerView::cancel_dialog,
    )
}

/// The Cancel and Create/Rename buttons of a prompt with one field.
fn confirm_footer(
    view: &SftpDrawerView,
    confirm_id: &'static str,
    confirm_label: &str,
    disabled: bool,
    cx: &mut Context<SftpDrawerView>,
) -> Div {
    let theme = view.theme;
    let cancel_label = view.text(cx, keys::COMMON_CANCEL);
    let cancel = footer_button(
        "sftp-dialog-cancel",
        &cancel_label,
        Variant::Outline,
        false,
        theme,
    )
    .on_click(cx.listener(|this, _, window, cx| this.cancel_dialog(window, cx)));
    let mut confirm = footer_button(confirm_id, confirm_label, Variant::Default, disabled, theme);
    if !disabled {
        confirm =
            confirm.on_click(cx.listener(|this, _, window, cx| this.submit_dialog(window, cx)));
    }
    div().flex().gap(px(8.0)).child(cancel).child(confirm)
}

/// The Cancel and Delete buttons of the delete confirmation.
fn delete_footer(view: &SftpDrawerView, busy: bool, cx: &mut Context<SftpDrawerView>) -> Div {
    let theme = view.theme;
    let cancel_label = view.text(cx, keys::COMMON_CANCEL);
    let delete_label = view.text(cx, keys::sftp::DELETE);
    let cancel = footer_button(
        "sftp-delete-cancel",
        &cancel_label,
        Variant::Outline,
        false,
        theme,
    )
    .on_click(cx.listener(|this, _, window, cx| this.cancel_dialog(window, cx)));
    let mut delete = footer_button(
        "sftp-delete-confirm",
        &delete_label,
        Variant::Destructive,
        busy,
        theme,
    );
    if !busy {
        delete = delete.on_click(cx.listener(|this, _, window, cx| this.submit_dialog(window, cx)));
    }
    div().flex().gap(px(8.0)).child(cancel).child(delete)
}

/// The Cancel, Use SFTP Delete and Use Command Delete buttons.
fn command_footer(view: &SftpDrawerView, busy: bool, cx: &mut Context<SftpDrawerView>) -> Div {
    let theme = view.theme;
    let cancel_label = view.text(cx, keys::COMMON_CANCEL);
    let sftp_label = view.text(cx, keys::sftp::USE_SFTP_DELETE);
    let command_label = view.text(cx, keys::sftp::USE_COMMAND_DELETE);
    let cancel = footer_button(
        "sftp-command-delete-cancel",
        &cancel_label,
        Variant::Outline,
        false,
        theme,
    )
    .on_click(cx.listener(|this, _, window, cx| this.cancel_dialog(window, cx)));
    let mut sftp = footer_button(
        "sftp-delete-use-sftp",
        &sftp_label,
        Variant::Secondary,
        busy,
        theme,
    );
    let mut command = footer_button(
        "sftp-delete-use-command",
        &command_label,
        Variant::Destructive,
        busy,
        theme,
    );
    if !busy {
        sftp = sftp.on_click(
            cx.listener(|this, _, window, cx| this.confirm_command_delete(false, window, cx)),
        );
        command = command.on_click(
            cx.listener(|this, _, window, cx| this.confirm_command_delete(true, window, cx)),
        );
    }
    div()
        .flex()
        .gap(px(8.0))
        .child(cancel)
        .child(sftp)
        .child(command)
}
