//! The built-in remote file editor, from `src/components/RemoteFileEditor.tsx`.
//!
//! The editor is a large card over the whole window rather than a panel of the
//! drawer, so a long file keeps the height it needs. Its header names the file
//! and says whether the server has its text; its body is the code editor; and a
//! close that would drop unsaved changes asks first, below the code.

use gpui_kit::component::input::Editor;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Div, FontWeight, KeyDownEvent, Role, Stateful, div, px, relative,
};
use tterm_core::i18n::keys;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::dialog::presentation::OVERLAY_OPACITY;
use tterm_ui::components::icons::{ROTATE_CCW, SAVE, X, icon};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::super::dialog_state::SftpDialogState;
use super::super::edit_state::{RemoteFileEditState, RemoteFileEditStatus};
use super::super::panel::{DrawerSnapshot, SftpDrawerView};
use super::{REMOTE_EDIT_DIALOG_ID, REMOTE_EDIT_EDITOR_ID};

/// The card's preferred size; the window's own size caps both.
const CARD_WIDTH: f32 = 900.0;
const CARD_HEIGHT: f32 = 620.0;
const CARD_MAX_WIDTH: f32 = 0.92;
const CARD_MAX_HEIGHT: f32 = 0.86;
const ICON_SIZE: f32 = 14.0;
const CODE_TEXT_SIZE: f32 = 13.0;
const BADGE_TEXT: f32 = 11.0;

/// The highlight language an editor is opened with, judged by the file's
/// suffix. An unknown or absent suffix leaves the text unhighlighted.
pub(super) fn language_for(file_name: &str) -> &'static str {
    let lower = file_name.to_lowercase();
    let Some((_, extension)) = lower.rsplit_once('.') else {
        return "";
    };
    match extension {
        "rs" => "rust",
        "ts" | "tsx" => "typescript",
        "js" | "jsx" | "mjs" | "cjs" => "javascript",
        "json" => "json",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        "sh" | "bash" | "zsh" => "bash",
        "py" => "python",
        "md" | "markdown" => "markdown",
        "html" | "htm" => "html",
        "css" => "css",
        _ => "",
    }
}

/// Whether the save button may write the file: it needs changes the server
/// does not have and a version to write over.
fn can_save(edit: &RemoteFileEditState) -> bool {
    edit.is_dirty() && !edit.loading && !edit.saving && edit.baseline.is_some()
}

/// The built-in editor for the file the dialog names.
pub(super) fn render(
    view: &mut SftpDrawerView,
    snapshot: &DrawerSnapshot,
    cx: &mut Context<SftpDrawerView>,
) -> AnyElement {
    let SftpDialogState::RemoteFileEdit(edit) = &snapshot.dialog else {
        return div().into_any_element();
    };
    let theme = view.theme;
    let colors = theme.colors;
    let error = edit.error.clone();
    let confirm_close = edit.confirm_close;
    let loading = edit.loading;
    let save_allowed = can_save(edit);
    let card = div()
        .id(REMOTE_EDIT_DIALOG_ID)
        .debug_selector(|| REMOTE_EDIT_DIALOG_ID.to_string())
        .relative()
        .w(px(CARD_WIDTH))
        .max_w(relative(CARD_MAX_WIDTH))
        .h(px(CARD_HEIGHT))
        .max_h(relative(CARD_MAX_HEIGHT))
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(px(8.0))
        .border(px(1.0))
        .border_color(hsla(colors.border, 1.0))
        .bg(hsla(colors.background, 1.0))
        .text_color(hsla(colors.foreground, 1.0))
        .child(header(view, edit, save_allowed, cx))
        .children(error.map(|message| error_strip(theme, message)))
        .child(body(view, loading, cx))
        .children(confirm_close.then(|| close_guard(view, cx)))
        .child(
            // The anchor registers the card's focus handle, so Escape reaches
            // the drawer while the file is still loading and has no editor.
            div()
                .size(px(0.0))
                .flex_none()
                .track_focus(&view.dialog_focus),
        );
    div()
        .absolute()
        .inset_0()
        .occlude()
        .bg(hsla(colors.background, 1.0).opacity(OVERLAY_OPACITY))
        .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            SftpDrawerView::dialog_key(this, event, window, cx);
        }))
        .child(
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(card),
        )
        .into_any_element()
}

/// The band that shows why the last load or save failed.
fn error_strip(theme: Theme, message: String) -> Stateful<Div> {
    let colors = theme.colors;
    div()
        .id(format!("{REMOTE_EDIT_DIALOG_ID}-error"))
        .debug_selector(move || format!("{REMOTE_EDIT_DIALOG_ID}-error"))
        .flex_none()
        .role(Role::Alert)
        .px(px(16.0))
        .py(px(8.0))
        .border_b(px(1.0))
        .border_color(hsla(colors.border, 1.0))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(hsla(colors.destructive, 1.0))
        .child(message)
}

