//! The theme choice and library on the Appearance settings page.
//!
//! This editor saves the shared `theme`, `theme_follow_system`, `theme_light`
//! and `theme_dark` fields, and the custom themes, preset overrides and
//! favourite library themes beside them. The window repaints from the accepted
//! save, so the choice does not wait for a restart. Choosing a preset keeps the
//! follow-system mode exactly as the user left it; the page changes that mode
//! only through its own switch.
//!
//! The library browser is transient: highlighting an entry previews it, but
//! only Apply writes the shared fields and Cancel or Escape restores the saved
//! theme. The editor modal is the page's own child (see [`editor`]) and the
//! importer is another (see [`import_dialog`]), so the page owns neither.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, KeyDownEvent, Subscription,
    Window, WindowAppearance,
};
use tterm_core::config::theme_file::ThemeSettings;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{TranslationKey, TranslationRequest};
#[cfg(test)]
use tterm_core::theme::definitions;
use tterm_core::theme::derivation;
use tterm_core::theme::types::CustomTheme;
#[cfg(test)]
use tterm_core::theme::types::PRESET_THEME_IDS;
use tterm_ui::tokens::theme::Theme;

use crate::app_window::theme::{self, ResolvedTheme};
use crate::config_state::ConfigState;
use crate::locale::Locale;

mod browser;
pub(crate) mod cards;
// The importer reads the picker's draft and resolved colour next; until then
// only the picker's own tests call those accessors, and the expectation fails
// once production code uses them.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the theme importer reads these next")
)]
pub(crate) mod color_picker;
pub(crate) mod dialogs;
pub(crate) mod editor;
pub(crate) mod import_dialog;
pub(crate) mod library;
pub(crate) mod library_detail;
mod library_view;
pub(crate) mod live_preview;
pub(crate) mod palette_preview;
pub(crate) mod slot_select;
#[cfg(test)]
mod test_access;
mod view;

#[cfg(test)]
mod tests;

use self::dialogs::ThemeDialog;
use self::editor::{ThemeEditor, ThemeEditorEvent, ThemeEditorMode, ThemeEditorStart};
use self::import_dialog::ThemeImportDialog;
use self::library::ThemeLibrary;
use self::slot_select::SlotSelects;

/// A transient library preview the window should paint.
///
/// The Appearance page emits this while browsing and when it restores the
/// saved theme; no configuration write is involved.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ThemePreviewRequested {
    /// The palette to paint without saving it.
    pub(crate) resolved: ResolvedTheme,
}

/// A request the page raises for the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ThemeSettingEvent {
    /// A message the window's toast center should show.
    Toast {
        title: String,
        description: Option<String>,
        destructive: bool,
    },
    /// The library's attribution link should open in the system browser.
    OpenUrl(String),
}

/// The section and the controls the route tests look up.
pub(crate) const SECTION_ID: &str = "settings-appearance-theme";
pub(crate) const FOLLOW_ROW_ID: &str = "settings-theme-follow-system";
pub(crate) const FOLLOW_SWITCH_ID: &str = "settings-theme-follow-system-switch";
pub(crate) const ERROR_ID: &str = "settings-theme-error";
pub(crate) const LIGHT_GROUP_ID: &str = "settings-theme-light-group";
pub(crate) const DARK_GROUP_ID: &str = "settings-theme-dark-group";
const OPTION_PREFIX: &str = "settings-theme-option-";

/// The built-in themes in the order the reference theme library shows them.
#[cfg(test)]
pub(crate) const PRESETS: [&str; 6] = PRESET_THEME_IDS;

/// Which saved field a theme card changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ThemeSlot {
    /// The single theme shown when the client does not follow the system.
    Single,
    /// The theme for a light system appearance.
    Light,
    /// The theme for a dark system appearance.
    Dark,
}

