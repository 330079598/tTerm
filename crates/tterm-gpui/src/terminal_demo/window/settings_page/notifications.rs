//! Lifecycle hooks for the Notifications page.
//!
//! The page saves one edit at a time and renders its own cards, so the route
//! only forwards the visits, the palette, the Escape key, the search focus and
//! the one link that leaves for Terminal settings.

use gpui_kit::{AnyElement, App, Context, IntoElement as _, Window};
use tterm_ui::tokens::theme::Theme;

use super::SettingsPage;
use super::tabs::SettingsTab;

impl SettingsPage {
    /// Shows the page for this settings visit and reads the notification
    /// permission and the agent statuses again.
    pub(super) fn open_notifications(&mut self, cx: &mut Context<Self>) {
        let page = cx.entity().downgrade();
        self.notification.update(cx, |setting, _| {
            setting.set_open_terminal_settings(std::sync::Arc::new(move |window, app| {
                let _ = page.update(app, |this, cx| {
                    this.select_tab(SettingsTab::Terminal, window, cx);
                });
            }));
        });
        self.notification
            .update(cx, |setting, cx| setting.open_page(cx));
    }

    /// Whether the route may close without dropping a pending write.
    pub(super) fn notifications_can_close(&self, cx: &App) -> bool {
        self.notification.read(cx).can_close()
    }

    /// Hides the page, unless a write in flight keeps the route open.
    pub(super) fn close_notifications(&self, cx: &mut Context<Self>) -> bool {
        self.notification
            .update(cx, |setting, cx| setting.close_page(cx))
    }

    pub(super) fn set_notifications_theme(&self, theme: Theme, cx: &mut Context<Self>) {
        self.notification
            .update(cx, |setting, cx| setting.set_theme(theme, cx));
    }

    /// Renders the four cards.
    pub(super) fn notifications_section(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.notification.update(cx, |setting, cx| {
            setting.section(window, cx).into_any_element()
        })
    }

    /// Focuses the control a settings search result names.
    pub(super) fn focus_notifications_search_result(
        &self,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.notification.update(cx, |setting, cx| {
            setting.focus_search_result(title, window, cx)
        })
    }
}
