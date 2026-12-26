//! The theme editor's draft, its colour rows and its writes.
//!
//! The editor holds one [`EditorDraft`]-shaped state: the name and
//! description, the interface colours, the terminal palette and the tab it
//! shows. Every colour row is a [`ColorPicker`] entity created when the editor
//! opens, so the row can commit as the user drags while this module only
//! reacts to [`ColorChanged`].
//!
//! Escape has two levels. An open picker owns Escape first and puts back the
//! colour it opened on; otherwise Escape closes the editor without writing.
//! The editor controls one picker at a time as well: opening a second one
//! cancels the first, so only one panel is ever showing.
//!
//! Save writes through [`ConfigState`], which already assigns ids, keeps the
//! preset id when a preset is edited, and publishes the new list only after
//! the store accepted it. A create then reports the new id to the page, which
//! applies it like a card choice; an edit needs no second write because the
//! page's own theme resolution follows the edited list.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, KeyDownEvent, Subscription,
    Window,
};

use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::theme::derivation::derive_theme_colors;
use tterm_core::theme::types::{CustomTheme, NewCustomTheme};
use tterm_core::themes::service::CustomThemeUpdates;
use tterm_terminal::theme::{OptionalText, PaletteText, ThemeColors};
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::EditorTab;
use super::ThemeEditorMode;
use super::draft::{
    EditorDraft, EditorLabels, FieldContext, terminal_field_props, text, ui_field_props,
};
use super::fields::{ALL_TERMINAL_FIELDS, ALL_UI_FIELDS, TerminalColorField, UiColorField};
use crate::config_state::ConfigState;
use crate::locale::Locale;
use crate::settings::theme::color_picker::{ColorChanged, ColorPicker};

/// Everything the editor needs when the page opens it.
pub(crate) struct ThemeEditorStart {
    pub(crate) mode: ThemeEditorMode,
    pub(crate) config: Entity<ConfigState>,
    pub(crate) locale: Entity<Locale>,
    /// The page's current palette, which draws the dialog and its preview.
    pub(crate) theme: Theme,
    /// The focus the page had, which Escape puts back.
    pub(crate) return_focus: FocusHandle,
}

/// What the editor tells the page that owns it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ThemeEditorEvent {
    /// The editor finished. `created` names a theme the page should apply.
    Close { created: Option<String> },
    /// A failed write the window should report.
    Toast {
        title: String,
        description: Option<String>,
        destructive: bool,
    },
}