impl ThemeSlot {
    fn key(self) -> &'static str {
        match self {
            Self::Single => "single",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

/// The debug selector of one theme card.
pub(crate) fn option_id(slot: ThemeSlot, id: &str) -> String {
    format!("{OPTION_PREFIX}{}-{id}", slot.key())
}

/// The localized name of a built-in theme.
pub(super) fn name_key(id: &str) -> TranslationKey {
    match id {
        "light" => keys::THEME_LIGHT,
        "ocean" => keys::THEME_OCEAN,
        "forest" => keys::THEME_FOREST,
        "sunset" => keys::THEME_SUNSET,
        "ubuntu" => keys::THEME_UBUNTU,
        _ => keys::THEME_DEFAULT,
    }
}

/// The localized one-line description of a built-in theme.
pub(super) fn description_key(id: &str) -> TranslationKey {
    match id {
        "light" => keys::window_appearance::THEME_LIGHT_DESC,
        "ocean" => keys::window_appearance::THEME_OCEAN_DESC,
        "forest" => keys::window_appearance::THEME_FOREST_DESC,
        "sunset" => keys::window_appearance::THEME_SUNSET_DESC,
        "ubuntu" => keys::window_appearance::THEME_UBUNTU_DESC,
        _ => keys::window_appearance::THEME_DEFAULT_DESC,
    }
}

impl EventEmitter<ThemePreviewRequested> for ThemeSetting {}
impl EventEmitter<ThemeSettingEvent> for ThemeSetting {}

/// Whether a saved preset, library or custom theme id is a dark theme.
pub(super) fn theme_is_dark(id: &str, custom_themes: &[CustomTheme]) -> bool {
    theme::resolve_theme_id(id, custom_themes)
        .is_some_and(|resolved| derivation::is_dark_palette(&resolved.terminal))
}

/// Whether a built-in preset belongs in the dark slot.
#[cfg(test)]
pub(super) fn is_dark(id: &str) -> bool {
    definitions::get_preset_theme(id)
        .is_some_and(|theme| derivation::is_dark_palette(&theme.terminal))
}

/// The built-in theme editor on the Appearance page.
pub(crate) struct ThemeSetting {
    config: Entity<ConfigState>,
    locale: Entity<Locale>,
    theme: Theme,
    draft: ThemeSettings,
    /// The system appearance this window currently shows.
    system_dark: bool,
    saving: bool,
    error: Option<String>,
    focus: FocusHandle,
    follow_focus: FocusHandle,
    library: ThemeLibrary,
    slot_selects: SlotSelects,
    /// Whether the preset list shows every built-in theme.
    show_all_presets: bool,
    dialog: Option<ThemeDialog>,
    /// The theme editor modal, while it is open.
    editor: Option<Entity<ThemeEditor>>,
    /// The theme import modal, while it is open.
    import: Option<Entity<ThemeImportDialog>>,
    open: bool,
    _config: Subscription,
    _locale: Subscription,
    _editor_events: Option<Subscription>,
    _import_events: Option<Subscription>,
}

impl ThemeSetting {
    /// Creates the editor from the saved configuration.
    pub(crate) fn new(
        config: Entity<ConfigState>,
        locale: Entity<Locale>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        let draft = ThemeSettings::from(config.read(cx).config());
        let config_observer = cx.observe(&config, |this, _, cx| {
            this.sync_library_favorites(cx);
            this.sync_slot_selects(cx);
            cx.notify();
        });
        let locale_observer = cx.observe(&locale, |this, _, cx| {
            this.sync_slot_selects(cx);
            cx.notify();
        });
        let library_focus = cx.focus_handle();
        let mut setting = Self {
            config,
            locale,
            theme,
            draft,
            system_dark: false,
            saving: false,
            error: None,
            focus: cx.focus_handle(),
            follow_focus: cx.focus_handle(),
            library: ThemeLibrary::new(library_focus),
            slot_selects: SlotSelects::new(),
            show_all_presets: true,
            dialog: None,
            editor: None,
            import: None,
            open: false,
            _config: config_observer,
            _locale: locale_observer,
            _editor_events: None,
            _import_events: None,
        };
        setting.sync_library_favorites(cx);
        setting.sync_slot_selects(cx);
        setting
    }

    /// Replaces the interface palette without reloading the saved draft.
    ///
    /// While the library is open it owns the palette colours, because the entry
    /// under the pointer is a transient preview rather than the saved theme,
    /// while window-blur opacity still updates in place.
    pub(crate) fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        let next = if self.library.open {
            self.theme.with_card_alpha(theme.card_alpha())
        } else {
            theme
        };
        if self.theme == next {
            return;
        }
        self.theme = next;
        if let Some(editor) = &self.editor {
            editor.update(cx, |editor, cx| editor.set_theme(next, cx));
        }
        if let Some(import) = &self.import {
            import.update(cx, |import, cx| import.set_theme(next, cx));
        }
        self.sync_slot_selects(cx);
        cx.notify();
    }

    /// Whether the library browser is open.
    pub(crate) fn library_open(&self) -> bool {
        self.library.open
    }

    /// Whether a dialog or a modal is above the page.
    pub(crate) fn dialog_open(&self) -> bool {
        self.dialog.is_some() || self.editor.is_some() || self.import.is_some()
    }

    /// Tracks the window appearance for the follow-system draft rules.
    pub(crate) fn set_system_dark(&mut self, system_dark: bool, cx: &mut Context<Self>) {
        if self.system_dark == system_dark {
            return;
        }
        self.system_dark = system_dark;
        self.sync_slot_selects(cx);
        cx.notify();
    }

    /// Shows the section for this settings visit, reloading every saved value.
    pub(crate) fn open_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            return;
        }
        self.open = true;
        self.update_system_appearance(window);
        self.reload(cx);
        self.sync_library_favorites(cx);
        self.sync_slot_selects(cx);
        cx.notify();
    }

    /// Hides the section and drops its draft.
    pub(crate) fn close_page(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.open {
            return true;
        }
        if self.library.open {
            self.library.close();
            self.restore_effective_theme(cx);
        }
        // A dialog or a modal never outlives the settings visit.
        self.dialog = None;
        self.editor = None;
        self.import = None;
        self._import_events = None;
        self.open = false;
        self.error = None;
        cx.notify();
        true
    }

    /// Whether the route may close without losing a pending write.
    pub(crate) fn can_close(&self, cx: &App) -> bool {
        !self.saving && !self.dialog_busy() && !self.editor_busy(cx) && !self.import_busy(cx)
    }

    /// Whether the editor's write is still running.
    fn editor_busy(&self, cx: &App) -> bool {
        self.editor
            .as_ref()
            .is_some_and(|editor| editor.read(cx).is_saving())
    }

    /// Opens the theme editor over the page.
    pub(super) fn open_editor(
        &mut self,
        mode: ThemeEditorMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editor.is_some() {
            return;
        }
        let start = ThemeEditorStart {
            mode,
            config: self.config.clone(),
            locale: self.locale.clone(),
            theme: self.theme,
            return_focus: self.focus.clone(),
        };
        let editor = cx.new(|cx| ThemeEditor::new(start, window, cx));
        self._editor_events = Some(cx.subscribe_in(
            &editor,
            window,
            |this, _, event: &ThemeEditorEvent, window, cx| {
                this.handle_editor_event(event, window, cx);
            },
        ));
        self.editor = Some(editor);
        cx.notify();
    }

    /// Closes the editor and applies a theme it created.
    fn handle_editor_event(
        &mut self,
        event: &ThemeEditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ThemeEditorEvent::Close { created } => {
                self.editor = None;
                self.reload(cx);
                self.sync_library_favorites(cx);
                self.sync_slot_selects(cx);
                self.focus.focus(window, cx);
                if let Some(theme_id) = created.clone() {
                    // A new theme becomes the one in use, like choosing it
                    // from its card after the editor closes.
                    self.select_theme_by_id(theme_id, cx);
                }
                cx.notify();
            }
            ThemeEditorEvent::Toast {
                title,
                description,
                destructive,
            } => cx.emit(ThemeSettingEvent::Toast {
                title: title.clone(),
                description: description.clone(),
                destructive: *destructive,
            }),
        }
    }

    /// The editor element, while it is open, for the page's overlay slot.
    pub(crate) fn editor_element(&self) -> Option<AnyElement> {
        self.editor
            .as_ref()
            .map(|editor| editor.clone().into_any_element())
    }

    /// Puts the preset cards in focus when their search result opens.
    pub(crate) fn focus_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.library.open && !self.close_library(window, cx) {
            return;
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Puts the follow-system switch in focus when its search result opens.
    pub(crate) fn focus_follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.follow_focus.focus(window, cx);
        cx.notify();
    }

    fn update_system_appearance_from_app(&mut self, cx: &App) {
        self.system_dark = matches!(
            cx.window_appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
    }

    fn reload(&mut self, cx: &App) {
        self.draft = ThemeSettings::from(self.config.read(cx).config());
        self.error = None;
    }

    fn update_system_appearance(&mut self, window: &Window) {
        self.system_dark = matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
    }

    /// Applies a card's choice to one saved slot.
    fn select_theme(&mut self, slot: ThemeSlot, id: String, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.update_system_appearance_from_app(cx);
        if !self.assign(slot, id) {
            return;
        }
        let inactive = self.slot_is_inactive(slot);
        self.persist(cx);
        if inactive {
            self.toast_for_inactive_slot(slot, cx);
        }
    }

    /// Applies a theme by its own tone, which is how a library card and the
    /// gallery choose a slot while Following is on.
    pub(super) fn select_theme_by_id(&mut self, id: String, cx: &mut Context<Self>) {
        let slot = self.auto_slot(&id, cx);
        self.select_theme(slot, id, cx);
    }

    /// The slot a theme id would change while the page follows the system.
    pub(super) fn auto_slot(&self, id: &str, cx: &App) -> ThemeSlot {
        if !self.draft.follow_system {
            return ThemeSlot::Single;
        }
        if theme_is_dark(id, self.config.read(cx).custom_themes()) {
            ThemeSlot::Dark
        } else {
            ThemeSlot::Light
        }
    }

    /// Whether a slot belongs to the system appearance the window is not
    /// showing, so a save to it only takes effect later.
    fn slot_is_inactive(&self, slot: ThemeSlot) -> bool {
        match slot {
            ThemeSlot::Single => false,
            ThemeSlot::Dark => !self.system_dark,
            ThemeSlot::Light => self.system_dark,
        }
    }

    /// Stores one slot's value; `true` when it changed.
    fn assign(&mut self, slot: ThemeSlot, id: String) -> bool {
        let selected = match slot {
            ThemeSlot::Single => &mut self.draft.theme,
            ThemeSlot::Light => &mut self.draft.theme_light,
            ThemeSlot::Dark => &mut self.draft.theme_dark,
        };
        if *selected == id {
            return false;
        }
        *selected = id;
        true
    }

    fn toggle_presets(&mut self, cx: &mut Context<Self>) {
        self.show_all_presets = !self.show_all_presets;
        cx.notify();
    }

    /// Stars or unstars one library theme through the shared config save.
    fn toggle_favorite(&mut self, theme_id: String, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let config = self.config.clone();
        let task = config.update(cx, |config, cx| config.toggle_favorite_theme(theme_id, cx));
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(()) => {
                    this.sync_library_favorites(cx);
                    this.sync_slot_selects(cx);
                    cx.notify();
                }
                Err(error) => this.error_toast(cx, keys::ERRORS_CONFIG_SAVE_FAILED, error),
            });
        })
        .detach();
    }

    /// Removes a preset override so the built-in theme shows again.
    fn reset_preset(&mut self, theme_id: String, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let config = self.config.clone();
        let task = config.update(cx, |config, cx| config.reset_preset_theme(theme_id, cx));
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(()) => {
                    this.sync_slot_selects(cx);
                    cx.notify();
                }
                Err(error) => {
                    this.error_toast(cx, keys::theme_editor::THEME_EDITOR_RESET_FAILED, error);
                }
            });
        })
        .detach();
    }

    /// Keeps the browser's own favourite list on the saved one.
    fn sync_library_favorites(&mut self, cx: &App) {
        self.library.favorites = self.config.read(cx).config().favorite_themes.clone();
    }

    fn set_follow_system(&mut self, next: bool, cx: &mut Context<Self>) {
        if self.saving || next == self.draft.follow_system {
            return;
        }
        self.update_system_appearance_from_app(cx);
        self.draft.follow_system = next;
        if next {
            // The theme on screen becomes the theme for its own appearance,
            // like the reference page does when Following is turned on.
            let current = self.draft.theme.clone();
            let custom_themes = self.config.read(cx).custom_themes();
            if theme::resolve_theme_id(&current, custom_themes).is_some() {
                if theme_is_dark(&current, custom_themes) {
                    self.draft.theme_dark = current;
                } else {
                    self.draft.theme_light = current;
                }
            }
        } else {
            // Turning Following off freezes the slot this window would show.
            let slot = if self.system_dark {
                self.draft.theme_dark.clone()
            } else {
                self.draft.theme_light.clone()
            };
            let custom_themes = self.config.read(cx).custom_themes();
            self.draft.theme = if theme::resolve_theme_id(&slot, custom_themes).is_some() {
                slot
            } else {
                "default".to_string()
            };
        }
        self.persist(cx);
    }

    fn persist(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.update_system_appearance_from_app(cx);
        if self.draft == ThemeSettings::from(self.config.read(cx).config()) {
            self.error = None;
            cx.notify();
            return;
        }
        self.saving = true;
        self.error = None;
        cx.notify();
        let settings = self.draft.clone();
        let config = self.config.clone();
        let task = config.update(cx, |config, cx| config.save_theme_settings(settings, cx));
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| this.finish(result, cx));
        })
        .detach();
    }

    fn finish(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        self.saving = false;
        let was_browsing = self.library.open;
        match result {
            Ok(()) => {
                self.reload(cx);
                self.sync_slot_selects(cx);
                if was_browsing {
                    self.library.close();
                    self.restore_effective_theme(cx);
                }
            }
            Err(error) => {
                self.error = Some(error.clone());
                self.error_toast(cx, keys::SETTINGS_THEME_CHANGE_FAILED, error);
            }
        }
        cx.notify();
    }

    /// Shows a destructive toast under the given title.
    fn error_toast(&self, cx: &mut Context<Self>, title_key: TranslationKey, _detail: String) {
        let title = self.text(cx, keys::COMMON_ERROR);
        let description = self.text(cx, title_key);
        cx.emit(ThemeSettingEvent::Toast {
            title,
            description: Some(description),
            destructive: true,
        });
    }

    /// Reports a save to the appearance the window is not showing.
    fn toast_for_inactive_slot(&self, slot: ThemeSlot, cx: &mut Context<Self>) {
        let (title_key, description_key) = match slot {
            ThemeSlot::Dark => (
                keys::theme_editor::THEME_SAVED_FOR_DARK,
                keys::theme_editor::THEME_SAVED_FOR_DARK_DESC,
            ),
            _ => (
                keys::theme_editor::THEME_SAVED_FOR_LIGHT,
                keys::theme_editor::THEME_SAVED_FOR_LIGHT_DESC,
            ),
        };
        let title = self.text(cx, title_key);
        let description = self.text(cx, description_key);
        cx.emit(ThemeSettingEvent::Toast {
            title,
            description: Some(description),
            destructive: false,
        });
    }

    fn handle_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "tab" {
            // The section is one focus stop; Tab leaves it instead of being
            // trapped by the cards.
            window.prevent_default();
            cx.stop_propagation();
            if event.keystroke.modifiers.shift {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
        }
    }

    fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a theme setting label: {error}");
            key.as_str().to_string()
        })
    }

    fn translated(&self, cx: &App, request: TranslationRequest<'_>) -> String {
        let key = request.key;
        self.locale
            .read(cx)
            .translate(request)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate a theme setting label: {error}");
                key.as_str().to_string()
            })
    }

    /// The name a preset shows: its saved override's name when it has one,
    /// else the built-in name in the interface language.
    fn preset_name(&self, cx: &App, id: &str) -> String {
        self.config
            .read(cx)
            .preset_overrides()
            .iter()
            .find(|theme| theme.id == id)
            .map_or_else(|| self.text(cx, name_key(id)), |theme| theme.name.clone())
    }
}

/// The interface palette of a preset, with its saved override merged in.
pub(super) fn preset_ui_theme(id: &str, custom_themes: &[CustomTheme]) -> Theme {
    theme::preset_ui_theme(id, custom_themes)
}
