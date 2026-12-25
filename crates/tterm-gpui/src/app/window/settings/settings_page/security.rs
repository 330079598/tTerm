//! Lifecycle hooks for the optional security page.

use gpui_kit::{AnyElement, Context, Window};
use tterm_ui::tokens::theme::Theme;

use super::SettingsPage;

impl SettingsPage {
    pub(super) fn open_security(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(setting) = &self.security {
            setting.update(cx, |setting, cx| setting.open_page(window, cx));
        }
    }

    pub(super) fn security_can_close(&self, cx: &gpui_kit::App) -> bool {
        self.security
            .as_ref()
            .is_none_or(|setting| setting.read(cx).can_close())
    }

    pub(super) fn close_security(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.security
            .as_ref()
            .is_none_or(|setting| setting.update(cx, |setting, cx| setting.close_page(window, cx)))
    }

    pub(super) fn set_security_theme(&self, theme: Theme, cx: &mut Context<Self>) {
        if let Some(setting) = &self.security {
            setting.update(cx, |setting, cx| setting.set_theme(theme, cx));
        }
    }

    /// Returns focus to the security page itself, which owns no single field
    /// a search result could name.
    pub(super) fn focus_security(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(setting) = &self.security {
            setting.update(cx, |setting, cx| setting.focus.focus(window, cx));
        }
    }

    /// Offers Escape to a security dialog. Returns whether it was consumed.
    pub(super) fn dismiss_security_dialog(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(setting) = &self.security else {
            return false;
        };
        if !setting.read(cx).dialog_open() {
            return false;
        }
        setting.update(cx, |setting, cx| setting.dismiss_dialog(window, cx));
        true
    }
}

/// The security modal, mounted above the page only while its tab is showing,
/// so Escape and tab switches never leave it over another page.
pub(super) fn security_dialog(
    page: &mut SettingsPage,
    window: &Window,
    cx: &mut Context<SettingsPage>,
) -> Option<AnyElement> {
    if page.active_tab != super::SettingsTab::Security {
        return None;
    }
    let setting = page.security.as_ref()?;
    setting.update(cx, |setting, cx| setting.dialog(window, cx))
}
