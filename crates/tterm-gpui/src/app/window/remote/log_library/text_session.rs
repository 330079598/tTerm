//! The plain-text pane's load lifecycle and the Escape order for the overlay.
//!
//! Each load owns at most one read-only, searchable text entity. Leaving the
//! text view keeps the entity but clears its interaction; changing the log,
//! closing or deleting drops it together with its answer pipeline.

use std::sync::Arc;

#[cfg(test)]
use gpui_kit::App;
use gpui_kit::component::input::TextareaState;
use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Focusable as _, KeyDownEvent, Window, point, px};

use super::LogLibrary;
use super::model::{LogViewMode, TextState};

/// One session's loaded text and the entity that displays it.
pub(super) struct LoadedText {
    state: LoadedTextState,
    truncated: bool,
}

/// The text entity's lifecycle inside [`LoadedText`].
enum LoadedTextState {
    /// Freshly loaded text that the first text frame turns into its entity.
    Pending(String),
    /// The entity showing this load.
    Ready(Entity<TextareaState>),
}

impl LoadedText {
    /// Wraps freshly loaded text until the first frame creates its entity.
    pub(super) fn new(text: String, truncated: bool) -> Self {
        Self {
            state: LoadedTextState::Pending(text),
            truncated,
        }
    }

    /// Whether older bytes of an oversized log were left out of the preview.
    pub(super) fn is_truncated(&self) -> bool {
        self.truncated
    }

    /// The entity showing this load, once a text frame created it.
    pub(super) fn pane(&self) -> Option<&Entity<TextareaState>> {
        match &self.state {
            LoadedTextState::Pending(_) => None,
            LoadedTextState::Ready(pane) => Some(pane),
        }
    }

    /// Creates the entity on the first text frame, then reuses it.
    pub(super) fn ensure_pane(
        &mut self,
        window: &mut Window,
        cx: &mut Context<LogLibrary>,
    ) -> Entity<TextareaState> {
        match &self.state {
            LoadedTextState::Ready(pane) => pane.clone(),
            LoadedTextState::Pending(text) => {
                let source = text.clone();
                let pane = cx.new(move |cx| {
                    TextareaState::new(window, cx)
                        .searchable(true)
                        .default_value(source)
                });
                self.state = LoadedTextState::Ready(pane.clone());
                pane
            }
        }
    }
}