/// The theme editor modal.
pub(crate) struct ThemeEditor {
    pub(super) mode: ThemeEditorMode,
    pub(super) config: Entity<ConfigState>,
    pub(super) locale: Entity<Locale>,
    /// The page's palette, which draws the dialog; not the edited colours.
    pub(super) page_theme: Theme,
    pub(super) return_focus: FocusHandle,
    pub(super) name_input: Entity<InputState>,
    pub(super) description_input: Entity<InputState>,
    pub(super) name: String,
    pub(super) description: String,
    pub(super) colors: ThemeColors,
    pub(super) terminal: PaletteText,
    pub(super) active_tab: EditorTab,
    labels: EditorLabels,
    pub(super) ui_pickers: Vec<(UiColorField, Entity<ColorPicker>)>,
    pub(super) terminal_pickers: Vec<(TerminalColorField, Entity<ColorPicker>)>,
    pub(super) saving: bool,
    pub(super) error: Option<String>,
    pub(super) focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ThemeEditorEvent> for ThemeEditor {}

impl ThemeEditor {
    /// Builds the editor for `start` and every colour row it can show.
    pub(crate) fn new(
        start: ThemeEditorStart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let draft = {
            let config = start.config.read(cx);
            let locale = start.locale.read(cx);
            match &start.mode {
                ThemeEditorMode::Create { base_theme_id } => {
                    EditorDraft::create(base_theme_id.as_deref(), locale)
                }
                ThemeEditorMode::Edit { theme_id } => {
                    EditorDraft::edit(theme_id, config.custom_themes(), locale)
                }
            }
        };
        let name_placeholder = text(
            start.locale.read(cx),
            keys::theme_editor::THEME_EDITOR_NAME_PLACEHOLDER,
        );
        let description_placeholder = text(
            start.locale.read(cx),
            keys::theme_editor::THEME_EDITOR_DESCRIPTION_PLACEHOLDER,
        );
        let name_input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(draft.name.clone(), window, cx);
            input.set_placeholder(name_placeholder, window, cx);
            input
        });
        let description_input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(draft.description.clone(), window, cx);
            input.set_placeholder(description_placeholder, window, cx);
            input
        });
        let mut subscriptions = Vec::new();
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
        subscriptions.push(cx.subscribe_in(
            &description_input,
            window,
            |this, field, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.description = field.read(cx).value().to_string();
                    cx.notify();
                }
            },
        ));

        let page_theme = start.theme.with_card_alpha(1.0);
        let labels = EditorLabels::build(start.locale.read(cx));
        let typography = typography_of(start.config.read(cx));
        let mut ui_pickers = Vec::with_capacity(ALL_UI_FIELDS.len());
        for field in ALL_UI_FIELDS {
            let value = field.value(&draft.colors).to_string();
            let props = ui_field_props(
                &labels.ui[ui_pickers.len()],
                field,
                &FieldContext {
                    theme: page_theme,
                    typography,
                    colors: &draft.colors,
                    terminal: &draft.terminal,
                    disabled: false,
                },
            );
            let picker = cx.new(|cx| ColorPicker::new(props, value, window, cx));
            subscriptions.push(cx.subscribe_in(
                &picker,
                window,
                move |this, _, event: &ColorChanged, _, cx| {
                    this.apply_ui_color(field, event.0.clone(), cx);
                },
            ));
            subscriptions
                .push(cx.observe(&picker, |this, picker, cx| this.keep_one_picker(picker, cx)));
            ui_pickers.push((field, picker));
        }
        let mut terminal_pickers = Vec::with_capacity(ALL_TERMINAL_FIELDS.len());
        for field in ALL_TERMINAL_FIELDS {
            let value = field.value(&draft.terminal).to_string();
            let props = terminal_field_props(
                &labels.terminal[terminal_pickers.len()],
                field,
                &FieldContext {
                    theme: page_theme,
                    typography,
                    colors: &draft.colors,
                    terminal: &draft.terminal,
                    disabled: false,
                },
            );
            let picker = cx.new(|cx| ColorPicker::new(props, value, window, cx));
            subscriptions.push(cx.subscribe_in(
                &picker,
                window,
                move |this, _, event: &ColorChanged, _, cx| {
                    this.apply_terminal_color(field, event.0.clone(), cx);
                },
            ));
            subscriptions
                .push(cx.observe(&picker, |this, picker, cx| this.keep_one_picker(picker, cx)));
            terminal_pickers.push((field, picker));
        }

        let editor = Self {
            mode: start.mode,
            config: start.config,
            locale: start.locale,
            page_theme,
            return_focus: start.return_focus,
            name_input: name_input.clone(),
            description_input,
            name: draft.name,
            description: draft.description,
            colors: draft.colors,
            terminal: draft.terminal,
            active_tab: EditorTab::Basic,
            labels,
            ui_pickers,
            terminal_pickers,
            saving: false,
            error: None,
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        };
        name_input.update(cx, |input, cx| input.focus(window, cx));
        editor
    }

    /// The tab the form shows.
    pub(crate) fn active_tab(&self) -> EditorTab {
        self.active_tab
    }

    /// The draft interface colours, for the live preview and the tests.
    pub(crate) fn colors(&self) -> &ThemeColors {
        &self.colors
    }

    /// The draft palette, for the live preview and the tests.
    pub(crate) fn palette(&self) -> &PaletteText {
        &self.terminal
    }

    /// Whether Save writes: a write is not running and the name is not blank.
    pub(crate) fn can_save(&self) -> bool {
        !self.saving && !self.name.trim().is_empty()
    }

    /// Whether a write is running.
    pub(crate) fn is_saving(&self) -> bool {
        self.saving
    }

    /// The inline save error, when the last write failed.
    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The focus the modal traps and returns to the page.
    pub(crate) fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// Replaces the page palette the dialog paints with.
    pub(crate) fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        let theme = theme.with_card_alpha(1.0);
        if self.page_theme == theme {
            return;
        }
        self.page_theme = theme;
        self.refresh_picker_props(cx);
        cx.notify();
    }

    /// Shows another tab and commits any picker the old one left open.
    pub(super) fn select_tab(&mut self, tab: EditorTab, cx: &mut Context<Self>) {
        if self.active_tab == tab {
            return;
        }
        self.active_tab = tab;
        for picker in self.open_pickers(cx) {
            picker.update(cx, |picker, cx| picker.done(cx));
        }
        cx.notify();
    }

    /// Rebuilds the palette from the drafted interface colours.
    pub(super) fn generate_palette(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.terminal = PaletteText::from_theme_colors(&self.colors);
        self.sync_terminal_pickers(cx);
        cx.notify();
    }

    /// Derives the interface colours from the drafted palette, the shared
    /// `deriveThemeColors` rule the reference action uses.
    pub(super) fn derive_colors(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.colors = derive_theme_colors(&self.terminal);
        self.sync_ui_pickers(cx);
        cx.notify();
    }

    /// Escape closes the open picker first, then the editor.
    pub(super) fn handle_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key != "escape" {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
        self.cancel_for_escape(window, cx);
    }

    /// Escape from the page's keyboard handler: the open picker first, then
    /// the modal.
    pub(crate) fn cancel_for_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        if let Some(picker) = self.open_picker(cx) {
            picker.update(cx, |picker, cx| picker.cancel(cx));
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
        cx.emit(ThemeEditorEvent::Close { created: None });
    }

    /// Writes the draft as a new theme or as an edit of the saved one.
    pub(super) fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_save() {
            return;
        }
        let name = self.name.trim().to_string();
        let description = self.description.trim().to_string();
        let colors = self.colors.clone();
        let terminal = self.terminal.clone();
        self.saving = true;
        self.error = None;
        self.refresh_picker_props(cx);
        cx.notify();
        let config = self.config.clone();
        match self.mode.clone() {
            ThemeEditorMode::Create { base_theme_id } => {
                let base = base_theme_id.unwrap_or_else(|| "default".to_string());
                let now = now_millis();
                let new_theme = NewCustomTheme {
                    name,
                    description: OptionalText::from(description),
                    colors,
                    terminal,
                    base_theme: OptionalText::from(base),
                    is_custom: true,
                    created_at: now,
                    updated_at: now,
                };
                let task = config.update(cx, |config, cx| {
                    config.create_custom_themes(vec![new_theme], cx)
                });
                cx.spawn_in(window, async move |this, cx| {
                    let result = task.await;
                    let _ = this.update(cx, |this, cx| this.finish_create(result, cx));
                })
                .detach();
            }
            ThemeEditorMode::Edit { theme_id } => {
                let updates = CustomThemeUpdates {
                    name: Some(name),
                    description: Some(OptionalText::from(description)),
                    colors: Some(colors),
                    terminal: Some(terminal),
                    base_theme: None,
                };
                let task = config.update(cx, |config, cx| {
                    config.update_custom_theme(theme_id, updates, cx)
                });
                cx.spawn_in(window, async move |this, cx| {
                    let result = task.await;
                    let _ = this.update(cx, |this, cx| this.finish_update(result, cx));
                })
                .detach();
            }
        }
    }

    fn finish_create(&mut self, result: Result<Vec<CustomTheme>, String>, cx: &mut Context<Self>) {
        match result {
            Ok(created) => {
                let created = created.first().map(|theme| theme.id.clone());
                cx.emit(ThemeEditorEvent::Close { created });
            }
            Err(error) => self.fail(error, cx),
        }
    }

    fn finish_update(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        match result {
            Ok(()) => cx.emit(ThemeEditorEvent::Close { created: None }),
            Err(error) => self.fail(error, cx),
        }
    }

    /// Keeps the draft open and reports the failed write.
    fn fail(&mut self, error: String, cx: &mut Context<Self>) {
        self.saving = false;
        self.error = Some(error);
        let locale = self.locale.read(cx);
        let title = text(locale, keys::COMMON_ERROR);
        let description = text(locale, keys::theme_editor::THEME_IMPORT_SAVE_FAILED);
        self.refresh_picker_props(cx);
        cx.emit(ThemeEditorEvent::Toast {
            title,
            description: Some(description),
            destructive: true,
        });
        cx.notify();
    }

    fn apply_ui_color(&mut self, field: UiColorField, value: String, cx: &mut Context<Self>) {
        field.store(&mut self.colors, value);
        cx.notify();
    }

    fn apply_terminal_color(
        &mut self,
        field: TerminalColorField,
        value: String,
        cx: &mut Context<Self>,
    ) {
        field.store(&mut self.terminal, value);
        cx.notify();
    }

    /// Cancels every picker except the one that just opened.
    fn keep_one_picker(&mut self, opened: Entity<ColorPicker>, cx: &mut Context<Self>) {
        if !opened.read(cx).is_open() {
            return;
        }
        let others = self
            .ui_pickers
            .iter()
            .map(|(_, picker)| picker)
            .chain(self.terminal_pickers.iter().map(|(_, picker)| picker))
            .filter(|picker| picker.entity_id() != opened.entity_id() && picker.read(cx).is_open())
            .cloned()
            .collect::<Vec<_>>();
        for picker in others {
            picker.update(cx, |picker, cx| picker.cancel(cx));
        }
    }

    /// The first open picker, if one is showing.
    fn open_picker(&self, cx: &App) -> Option<Entity<ColorPicker>> {
        self.open_pickers(cx).first().cloned()
    }

    fn open_pickers(&self, cx: &App) -> Vec<Entity<ColorPicker>> {
        self.ui_pickers
            .iter()
            .map(|(_, picker)| picker)
            .chain(self.terminal_pickers.iter().map(|(_, picker)| picker))
            .filter(|picker| picker.read(cx).is_open())
            .cloned()
            .collect()
    }

    /// The row of one interface colour.
    pub(super) fn ui_picker(&self, field: UiColorField) -> Option<&Entity<ColorPicker>> {
        self.ui_pickers
            .iter()
            .find(|(candidate, _)| *candidate == field)
            .map(|(_, picker)| picker)
    }

    /// The row of one palette colour.
    pub(super) fn terminal_picker(
        &self,
        field: TerminalColorField,
    ) -> Option<&Entity<ColorPicker>> {
        self.terminal_pickers
            .iter()
            .find(|(candidate, _)| *candidate == field)
            .map(|(_, picker)| picker)
    }

    /// The page's interface scale.
    pub(super) fn typography(&self, cx: &App) -> UiTypography {
        typography_of(self.config.read(cx))
    }

    pub(super) fn title_key(&self) -> TranslationKey {
        self.mode.title_key()
    }

    pub(super) fn text(&self, cx: &App, key: TranslationKey) -> String {
        text(self.locale.read(cx), key)
    }

    /// Pushes the draft's interface colours into the rows without reporting
    /// them back, which is what a derive needs.
    fn sync_ui_pickers(&mut self, cx: &mut Context<Self>) {
        let values = ALL_UI_FIELDS.map(|field| field.value(&self.colors).to_string());
        for ((_, picker), value) in self.ui_pickers.iter().zip(values) {
            picker.update(cx, |picker, cx| picker.set_value(value, cx));
        }
    }

    /// Pushes the draft palette into the rows without reporting it back,
    /// which is what a generate needs.
    fn sync_terminal_pickers(&mut self, cx: &mut Context<Self>) {
        let values = ALL_TERMINAL_FIELDS.map(|field| field.value(&self.terminal).to_string());
        for ((_, picker), value) in self.terminal_pickers.iter().zip(values) {
            picker.update(cx, |picker, cx| picker.set_value(value, cx));
        }
    }

    /// Repaints every row with the current page palette, scale, suggestions
    /// and disabled state.
    fn refresh_picker_props(&mut self, cx: &mut Context<Self>) {
        let (ui, palette) = {
            let typography = typography_of(self.config.read(cx));
            let context = FieldContext {
                theme: self.page_theme,
                typography,
                colors: &self.colors,
                terminal: &self.terminal,
                disabled: self.saving,
            };
            let ui = self
                .ui_pickers
                .iter()
                .enumerate()
                .map(|(index, (field, _))| ui_field_props(&self.labels.ui[index], *field, &context))
                .collect::<Vec<_>>();
            let palette = self
                .terminal_pickers
                .iter()
                .enumerate()
                .map(|(index, (field, _))| {
                    terminal_field_props(&self.labels.terminal[index], *field, &context)
                })
                .collect::<Vec<_>>();
            (ui, palette)
        };
        for ((_, picker), props) in self.ui_pickers.iter().zip(ui) {
            picker.update(cx, |picker, cx| picker.set_props(props, cx));
        }
        for ((_, picker), props) in self.terminal_pickers.iter().zip(palette) {
            picker.update(cx, |picker, cx| picker.set_props(props, cx));
        }
    }
}

/// The page's interface scale.
fn typography_of(config: &ConfigState) -> UiTypography {
    UiTypography::for_scale(config.config().ui_scale_percent)
}

fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}
