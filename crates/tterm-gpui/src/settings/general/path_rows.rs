//! The read-only path rows of the General page: the program that opens an SFTP
//! file for external editing, and where ZMODEM downloads are saved.
//!
//! Each row shows the saved value or its placeholder and offers a Choose
//! button that opens the platform's file dialog. The picked path is written as
//! soon as the dialog answers, because neither row has a Save button; a
//! cancelled dialog, or an answer that outlived the page, writes nothing.
//!
//! The rows live here because `view.rs` is at its size limit.

use std::path::PathBuf;

use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, PathPromptOptions, Role, Window, div, px};
use tterm_core::config::general_file::GeneralSettingsEdit;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{FOLDER_OPEN, X};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::{FocusHandle, GeneralSetting, GeneralValues};

/// The debug selectors of the SFTP external editor row.
pub(crate) const SFTP_EXTERNAL_EDITOR_ROW_ID: &str = "settings-general-sftp-external-editor";
/// The debug selector of the external editor's Choose button.
pub(crate) const SFTP_EXTERNAL_EDITOR_CHOOSE_ID: &str =
    "settings-general-sftp-external-editor-choose";
/// The debug selector of the external editor's Clear button.
pub(crate) const SFTP_EXTERNAL_EDITOR_CLEAR_ID: &str =
    "settings-general-sftp-external-editor-clear";
/// The debug selectors of the ZMODEM download directory row.
pub(crate) const ZMODEM_DOWNLOAD_ROW_ID: &str = "settings-general-zmodem-download";
/// The debug selector of the ZMODEM download directory's Choose button.
pub(crate) const ZMODEM_DOWNLOAD_CHOOSE_ID: &str = "settings-general-zmodem-download-choose";
/// The debug selector of the ZMODEM download directory's Clear button.
pub(crate) const ZMODEM_DOWNLOAD_CLEAR_ID: &str = "settings-general-zmodem-download-clear";

/// Which path the page's one file dialog fills.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PathField {
    /// The program that opens a remote file for external editing.
    SftpExternalEditor,
    /// Where auto-detected ZMODEM downloads are saved.
    ZmodemDownloadDirectory,
}

impl PathField {
    /// The row, Choose and Clear selectors of this field.
    fn ids(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::SftpExternalEditor => (
                SFTP_EXTERNAL_EDITOR_ROW_ID,
                SFTP_EXTERNAL_EDITOR_CHOOSE_ID,
                SFTP_EXTERNAL_EDITOR_CLEAR_ID,
            ),
            Self::ZmodemDownloadDirectory => (
                ZMODEM_DOWNLOAD_ROW_ID,
                ZMODEM_DOWNLOAD_CHOOSE_ID,
                ZMODEM_DOWNLOAD_CLEAR_ID,
            ),
        }
    }

    /// Whether the dialog asks for a file rather than a directory.
    fn files(self) -> bool {
        matches!(self, Self::SftpExternalEditor)
    }

    /// Whether the dialog asks for a directory rather than a file.
    fn directories(self) -> bool {
        matches!(self, Self::ZmodemDownloadDirectory)
    }

    /// The dialog's title.
    fn prompt_key(self) -> TranslationKey {
        match self {
            Self::SftpExternalEditor => keys::general::SFTP_EXTERNAL_EDITOR_CHOOSE,
            Self::ZmodemDownloadDirectory => keys::general::ZMODEM_DOWNLOAD_DIRECTORY_CLEAR,
        }
    }

    /// The row's title, description and placeholder.
    fn label_keys(self) -> (TranslationKey, TranslationKey, TranslationKey) {
        match self {
            Self::SftpExternalEditor => (
                keys::general::SFTP_EXTERNAL_EDITOR,
                keys::general::SFTP_EXTERNAL_EDITOR_DESC,
                keys::general::SFTP_EXTERNAL_EDITOR_PLACEHOLDER,
            ),
            Self::ZmodemDownloadDirectory => (
                keys::general::ZMODEM_DOWNLOAD_DIRECTORY,
                keys::general::ZMODEM_DOWNLOAD_DIRECTORY_DESC,
                keys::general::ZMODEM_DOWNLOAD_DIRECTORY_PLACEHOLDER,
            ),
        }
    }

    /// The accessible label of the Clear button.
    fn clear_key(self) -> TranslationKey {
        match self {
            Self::SftpExternalEditor => keys::general::SFTP_EXTERNAL_EDITOR_CLEAR,
            Self::ZmodemDownloadDirectory => keys::general::ZMODEM_DOWNLOAD_DIRECTORY_CLEAR,
        }
    }

    /// The saved value this row shows.
    fn value(self, values: &GeneralValues) -> &str {
        match self {
            Self::SftpExternalEditor => &values.sftp_external_editor,
            Self::ZmodemDownloadDirectory => &values.zmodem_download_directory,
        }
    }

    /// The focus stop the settings search hands this row's result to.
    fn focus(self, page: &GeneralSetting) -> &FocusHandle {
        match self {
            Self::SftpExternalEditor => &page.sftp_external_editor_focus,
            Self::ZmodemDownloadDirectory => &page.zmodem_download_focus,
        }
    }

    /// The one-field edit that stores `value`.
    fn edit(self, value: String) -> GeneralSettingsEdit {
        match self {
            Self::SftpExternalEditor => GeneralSettingsEdit {
                sftp_external_editor: Some(value),
                ..GeneralSettingsEdit::default()
            },
            Self::ZmodemDownloadDirectory => GeneralSettingsEdit {
                zmodem_download_directory: Some(value),
                ..GeneralSettingsEdit::default()
            },
        }
    }
}