impl LogLibrary {
    /// Reads one session's text, dropping the old entity and any older answer.
    pub(super) fn load_text(&mut self, id: String, cx: &mut Context<Self>) {
        self.text_generation = self.text_generation.wrapping_add(1);
        let generation = self.text_generation;
        self.text = TextState::Loading;
        let backend = Arc::clone(&self.backend);
        cx.spawn(async move |library, cx| {
            let result = backend.load_text(id.clone()).await;
            let _ = library.update(cx, |library, cx| {
                if library.text_generation != generation
                    || library.selected.as_deref() != Some(id.as_str())
                {
                    return;
                }
                library.text = match result {
                    Ok(load) => TextState::Loaded(LoadedText::new(load.text, load.truncated)),
                    Err(error) => TextState::Failed(error),
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Reads the selected session's text again after a failure.
    pub(super) fn retry_text(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.selected.clone() {
            self.load_text(id, cx);
        }
    }

    /// Clears the loaded pane's search, selection and scroll before it goes.
    fn reset_text_pane_interaction(&mut self, cx: &mut Context<Self>) {
        let Some(pane) = self.loaded_text_pane().cloned() else {
            return;
        };
        pane.update(cx, |pane, cx| {
            let (open, has_query) = {
                let session = pane.search_session();
                (session.open, !session.query.is_empty())
            };
            if open || has_query {
                pane.set_search_query("", true, cx);
                pane.close_search(cx);
            }
            pane.set_selected_range(0..0, cx);
            pane.set_scroll_offset(point(px(0.0), px(0.0)), cx);
        });
    }

    /// Drops the loaded entity and any answer still on its way.
    pub(super) fn reset_text(&mut self) {
        self.text_generation = self.text_generation.wrapping_add(1);
        self.text = TextState::None;
    }

    /// Replaces the text state with the unavailable marker.
    pub(super) fn set_text_unavailable(&mut self, cx: &mut Context<Self>) {
        self.text_generation = self.text_generation.wrapping_add(1);
        self.text = TextState::Unavailable;
        cx.notify();
    }

    /// Clears the text pane's interaction when its view is hidden, keeping the
    /// entity so returning to the view needs no second copy of the text.
    fn leave_text_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.loaded_text_pane().cloned() else {
            return;
        };
        let focused = {
            let state = pane.read(cx);
            state.search_session().open || state.focus_handle(cx).is_focused(window)
        };
        self.reset_text_pane_interaction(cx);
        if focused {
            self.focus.focus(window, cx);
        }
    }

    /// Switches between replay and plain-text views, clearing the text pane's
    /// query, selection and scroll when the replay view takes over.
    pub(super) fn set_view_mode(
        &mut self,
        mode: LogViewMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.view_mode == mode {
            return;
        }
        self.view_mode = mode;
        if mode == LogViewMode::Replay {
            self.leave_text_view(window, cx);
        } else {
            self.replay_pause();
        }
        cx.notify();
    }

    /// The text entity the current load owns, if a text frame created it.
    pub(super) fn loaded_text_pane(&self) -> Option<&Entity<TextareaState>> {
        match &self.text {
            TextState::Loaded(loaded) => loaded.pane(),
            _ => None,
        }
    }

    /// The current text load's value, for state checks in tests.
    #[cfg(test)]
    pub(super) fn loaded_text_value(&self, cx: &App) -> Option<String> {
        let TextState::Loaded(loaded) = &self.text else {
            return None;
        };
        Some(match loaded {
            LoadedText {
                state: LoadedTextState::Pending(text),
                ..
            } => text.clone(),
            LoadedText {
                state: LoadedTextState::Ready(pane),
                ..
            } => pane.read(cx).value().to_string(),
        })
    }

    /// Selects another row from the list and keeps focus inside the overlay
    /// when it was on the text or its search, which the new load drops.
    pub(super) fn select_from_list(
        &mut self,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected.as_deref() == Some(id.as_str()) {
            return;
        }
        let had_text_focus = self.loaded_text_pane().is_some_and(|pane| {
            let state = pane.read(cx);
            state.search_session().open || state.focus_handle(cx).is_focused(window)
        });
        self.select(id, cx);
        if had_text_focus {
            self.focus.focus(window, cx);
        }
    }

    /// Closes an open in-body search and puts focus back on the body.
    fn close_text_search(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(pane) = self.loaded_text_pane().cloned() else {
            return false;
        };
        if !pane.read(cx).search_session().open {
            return false;
        }
        pane.update(cx, |pane, cx| {
            pane.close_search(cx);
            pane.focus(window, cx);
        });
        cx.notify();
        true
    }

    /// Escape closes the delete confirmation, then body search, then the
    /// library. Replay shortcuts move the playhead while the replay view is
    /// shown and the filter or a text field does not own the keyboard.
    /// Returns whether the key was consumed.
    pub(super) fn handle_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if event.keystroke.key == "escape" {
            if self.confirm.is_some() {
                self.cancel_delete(cx);
                return true;
            }
            if self.close_text_search(window, cx) {
                return true;
            }
            self.close(window, cx);
            return true;
        }
        if event.keystroke.modifiers.modified()
            || self.confirm.is_some()
            || self
                .filter_input
                .as_ref()
                .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window))
            || self
                .selected_entry()
                .and_then(|entry| self.shown_view(entry))
                != Some(LogViewMode::Replay)
            || self.replay.player_mut().is_none()
        {
            return false;
        }
        match event.keystroke.key.as_str() {
            "space" => {
                self.replay_toggle_playing();
                self.replay_sync_timer(cx);
                cx.notify();
                true
            }
            "left" => self.replay_seek_relative(-5_000.0, cx),
            "right" => self.replay_seek_relative(5_000.0, cx),
            "home" => self.replay_seek_to(0.0, cx),
            "end" => {
                self.replay_skip_to_end(cx);
                true
            }
            _ => false,
        }
    }

    /// Moves the replay playhead by `delta_ms` while keeping the playback state.
    fn replay_seek_relative(&mut self, delta_ms: f64, cx: &mut Context<Self>) -> bool {
        let Some(player) = self.replay.player_mut() else {
            return false;
        };
        player.seek_relative(delta_ms);
        cx.notify();
        true
    }

    /// Moves the replay playhead to `position_ms` while keeping playback.
    fn replay_seek_to(&mut self, position_ms: f64, cx: &mut Context<Self>) -> bool {
        let Some(player) = self.replay.player_mut() else {
            return false;
        };
        player.seek(position_ms);
        cx.notify();
        true
    }
}
