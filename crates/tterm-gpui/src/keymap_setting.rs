//! The Keyboard Shortcuts settings page: the per-action bindings, the chord
//! recorder, the conflict check and the reset actions.
//!
//! Every control saves through [`ConfigState::save_keymap`] as soon as the
//! user finishes with it, the way the reference page does, so the page has no
//! Save button and no draft. A chord another action already owns is refused
//! before the write and named in the row that started the conflict. While a
//! recorder listens, the page focuses its own handle and consumes every
//! keydown, so the chord being recorded reaches no action. A write in flight
//! keeps the route open ([`KeymapSetting::can_close`]) and disables the
//! controls until it reports back. A failed write shows the writer's message
//! and leaves the saved bindings alone, because the configuration snapshot
//! only changes after the strict config file accepted the edit.

use gpui_kit::{App, Context, Entity, FocusHandle, KeyDownEvent, Task, Window};
use tterm_core::config::keymap::KeymapConfig;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::keymap::actions::{KeymapActionGroup, KeymapActionId};
use tterm_core::keymap::chord::{Chord, event_to_chord, serialize_chord};
use tterm_core::keymap::config::{
    EffectiveKeymap, KeymapConfig as ResolvedKeymapConfig, find_keymap_conflicts,
    resolve_effective_keymap,
};
use tterm_ui::tokens::theme::Theme;

mod view;

#[cfg(test)]
mod tests;

use crate::config_state::ConfigState;
use crate::locale::Locale;

/// The page, its error banner and the selectors the route tests look up.
pub(crate) const KEYMAP_SECTION_ID: &str = "settings-keymap";
/// The banner above the page that shows a failed write.
pub(crate) const KEYMAP_ERROR_ID: &str = "settings-keymap-error";
/// The header button that removes every override.
pub(crate) const KEYMAP_RESET_ALL_ID: &str = "keymap-reset-all";
/// The help text below the groups.
pub(crate) const KEYMAP_HELP_ID: &str = "keymap-help";

/// The debug selector of one action's group.
pub(crate) fn group_id(group: KeymapActionGroup) -> &'static str {
    match group {
        KeymapActionGroup::Workspace => "keymap-group-workspace",
        KeymapActionGroup::Tabs => "keymap-group-tabs",
        KeymapActionGroup::Terminal => "keymap-group-terminal",
        KeymapActionGroup::Sftp => "keymap-group-sftp",
        KeymapActionGroup::Zmodem => "keymap-group-zmodem",
        KeymapActionGroup::Editor => "keymap-group-editor",
    }
}

/// The debug selector of one action's recorder.
pub(crate) fn record_id(action: KeymapActionId) -> String {
    format!("keymap-record-{}", action.as_str())
}

/// The debug selector of one action's clear button.
pub(crate) fn clear_id(action: KeymapActionId) -> String {
    format!("keymap-clear-{}", action.as_str())
}

/// The debug selector of one action's restore-default button.
pub(crate) fn restore_id(action: KeymapActionId) -> String {
    format!("keymap-restore-{}", action.as_str())
}

/// The debug selector of one action's conflict message.
pub(crate) fn conflict_id(action: KeymapActionId) -> String {
    format!("keymap-conflict-{}", action.as_str())
}

/// The debug selector of one action's recording error.
pub(crate) fn error_id(action: KeymapActionId) -> String {
    format!("keymap-error-{}", action.as_str())
}

/// A chord the recorder refused because another action already owns it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct KeymapConflict {
    /// The action the user was recording when the conflict appeared.
    pub(crate) action_id: KeymapActionId,
    /// The actions that already own the chord, in registry order.
    pub(crate) owners: Vec<KeymapActionId>,
}

/// The Keyboard Shortcuts page, saved one binding at a time.
pub(crate) struct KeymapSetting {
    config: Entity<ConfigState>,
    locale: Entity<Locale>,
    theme: Theme,
    /// Whether the page formats and records macOS chords.
    mac: bool,
    open: bool,
    saving: bool,
    error: Option<String>,
    /// The action whose recorder is listening, if any.
    recording: Option<KeymapActionId>,
    /// The chord conflict the recorder refused, with the actions that own it.
    conflict: Option<KeymapConflict>,
    /// The action whose recording was rejected for a reason other than a chord
    /// clash, such as a tab-switch shortcut that did not end in a digit.
    recording_error: Option<KeymapActionId>,
    /// The handle that owns every keydown while a recorder listens.
    focus_handle: FocusHandle,
    /// The focus stop a settings search result for the page title lands on.
    header_focus: FocusHandle,
}