/// The one path dialog the page may have open.
///
/// A second Choose click while a dialog is open is ignored, and an answer only
/// applies to the row that opened the dialog and to the visit that opened it.
#[derive(Default)]
pub(crate) struct PathPicker {
    open: Option<PathField>,
}

impl PathPicker {
    /// Claims the dialog for `field`, or refuses because one is already open.
    fn begin(&mut self, field: PathField) -> bool {
        if self.open.is_some() {
            return false;
        }
        self.open = Some(field);
        true
    }

    /// Records an answer for `field`; a stale answer is ignored.
    fn finish(&mut self, field: PathField) -> bool {
        if self.open != Some(field) {
            return false;
        }
        self.open = None;
        true
    }

    /// Forgets any dialog still in flight, so a later visit starts clean.
    pub(super) fn reset(&mut self) {
        self.open = None;
    }

    /// Whether a dialog is open, and for which row.
    #[cfg(test)]
    pub(crate) fn open_field(&self) -> Option<PathField> {
        self.open
    }
}

impl GeneralSetting {
    /// The SFTP external editor row, above the external upload choice.
    pub(super) fn external_editor_row(
        &self,
        values: &GeneralValues,
        cx: &mut Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        self.path_row(PathField::SftpExternalEditor, values, cx)
    }

    /// The ZMODEM download directory row, under its auto-detect switch.
    pub(super) fn zmodem_download_row(
        &self,
        values: &GeneralValues,
        cx: &mut Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        self.path_row(PathField::ZmodemDownloadDirectory, values, cx)
    }

