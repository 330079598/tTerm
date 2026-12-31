//! Escape handling for the settings page.
//!
//! The cascade mirrors what the shell paints: overlays mounted above the page
//! come first, then the editors and popovers inside the active tab, and finally
//! the search query. Search results replace the tab content, so an inline
//! editor is not on screen while a query is present and only the overlays can
//! be open above them.

use gpui_kit::{Context, Window};

use super::SettingsPage;
use super::tabs::SettingsTab;

impl SettingsPage {
    /// Dismisses the topmost overlay, editor or search query. Returns whether
    /// Escape was consumed, so the route leaves the page only when nothing was
    /// open.
    pub(in crate::app::window) fn dismiss_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.active_tab == SettingsTab::Highlight && self.dismiss_highlight_dialog(window, cx) {
            return true;
        }
        // The Clear Session confirmation is mounted above the page regardless
        // of the active tab.
        if self.general.update(cx, |setting, cx| {
            setting.dismiss_maintenance_dialog(window, cx)
        }) {
            return true;
        }
        if self.dismiss_profile_groups_dialog(window, cx) {
            return true;
        }
        if self.dismiss_data_migration_dialog(cx) {
            return true;
        }
        if self.active_tab == SettingsTab::Security && self.dismiss_security_dialog(window, cx) {
            return true;
        }
        if self.active_tab == SettingsTab::Mcp && self.dismiss_mcp_dialog(window, cx) {
            return true;
        }
        if self.active_tab == SettingsTab::Proxies && self.dismiss_proxies_dialog(window, cx) {
            return true;
        }
        if self.active_tab == SettingsTab::Appearance && self.dismiss_theme_dialog(window, cx) {
            return true;
        }
        if !self.query.is_empty() {
            return self.clear_search(window, cx);
        }
        if self.active_tab == SettingsTab::Appearance {
            if self.theme_setting.read(cx).library_open() {
                return self
                    .theme_setting
                    .update(cx, |setting, cx| setting.cancel_library(window, cx));
            }
            if self
                .tab_appearance
                .update(cx, |setting, cx| setting.dismiss_hex(window, cx))
            {
                if window.focused(cx).is_none() {
                    self.tab_focus(SettingsTab::Appearance).focus(window, cx);
                }
                return true;
            }
        }
        if self.active_tab == SettingsTab::LocalShells
            && self
                .local_shells
                .update(cx, |setting, cx| setting.dismiss_editor(cx))
        {
            if self.local_shells.read(cx).can_close() {
                self.tab_focus(SettingsTab::LocalShells).focus(window, cx);
            }
            return true;
        }
        if self.active_tab == SettingsTab::Notifications
            && self.notification.update(cx, |setting, cx| {
                setting.dismiss_custom_agent_editor(window, cx)
            })
        {
            if self.notification.read(cx).custom_agent_editor().is_none() {
                self.tab_focus(SettingsTab::Notifications).focus(window, cx);
            }
            return true;
        }
        false
    }
}
