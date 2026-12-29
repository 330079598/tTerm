//! Live palette updates for the settings route and its editors.

use gpui_kit::{AnyElement, Context, Window};
use tterm_terminal::palette::TerminalPalette;
use tterm_ui::tokens::theme::Theme;

use super::{SettingsPage, SettingsTab};

impl SettingsPage {
    /// Whether the theme page may close without losing a pending write.
    pub(super) fn theme_can_close(&self, cx: &gpui_kit::App) -> bool {
        self.theme_setting.read(cx).can_close(cx)
    }

    /// Offers Escape to the theme editor or a theme dialog. Returns whether
    /// it was consumed.
    pub(super) fn dismiss_theme_dialog(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.theme_setting.read(cx).dialog_open() {
            return false;
        }
        self.theme_setting
            .update(cx, |setting, cx| setting.dismiss_dialog(window, cx));
        true
    }

    /// The live theme editor, so the window can subscribe to its transient
    /// previews without reaching through the page's private fields.
    pub(crate) fn theme_setting_entity(
        &self,
    ) -> gpui_kit::Entity<crate::settings::theme::ThemeSetting> {
        self.theme_setting.clone()
    }

    /// Replaces every page palette without closing the route or dropping a
    /// draft. The search field is painted from `self.theme` on each frame, so
    /// notifying the page also updates it.
    pub(crate) fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        self.scrollback
            .update(cx, |setting, cx| setting.set_theme(theme, cx));
        self.font
            .update(cx, |setting, cx| setting.set_theme(theme, cx));
        self.theme_setting
            .update(cx, |setting, cx| setting.set_theme(theme, cx));
        self.window_appearance
            .update(cx, |setting, cx| setting.set_theme(theme, cx));
        self.tab_appearance
            .update(cx, |setting, cx| setting.set_theme(theme, cx));
        self.pane_appearance
            .update(cx, |setting, cx| setting.set_theme(theme, cx));
        self.appearance
            .update(cx, |setting, cx| setting.set_theme(theme, cx));
        self.clipboard
            .update(cx, |setting, cx| setting.set_theme(theme, cx));
        self.command_marks
            .update(cx, |setting, cx| setting.set_theme(theme, cx));
        self.local_shells
            .update(cx, |setting, cx| setting.set_theme(theme, cx));
        self.general
            .update(cx, |setting, cx| setting.set_theme(theme, cx));
        self.set_connection_theme(theme, cx);
        self.set_highlight_theme(theme, cx);
        self.set_notifications_theme(theme, cx);
        self.set_updates_theme(theme, cx);
        self.set_keymap_theme(theme, cx);
        self.set_logging_theme(theme, cx);
        self.set_profile_groups_theme(theme, cx);
        self.set_proxies_theme(theme, cx);
        self.set_security_theme(theme, cx);
        self.set_mcp_theme(theme, cx);
        if let Some(setting) = &self.data_migration {
            setting.update(cx, |setting, cx| setting.set_theme(theme, cx));
        }
        cx.notify();
    }

    /// Keeps the Highlighting page's swatches and preview on the live palette.
    ///
    /// A theme switch changes what a rule's palette name means, so the page
    /// follows the terminal the views are painting with.
    pub(crate) fn set_terminal_palette(
        &mut self,
        palette: TerminalPalette,
        cx: &mut Context<Self>,
    ) {
        self.set_highlight_palette(palette, cx);
    }

    /// Keeps the appearance editor's draft rules in step with the window.
    pub(crate) fn set_system_dark(&mut self, system_dark: bool, cx: &mut Context<Self>) {
        self.theme_setting
            .update(cx, |setting, cx| setting.set_system_dark(system_dark, cx));
    }
}

/// The Appearance page's modal, mounted above the page only while its tab is
/// showing, so Escape and tab switches never leave it over another page.
pub(super) fn theme_dialog(
    page: &mut SettingsPage,
    window: &mut Window,
    cx: &mut Context<SettingsPage>,
) -> Option<AnyElement> {
    if page.active_tab != SettingsTab::Appearance {
        return None;
    }
    page.theme_setting
        .update(cx, |setting, cx| setting.dialog(window, cx))
}

/// The theme importer's modal, mounted beside the editor for the same reason.
pub(super) fn theme_import_dialog(
    page: &mut SettingsPage,
    cx: &mut Context<SettingsPage>,
) -> Option<AnyElement> {
    if page.active_tab != SettingsTab::Appearance {
        return None;
    }
    page.theme_setting
        .update(cx, |setting, _| setting.import_element())
}
