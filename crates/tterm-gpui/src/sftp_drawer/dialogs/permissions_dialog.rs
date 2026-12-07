//! The permission editor, from
//! `src/components/SftpDrawer/SftpPermissionsDialog.tsx`.
//!
//! The nine checkboxes and the octal field edit one mode. The boxes always
//! write the whole mode back through the octal string, so a setuid, setgid or
//! sticky bit the entry already had survives a click on an ordinary bit.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, Role, Stateful, Toggled, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::sftp::view::sort::PERMISSION_BITS;
use tterm_ui::components::button::Variant;
use tterm_ui::components::icons::{CHECK, icon};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::super::dialog_state::SftpDialogState;
use super::super::panel::{DrawerSnapshot, SftpDrawerView};
use super::shell::{ModalParts, alert, footer_button, hint, modal};
use super::{OCTAL_INPUT_ID, PERMISSIONS_DIALOG_ID};

const BOX_SIZE: f32 = 16.0;

/// The permission editor for one or more entries.
pub(super) fn render(
    view: &mut SftpDrawerView,
    snapshot: &DrawerSnapshot,
    cx: &mut Context<SftpDrawerView>,
) -> AnyElement {
    let SftpDialogState::Permissions {
        entries,
        applying,
        error,
        ..
    } = &snapshot.dialog
    else {
        return div().into_any_element();
    };
    let theme = view.theme;
    let busy = *applying;
    let error = error.clone();
    let mode = snapshot.dialog.parsed_mode();
    let title = view.text(cx, keys::sftp::PERMISSIONS_TITLE);
    let description = if let [entry] = entries.as_slice() {
        entry.path.clone()
    } else {
        view.text_with(
            cx,
            keys::sftp::PERMISSIONS_MULTIPLE,
            Some(entries.len()),
            &[],
        )
    };
    let octal_label = view.text(cx, keys::sftp::PERMISSIONS_OCTAL);
    let hint_text = view.text(
        cx,
        if snapshot.dialog.has_special_bits() {
            keys::sftp::PERMISSIONS_SPECIAL_HINT
        } else {
            keys::sftp::PERMISSIONS_OCTAL_HINT
        },
    );
    let column_labels = [
        view.text(cx, keys::sftp::PERMISSIONS_READ),
        view.text(cx, keys::sftp::PERMISSIONS_WRITE),
        view.text(cx, keys::sftp::PERMISSIONS_EXECUTE),
    ];
    let body = div()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(grid(view, mode, busy, &column_labels, cx))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(16.0))
                        .text_color(hsla(theme.colors.foreground, 1.0))
                        .child(octal_label),
                )
                .children(
                    view.dialog_input
                        .as_ref()
                        .and_then(|held| held.text_field(OCTAL_INPUT_ID, theme, busy)),
                )
                .child(hint(theme, hint_text)),
        )
        .children(error.map(|error| alert(theme, format!("{PERMISSIONS_DIALOG_ID}-error"), &error)))
        .into_any_element();
    let footer = footer(view, mode.is_none() || busy, cx);
    modal(
        theme,
        ModalParts {
            id: PERMISSIONS_DIALOG_ID,
            trap: false,
            trap_id: "sftp-permissions-trap",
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

/// The three scope rows, each with its read, write and execute box.
fn grid(
    view: &SftpDrawerView,
    mode: Option<u32>,
    busy: bool,
    column_labels: &[String],
    cx: &mut Context<SftpDrawerView>,
) -> Stateful<Div> {
    let theme = view.theme;
    let mut grid = div()
        .id("sftp-permissions-grid")
        .flex()
        .flex_col()
        .gap(px(6.0))
        .role(Role::Group)
        .aria_label(view.text(cx, keys::sftp::PERMISSIONS_TITLE))
        .child(
            div()
                .flex()
                .gap(px(6.0))
                .child(div().flex_grow(1.0).flex_basis(px(0.0)))
                .children(column_labels.iter().map(|label| {
                    div()
                        .w(px(64.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(11.0))
                        .text_color(hsla(theme.colors.muted_foreground, 1.0))
                        .child(label.clone())
                })),
        );
    for bits in PERMISSION_BITS {
        let scope = scope_label(bits.scope);
        let scope_text = view.text(cx, scope);
        let mut row = div().flex().items_center().gap(px(6.0)).child(
            div()
                .flex_grow(1.0)
                .flex_basis(px(0.0))
                .text_size(px(12.0))
                .text_color(hsla(theme.colors.foreground, 1.0))
                .child(scope_text),
        );
        for (access, bit) in [
            ("read", bits.read),
            ("write", bits.write),
            ("execute", bits.execute),
        ] {
            let checked = mode.is_some_and(|mode| mode & bit != 0);
            let id = format!("sftp-permissions-{}-{}", bits.scope, access);
            let label = format!(
                "{} {}",
                view.text(cx, scope),
                view.text(cx, access_label(access))
            );
            row = row.child(checkbox(theme, id, label, checked, bit, busy, cx));
        }
        grid = grid.child(row);
    }
    grid
}

/// One 16 px checkbox. A busy editor shows its state without taking clicks.
fn checkbox(
    theme: Theme,
    id: String,
    label: String,
    checked: bool,
    bit: u32,
    busy: bool,
    cx: &mut Context<SftpDrawerView>,
) -> Stateful<Div> {
    let colors = theme.colors;
    let box_id = id.clone();
    let mut button = div()
        .id(id)
        .debug_selector(move || box_id.clone())
        .w(px(64.0))
        .flex()
        .items_center()
        .justify_center()
        .role(Role::CheckBox)
        .aria_label(label)
        .aria_toggled(if checked {
            Toggled::True
        } else {
            Toggled::False
        })
        .opacity(if busy { 0.5 } else { 1.0 })
        .child(
            div()
                .size(px(BOX_SIZE))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(3.0))
                .border(px(1.0))
                .border_color(hsla(colors.border, 1.0))
                .when(checked, |checkbox| {
                    checkbox.bg(hsla(colors.primary, 1.0)).child(icon(
                        CHECK,
                        hsla(colors.primary_foreground, 1.0),
                        10.0,
                    ))
                }),
        );
    if !busy {
        button = button
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.toggle_permission_bit(bit, !checked, window, cx);
            }));
    }
    button
}

