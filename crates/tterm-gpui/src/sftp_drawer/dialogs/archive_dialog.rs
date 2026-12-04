//! The compress and extract prompts, from
//! `src/components/SftpDrawer/SftpArchiveDialog.tsx`.
//!
//! Both prompts are drawn from the controller's dialog state, so the archive
//! the footer button asks for is always the one the fields describe. Choosing
//! another format renames the archive the way the WebView's select does: the
//! previous format's suffix becomes the new one.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, Role, Stateful, Toggled, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;
use tterm_core::sftp::internal::api::archive::ArchiveFormat;
use tterm_core::sftp::view::archive::{COMPRESS_FORMATS, compress_extension};
use tterm_ui::components::button::Variant;
use tterm_ui::tokens::gpui::hsla;

use super::super::dialog_state::SftpDialogState;
use super::super::panel::{DrawerSnapshot, SftpDrawerView};
use super::shell::{ModalParts, alert, field_label, footer_button, modal};
use super::{COMPRESS_DIALOG_ID, COMPRESS_INPUT_ID, EXTRACT_DIALOG_ID, EXTRACT_INPUT_ID};

const BOX_SIZE: f32 = 16.0;
const PILL_HEIGHT: f32 = 28.0;

/// The prompt that names the archive the selected entries go into.
pub(super) fn compress(
    view: &mut SftpDrawerView,
    snapshot: &DrawerSnapshot,
    cx: &mut Context<SftpDrawerView>,
) -> AnyElement {
    let SftpDialogState::ArchiveCompress {
        entries,
        directory,
        name,
        format,
        submitting,
        error,
    } = &snapshot.dialog
    else {
        return div().into_any_element();
    };
    let theme = view.theme;
    let busy = *submitting;
    let error = error.clone();
    let format = *format;
    let disabled = busy || name.trim().is_empty();
    let count = entries.len();
    let description = view.text_with(
        cx,
        keys::sftp::ARCHIVE_COMPRESS_DESCRIPTION,
        Some(count),
        &[("folder", ArgumentValue::Text(directory))],
    );
    let title = view.text(cx, keys::sftp::ARCHIVE_COMPRESS_TITLE);
    let name_label = view.text(cx, keys::sftp::ARCHIVE_NAME_LABEL);
    let format_label = view.text(cx, keys::sftp::ARCHIVE_FORMAT_LABEL);
    let body = div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(
            div()
                .flex()
                .flex_col()
                .child(field_label(theme, name_label))
                .children(
                    view.dialog_input
                        .as_ref()
                        .and_then(|held| held.text_field(COMPRESS_INPUT_ID, theme, busy)),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .child(field_label(theme, format_label))
                .child(formats(view, format, busy, cx)),
        )
        .children(error.map(|error| alert(theme, format!("{COMPRESS_DIALOG_ID}-error"), &error)))
        .into_any_element();
    let footer = compress_footer(view, disabled, cx);
    modal(
        theme,
        ModalParts {
            id: COMPRESS_DIALOG_ID,
            trap: false,
            trap_id: "sftp-compress-trap",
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

/// The five formats, each a pill that renames the archive it selects.
fn formats(
    view: &SftpDrawerView,
    selected: ArchiveFormat,
    busy: bool,
    cx: &mut Context<SftpDrawerView>,
) -> Stateful<Div> {
    let theme = view.theme;
    let colors = theme.colors;
    let mut group = div()
        .id("sftp-archive-formats")
        .flex()
        .flex_wrap()
        .gap(px(6.0))
        .role(Role::Group)
        .aria_label(view.text(cx, keys::sftp::ARCHIVE_FORMAT_LABEL));
    for (index, format) in COMPRESS_FORMATS.into_iter().enumerate() {
        let chosen = format == selected;
        let id = format!("sftp-archive-format-{index}");
        let label = compress_extension(format).unwrap_or("");
        let debug_id = id.clone();
        let aria = label.to_owned();
        let mut pill = div()
            .id(id)
            .debug_selector(move || debug_id.clone())
            .h(px(PILL_HEIGHT))
            .flex()
            .items_center()
            .px(px(10.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(if chosen { colors.ring } else { colors.border }, 1.0))
            .text_size(px(12.0))
            .text_color(hsla(colors.foreground, 1.0))
            .role(Role::Button)
            .aria_selected(chosen)
            .aria_label(aria)
            .opacity(if busy { 0.5 } else { 1.0 })
            .when(chosen, |pill| pill.bg(hsla(colors.primary, 0.12)))
            .when(!chosen && !busy, |pill| {
                pill.hover(move |style| style.bg(hsla(colors.muted, 1.0)))
            })
            .child(label.to_owned());
        if !busy {
            pill =
                pill.cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.set_archive_format(format, window, cx)
                    }));
        }
        group = group.child(pill);
    }
    group
}

/// The Cancel and Compress buttons.
fn compress_footer(view: &SftpDrawerView, disabled: bool, cx: &mut Context<SftpDrawerView>) -> Div {
    let theme = view.theme;
    let cancel_label = view.text(cx, keys::COMMON_CANCEL);
    let compress_label = view.text(cx, keys::sftp::ARCHIVE_COMPRESS);
    let cancel = footer_button(
        "sftp-compress-cancel",
        &cancel_label,
        Variant::Outline,
        false,
        theme,
    )
    .on_click(cx.listener(|this, _, window, cx| this.cancel_dialog(window, cx)));
    let mut compress = footer_button(
        "sftp-compress-confirm",
        &compress_label,
        Variant::Default,
        disabled,
        theme,
    );
    if !disabled {
        compress =
            compress.on_click(cx.listener(|this, _, window, cx| this.submit_compress(window, cx)));
    }
    div().flex().gap(px(8.0)).child(cancel).child(compress)
}

/// The prompt that asks where the selected archive unpacks.
pub(super) fn extract(
    view: &mut SftpDrawerView,
    snapshot: &DrawerSnapshot,
    cx: &mut Context<SftpDrawerView>,
) -> AnyElement {
    let SftpDialogState::ArchiveExtract {
        entry,
        destination,
        overwrite,
        submitting,
        error,
    } = &snapshot.dialog
    else {
        return div().into_any_element();
    };
    let theme = view.theme;
    let busy = *submitting;
    let error = error.clone();
    let overwrite = *overwrite;
    let disabled = busy || destination.trim().is_empty();
    let title = view.text_with(
        cx,
        keys::sftp::ARCHIVE_EXTRACT_TITLE,
        None,
        &[("name", ArgumentValue::Text(&entry.name))],
    );
    let description = view.text(cx, keys::sftp::ARCHIVE_EXTRACT_DESCRIPTION);
    let destination_label = view.text(cx, keys::sftp::ARCHIVE_DESTINATION_LABEL);
    let body = div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(
            div()
                .flex()
                .flex_col()
                .child(field_label(theme, destination_label))
                .children(view.dialog_input.as_ref().and_then(|held| {
                    held.text_field(EXTRACT_INPUT_ID, theme, busy)
                        .map(|field| field.font_family("monospace"))
                })),
        )
        .child(overwrite_row(view, overwrite, busy, cx))
        .children(error.map(|error| alert(theme, format!("{EXTRACT_DIALOG_ID}-error"), &error)))
        .into_any_element();
    let footer = extract_footer(view, disabled, cx);
    modal(
        theme,
        ModalParts {
            id: EXTRACT_DIALOG_ID,
            trap: false,
            trap_id: "sftp-extract-trap",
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

/// The replace-existing-files checkbox.
fn overwrite_row(
    view: &SftpDrawerView,
    checked: bool,
    busy: bool,
    cx: &mut Context<SftpDrawerView>,
) -> Stateful<Div> {
    let theme = view.theme;
    let colors = theme.colors;
    let label = view.text(cx, keys::sftp::ARCHIVE_OVERWRITE);
    let mut row = div()
        .id("sftp-extract-overwrite")
        .debug_selector(|| "sftp-extract-overwrite".to_owned())
        .flex()
        .items_center()
        .gap(px(8.0))
        .role(Role::CheckBox)
        .aria_label(label.clone())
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
                    checkbox
                        .bg(hsla(colors.primary, 1.0))
                        .text_color(hsla(colors.primary_foreground, 1.0))
                        .child("✓")
                }),
        )
        .child(
            div()
                .text_size(px(12.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.foreground, 1.0))
                .child(label),
        );
    if !busy {
        row = row
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.set_extract_overwrite(!checked, cx)));
    }
    row
}

/// The Cancel and Extract buttons.
fn extract_footer(view: &SftpDrawerView, disabled: bool, cx: &mut Context<SftpDrawerView>) -> Div {
    let theme = view.theme;
    let cancel_label = view.text(cx, keys::COMMON_CANCEL);
    let extract_label = view.text(cx, keys::sftp::ARCHIVE_EXTRACT);
    let cancel = footer_button(
        "sftp-extract-cancel",
        &cancel_label,
        Variant::Outline,
        false,
        theme,
    )
    .on_click(cx.listener(|this, _, window, cx| this.cancel_dialog(window, cx)));
    let mut extract = footer_button(
        "sftp-extract-confirm",
        &extract_label,
        Variant::Default,
        disabled,
        theme,
    );
    if !disabled {
        extract =
            extract.on_click(cx.listener(|this, _, window, cx| this.submit_extract(window, cx)));
    }
    div().flex().gap(px(8.0)).child(cancel).child(extract)
}