/// The file's name, path and state, and the buttons that act on it.
fn header(
    view: &SftpDrawerView,
    edit: &RemoteFileEditState,
    save_allowed: bool,
    cx: &mut Context<SftpDrawerView>,
) -> Div {
    let theme = view.theme;
    let colors = theme.colors;
    let title = div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .flex_1()
        .min_w(px(0.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .truncate()
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .font_weight(FontWeight(600.0))
                        .child(edit.file_name.clone()),
                )
                .children(edit.as_root.then(|| {
                    div()
                        .flex_none()
                        .px(px(6.0))
                        .rounded(px(4.0))
                        .bg(hsla(colors.destructive, 0.15))
                        .text_size(px(BADGE_TEXT))
                        .font_weight(FontWeight(600.0))
                        .text_color(hsla(colors.destructive, 1.0))
                        .child(view.text(cx, keys::sftp::REMOTE_EDITOR_AS_ROOT))
                })),
        )
        .child(
            div()
                .truncate()
                .text_size(px(11.0))
                .line_height(px(15.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(edit.path.clone()),
        );
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .px(px(16.0))
        .py(px(10.0))
        .border_b(px(1.0))
        .border_color(hsla(colors.border, 1.0))
        .child(title)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(status_pill(view, edit, cx))
                .child(reload_button(view, edit.loading, cx))
                .child(save_button(view, save_allowed, cx))
                .child(close_button(view, cx)),
        )
}

/// The line that says whether the server has what the editor holds.
fn status_pill(
    view: &SftpDrawerView,
    edit: &RemoteFileEditState,
    cx: &mut Context<SftpDrawerView>,
) -> Stateful<Div> {
    let colors = view.theme.colors;
    let (text, color) = match edit.status() {
        RemoteFileEditStatus::Saving => (
            view.text(cx, keys::sftp::REMOTE_EDITOR_SAVING),
            colors.primary,
        ),
        RemoteFileEditStatus::Loading => (
            view.text(cx, keys::sftp::REMOTE_EDITOR_LOADING_SHORT),
            colors.muted_foreground,
        ),
        RemoteFileEditStatus::Dirty => (
            view.text(cx, keys::sftp::REMOTE_EDITOR_UNSAVED),
            colors.warning,
        ),
        RemoteFileEditStatus::Saved => (
            view.text(cx, keys::sftp::REMOTE_EDITOR_SAVED),
            colors.success,
        ),
    };
    div()
        .id("sftp-remote-edit-status")
        .debug_selector(|| "sftp-remote-edit-status".to_owned())
        .flex_none()
        .min_w(px(84.0))
        .flex()
        .justify_end()
        .text_size(px(12.0))
        .text_color(hsla(color, 1.0))
        .child(text)
}

/// The button that reads the file again.
fn reload_button(
    view: &SftpDrawerView,
    loading: bool,
    cx: &mut Context<SftpDrawerView>,
) -> Stateful<Div> {
    let colors = view.theme.colors;
    let label = view.text(cx, keys::sftp::REMOTE_EDITOR_RELOAD);
    let reload = header_button(
        view,
        "sftp-remote-edit-reload",
        &label,
        Variant::Outline,
        loading,
    )
    .role(Role::Button)
    .aria_label(label)
    .child(icon(ROTATE_CCW, hsla(colors.foreground, 1.0), ICON_SIZE));
    if loading {
        return reload;
    }
    reload
        .cursor_pointer()
        .on_click(cx.listener(|this, _, window, cx| {
            this.reload_remote_file_edit(window, cx);
        }))
}

/// The button that writes the file back to the server.
fn save_button(
    view: &SftpDrawerView,
    save_allowed: bool,
    cx: &mut Context<SftpDrawerView>,
) -> Stateful<Div> {
    let colors = view.theme.colors;
    let label = view.text(cx, keys::sftp::REMOTE_EDITOR_SAVE);
    let save = header_button(
        view,
        "sftp-remote-edit-save",
        &label,
        Variant::Default,
        !save_allowed,
    )
    .role(Role::Button)
    .aria_label(label)
    .child(icon(SAVE, hsla(colors.primary_foreground, 1.0), ICON_SIZE));
    if !save_allowed {
        return save;
    }
    save.cursor_pointer()
        .on_click(cx.listener(|this, _, window, cx| {
            this.save_remote_file_edit(window, cx);
        }))
}

/// The button that asks to close the editor.
fn close_button(view: &SftpDrawerView, cx: &mut Context<SftpDrawerView>) -> Stateful<Div> {
    let colors = view.theme.colors;
    let label = view.text(cx, keys::sftp::CLOSE);
    header_button(view, "sftp-remote-edit-close", "", Variant::Ghost, false)
        .role(Role::Button)
        .aria_label(label)
        .cursor_pointer()
        .on_click(cx.listener(|this, _, window, cx| {
            this.request_close_remote_file_edit(window, cx);
        }))
        .child(icon(X, hsla(colors.foreground, 1.0), ICON_SIZE))
}

/// One header button, faded while it does nothing.
fn header_button(
    view: &SftpDrawerView,
    id: &'static str,
    label: &str,
    variant: Variant,
    disabled: bool,
) -> Stateful<Div> {
    button(
        id,
        label.to_owned(),
        variant,
        ButtonSize::Sm,
        ButtonState {
            disabled,
            ..ButtonState::default()
        },
        view.theme,
    )
    .debug_selector(move || id.to_string())
    .opacity(if disabled { 0.5 } else { 1.0 })
}

/// The loading line, or the code itself.
fn body(view: &SftpDrawerView, loading: bool, cx: &mut Context<SftpDrawerView>) -> Div {
    let colors = view.theme.colors;
    let body = div().min_h(px(0.0)).flex_1().flex().flex_col();
    if loading {
        return body.items_center().justify_center().child(
            div()
                .text_size(px(CODE_TEXT_SIZE))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(view.text(cx, keys::sftp::REMOTE_EDITOR_LOADING)),
        );
    }
    let Some(editor) = view
        .dialog_input
        .as_ref()
        .and_then(|held| held.code_editor())
    else {
        return body;
    };
    body.child(
        div()
            .id(REMOTE_EDIT_EDITOR_ID)
            .debug_selector(|| REMOTE_EDIT_EDITOR_ID.to_string())
            .flex_1()
            .min_h(px(0.0))
            .child(
                Editor::new(editor)
                    .size_full()
                    .appearance(false)
                    .text_size(px(CODE_TEXT_SIZE)),
            ),
    )
}

/// The question a close asks while the file holds changes the server does
/// not have.
fn close_guard(view: &SftpDrawerView, cx: &mut Context<SftpDrawerView>) -> Stateful<Div> {
    let theme = view.theme;
    let colors = theme.colors;
    let title = view.text(cx, keys::sftp::REMOTE_EDITOR_CLOSE_UNSAVED_TITLE);
    let description = view.text(cx, keys::sftp::REMOTE_EDITOR_CLOSE_UNSAVED_DESCRIPTION);
    let cancel_label = view.text(cx, keys::COMMON_CANCEL);
    let discard_label = view.text(cx, keys::sftp::REMOTE_EDITOR_CLOSE_UNSAVED_CONFIRM);
    let cancel = button(
        "sftp-remote-edit-keep",
        cancel_label.clone(),
        Variant::Outline,
        ButtonSize::Sm,
        ButtonState::default(),
        theme,
    )
    .debug_selector(|| "sftp-remote-edit-keep".to_owned())
    .role(Role::Button)
    .aria_label(cancel_label)
    .cursor_pointer()
    .on_click(cx.listener(|this, _, window, cx| {
        this.cancel_close_remote_file_edit(window, cx);
    }));
    let discard = button(
        "sftp-remote-edit-discard",
        discard_label.clone(),
        Variant::Destructive,
        ButtonSize::Sm,
        ButtonState::default(),
        theme,
    )
    .debug_selector(|| "sftp-remote-edit-discard".to_owned())
    .role(Role::Button)
    .aria_label(discard_label)
    .cursor_pointer()
    .on_click(cx.listener(|this, _, window, cx| {
        this.confirm_close_remote_file_edit(window, cx);
    }));
    div()
        .id("sftp-remote-edit-close-guard")
        .debug_selector(|| "sftp-remote-edit-close-guard".to_owned())
        .flex_none()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .px(px(16.0))
        .py(px(10.0))
        .border_t(px(1.0))
        .border_color(hsla(colors.border, 1.0))
        .bg(hsla(colors.warning, 0.12))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .flex_1()
                .min_w(px(0.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight(600.0))
                        .text_color(hsla(colors.warning_foreground, 1.0))
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .line_height(px(15.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(description),
                ),
        )
        .child(div().flex().gap(px(8.0)).child(cancel).child(discard))
}

#[cfg(test)]
mod tests {
    use super::language_for;

    #[test]
    fn the_editor_opens_files_in_the_language_their_suffix_names() {
        assert_eq!(language_for("main.rs"), "rust");
        assert_eq!(language_for("App.TSX"), "typescript");
        assert_eq!(language_for("index.jsx"), "javascript");
        assert_eq!(language_for("package.json"), "json");
        assert_eq!(language_for("Cargo.toml"), "toml");
        assert_eq!(language_for("compose.yml"), "yaml");
        assert_eq!(language_for("deploy.zsh"), "bash");
        assert_eq!(language_for("README.md"), "markdown");
    }

    #[test]
    fn a_name_without_a_known_suffix_stays_unhighlighted() {
        assert_eq!(language_for("Makefile"), "");
        assert_eq!(language_for("notes.txt"), "");
        assert_eq!(language_for(".bashrc"), "");
    }
}
