//! Lifecycle hooks for the Highlighting page.
//!
//! The page saves one edit at a time and renders its own dialogs, so the route
//! only forwards the visits, the palette and Escape, and mounts the overlay
//! above the panel while the Highlighting tab is showing.

use gpui_kit::{AnyElement, App, Context, Div, Stateful, Window};
use tterm_terminal::palette::TerminalPalette;
use tterm_ui::tokens::theme::Theme;

use super::SettingsPage;
use super::tabs::SettingsTab;

impl SettingsPage {
    /// Shows the page for this settings visit with the saved sets.
    pub(super) fn open_highlight(&mut self, cx: &mut Context<Self>) {
        self.highlight
            .update(cx, |setting, cx| setting.open_page(cx));
    }

    /// Whether the route may close without dropping a pending write.
    pub(super) fn highlight_can_close(&self, cx: &App) -> bool {
        self.highlight.read(cx).can_close()
    }

    /// Hides the page, unless a write in flight keeps the route open.
    pub(super) fn close_highlight(&self, cx: &mut Context<Self>) -> bool {
        self.highlight
            .update(cx, |setting, cx| setting.close_page(cx))
    }

    pub(super) fn set_highlight_theme(&self, theme: Theme, cx: &mut Context<Self>) {
        self.highlight
            .update(cx, |setting, cx| setting.set_theme(theme, cx));
    }

    /// Keeps the swatches and the preview resolving through the live palette.
    pub(super) fn set_highlight_palette(&self, palette: TerminalPalette, cx: &mut Context<Self>) {
        self.highlight
            .update(cx, |setting, cx| setting.set_terminal_palette(palette, cx));
    }

    /// Renders the switches, the sets and rules, and the preview.
    pub(super) fn highlight_section(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.highlight
            .update(cx, |setting, cx| setting.section(window, cx))
    }

    /// Closes an open set name or confirmation dialog, or else an open custom
    /// color panel. Returns whether Escape was consumed, so it leaves the page
    /// only when neither is open.
    pub(in crate::app::window) fn dismiss_highlight_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.highlight.update(cx, |setting, cx| {
            setting.dismiss_dialog(window, cx) || setting.cancel_custom_picker(window, cx)
        })
    }

    /// Focuses the control a settings search result names.
    pub(super) fn focus_highlight_search_result(
        &self,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.highlight.update(cx, |setting, cx| {
            setting.focus_search_result(title, window, cx)
        })
    }
}

/// The Highlighting page's dialogs, mounted above the page only while its tab
/// is showing, so Escape and tab switches never leave one over another page.
pub(super) fn highlight_overlay(
    page: &mut SettingsPage,
    window: &mut Window,
    cx: &mut Context<SettingsPage>,
) -> Option<AnyElement> {
    if page.active_tab != SettingsTab::Highlight {
        return None;
    }
    page.highlight
        .update(cx, |setting, cx| setting.overlay(window, cx))
}
