//! The theme import modal.
//!
//! The dialog mirrors `src/components/ThemeImportDialog.tsx`: the user pastes
//! a theme file or picks one, the dialog parses it live, previews the scheme
//! (or every scheme of a multi-scheme file) and saves all of them in one
//! batch. The parse keeps the derived interface colours, so the preview and
//! the scheme rows never recompute on a frame.
//!
//! Escape closes the dialog unless its write is running, and the page puts the
//! keyboard back where it was. The dialog reports the ids it created through
//! [`ThemeImportDialogEvent`]; the page applies the first one and closes the
//! modal, exactly like the reference handoff does.

use std::path::PathBuf;

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, IntoElement,
    KeyDownEvent, PathPromptOptions, Subscription, Window,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::theme::types::CustomTheme;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use self::file::ThemeFilePicker;
use self::source::{ImportedTheme, ParseOutcome};
use super::ThemeSettingEvent;
use crate::config_state::ConfigState;
use crate::locale::Locale;

pub(super) mod file;
pub(super) mod source;
#[cfg(test)]
mod tests;
mod view;

/// The dialog and its controls, as the tests look them up.
pub(crate) const IMPORT_DIALOG_ID: &str = "settings-theme-import-dialog";
pub(crate) const IMPORT_TRAP_ID: &str = "settings-theme-import-trap";
pub(crate) const IMPORT_TITLE_ID: &str = "settings-theme-import-title";
pub(crate) const IMPORT_CLOSE_ID: &str = "settings-theme-import-close";
pub(crate) const IMPORT_DESCRIPTION_ID: &str = "settings-theme-import-description";
pub(crate) const IMPORT_CHOOSE_FILE_ID: &str = "settings-theme-import-choose-file";
pub(crate) const IMPORT_FILE_NAME_ID: &str = "settings-theme-import-file-name";
pub(crate) const IMPORT_TEXT_ID: &str = "settings-theme-import-text";
pub(crate) const IMPORT_ERROR_ID: &str = "settings-theme-import-error";
pub(crate) const IMPORT_DETECTED_ID: &str = "settings-theme-import-detected";
pub(crate) const IMPORT_NAME_ID: &str = "settings-theme-import-name";
pub(crate) const IMPORT_LIST_ID: &str = "settings-theme-import-list";
pub(crate) const IMPORT_PREVIEW_ID: &str = "settings-theme-import-preview";
pub(crate) const IMPORT_PREVIEW_EMPTY_ID: &str = "settings-theme-import-preview-empty";
pub(crate) const IMPORT_SAVE_ERROR_ID: &str = "settings-theme-import-save-error";
pub(crate) const IMPORT_CANCEL_ID: &str = "settings-theme-import-cancel";
pub(crate) const IMPORT_CONFIRM_ID: &str = "settings-theme-import-confirm";

/// The debug selector prefix of one scheme row.
pub(crate) const IMPORT_ROW_PREFIX: &str = "settings-theme-import-row-";

/// The multi-line field's placeholder, the shape of a Ghostty theme.
const SOURCE_PLACEHOLDER: &str = "palette = 0=#21222c\npalette = 1=#ff5555\n…\n\
background = #282a36\nforeground = #f8f8f2";

/// What the dialog tells the page that owns it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ThemeImportDialogEvent {
    /// The dialog finished. `imported` holds the created theme ids, empty when
    /// the user cancelled or closed it.
    Close { imported: Vec<String> },
}

/// Everything the dialog needs when the page opens it.
pub(crate) struct ThemeImportDialogStart {
    pub(crate) config: Entity<ConfigState>,
    pub(crate) locale: Entity<Locale>,
    /// The page's palette, which draws the dialog and its preview frame.
    pub(crate) theme: Theme,
    /// The focus the page had, which Escape puts back.
    pub(crate) return_focus: FocusHandle,
    /// The file dialog and the reading it returns.
    pub(crate) picker: ThemeFilePicker,
}