/// The Cancel and Apply buttons of the permission editor.
fn footer(view: &SftpDrawerView, disabled: bool, cx: &mut Context<SftpDrawerView>) -> Div {
    let theme = view.theme;
    let cancel_label = view.text(cx, keys::COMMON_CANCEL);
    let apply_label = view.text(cx, keys::sftp::PERMISSIONS_APPLY);
    let cancel = footer_button(
        "sftp-permissions-cancel",
        &cancel_label,
        Variant::Outline,
        false,
        theme,
    )
    .on_click(cx.listener(|this, _, window, cx| this.cancel_dialog(window, cx)));
    let mut apply = footer_button(
        "sftp-permissions-apply",
        &apply_label,
        Variant::Default,
        disabled,
        theme,
    );
    if !disabled {
        apply = apply.on_click(cx.listener(|this, _, window, cx| this.submit_dialog(window, cx)));
    }
    div().flex().gap(px(8.0)).child(cancel).child(apply)
}

fn scope_label(scope: &str) -> TranslationKey {
    match scope {
        "group" => keys::sftp::PERMISSIONS_GROUP,
        "others" => keys::sftp::PERMISSIONS_OTHERS,
        _ => keys::sftp::PERMISSIONS_OWNER,
    }
}

fn access_label(access: &str) -> TranslationKey {
    match access {
        "write" => keys::sftp::PERMISSIONS_WRITE,
        "execute" => keys::sftp::PERMISSIONS_EXECUTE,
        _ => keys::sftp::PERMISSIONS_READ,
    }
}
