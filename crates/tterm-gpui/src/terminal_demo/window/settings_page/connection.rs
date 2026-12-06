//! Lifecycle hooks for the Connection page.
//!
//! The page saves every control itself, so the route only forwards the visits,
//! the palette and a settings search result, and mounts the cards while the
//! Connection tab is showing.

use gpui_kit::{App, Context, Stateful, Window};
use tterm_ui::tokens::theme::Theme;

use super::SettingsPage;

impl SettingsPage {
    /// Shows the page for this settings visit with the saved values.
    pub(super) fn open_connection(&mut self, cx: &mut Context<Self>) {
        self.connection
            .update(cx, |setting, cx| setting.open_page(cx));
    }

    /// Whether the route may close without dropping a pending write.
    pub(super) fn connection_can_close(&self, cx: &App) -> bool {
        self.connection.read(cx).can_close()
    }

    /// Hides the page, unless a write in flight keeps the route open.
    pub(super) fn close_connection(&self, cx: &mut Context<Self>) -> bool {
        self.connection
            .update(cx, |setting, cx| setting.close_page(cx))
    }

    /// Replaces the page's palette without touching a write in flight.
    pub(super) fn set_connection_theme(&self, theme: Theme, cx: &mut Context<Self>) {
        self.connection
            .update(cx, |setting, cx| setting.set_theme(theme, cx));
    }

    /// Renders the connection recovery, typing, shell integration, jump-host,
    /// sudo and monitor cards.
    pub(super) fn connection_section(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui_kit::Div> {
        self.connection
            .update(cx, |setting, cx| setting.section(window, cx))
    }

    /// Focuses the control a settings search result names and reports the card
    /// the panel should scroll to.
    pub(super) fn focus_connection_search_result(
        &self,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        self.connection.update(cx, |setting, cx| {
            setting.focus_search_result(title, window, cx)
        })
    }
}
