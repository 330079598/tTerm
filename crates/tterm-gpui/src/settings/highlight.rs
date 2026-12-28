//! The Highlighting settings page: the enable switches, the highlight sets and
//! their rules, and a live preview of the set being edited.
//!
//! Every control saves as soon as it changes, the way the reference page does,
//! so the page has no Save button. The page keeps the latest edit as a draft
//! while the previous write is in flight, so rapid clicks build on each other
//! instead of being refused or lost. A write in flight keeps the route open
//! ([`HighlightSetting::can_close`]) and disables the destructive controls
//! until it reports back. A failed write shows the writer's message and leaves
//! the saved rules alone, because the configuration snapshot only changes after
//! the strict config file accepted the edit.
//!
//! The set name dialogs and the delete and restore confirmations render from
//! [`HighlightSetting::overlay`], so Escape closes the dialog before it leaves
//! the settings page.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, Entity, FocusHandle, Stateful, Subscription, Window, div, px};
use tterm_core::config::keyword_highlight_file::{
    from_runtime_highlight_config, to_runtime_highlight_config,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::keyword_highlight::{
    HighlightRuleChanges, KeywordHighlightConfig, highlight_set_name, highlight_sets,
    update_highlight_rule, update_highlight_set,
};
use tterm_terminal::keyword_highlight::{HighlightRule, HighlightSet, builtin_highlight_set};
use tterm_terminal::palette::TerminalPalette;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use self::color_picker::HighlightColorField;
use self::custom_picker::CustomPicker;
use self::dialogs::HighlightDialog;
use crate::config_state::ConfigState;
use crate::locale::Locale;

mod color_picker;
mod custom_picker;
mod dialogs;
mod preview;
mod rule_editor;
mod rule_list;
mod toolbar;
mod top_section;

#[cfg(test)]
mod tests;

/// The page and the controls the route tests look up.
pub(crate) const HIGHLIGHT_SECTION_ID: &str = "settings-highlight";
pub(crate) const HIGHLIGHT_ERROR_ID: &str = "settings-highlight-error";
pub(crate) const HIGHLIGHT_TOP_SECTION_ID: &str = "settings-highlight-top";
pub(crate) const HIGHLIGHT_ENABLED_SWITCH_ID: &str = "highlight-enabled-switch";
pub(crate) const HIGHLIGHT_DEFAULT_SET_SELECT_ID: &str = "highlight-default-set-select";
pub(crate) const HIGHLIGHT_ALT_SCREEN_SWITCH_ID: &str = "highlight-alt-screen-switch";
pub(crate) const HIGHLIGHT_SETS_SECTION_ID: &str = "settings-highlight-sets";
pub(crate) const HIGHLIGHT_EDITING_SET_SELECT_ID: &str = "highlight-editing-set-select";
pub(crate) const HIGHLIGHT_NEW_SET_ID: &str = "highlight-new-set";
pub(crate) const HIGHLIGHT_DUPLICATE_SET_ID: &str = "highlight-duplicate-set";
pub(crate) const HIGHLIGHT_RENAME_SET_ID: &str = "highlight-rename-set";
pub(crate) const HIGHLIGHT_DELETE_SET_ID: &str = "highlight-delete-set";
pub(crate) const HIGHLIGHT_RESTORE_BUILTIN_ID: &str = "highlight-restore-builtin";
pub(crate) const HIGHLIGHT_ADD_RULE_ID: &str = "highlight-add-rule";

/// The Highlighting page, saved one edit at a time.
pub(crate) struct HighlightSetting {
    config: Entity<ConfigState>,
    locale: Entity<Locale>,
    theme: Theme,
    /// The colors the swatches and the preview resolve palette names through.
    terminal_palette: TerminalPalette,
    open: bool,
    saving: bool,
    error: Option<String>,
    /// The set whose rules the page shows.
    editing_set_id: String,
    selected_rule_id: Option<String>,
    dialog: Option<HighlightDialog>,
    pattern_input: Option<Entity<InputState>>,
    custom_fg_input: Option<Entity<InputState>>,
    custom_bg_input: Option<Entity<InputState>>,
    /// The open custom color panel, at most one for both colors.
    custom_picker: Option<CustomPicker>,
    preview_input: Option<Entity<InputState>>,
    dialog_input: Option<Entity<InputState>>,
    input_subscriptions: Vec<Subscription>,
    /// The rule and match type the pattern field last showed, so a selection or
    /// kind change reloads it without overwriting what the user is typing.
    pattern_synced: Option<(String, String)>,
    /// The rule the color fields and the pattern field last followed.
    selection_synced: Option<String>,
    /// The newest edit, kept while the previous write is in flight.
    draft: Option<KeywordHighlightConfig>,
    header_focus: FocusHandle,
    enabled_focus: FocusHandle,
    default_set_focus: FocusHandle,
    alternate_screen_focus: FocusHandle,
    sets_focus: FocusHandle,
    preview_focus: FocusHandle,
    dialog_focus: FocusHandle,
}

impl HighlightSetting {
    /// Creates the page over the shared configuration and locale.
    ///
    /// Both entities are observed, so an edit another surface wrote — a config
    /// reload, a language switch — repaints every control without the page
    /// keeping a copy.
    pub(crate) fn new(
        config: Entity<ConfigState>,
        locale: Entity<Locale>,
        theme: Theme,
        terminal_palette: TerminalPalette,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&config, |_, _, cx| cx.notify()).detach();
        cx.observe(&locale, |_, _, cx| cx.notify()).detach();
        let editing_set_id = config
            .read(cx)
            .config()
            .keyword_highlight
            .default_set
            .clone();
        Self {
            config,
            locale,
            theme,
            terminal_palette,
            open: false,
            saving: false,
            error: None,
            editing_set_id,
            selected_rule_id: None,
            dialog: None,
            pattern_input: None,
            custom_fg_input: None,
            custom_bg_input: None,
            custom_picker: None,
            preview_input: None,
            dialog_input: None,
            input_subscriptions: Vec::new(),
            pattern_synced: None,
            selection_synced: None,
            draft: None,
            header_focus: cx.focus_handle(),
            enabled_focus: cx.focus_handle(),
            default_set_focus: cx.focus_handle(),
            alternate_screen_focus: cx.focus_handle(),
            sets_focus: cx.focus_handle(),
            preview_focus: cx.focus_handle(),
            dialog_focus: cx.focus_handle(),
        }
    }

    /// Replaces the interface palette without touching a write in flight.
    pub(crate) fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        cx.notify();
    }

    /// Replaces the terminal palette the swatches and the preview resolve through.
    ///
    /// A theme switch changes what a rule's palette name means, so the page
    /// follows the live terminal instead of keeping the colors it opened with.
    pub(crate) fn set_terminal_palette(
        &mut self,
        palette: TerminalPalette,
        cx: &mut Context<Self>,
    ) {
        if self.terminal_palette == palette {
            return;
        }
        self.terminal_palette = palette;
        cx.notify();
    }

    /// Shows the page for this settings visit with the saved sets.
    pub(crate) fn open_page(&mut self, cx: &mut Context<Self>) {
        if self.is_open() {
            return;
        }
        self.open = true;
        self.error = None;
        self.dialog = None;
        self.draft = None;
        self.editing_set_id = self.saved_config(cx).default_set;
        self.selected_rule_id = None;
        self.pattern_synced = None;
        self.selection_synced = None;
        cx.notify();
    }

    /// Hides the page. A write in flight keeps the route open instead, because
    /// closing it would hide the writer's answer from the user.
    pub(crate) fn close_page(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.is_open() {
            return true;
        }
        if self.saving {
            return false;
        }
        self.open = false;
        self.error = None;
        self.dialog = None;
        self.draft = None;
        self.selected_rule_id = None;
        self.clear_inputs();
        cx.notify();
        true
    }

    /// Whether the route may close without dropping a pending write.
    pub(crate) fn can_close(&self) -> bool {
        !self.saving
    }

    /// Whether the page was opened for this settings visit.
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    /// Closes an open set name or confirmation dialog and returns focus to the
    /// toolbar that opened it.
    ///
    /// Returns `false` when no dialog is open, so the caller can let Escape
    /// leave the settings page instead.
    pub(crate) fn dismiss_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.dialog.take().is_none() {
            return false;
        }
        self.dialog_input = None;
        self.sets_focus.focus(window, cx);
        cx.notify();
        true
    }

    /// Focuses the control a settings search result names.
    ///
    /// Returns whether the title named something on this page.
    pub(crate) fn focus_search_result(
        &self,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let targets = [
            (keys::highlight::TITLE, &self.header_focus),
            (keys::highlight::ENABLED, &self.enabled_focus),
            (keys::highlight::DEFAULT_SET, &self.default_set_focus),
            (
                keys::highlight::ALTERNATE_SCREEN,
                &self.alternate_screen_focus,
            ),
            (keys::highlight::SETS, &self.sets_focus),
            (keys::highlight::PREVIEW, &self.preview_focus),
        ];
        for (key, focus) in targets {
            if self.text(cx, key) == title {
                focus.focus(window, cx);
                return true;
            }
        }
        false
    }

    /// Renders the page: the switches, the sets and rules, and the preview.
    pub(crate) fn section(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        self.sync_inputs(window, cx);
        let typography = self.typography(cx);
        let mut section = div()
            .id(HIGHLIGHT_SECTION_ID)
            .debug_selector(|| HIGHLIGHT_SECTION_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(24.0));
        if let Some(error) = self.error.clone() {
            section = section.child(self.error_banner(typography, &error));
        }
        section
            .child(self.top_section(typography, cx))
            .child(self.sets_section(typography, cx))
            .child(self.preview_section(typography, cx))
    }

    /// Renders the modal dialog above the page, if one is open.
    pub(crate) fn overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        dialogs::render(self, window, cx)
    }

    /// The saved configuration in the editing helpers' type.
    fn saved_config(&self, cx: &App) -> KeywordHighlightConfig {
        to_runtime_highlight_config(&self.config.read(cx).config().keyword_highlight)
    }

    /// The configuration the page shows: the newest edit, or the saved one.
    fn highlight(&self, cx: &App) -> KeywordHighlightConfig {
        self.draft.clone().unwrap_or_else(|| self.saved_config(cx))
    }

    /// Every set the page shows, with the built-in set before the first edit.
    fn sets(&self, cx: &App) -> Vec<HighlightSet> {
        highlight_sets(&self.highlight(cx))
    }

    /// The set whose rules the page lists.
    fn editing_set(&self, cx: &App) -> HighlightSet {
        let config = self.highlight(cx);
        let sets = highlight_sets(&config);
        sets.iter()
            .find(|set| set.id == self.editing_set_id)
            .or_else(|| sets.iter().find(|set| set.id == config.default_set))
            .or_else(|| sets.first())
            .cloned()
            .unwrap_or_else(builtin_highlight_set)
    }

    /// The rule the editor shows, if the user selected one.
    fn selected_rule(&self, cx: &App) -> Option<HighlightRule> {
        let selected = self.selected_rule_id.as_ref()?;
        self.editing_set(cx)
            .rules
            .into_iter()
            .find(|rule| &rule.id == selected)
    }

    /// Applies one change to the newest draft and queues its write.
    fn edit(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&KeywordHighlightConfig) -> KeywordHighlightConfig,
    ) {
        let current = self.highlight(cx);
        let next = change(&current);
        if next == current {
            return;
        }
        self.apply_config(next, cx);
    }

    /// Applies one change to the editing set and queues its write.
    fn edit_set(
        &mut self,
        set_id: &str,
        change: impl Fn(&HighlightSet) -> HighlightSet,
        cx: &mut Context<Self>,
    ) {
        self.edit(cx, |current| update_highlight_set(current, set_id, change));
    }

    /// Applies one change to the selected rule and queues its write.
    fn update_selected_rule(&mut self, changes: HighlightRuleChanges, cx: &mut Context<Self>) {
        let Some(rule) = self.selected_rule(cx) else {
            return;
        };
        let set_id = self.editing_set(cx).id;
        self.edit_set(
            &set_id,
            |set| update_highlight_rule(set, &rule.id, changes.clone()),
            cx,
        );
    }

    /// Makes `next` the newest draft, writes it when nothing else is in
    /// flight, and repaints.
    fn apply_config(&mut self, next: KeywordHighlightConfig, cx: &mut Context<Self>) {
        self.draft = Some(next);
        self.error = None;
        self.flush_draft(cx);
        cx.notify();
    }

    /// Starts the write of the newest draft unless one is already running.
    fn flush_draft(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some(draft) = self.draft.clone() else {
            return;
        };
        let persisted = from_runtime_highlight_config(&draft);
        if persisted == self.config.read(cx).config().keyword_highlight {
            self.draft = None;
            cx.notify();
            return;
        }
        self.saving = true;
        self.error = None;
        let task = self.config.update(cx, |config, cx| {
            config.save_keyword_highlight(persisted, cx)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| this.finish_save(result, cx));
        })
        .detach();
        cx.notify();
    }

    /// Ends a write: a success saves the newer draft, if the user made one,
    /// and a failure drops the draft and shows the writer's message.
    fn finish_save(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        self.saving = false;
        match result {
            Ok(()) => {
                let saved = self.saved_config(cx);
                let newer = self.draft.take().filter(|draft| *draft != saved);
                self.draft = newer;
                self.clamp_selection(cx);
                self.flush_draft(cx);
            }
            Err(message) => {
                self.draft = None;
                self.error = Some(message);
                self.clamp_selection(cx);
            }
        }
        cx.notify();
    }

    /// Moves the selection back to a set or rule that still exists.
    fn clamp_selection(&mut self, cx: &App) {
        let config = self.highlight(cx);
        let sets = highlight_sets(&config);
        if !sets.iter().any(|set| set.id == self.editing_set_id) {
            self.editing_set_id = config.default_set;
            self.selected_rule_id = None;
            self.pattern_synced = None;
            self.selection_synced = None;
            return;
        }
        let selected = self.selected_rule_id.as_ref();
        let still_exists = selected.is_some_and(|id| {
            sets.iter()
                .filter(|set| set.id == self.editing_set_id)
                .any(|set| set.rules.iter().any(|rule| &rule.id == id))
        });
        if !still_exists {
            self.selected_rule_id = None;
        }
    }

    /// Creates every text field on the first render, then follows the selected
    /// rule in the pattern and custom color fields.
    fn ensure_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pattern_input.is_some() {
            return;
        }
        let pattern = cx.new(|cx| InputState::new(window, cx));
        let custom_fg = cx.new(|cx| InputState::new(window, cx));
        let custom_bg = cx.new(|cx| InputState::new(window, cx));
        let preview = cx.new(|cx| InputState::new(window, cx));
        let sample = self.preview_sample(cx);
        preview.update(cx, |state, cx| state.set_value(sample, window, cx));

        let mut subscriptions = Vec::new();
        subscriptions.push(
            cx.subscribe_in(&pattern, window, |this, _, event, window, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } | InputEvent::Blur => {
                    this.commit_pattern(window, cx);
                }
                _ => {}
            }),
        );
        for field in [
            HighlightColorField::Foreground,
            HighlightColorField::Background,
        ] {
            let input = match field {
                HighlightColorField::Foreground => &custom_fg,
                HighlightColorField::Background => &custom_bg,
            };
            subscriptions.push(cx.subscribe_in(
                input,
                window,
                move |this, _, event, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                        this.commit_custom_color(field, window, cx);
                    }
                },
            ));
        }
        subscriptions.push(cx.subscribe_in(&preview, window, |_, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        }));
        self.pattern_input = Some(pattern);
        self.custom_fg_input = Some(custom_fg);
        self.custom_bg_input = Some(custom_bg);
        self.preview_input = Some(preview);
        self.input_subscriptions = subscriptions;
    }

    /// Brings the fields in line with the selected rule after a selection or
    /// match-type change.
    fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_inputs(window, cx);
        let Some(rule) = self.selected_rule(cx) else {
            return;
        };
        let placeholder_key = if rule.kind == "regex" {
            keys::highlight::REGEX_PLACEHOLDER
        } else {
            keys::highlight::KEYWORD_PLACEHOLDER
        };
        let placeholder = self.text(cx, placeholder_key);
        if self.pattern_synced.as_ref() != Some(&(rule.id.clone(), rule.kind.clone())) {
            self.pattern_synced = Some((rule.id.clone(), rule.kind.clone()));
            if let Some(input) = &self.pattern_input {
                input.update(cx, |state, cx| {
                    state.set_placeholder(placeholder, window, cx)
                });
            }
        }
        if self.selection_synced.as_deref() != self.selected_rule_id.as_deref() {
            self.selection_synced = self.selected_rule_id.clone();
            self.custom_picker = None;
            let pattern = rule.pattern.clone();
            if let Some(input) = &self.pattern_input {
                input.update(cx, |state, cx| state.set_value(pattern, window, cx));
            }
            self.write_custom_inputs(&rule, window, cx);
        }
    }

    /// Drops the text fields and their subscriptions with the page visit.
    fn clear_inputs(&mut self) {
        self.pattern_input = None;
        self.custom_fg_input = None;
        self.custom_bg_input = None;
        self.custom_picker = None;
        self.preview_input = None;
        self.dialog_input = None;
        self.input_subscriptions.clear();
        self.pattern_synced = None;
        self.selection_synced = None;
    }

    /// Writes the selected rule's custom colors into the hex fields.
    fn write_custom_inputs(
        &mut self,
        rule: &HighlightRule,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for field in [
            HighlightColorField::Foreground,
            HighlightColorField::Background,
        ] {
            let text = field.custom_text(rule);
            if let Some(input) = self.custom_input(field).cloned() {
                input.update(cx, |state, cx| state.set_value(text, window, cx));
            }
        }
    }

    /// The custom hex field of one color.
    fn custom_input(&self, field: HighlightColorField) -> Option<&Entity<InputState>> {
        match field {
            HighlightColorField::Foreground => self.custom_fg_input.as_ref(),
            HighlightColorField::Background => self.custom_bg_input.as_ref(),
        }
    }

    /// The interface scale the page follows, from the saved configuration.
    fn typography(&self, cx: &App) -> UiTypography {
        UiTypography::for_scale(self.config.read(cx).config().ui_scale_percent)
    }

    /// The catalogue text for one key in the current language.
    fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a highlight label: {error}");
            key.as_str().to_string()
        })
    }

    /// One translated template with a single interpolated argument.
    fn text_argument(
        &self,
        cx: &App,
        key: TranslationKey,
        name: &'static str,
        value: ArgumentValue<'_>,
    ) -> String {
        let arguments = [(name, value)];
        let request = TranslationRequest::new(key).arguments(&arguments);
        self.locale
            .read(cx)
            .translate(request)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate a highlight template: {error}");
                key.as_str().to_string()
            })
    }

    /// A set's display name, with the built-in and unnamed names translated.
    fn set_name(&self, set: &HighlightSet, cx: &App) -> String {
        highlight_set_name(set, |key| match key {
            "keywordHighlight.builtinSetName" => self.text(cx, keys::highlight::BUILTIN_SET_NAME),
            "keywordHighlight.unnamedSet" => self.text(cx, keys::highlight::UNNAMED_SET),
            other => other.to_string(),
        })
    }

    /// The sample output the preview shows before the user replaces it.
    fn preview_sample(&self, cx: &App) -> String {
        self.text(cx, keys::highlight::PREVIEW_SAMPLE)
            .replace(['\n', '\r'], " ")
    }
}