    /// A labelled row with the path display and its buttons below the text.
    fn path_row(
        &self,
        field: PathField,
        values: &GeneralValues,
        cx: &mut Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        let (label_key, description_key, placeholder_key) = field.label_keys();
        let (row_id, _, _) = field.ids();
        let value = field.value(values);
        let mut control = div()
            .mt(px(8.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .track_focus(field.focus(self))
            .child(path_display(
                self.theme,
                value,
                &self.text(cx, placeholder_key),
            ))
            .child(self.choose_button(field, cx));
        if !value.is_empty() {
            control = control.child(self.clear_button(field, cx));
        }
        div()
            .id(row_id)
            .debug_selector(move || row_id.to_string())
            .flex()
            .flex_col()
            .min_w_0()
            .child(self.field_label(self.text(cx, label_key)))
            .child(self.field_description(self.text(cx, description_key)))
            .child(control)
            .test_support()
    }

    /// The Choose button that opens the dialog for this row.
    fn choose_button(
        &self,
        field: PathField,
        cx: &mut Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        let (_, choose_id, _) = field.ids();
        let label = self.text(cx, keys::general::TERMINAL_LOGGING_CHOOSE);
        button(
            choose_id,
            "",
            Variant::Outline,
            ButtonSize::Sm,
            ButtonState {
                disabled: self.saving,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(move || choose_id.to_string())
        .role(Role::Button)
        .aria_label(label.clone())
        .on_click(cx.listener(move |this, _, window, cx| this.pick_path(field, window, cx)))
        .action_icon_if(
            !self.saving,
            FOLDER_OPEN,
            hsla(self.theme.colors.foreground, 1.0),
            14.0,
        )
        .child(label)
        .test_support()
    }

    /// The Clear button that empties the row, shown only for a saved value.
    fn clear_button(&self, field: PathField, cx: &mut Context<Self>) -> impl gpui_kit::IntoElement {
        let (_, _, clear_id) = field.ids();
        let label = self.text(cx, field.clear_key());
        button(
            clear_id,
            "",
            Variant::Ghost,
            ButtonSize::IconSm,
            ButtonState {
                disabled: self.saving,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(move || clear_id.to_string())
        .role(Role::Button)
        .aria_label(label)
        .on_click(cx.listener(move |this, _, _, cx| this.save_path(field, String::new(), cx)))
        .action_icon_if(
            !self.saving,
            X,
            hsla(self.theme.colors.muted_foreground, 1.0),
            14.0,
        )
        .test_support()
    }

    /// Opens the platform's dialog for one row.
    ///
    /// Nothing is written until the dialog answers, and a write in flight keeps
    /// the page from asking for another path.
    fn pick_path(&mut self, field: PathField, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving || !self.picker.begin(field) {
            return;
        }
        let prompt = self.text(cx, field.prompt_key());
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: field.files(),
            directories: field.directories(),
            multiple: false,
            prompt: Some(prompt.into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let selected = match receiver.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                _ => None,
            };
            let _ = cx.update(|_, app| {
                let _ = this.update(app, |this, cx| this.finish_path_pick(field, selected, cx));
            });
        })
        .detach();
    }

    /// Writes the path a dialog answered with, unless the answer is stale.
    fn finish_path_pick(
        &mut self,
        field: PathField,
        selected: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        if !self.picker.finish(field) {
            return;
        }
        // Cancelling the dialog, and a write that started while it was open,
        // both leave the saved path alone.
        let Some(path) = selected else {
            return;
        };
        let value = path.to_string_lossy().into_owned();
        if value.is_empty() || self.saving {
            return;
        }
        self.save_path(field, value, cx);
    }

    /// Saves one row's path through the shared General settings write.
    fn save_path(&mut self, field: PathField, value: String, cx: &mut Context<Self>) {
        self.save_edit(field.edit(value), cx);
    }
}

/// The bordered, monospace display of a saved path or its placeholder.
fn path_display(theme: Theme, value: &str, placeholder: &str) -> Div {
    let colors = theme.colors;
    let empty = value.is_empty();
    div()
        .flex_1()
        .min_w_0()
        .h(px(32.0))
        .px(px(10.0))
        .flex()
        .items_center()
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.input, 1.0))
        .font_family("monospace")
        .text_size(px(12.0))
        .text_color(hsla(
            if empty {
                colors.muted_foreground
            } else {
                colors.foreground
            },
            1.0,
        ))
        .truncate()
        .child(if empty {
            placeholder.to_string()
        } else {
            value.to_string()
        })
}

/// Test access to the rows' saved values and their pending dialog.
#[cfg(test)]
impl GeneralSetting {
    /// The saved path one row shows.
    pub(crate) fn path_value(&self, field: PathField, cx: &gpui_kit::App) -> String {
        field.value(&self.values(cx)).to_string()
    }

    /// Whether a path dialog is open, and for which row.
    pub(crate) fn path_picker_open(&self) -> Option<PathField> {
        self.picker.open_field()
    }
}
