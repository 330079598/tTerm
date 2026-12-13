//! Lifecycle hooks for the Logging page.
//!
//! The page saves one change at a time and renders its own cards, so the route
//! only forwards the visits, the palette, the search focus and the pending
//! write that keeps the settings tab open.

use gpui_kit::{AnyElement, App, Context, IntoElement as _, Window};
use tterm_ui::tokens::theme::Theme;

use super::SettingsPage;

impl SettingsPage {
    /// Shows the page for this settings visit and reads the manager's status.
    pub(super) fn open_logging(&mut self, cx: &mut Context<Self>) {
        self.logging.update(cx, |setting, cx| setting.open_page(cx));
    }

    /// Whether the route may close without dropping a pending write.
    pub(super) fn logging_can_close(&self, cx: &App) -> bool {
        self.logging.read(cx).can_close()
    }

    /// Hides the page, unless a write in flight keeps the route open.
    pub(super) fn close_logging(&self, cx: &mut Context<Self>) -> bool {
        self.logging
            .update(cx, |setting, cx| setting.close_page(cx))
    }

    pub(super) fn set_logging_theme(&self, theme: Theme, cx: &mut Context<Self>) {
        self.logging
            .update(cx, |setting, cx| setting.set_theme(theme, cx));
    }

    /// Renders the cards.
    pub(super) fn logging_section(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.logging
            .update(cx, |setting, cx| setting.section(window, cx))
            .into_any_element()
    }

    /// Focuses the control a settings search result names.
    pub(super) fn focus_logging_search_result(
        &self,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.logging.update(cx, |setting, cx| {
            setting.focus_search_result(title, window, cx)
        })
    }
}