/// The theme import modal.
pub(crate) struct ThemeImportDialog {
    pub(super) config: Entity<ConfigState>,
    pub(super) locale: Entity<Locale>,
    pub(super) theme: Theme,
    /// The pasted or picked theme text.
    pub(super) source_input: Entity<TextareaState>,
    /// The picked file's name, which names a scheme the file leaves unnamed.
    pub(super) file_name: Option<String>,
    /// The editable name of a single-scheme file.
    pub(super) name_input: Entity<InputState>,
    pub(super) name: String,
    /// The parsed file, recomputed whenever the text or the file changes.
    pub(super) parsed: Option<ParseOutcome>,
    /// The scheme the preview shows, out of a multi-scheme file.
    pub(super) selected_index: usize,
    pub(super) saving: bool,
    /// Why the picked file could not be read.
    pub(super) file_error: Option<String>,
    /// The inline message a failed write leaves behind.
    pub(super) save_error: Option<String>,
    pub(super) focus: FocusHandle,
    /// The scheme list's focus, which its arrow keys move.
    pub(super) list_focus: FocusHandle,
    pub(super) return_focus: FocusHandle,
    picker: ThemeFilePicker,
    /// Whether the platform's file dialog is open.
    picking: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ThemeImportDialogEvent> for ThemeImportDialog {}

impl ThemeImportDialog {
    /// Builds the dialog and focuses its paste field.
    pub(crate) fn new(
        start: ThemeImportDialogStart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let source_input = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx);
            state.set_placeholder(SOURCE_PLACEHOLDER, window, cx);
            state
        });
        let name_input = cx.new(|cx| InputState::new(window, cx));
        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe_in(
            &source_input,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.reparse(window, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &name_input,
            window,
            |this, field, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.name = field.read(cx).value().to_string();
                    cx.notify();
                }
            },
        ));
        let dialog = Self {
            config: start.config,
            locale: start.locale,
            theme: start.theme.with_card_alpha(1.0),
            source_input: source_input.clone(),
            file_name: None,
            name_input,
            name: String::new(),
            parsed: None,
            selected_index: 0,
            saving: false,
            file_error: None,
            save_error: None,
            focus: cx.focus_handle(),
            list_focus: cx.focus_handle(),
            return_focus: start.return_focus,
            picker: start.picker,
            picking: false,
            _subscriptions: subscriptions,
        };
        source_input.update(cx, |state, cx| state.focus(window, cx));
        dialog
    }

    /// Whether the saving write is still running.
    pub(crate) fn is_saving(&self) -> bool {
        self.saving
    }

    /// Whether the platform's file dialog is open.
    pub(crate) fn is_picking(&self) -> bool {
        self.picking
    }

    /// The focus the modal traps and gives back to the page.
    pub(crate) fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// Replaces the page palette the dialog paints with.
    pub(crate) fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        let theme = theme.with_card_alpha(1.0);
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        cx.notify();
    }

    /// Every scheme of the parsed file.
    pub(super) fn themes(&self) -> &[ImportedTheme] {
        self.parsed
            .as_ref()
            .and_then(|outcome| outcome.as_ref().ok())
            .map_or(&[], |parsed| parsed.themes.as_slice())
    }

    /// The scheme the preview shows.
    pub(super) fn previewed(&self) -> Option<&ImportedTheme> {
        let index = source::clamped_index(self.selected_index, self.themes().len())?;
        self.themes().get(index)
    }

    /// Whether the parse found more than one scheme.
    pub(super) fn is_multi(&self) -> bool {
        self.themes().len() > 1
    }

    /// Whether Import writes: a write is not running, a scheme is parsed and a
    /// single-scheme file has a name.
    pub(crate) fn can_import(&self) -> bool {
        let count = self.themes().len();
        if self.saving || count == 0 {
            return false;
        }
        count != 1 || source::name_is_valid(&self.name)
    }

    /// The banner a failed parse or a failed read shows.
    pub(super) fn error_text(&self, cx: &App) -> Option<String> {
        if let Some(error) = &self.file_error {
            return Some(error.clone());
        }
        match self.parsed.as_ref() {
            Some(Err(error)) => Some(source::error_message(self.locale.read(cx), error)),
            _ => None,
        }
    }

    /// Reparses the field after the text or the file changed.
    fn reparse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.source_input.read(cx).value().to_string();
        let file_name = self.file_name.clone().unwrap_or_default();
        self.parsed = source::parse_source(&text, &file_name);
        self.file_error = None;
        self.save_error = None;
        self.selected_index = 0;
        self.sync_name_input(window, cx);
        cx.notify();
    }

    /// Keeps the Name field on the only scheme of a single-scheme file.
    fn sync_name_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = match self.parsed.as_ref() {
            Some(Ok(parsed)) if parsed.themes.len() == 1 => parsed.themes[0].name.clone(),
            _ => String::new(),
        };
        self.name = name.clone();
        self.name_input
            .update(cx, |state, cx| state.set_value(name, window, cx));
    }

    /// Opens the platform's file dialog.
    ///
    /// There is no extension filter: a Ghostty theme file has no extension.
    pub(super) fn choose_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving || self.picking {
            return;
        }
        let prompt = self.text(cx, keys::theme_editor::THEME_IMPORT_CHOOSE_FILE);
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        self.picking = true;
        let picker = self.picker.clone();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let selected = match receiver.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                _ => None,
            };
            let Some(path) = selected else {
                let _ = cx.update(|_, app| {
                    let _ = this.update(app, |this, cx| this.finish_cancel_pick(cx));
                });
                return;
            };
            let file_path = path.clone();
            // Reading happens on a background thread, so a large settings file
            // never stalls the frame. The reader is the picker's seam.
            let read = cx
                .background_executor()
                .spawn(async move { picker.read(&file_path) });
            let result = read.await;
            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| this.apply_pick(path, result, window, cx));
            });
        })
        .detach();
    }

    /// Records that the dialog closed without a file, so it may open again.
    fn finish_cancel_pick(&mut self, cx: &mut Context<Self>) {
        self.picking = false;
        cx.notify();
    }

    /// Puts a picked file's text in the field and parses it.
    fn apply_pick(
        &mut self,
        path: PathBuf,
        result: Result<String, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.picking = false;
        match result {
            Ok(text) => {
                self.file_name = file::fallback_file_name(&path);
                self.source_input
                    .update(cx, |state, cx| state.set_value(text, window, cx));
                self.reparse(window, cx);
            }
            Err(error) => {
                self.file_error = Some(error);
                cx.notify();
            }
        }
    }

    /// Saves every parsed scheme as one batch and reports the created ids.
    pub(super) fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_import() {
            return;
        }
        let Some(parsed) = self
            .parsed
            .as_ref()
            .and_then(|outcome| outcome.as_ref().ok())
        else {
            return;
        };
        let description = source::imported_from(self.locale.read(cx), parsed.format);
        let single_name = (parsed.themes.len() == 1).then(|| self.name.trim().to_string());
        let planned = source::new_custom_themes(
            &parsed.themes,
            single_name.as_deref(),
            &description,
            now_millis(),
        );
        self.saving = true;
        self.save_error = None;
        cx.notify();
        let config = self.config.clone();
        let task = config.update(cx, |config, cx| config.create_custom_themes(planned, cx));
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| this.finish_import(result, window, cx));
            });
        })
        .detach();
    }

    fn finish_import(
        &mut self,
        result: Result<Vec<CustomTheme>, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(created) => {
                let imported = created.into_iter().map(|theme| theme.id).collect();
                self.return_focus.focus(window, cx);
                cx.emit(ThemeImportDialogEvent::Close { imported });
            }
            Err(error) => {
                self.saving = false;
                eprintln!("tterm-gpui: failed to import a theme: {error}");
                self.save_error = Some(self.text(cx, keys::theme_editor::THEME_IMPORT_SAVE_FAILED));
                cx.notify();
            }
        }
    }

    /// Escape from the dialog's own key handler.
    pub(super) fn handle_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event.keystroke.key.as_str() {
            "escape" => {
                window.prevent_default();
                cx.stop_propagation();
                self.cancel_for_escape(window, cx);
            }
            "up" | "down" => {
                if !self.is_multi() || !self.list_focus.is_focused(window) {
                    return;
                }
                window.prevent_default();
                cx.stop_propagation();
                self.move_selection(event.keystroke.key == "down", cx);
            }
            _ => {}
        }
    }

    /// Escape from the page's keyboard handler.
    pub(crate) fn cancel_for_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.cancel(window, cx);
    }

    /// Closes the modal without writing and hands the keyboard back.
    pub(super) fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.return_focus.focus(window, cx);
        cx.emit(ThemeImportDialogEvent::Close {
            imported: Vec::new(),
        });
    }

    /// Moves the preview to the next or previous scheme, wrapping around.
    fn move_selection(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(step) = source::stepped_index(self.selected_index, self.themes().len(), forward)
        else {
            return;
        };
        self.selected_index = step;
        cx.notify();
    }

    /// Selects one scheme row for the preview and puts the list in focus.
    pub(super) fn select_scheme(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.list_focus.focus(window, cx);
        if index >= self.themes().len() || index == self.selected_index {
            cx.notify();
            return;
        }
        self.selected_index = index;
        cx.notify();
    }

    /// The page's interface scale.
    pub(super) fn typography(&self, cx: &App) -> UiTypography {
        UiTypography::for_scale(self.config.read(cx).config().ui_scale_percent)
    }

    /// One translated label.
    pub(super) fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a theme import label: {error}");
            key.as_str().to_string()
        })
    }
}

fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

impl super::ThemeSetting {
    /// Whether the import modal's write is still running.
    pub(super) fn import_busy(&self, cx: &App) -> bool {
        self.import
            .as_ref()
            .is_some_and(|import| import.read(cx).is_saving())
    }

    /// The import modal, while it is open, for the page's overlay slot.
    pub(crate) fn import_element(&self) -> Option<AnyElement> {
        self.import
            .as_ref()
            .map(|import| import.clone().into_any_element())
    }

    /// Opens the theme import modal over the page.
    pub(super) fn open_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving || self.import.is_some() || self.editor.is_some() || self.dialog.is_some() {
            return;
        }
        let start = ThemeImportDialogStart {
            config: self.config.clone(),
            locale: self.locale.clone(),
            theme: self.theme,
            return_focus: self.focus.clone(),
            picker: ThemeFilePicker::system(),
        };
        let import = cx.new(|cx| ThemeImportDialog::new(start, window, cx));
        self._import_events = Some(cx.subscribe_in(
            &import,
            window,
            |this, _, event: &ThemeImportDialogEvent, window, cx| {
                this.handle_import_event(event, window, cx);
            },
        ));
        self.import = Some(import);
        cx.notify();
    }

    /// Closes the import modal and applies the first theme it created.
    fn handle_import_event(
        &mut self,
        event: &ThemeImportDialogEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ThemeImportDialogEvent::Close { imported } = event;
        self.import = None;
        self._import_events = None;
        self.reload(cx);
        self.sync_library_favorites(cx);
        self.sync_slot_selects(cx);
        self.focus.focus(window, cx);
        if let Some(first) = imported.first() {
            // Importing applies the first theme, like choosing it from its
            // card; the shared rules put it in the slot the system shows.
            self.select_theme_by_id(first.clone(), cx);
            let title = source::imported_toast(self.locale.read(cx), imported.len());
            cx.emit(ThemeSettingEvent::Toast {
                title,
                description: None,
                destructive: false,
            });
        }
        cx.notify();
    }
}

#[cfg(test)]
impl ThemeImportDialog {
    /// The scheme names the dialog parsed, for the unit tests.
    pub(crate) fn scheme_names(&self) -> Vec<String> {
        self.themes()
            .iter()
            .map(|theme| theme.name.clone())
            .collect()
    }

    /// The picked file's name, for the picker tests.
    pub(crate) fn picked_file_name(&self) -> Option<&str> {
        self.file_name.as_deref()
    }

    /// The scheme the preview shows, by name.
    pub(crate) fn previewed_name(&self) -> Option<String> {
        self.previewed().map(|theme| theme.name.clone())
    }
}