impl KeymapSetting {
    /// Creates the page over the shared configuration and locale.
    ///
    /// Both entities are observed, so an edit another surface wrote — a reset
    /// from the config file, a language switch — repaints every row without
    /// the page keeping a copy.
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
            mac: cfg!(target_os = "macos"),
            open: false,
            saving: false,
            error: None,
            recording: None,
            conflict: None,
            recording_error: None,
            focus_handle: cx.focus_handle(),
            header_focus: cx.focus_handle(),
        }
    }

    /// Replaces the platform the page formats and records chords for.
    ///
    /// Only a test uses this, so both the macOS and the Windows/Linux display
    /// and recorder rules run on every host.
    #[cfg(test)]
    pub(crate) fn with_platform(mut self, mac: bool) -> Self {
        self.mac = mac;
        self
    }

    /// Replaces the interface palette without touching a write in flight.
    pub(crate) fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        cx.notify();
    }

    /// Shows the page for this settings visit with the saved bindings.
    pub(crate) fn open_page(&mut self, cx: &mut Context<Self>) {
        if self.is_open() {
            return;
        }
        self.open = true;
        self.error = None;
        self.cancel_recording(cx);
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
        self.cancel_recording(cx);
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

    /// Whether a recorder is listening for the next chord.
    pub(crate) fn is_recording(&self) -> bool {
        self.recording.is_some()
    }

    /// Records or cancels a binding from one keydown.
    ///
    /// Returns `true` while a recorder owns the keyboard, whether or not the
    /// key became a chord, so the caller can swallow the event. Unmodified
    /// Escape cancels, and unmodified Backspace or Delete unbinds the action.
    /// A chord no action owns is saved at once; a clash is reported instead and
    /// waits for another chord.
    pub(crate) fn handle_record_key(
        &mut self,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(action_id) = self.recording else {
            return false;
        };
        if self.saving {
            return true;
        }
        let keystroke = &event.keystroke;
        if !keystroke.modifiers.modified() {
            match keystroke.key.as_str() {
                "escape" => {
                    self.cancel_recording(cx);
                    return true;
                }
                "backspace" | "delete" | "del" => {
                    self.clear_binding(action_id, cx);
                    return true;
                }
                _ => {}
            }
        }
        let Some(chord) = recorded_chord(event, self.mac) else {
            // A bare modifier press is not a chord; keep listening.
            return true;
        };
        if action_id == KeymapActionId::TabsSwitchToNth {
            let Some(chords) = nth_tab_chords(&chord) else {
                self.recording_error = Some(action_id);
                cx.notify();
                return true;
            };
            self.recording_error = None;
            self.set_binding(action_id, Some(chords), cx);
            return true;
        }
        let Some(serialized) = serialize_chord(&chord) else {
            return true;
        };
        self.recording_error = None;
        self.set_binding(action_id, Some(vec![serialized]), cx);
        true
    }

    /// Unbinds one action: the override stores an explicit unbound marker.
    pub(crate) fn clear_binding(&mut self, action_id: KeymapActionId, cx: &mut Context<Self>) {
        self.set_binding(action_id, None, cx);
    }

    /// Removes one action's override so its platform default applies again.
    pub(crate) fn restore_default(&mut self, action_id: KeymapActionId, cx: &mut Context<Self>) {
        self.recording_error = None;
        let mut overrides = self.overrides(cx);
        overrides.bindings.remove(action_id.as_str());
        self.persist(action_id, overrides, cx);
    }

    /// Removes every override, restoring the platform defaults.
    pub(crate) fn reset_all_overrides(&mut self, cx: &mut Context<Self>) {
        self.conflict = None;
        self.recording_error = None;
        let task = self.config.update(cx, |config, cx| {
            config.save_keymap(KeymapConfig::default(), cx)
        });
        self.await_save(task, cx);
    }

    /// Focuses the control a settings search result names.
    ///
    /// The page title lands on the header; an action's name lands on the
    /// recorder area the user would click to change it. Returns whether the
    /// title named something on this page.
    pub(crate) fn focus_search_result(
        &self,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.text(cx, keys::keymap::TITLE) == title {
            self.header_focus.focus(window, cx);
            return true;
        }
        for action in KeymapActionId::ALL {
            if self.text(cx, keys::keymap::action_key(*action)) == title {
                self.focus_handle.focus(window, cx);
                return true;
            }
        }
        false
    }

    /// The sparse overrides the config file currently holds.
    fn overrides(&self, cx: &App) -> KeymapConfig {
        self.config.read(cx).config().keymap.clone()
    }

    /// Resolves the saved overrides against this page's platform defaults.
    fn effective(&self, cx: &App) -> EffectiveKeymap {
        let overrides = self.overrides(cx);
        resolve_effective_keymap(&resolved(&overrides), self.mac)
    }

    /// Whether one action still has an override a restore could remove.
    fn can_restore_default(&self, action: KeymapActionId, cx: &App) -> bool {
        self.overrides(cx).bindings.contains_key(action.as_str())
    }

    /// Saves one action's override: `None` unbinds it, `Some` replaces its
    /// chords. The action with the restored default is a removal instead.
    fn set_binding(
        &mut self,
        action_id: KeymapActionId,
        chords: Option<Vec<String>>,
        cx: &mut Context<Self>,
    ) {
        let mut overrides = self.overrides(cx);
        overrides
            .bindings
            .insert(action_id.as_str().to_string(), chords);
        self.persist(action_id, overrides, cx);
    }

    /// Checks the edited overrides for a chord two actions would share, and
    /// saves them only when the chord map stays unambiguous.
    fn persist(
        &mut self,
        action_id: KeymapActionId,
        overrides: KeymapConfig,
        cx: &mut Context<Self>,
    ) {
        let effective = resolve_effective_keymap(&resolved(&overrides), self.mac);
        if let Some(owners) = find_keymap_conflicts(&effective).into_values().next() {
            self.conflict = Some(KeymapConflict { action_id, owners });
            cx.notify();
            return;
        }
        self.conflict = None;
        let task = self
            .config
            .update(cx, |config, cx| config.save_keymap(overrides, cx));
        self.await_save(task, cx);
    }

    /// Waits for the shared save so the page can show its result and enable
    /// the controls again; [`ConfigState`] publishes the accepted snapshot
    /// itself.
    fn await_save(&mut self, task: Task<Result<(), String>>, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.saving = true;
        self.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| this.finish_save(result, cx));
        })
        .detach();
    }

    /// Ends a save: a success leaves the recorder and a failure shows the
    /// writer's message in the banner above the groups.
    fn finish_save(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        self.saving = false;
        match result {
            Ok(()) => {
                self.error = None;
                self.recording = None;
                self.recording_error = None;
                self.conflict = None;
            }
            Err(message) => self.error = Some(message),
        }
        cx.notify();
    }

    /// Stops listening for a chord and drops the messages about the last one.
    fn cancel_recording(&mut self, cx: &mut Context<Self>) {
        self.recording = None;
        self.conflict = None;
        self.recording_error = None;
        cx.notify();
    }

    /// Starts or stops listening for one action's chord.
    fn toggle_recording(
        &mut self,
        action_id: KeymapActionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.saving {
            return;
        }
        self.conflict = None;
        self.recording_error = None;
        if self.recording == Some(action_id) {
            self.recording = None;
        } else {
            self.recording = Some(action_id);
            self.focus_handle.focus(window, cx);
        }
        cx.notify();
    }

    /// The catalogue text for one key in the current language.
    fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a keymap label: {error}");
            key.as_str().to_string()
        })
    }

    /// One translated template with a single interpolated text argument.
    fn text_argument(
        &self,
        cx: &App,
        key: TranslationKey,
        name: &'static str,
        value: &str,
    ) -> String {
        let arguments = [(name, ArgumentValue::Text(value))];
        let request = TranslationRequest::new(key).arguments(&arguments);
        self.locale
            .read(cx)
            .translate(request)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate a keymap template: {error}");
                key.as_str().to_string()
            })
    }
}

