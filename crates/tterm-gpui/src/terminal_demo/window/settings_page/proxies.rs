//! Lifecycle hooks for the optional proxies page.

use gpui_kit::{AnyElement, Context, Window};
use tterm_ui::tokens::theme::Theme;

use super::SettingsPage;

impl SettingsPage {
    pub(super) fn open_proxies(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(setting) = &self.proxies {
            setting.update(cx, |setting, cx| setting.open_page(window, cx));
        }
    }

    pub(super) fn proxies_can_close(&self, cx: &gpui_kit::App) -> bool {
        self.proxies
            .as_ref()
            .is_none_or(|setting| setting.read(cx).can_close())
    }

    pub(super) fn close_proxies(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.proxies
            .as_ref()
            .is_none_or(|setting| setting.update(cx, |setting, cx| setting.close_page(window, cx)))
    }

    pub(super) fn set_proxies_theme(&self, theme: Theme, cx: &mut Context<Self>) {
        if let Some(setting) = &self.proxies {
            setting.update(cx, |setting, cx| setting.set_theme(theme, cx));
        }
    }

    /// Offers Escape to a proxies dialog. Returns whether it was consumed.
    pub(super) fn dismiss_proxies_dialog(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(setting) = &self.proxies else {
            return false;
        };
        if !setting.read(cx).dialog_open() {
            return false;
        }
        setting.update(cx, |setting, cx| setting.dismiss_dialog(window, cx));
        true
    }
}

/// The proxies modal, mounted above the page only while its tab is showing, so
/// Escape and tab switches never leave it over another page.
pub(super) fn proxies_dialog(
    page: &mut SettingsPage,
    window: &Window,
    cx: &mut Context<SettingsPage>,
) -> Option<AnyElement> {
    if page.active_tab != super::SettingsTab::Proxies {
        return None;
    }
    let setting = page.proxies.as_ref()?;
    setting.update(cx, |setting, cx| setting.dialog(window, cx))
}
