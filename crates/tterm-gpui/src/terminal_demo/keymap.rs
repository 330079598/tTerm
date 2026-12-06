//! Routes a keydown through the core application keymap before terminal encoding.
//!
//! The view asks this router once per keydown. A mounted handler must accept
//! the action for the key to be swallowed; otherwise the chord continues to
//! the terminal encoder. The public router gives later action owners a
//! production registration point; the prototype already uses the persisted
//! bindings so the routing priority is fixed now.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use gpui_kit::{KeyDownEvent, Keystroke};
use tterm_core::config::keymap::KeymapConfig as PersistedKeymapConfig;
use tterm_core::keymap::actions::KeymapActionId;
use tterm_core::keymap::chord::{EditableTarget, KeyEventData};
use tterm_core::keymap::config::{KeymapConfig, build_chord_index, resolve_effective_keymap};
use tterm_core::keymap::dispatcher::{
    DispatchEnvironment, DispatchEvent, KeymapHandler, dispatch_keydown_event,
    resolve_keydown_action,
};
use tterm_terminal_view::input::keyboard::EncoderConfig;

/// The mounted keymap of one window.
pub struct KeymapRouter {
    mac: bool,
    /// The serialized-chord lookup, rebuilt in place when a keymap edit is
    /// accepted so every mounted handler keeps working.
    index: RefCell<BTreeMap<String, KeymapActionId>>,
    handlers: RefCell<BTreeMap<KeymapActionId, Vec<KeymapHandler>>>,
    /// Whether a settings recorder owns the keyboard. A suppressed router never
    /// resolves a chord, so the recorded key reaches no action.
    suppressed: Cell<bool>,
}

impl KeymapRouter {
    /// Builds the router from the persisted overrides and platform defaults.
    pub fn new(config: &PersistedKeymapConfig, mac: bool) -> Self {
        let index = chord_index(config, mac);
        Self {
            mac,
            index: RefCell::new(index),
            handlers: RefCell::new(BTreeMap::new()),
            suppressed: Cell::new(false),
        }
    }

    /// Rebuilds the lookup after the strict config file accepted a keymap
    /// edit, so a new or cleared binding routes on the next keydown without
    /// remounting a handler.
    pub fn set_config(&self, config: &PersistedKeymapConfig) {
        *self.index.borrow_mut() = chord_index(config, self.mac);
    }

    /// The serialized chord currently bound to `action`, if any.
    ///
    /// The lookup is keyed by chord, so a caller that shows the binding of an
    /// action, such as a shortcut badge, needs this reverse direction.
    pub fn chord_for(&self, action: KeymapActionId) -> Option<String> {
        self.index
            .borrow()
            .iter()
            .find(|(_, bound)| **bound == action)
            .map(|(chord, _)| chord.clone())
    }

    /// Pauses or resumes dispatch while a settings recorder captures a chord.
    pub fn set_suppressed(&self, suppressed: bool) {
        self.suppressed.set(suppressed);
    }

    /// Whether dispatch is paused for a settings recorder.
    pub fn is_suppressed(&self) -> bool {
        self.suppressed.get()
    }

    /// Mounts a handler for an action. Every mounted handler gets the event;
    /// the key is consumed only when at least one accepts it.
    pub fn register(&self, action: KeymapActionId, handler: KeymapHandler) {
        self.handlers
            .borrow_mut()
            .entry(action)
            .or_default()
            .push(handler);
    }

    /// Returns the action when a mounted handler accepted the keydown.
    ///
    /// `composing` says whether an IME composition owns the keyboard. A
    /// composing keydown never names a chord, because the platform's input
    /// method has to commit or cancel the preedit itself.
    pub fn dispatch(&self, event: &KeyDownEvent, composing: bool) -> Option<KeymapActionId> {
        if event.prefer_character_input || composing {
            return None;
        }
        let mut event = DispatchEvent {
            data: key_event_data(&event.keystroke, composing),
            target: EditableTarget {
                form_control: false,
                content_editable: false,
                editable_ancestor: false,
            },
            prevented: false,
            stopped: false,
        };
        let mut handlers = self.handlers.borrow_mut();
        let index = self.index.borrow();
        let mut environment = DispatchEnvironment {
            suppressed: self.suppressed.get(),
            layer_open: false,
            mac: self.mac,
            index: &index,
            handlers: &mut handlers,
        };
        dispatch_keydown_event(&mut event, &mut environment)
    }

    /// Returns the action a keydown names, without running a handler.
    ///
    /// The SFTP drawer owns its chords only while it has focus, so it asks
    /// this instead of mounting window-wide handlers that would take the
    /// chords from a terminal.
    pub fn action_for(&self, event: &KeyDownEvent) -> Option<KeymapActionId> {
        if event.prefer_character_input || self.suppressed.get() {
            return None;
        }
        let index = self.index.borrow();
        resolve_keydown_action(
            key_event_data(&event.keystroke, false),
            EditableTarget {
                form_control: false,
                content_editable: false,
                editable_ancestor: false,
            },
            &index,
            self.mac,
        )
    }

    /// Whether the application keymap consumes this keydown.
    pub fn route(&self, event: &KeyDownEvent) -> bool {
        self.dispatch(event, false).is_some()
    }
}

/// A keydown that the view can hand to the router.
pub(crate) fn route_keymap(router: &Rc<KeymapRouter>, event: &KeyDownEvent) -> bool {
    router.route(event)
}

/// The serialized-chord lookup a persisted keymap resolves to on `mac`.
fn chord_index(config: &PersistedKeymapConfig, mac: bool) -> BTreeMap<String, KeymapActionId> {
    let bindings = KeymapConfig {
        bindings: config.bindings.clone(),
    };
    build_chord_index(&resolve_effective_keymap(&bindings, mac))
}

/// Builds the encoder policy from the persisted macOS Option setting.
///
/// Only macOS reads the setting. Every other platform keeps the encoder's
/// existing non-macOS policy, where Alt is always a Meta prefix.
pub(crate) const fn encoder_config(mac: bool, mac_option_is_meta: bool) -> EncoderConfig {
    if mac {
        EncoderConfig::macos(mac_option_is_meta)
    } else {
        EncoderConfig {
            alt_sends_escape: true,
        }
    }
}

/// The keydown fields the core chord mapper can use.
pub(crate) fn key_event_data(keystroke: &Keystroke, composing: bool) -> KeyEventData<'_> {
    KeyEventData {
        key: core_key(&keystroke.key),
        code: None,
        meta: keystroke.modifiers.platform,
        ctrl: keystroke.modifiers.control,
        alt: keystroke.modifiers.alt,
        shift: keystroke.modifiers.shift,
        composing,
    }
}

/// Converts GPUI's logical key names to the names accepted by the core chord map.
fn core_key(key: &str) -> &str {
    match key {
        "up" => "arrowup",
        "down" => "arrowdown",
        "left" => "arrowleft",
        "right" => "arrowright",
        "return" => "enter",
        "esc" => "escape",
        "del" => "delete",
        "ins" => "insert",
        _ => key,
    }
}

#[cfg(test)]
mod tests;
