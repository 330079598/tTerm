//! The Tab Appearance settings section: how wide a tab is and whether tabs
//! show icons.
//!
//! Every control saves as soon as it changes, the way the reference page does,
//! so the section keeps no Save button and no draft except the standard-width
//! field. That field commits on Enter and on blur: a number is clamped into
//! [`TAB_STANDARD_WIDTH_RANGE`], and a value that is not a number restores the
//! saved width without writing, exactly as the reference page does. A write in
//! flight keeps the route open ([`TabAppearanceSetting::can_close`]) and
//! disables the controls until it reports back. A failed write shows the
//! writer's message and leaves the saved values alone, because the
//! configuration snapshot only changes after the strict config file accepted
//! the edit.
//!
//! The standard-width [`InputState`] needs a [`Window`], but the settings route
//! builds this entity before the page is shown, so the field is created on the
//! first [`TabAppearanceSetting::open_page`].

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, FocusHandle, Subscription, Window};
use tterm_core::config::AppConfig;
use tterm_core::config::limits::TAB_STANDARD_WIDTH_RANGE;
use tterm_core::config::tab_appearance_file::TabAppearanceEdit;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_ui::tokens::theme::Theme;

mod view;

#[cfg(test)]
mod tests;

use crate::config_state::ConfigState;
use crate::locale::Locale;

/// The section, its two groups and the controls the route tests look up.
pub(crate) const SECTION_ID: &str = "settings-appearance-tabs";
pub(crate) const ERROR_ID: &str = "settings-appearance-tabs-error";
pub(crate) const WIDTH_SECTION_ID: &str = "settings-tab-width";
pub(crate) const WIDTH_ADAPTIVE_ID: &str = "settings-tab-width-adaptive";
pub(crate) const WIDTH_STANDARD_ID: &str = "settings-tab-width-standard";
pub(crate) const STANDARD_WIDTH_ROW_ID: &str = "settings-tab-standard-width";
pub(crate) const STANDARD_WIDTH_INPUT_ID: &str = "settings-tab-standard-width-input";
pub(crate) const ICONS_SECTION_ID: &str = "settings-tab-icons";
pub(crate) const ICONS_SHOW_SWITCH_ID: &str = "settings-tab-icons-show-switch";

/// The stored width mode that gives every tab the same width.
const STANDARD_WIDTH_MODE: &str = "standard";

/// The saved choices the section renders, read once per frame.
///
/// The mode is kept as the stored string; the reference page treats every
/// value other than `"standard"` as the adaptive choice, so the section shows
/// an active option even for a value this version does not know.
#[derive(Clone, Debug, PartialEq, Eq)]
struct TabAppearanceValues {
    /// How wide a tab is: `"adaptive"` or `"standard"`.
    width_mode: String,
    /// The width every tab shares in standard mode, in pixels.
    standard_width: u16,
    /// Whether a tab shows its shell's or host's icon in front of its title.
    icons_enabled: bool,
}

impl From<&AppConfig> for TabAppearanceValues {
    fn from(config: &AppConfig) -> Self {
        Self {
            width_mode: config.tab_width_mode.clone(),
            standard_width: config.tab_standard_width,
            icons_enabled: config.tab_icons.enabled,
        }
    }
}

/// The Tab preferences of the Appearance page, saved one change at a time.
pub(crate) struct TabAppearanceSetting {
    config: Entity<ConfigState>,
    locale: Entity<Locale>,
    theme: Theme,
    saving: bool,
    error: Option<String>,
    open: bool,
    width_input: Option<Entity<InputState>>,
    _width_events: Option<Subscription>,
    _width_observer: Option<Subscription>,
    width_mode_focus: FocusHandle,
    icons_show_focus: FocusHandle,
}