/// The saved overrides in the form the shared resolver reads.
fn resolved(overrides: &KeymapConfig) -> ResolvedKeymapConfig {
    ResolvedKeymapConfig {
        bindings: overrides.bindings.clone(),
    }
}

/// Whether a keydown is only a modifier press, which never becomes a chord.
fn is_modifier_key(key: &str) -> bool {
    matches!(
        key,
        "shift" | "control" | "alt" | "platform" | "function" | "meta"
    )
}

/// Converts a keydown to the chord the config file stores.
///
/// A modifier press reports no chord because the core map treats the modifier
/// name as a key on layouts whose own keys match it.
fn recorded_chord(event: &KeyDownEvent, mac: bool) -> Option<Chord> {
    if is_modifier_key(&event.keystroke.key) {
        return None;
    }
    event_to_chord(
        crate::terminal_demo::keymap::key_event_data(&event.keystroke, false),
        mac,
    )
}

/// The nine serialized tab-switch chords on the recorded chord's modifiers.
///
/// The reference page records one key for `tabs.switchToNth` and writes all
/// nine, because a tab switch has to end in a digit from 1 to 9.
fn nth_tab_chords(chord: &Chord) -> Option<Vec<String>> {
    if !matches!(
        chord.key.as_str(),
        "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9"
    ) {
        return None;
    }
    (1..=9)
        .map(|digit| {
            serialize_chord(&Chord {
                key: digit.to_string(),
                ..chord.clone()
            })
        })
        .collect()
}
