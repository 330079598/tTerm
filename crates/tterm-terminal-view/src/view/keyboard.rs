//! Routing GPUI keyboard events into the existing terminal encoder.

use gpui_kit::{Context, KeyDownEvent, KeyUpEvent, Keystroke, Window};
use tterm_terminal::mode::Modes;
use tterm_terminal::terminal::Scroll;

use super::TerminalView;
use crate::input::focus::focus_report;
use crate::input::keyboard::{KeyPress, KeyState, encode};

impl TerminalView {
    /// Applies the committed modifier policy without replacing the input sink or clearing composition.
    pub fn set_keyboard_config(&mut self, config: crate::input::keyboard::EncoderConfig) {
        self.keyboard = config;
    }

    pub(super) fn input_modes(&self) -> Modes {
        self.last_frame
            .as_ref()
            .map_or(Modes::NONE, |frame| frame.snapshot.modes())
    }

    pub(super) fn send_bytes(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        if bytes.is_empty() {
            return;
        }
        if let Some(input) = &self.input {
            input(bytes);
        }
        self.blink.reset();
        self.blink_task.take();
        self.invalidate(cx);
    }

    pub(super) fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.prefer_character_input {
            return;
        }
        if self.composition.active() {
            // Every key while a composition is live belongs to the IME. An
            // Enter confirms it, so remember that press to also swallow the
            // Enter release that follows the commit.
            self.ime_confirm = event.keystroke.key == "enter";
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if self.ime_confirm {
            if event.keystroke.key != "enter" {
                // The confirming Enter's release was lost or never delivered;
                // nothing else may stay suppressed by it.
                self.ime_confirm = false;
            } else if event.is_held {
                // Auto-repeat of the Enter that already confirmed the text.
                window.prevent_default();
                cx.stop_propagation();
                return;
            } else {
                // A non-repeat Enter after a commit is a new physical press,
                // not the press that confirmed the composition. If its KeyUp
                // went missing, this is the user's next real Enter and the
                // shell must receive it.
                self.ime_confirm = false;
            }
        }
        if self.keymap.as_ref().is_some_and(|route| route(event)) {
            self.consumed_keys.insert(event.keystroke.key.clone());
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if self.clipboard_key(&event.keystroke, window, cx)
            || self.encode_key(&event.keystroke, KeyState::Pressed, event.is_held, cx)
        {
            window.prevent_default();
            cx.stop_propagation();
        }
    }

    pub(super) fn on_key_up(
        &mut self,
        event: &KeyUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.consumed_keys.remove(&event.keystroke.key) {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if self.composition.active() {
            self.ime_confirm = false;
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        // The confirming Enter's release is swallowed once; a release that
        // belongs to a later press follows the normal encoder path.
        if self.ime_confirm && event.keystroke.key == "enter" {
            self.ime_confirm = false;
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if self.encode_key(&event.keystroke, KeyState::Released, false, cx) {
            window.prevent_default();
            cx.stop_propagation();
        }
    }

    fn encode_key(
        &mut self,
        keystroke: &Keystroke,
        state: KeyState,
        repeat: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut press = KeyPress::new(keystroke);
        press.state = state;
        press.repeat = repeat;
        let Some(bytes) = encode(&press, self.input_modes(), self.keyboard) else {
            return false;
        };
        if state == KeyState::Pressed && !press.is_modifier() {
            self.terminal.clear_selection();
            self.terminal.scroll(Scroll::Bottom);
        }
        if state == KeyState::Pressed {
            self.note_explicit_cursor_input(cx.background_executor().now());
        }
        self.send_bytes(&bytes, cx);
        true
    }

    pub(super) fn focus_changed(
        &mut self,
        focused: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.input_focused != focused {
            self.input_focused = focused;
            if let Some(bytes) = focus_report(self.input_modes(), focused) {
                self.send_bytes(bytes, cx);
            }
        }
        if !focused {
            self.ime_confirm = false;
            self.composition.clear();
            self.preedit = None;
            self.consumed_keys.clear();
            self.ime_hide_task.take();
            self.link.clear();
            window.notify_text_input_changed(&self.focus_handle);
            self.stop_blink();
        }
        window.invalidate_character_coordinates();
        self.invalidate(cx);
    }

    pub(super) fn observe_input_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.input_observed {
            return;
        }
        self.input_observed = true;
        cx.on_focus(&self.focus_handle, window, |view, window, cx| {
            view.focus_changed(window.is_window_active(), window, cx);
        })
        .detach();
        cx.on_blur(&self.focus_handle, window, |view, window, cx| {
            view.focus_changed(false, window, cx);
        })
        .detach();
        cx.observe_window_activation(window, |view, window, cx| {
            if !window.is_window_active() {
                view.focus_before_window_deactivation = view.focus_handle.is_focused(window);
            } else if view.focus_before_window_deactivation
                && !view.focus_handle.is_focused(window)
                && window.focused(cx).is_none()
            {
                window.focus(&view.focus_handle, cx);
            }
            let focused = window.is_window_active() && view.focus_handle.is_focused(window);
            view.focus_changed(focused, window, cx);
        })
        .detach();
    }
}
