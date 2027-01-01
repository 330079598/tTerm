//! The questions asked before a file is opened elsewhere or a copy is
//! uploaded or dropped, from `src/components/SftpDrawer/useSftpExternalEdits.tsx`.
//!
//! One card serves all three: a file too large to download without asking, a
//! copy whose upload would replace a remote file someone changed, and a copy
//! whose local changes stopping would drop. Only the wording and the kind of
//! the confirming button differ.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;
use tterm_core::sftp::view::format::format_bytes;
use tterm_ui::components::button::Variant;

use super::super::dialog_state::SftpDialogState;
use super::super::external_state::ExternalEditConfirmKind;
use super::super::panel::{DrawerSnapshot, SftpDrawerView};
use super::EXTERNAL_CONFIRM_DIALOG_ID;
use super::shell::{ModalParts, alert, footer_button, modal};

/// The wording one external-edit question asks, and how its confirming
/// button looks.
struct Confirmation {
    title: String,
    description: String,
    confirm: String,
    destructive: bool,
}

/// The question raised before the external edit goes ahead.
pub(super) fn render(
    view: &mut SftpDrawerView,
    snapshot: &DrawerSnapshot,
    cx: &mut Context<SftpDrawerView>,
) -> AnyElement {
    let SftpDialogState::ExternalEditConfirm {
        kind,
        submitting,
        error,
    } = &snapshot.dialog
    else {
        return div().into_any_element();
    };
    let theme = view.theme;
    let busy = *submitting;
    let error = error.clone();
    let question = confirmation(view, kind, cx);
    let body = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .children(
            error.map(|error| alert(theme, format!("{EXTERNAL_CONFIRM_DIALOG_ID}-error"), &error)),
        )
        .into_any_element();
    let footer = footer(view, &question, busy, cx);
    modal(
        theme,
        ModalParts {
            id: EXTERNAL_CONFIRM_DIALOG_ID,
            trap: true,
            trap_id: "sftp-external-confirm-trap",
            title: question.title,
            description: question.description,
            body,
            footer,
            focus: &view.dialog_focus,
        },
        cx,
        SftpDrawerView::dialog_key,
    )
}

/// The wording the question `kind` asks.
fn confirmation(
    view: &SftpDrawerView,
    kind: &ExternalEditConfirmKind,
    cx: &mut Context<SftpDrawerView>,
) -> Confirmation {
    match kind {
        ExternalEditConfirmKind::LargeFile { entry, .. } => {
            let size = format_bytes(entry.size);
            Confirmation {
                title: view.text_with(
                    cx,
                    keys::sftp::EXTERNAL_EDIT_LARGE_TITLE,
                    None,
                    &[("name", ArgumentValue::Text(&entry.name))],
                ),
                description: view.text_with(
                    cx,
                    keys::sftp::EXTERNAL_EDIT_LARGE_DESCRIPTION,
                    None,
                    &[("size", ArgumentValue::Text(&size))],
                ),
                confirm: view.text(cx, keys::sftp::EXTERNAL_EDIT_OPEN_ANYWAY),
                destructive: false,
            }
        }
        ExternalEditConfirmKind::UploadModified { edit } => Confirmation {
            title: view.text_with(
                cx,
                keys::sftp::EXTERNAL_EDIT_CHANGED_TITLE,
                None,
                &[("name", ArgumentValue::Text(&edit.file_name))],
            ),
            description: edit.remote_path.clone(),
            confirm: view.text(cx, keys::sftp::EXTERNAL_EDIT_UPLOAD),
            destructive: false,
        },
        ExternalEditConfirmKind::RemoteChanged { edit } => Confirmation {
            title: view.text_with(
                cx,
                keys::sftp::EXTERNAL_EDIT_REMOTE_CHANGED_TITLE,
                None,
                &[("name", ArgumentValue::Text(&edit.file_name))],
            ),
            description: view.text_with(
                cx,
                keys::sftp::EXTERNAL_EDIT_REMOTE_CHANGED_DESCRIPTION,
                None,
                &[("path", ArgumentValue::Text(&edit.remote_path))],
            ),
            confirm: view.text(cx, keys::sftp::EXTERNAL_EDIT_OVERWRITE),
            destructive: true,
        },
        ExternalEditConfirmKind::StopUnsaved { edit } => Confirmation {
            title: view.text_with(
                cx,
                keys::sftp::EXTERNAL_EDIT_STOP_TITLE,
                None,
                &[("name", ArgumentValue::Text(&edit.file_name))],
            ),
            description: view.text(cx, keys::sftp::EXTERNAL_EDIT_STOP_DESCRIPTION),
            confirm: view.text(cx, keys::sftp::EXTERNAL_EDIT_DISCARD),
            destructive: true,
        },
    }
}

/// The Cancel and confirming buttons.
fn footer(
    view: &SftpDrawerView,
    question: &Confirmation,
    busy: bool,
    cx: &mut Context<SftpDrawerView>,
) -> Div {
    let theme = view.theme;
    let cancel_label = view.text(cx, keys::COMMON_CANCEL);
    let variant = if question.destructive {
        Variant::Destructive
    } else {
        Variant::Default
    };
    let cancel = footer_button(
        "sftp-external-confirm-cancel",
        &cancel_label,
        Variant::Outline,
        false,
        theme,
    )
    .on_click(cx.listener(|this, _, window, cx| this.cancel_dialog(window, cx)));
    let mut confirm = footer_button(
        "sftp-external-confirm-ok",
        &question.confirm,
        variant,
        busy,
        theme,
    );
    if !busy {
        confirm = confirm
            .on_click(cx.listener(|this, _, window, cx| this.confirm_external_dialog(window, cx)));
    }
    div().flex().gap(px(8.0)).child(cancel).child(confirm)
}