impl TabAppearanceSetting {
    /// Creates the section over the shared configuration and locale.
    ///
    /// Both entities are observed, so a change another surface wrote — a new
    /// width mode, a width edit from the tab strip's menu, a language switch —
    /// repaints every control without the section keeping a copy.
    pub(crate) fn new(
        config: Entity<ConfigState>,
        locale: Entity<Locale>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&config, |_, _, cx| cx.notify()).detach();
        cx.observe(&locale, |_, _, cx| cx.notify()).detach();
        Self {
            config,
            locale,
            theme,
            saving: false,
            error: None,
            open: false,
            width_input: None,
            _width_events: None,
            _width_observer: None,
            width_mode_focus: cx.focus_handle(),
            icons_show_focus: cx.focus_handle(),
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

    /// Shows the section for this settings visit with the saved values.
    ///
    /// The standard-width field is created here because it needs a window; a
    /// second call for the same visit keeps the user's draft.
    pub(crate) fn open_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            return;
        }
        self.open = true;
        self.error = None;
        let initial = self.config.read(cx).config().tab_standard_width.to_string();
        let input = cx.new(|cx| InputState::new(window, cx));
        input.update(cx, |state, cx| state.set_value(initial, window, cx));
        let events = cx.subscribe_in(&input, window, |this, _input, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.commit_standard_width(window, cx);
            }
        });
        let observer = cx.observe(&input, |_, _, cx| cx.notify());
        self.width_input = Some(input);
        self._width_events = Some(events);
        self._width_observer = Some(observer);
        cx.notify();
    }

    /// Hides the section and drops the field. A write in flight keeps the
    /// route open instead, because closing it would hide the writer's answer
    /// from the user.
    pub(crate) fn close_page(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.open {
            return true;
        }
        if self.saving {
            return false;
        }
        self.open = false;
        self.error = None;
        self.width_input = None;
        self._width_events = None;
        self._width_observer = None;
        cx.notify();
        true
    }

    /// Whether the route may close without dropping a pending write.
    pub(crate) fn can_close(&self) -> bool {
        !self.saving
    }

    /// Focuses the control a settings search result names.
    ///
    /// A group title lands on that group's first control, so the result always
    /// opens where the user can act on it. The standard-width result lands on
    /// the field when it is shown and on the mode choice otherwise. Returns
    /// whether the title named a control on this section.
    pub(crate) fn focus_search_result(
        &self,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.text(cx, keys::tab_appearance::TAB_STANDARD_WIDTH) == title {
            if self.standard_mode(cx)
                && let Some(input) = &self.width_input
            {
                input.update(cx, |state, cx| state.focus(window, cx));
                return true;
            }
            self.width_mode_focus.focus(window, cx);
            return true;
        }
        let targets = [
            (keys::tab_appearance::TAB_WIDTH, &self.width_mode_focus),
            (keys::tab_appearance::TAB_WIDTH_MODE, &self.width_mode_focus),
            (
                keys::tab_appearance::TAB_ICONS_TITLE,
                &self.icons_show_focus,
            ),
            (keys::tab_appearance::TAB_ICONS_SHOW, &self.icons_show_focus),
        ];
        for (key, focus) in targets {
            if self.text(cx, key) == title {
                focus.focus(window, cx);
                return true;
            }
        }
        false
    }

    /// Saves the width mode the user chose.
    pub(crate) fn set_width_mode(&mut self, mode: &'static str, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.save(
            TabAppearanceEdit {
                tab_width_mode: Some(mode.to_string()),
                ..TabAppearanceEdit::default()
            },
            cx,
        );
    }

    /// Saves the field's width, normalized to the accepted range.
    ///
    /// A value that is not a number restores the saved width and writes
    /// nothing, the way the reference page's `Number.parseInt` check does. A
    /// failed write restores the field from the snapshot, which a failed edit
    /// never changes.
    pub(crate) fn commit_standard_width(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some(input) = self.width_input.clone() else {
            return;
        };
        let raw = input.read(cx).value().to_string();
        let saved = self.config.read(cx).config().tab_standard_width;
        let Ok(parsed) = raw.trim().parse::<u16>() else {
            self.write_width_input(saved.to_string(), window, cx);
            cx.notify();
            return;
        };
        let normalized = parsed.clamp(
            *TAB_STANDARD_WIDTH_RANGE.start(),
            *TAB_STANDARD_WIDTH_RANGE.end(),
        );
        self.write_width_input(normalized.to_string(), window, cx);
        if normalized == saved {
            cx.notify();
            return;
        }
        self.begin_save();
        cx.notify();
        let task = self.config.update(cx, |config, cx| {
            config.save_tab_appearance(
                TabAppearanceEdit {
                    tab_standard_width: Some(normalized),
                    ..TabAppearanceEdit::default()
                },
                cx,
            )
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| this.finish_width_save(result, window, cx));
            });
        })
        .detach();
    }

    /// Saves whether tabs show their shell's or host's icon.
    pub(crate) fn set_icons_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.save(
            TabAppearanceEdit {
                tab_icons_enabled: Some(enabled),
                ..TabAppearanceEdit::default()
            },
            cx,
        );
    }

    fn standard_mode(&self, cx: &App) -> bool {
        self.config.read(cx).config().tab_width_mode == STANDARD_WIDTH_MODE
    }

    /// Writes the field's text without moving the caret or saving.
    fn write_width_input(&self, value: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = &self.width_input {
            input.update(cx, |state, cx| state.set_value(value, window, cx));
        }
    }

    fn begin_save(&mut self) {
        self.saving = true;
        self.error = None;
    }

    /// Queues one edit and shows its result, then enables the controls again.
    fn save(&mut self, edit: TabAppearanceEdit, cx: &mut Context<Self>) {
        self.begin_save();
        cx.notify();
        let task = self
            .config
            .update(cx, |config, cx| config.save_tab_appearance(edit, cx));
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| this.finish_save(result, cx));
        })
        .detach();
    }

    fn finish_save(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        self.saving = false;
        match result {
            Ok(()) => self.error = None,
            Err(message) => self.error = Some(message),
        }
        cx.notify();
    }

    /// Applies a width write's result, putting the saved value back in the
    /// field when the file refused the edit.
    fn finish_width_save(
        &mut self,
        result: Result<(), String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let failed = result.is_err();
        self.finish_save(result, cx);
        if failed {
            let saved = self.config.read(cx).config().tab_standard_width;
            self.write_width_input(saved.to_string(), window, cx);
        }
    }

    fn values(&self, cx: &App) -> TabAppearanceValues {
        TabAppearanceValues::from(self.config.read(cx).config())
    }

    fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a tab appearance label: {error}");
            key.as_str().to_string()
        })
    }
}

/// Test access to the section's pending write and its error.
#[cfg(test)]
impl TabAppearanceSetting {
    pub(crate) fn is_saving(&self) -> bool {
        self.saving
    }

    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
}
