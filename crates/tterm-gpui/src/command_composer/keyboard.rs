//! The bar's keyboard handling. The field binds Enter, End and Ctrl-C itself,
//! so the bar claims those keys with a keystroke interceptor before the
//! bindings run.

use gpui_kit::{Context, Window};
use tterm_core::composer::input::{caret_on_first_line, caret_on_last_line, history_suggestion};

use super::CommandComposerView;

impl CommandComposerView {
    /// The unique command texts the history offers, newest first.
    fn history(&self) -> Vec<String> {
        let mut seen: Vec<String> = Vec::new();
        for command in &self.recent_commands {
            if !seen.contains(&command.command_text) {
                seen.push(command.command_text.clone());
            }
        }
        seen
    }

    /// The newest history entry that goes on past what is typed.
    pub(super) fn suggestion(&self) -> Option<String> {
        history_suggestion(&self.text, &self.history())
    }

    /// Recalls one history entry, or the draft when `index` is -1.
    fn recall(&mut self, index: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.history_index == -1 {
            self.history_draft = self.text.clone();
        }
        self.history_index = index;
        let text = if index == -1 {
            self.history_draft.clone()
        } else {
            self.history()
                .get(index.max(0) as usize)
                .cloned()
                .unwrap_or_default()
        };
        self.set_text(text, window, cx);
    }

    /// Moves to an older command; false when there is none.
    fn recall_older(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.history_index + 1 >= self.history().len() as isize {
            return false;
        }
        self.recall(self.history_index + 1, window, cx);
        true
    }

    /// Moves to a newer command or back to the draft; false when already there.
    fn recall_newer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.history_index < 0 {
            return false;
        }
        self.recall(self.history_index - 1, window, cx);
        true
    }

    /// Claims the keys the field would use for its own editing.
    ///
    /// GPUI dispatches key bindings before the key reaches an element, so a
    /// capture listener would miss Enter, End and Ctrl-C, which the field
    /// binds itself. The interceptor runs before those bindings, which is what
    /// lets the bar send, take a suggestion or interrupt the shell instead.
    pub(super) fn ensure_key_interceptor(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.key_interceptor.is_some() {
            return;
        }
        let handle = window.window_handle();
        let this = cx.weak_entity();
        self.key_interceptor = Some(cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != handle {
                return;
            }
            let handled = this
                .update(cx, |this, cx| {
                    if !this.open || this.target.is_none() {
                        return false;
                    }
                    this.handle_key(&event.keystroke, window, cx)
                })
                .unwrap_or(false);
            if handled {
                cx.stop_propagation();
                window.prevent_default();
            }
        }));
    }

    /// Handles a key before the field sees it, reporting whether it was used.
    pub(super) fn handle_key(
        &mut self,
        keystroke: &gpui_kit::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = keystroke.key.as_str();
        let modifiers = keystroke.modifiers;
        let (cursor, selection_start, selection_end) = self
            .input
            .as_ref()
            .map(|input| {
                let state = input.read(cx);
                (
                    state.cursor(),
                    state.selected_range().start,
                    state.selected_range().end,
                )
            })
            .unwrap_or((0, 0, 0));
        let no_selection = selection_start == selection_end;
        let at_end = cursor >= self.text.len();
        match key {
            "escape" if self.confirm_send => {
                self.confirm_send = false;
                cx.notify();
                true
            }
            "escape" => {
                // As the WebView's compose bar does, Escape hands the keyboard
                // back to the terminal and keeps the bar and its text for the next
                // command.
                self.focus_terminal(window, cx);
                true
            }
            "enter" if !modifiers.shift && !modifiers.alt => {
                self.submit(window, cx);
                true
            }
            "right" | "end" if no_selection && at_end && self.suggestion().is_some() => {
                if let Some(suggestion) = self.suggestion() {
                    self.history_index = -1;
                    self.set_text(suggestion, window, cx);
                }
                true
            }
            "up" if no_selection
                && caret_on_first_line(&self.text, utf16_offset(&self.text, cursor)) =>
            {
                self.recall_older(window, cx)
            }
            "down"
                if no_selection
                    && caret_on_last_line(&self.text, utf16_offset(&self.text, cursor)) =>
            {
                self.recall_newer(window, cx)
            }
            "c" if modifiers.control && !modifiers.platform && !modifiers.alt && no_selection => {
                self.send_raw(&[3], window, cx)
            }
            "d" if modifiers.control
                && !modifiers.platform
                && !modifiers.alt
                && !cfg!(target_os = "macos")
                && self.text.is_empty() =>
            {
                self.send_raw(&[4], window, cx)
            }
            _ => false,
        }
    }

    /// Writes one control byte to the focused pane.
    fn send_raw(&mut self, bytes: &[u8], window: &mut Window, cx: &mut Context<Self>) -> bool {
        match (self.hooks.on_send_raw)(bytes.to_vec(), window, cx) {
            Ok(()) => true,
            Err(error) => {
                if let Some(tab_id) = self.current_tab_id() {
                    self.notice = Some((tab_id, error));
                    cx.notify();
                }
                false
            }
        }
    }
}

/// The byte offset in `text` counted the way the core's caret helpers count.
fn utf16_offset(text: &str, byte_offset: usize) -> usize {
    let mut boundary = byte_offset.min(text.len());
    while boundary > 0 && !text.is_char_boundary(boundary) {
        boundary -= 1;
    }
    text[..boundary].encode_utf16().count()
}
