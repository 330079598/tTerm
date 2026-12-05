//! Lifecycle hooks for the Keyboard Shortcuts page.
//!
//! The route forwards visits, the palette and the recorder, and mirrors the
//! recorder's state into the window's keymap router so the chord being
//! recorded reaches no action.

use gpui_kit::{App, Context, Div, KeyDownEvent, Stateful, Window};
use tterm_ui::tokens::theme::Theme;

use super::SettingsPage;

impl SettingsPage {
    /// Shows the page for this settings visit with the saved bindings.
    pub(super) fn open_keymap(&mut self, cx: &mut Context<Self>) {
        self.keymap.update(cx, |setting, cx| setting.open_page(cx));
    }

    /// Whether the route may close without dropping a pending write.
    pub(super) fn keymap_can_close(&self, cx: &App) -> bool {
        self.keymap.read(cx).can_close()
    }

    /// Hides the page, unless a write in flight keeps the route open.
    pub(super) fn close_keymap(&self, cx: &mut Context<Self>) -> bool {
        self.keymap.update(cx, |setting, cx| setting.close_page(cx))
    }

    pub(super) fn set_keymap_theme(&self, theme: Theme, cx: &mut Context<Self>) {
        self.keymap
            .update(cx, |setting, cx| setting.set_theme(theme, cx));
    }

    /// Renders the header, the action groups and the help text.
    pub(super) fn keymap_section(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.keymap
            .update(cx, |setting, cx| setting.section(window, cx))
    }

    /// Whether a recorder is listening for the next chord.
    pub(in crate::terminal_demo::window) fn is_recording_keymap(&self, cx: &App) -> bool {
        self.keymap.read(cx).is_recording()
    }

    /// Records or cancels a binding from one keydown. Returns `true` while a
    /// recorder owns the keyboard, so the caller can swallow the event.
    pub(in crate::terminal_demo::window) fn handle_keymap_record_key(
        &mut self,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        self.keymap
            .update(cx, |setting, cx| setting.handle_record_key(event, cx))
    }

    /// Focuses the control a settings search result names.
    pub(super) fn focus_keymap_search_result(
        &self,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.keymap.update(cx, |setting, cx| {
            setting.focus_search_result(title, window, cx)
        })
    }
}
