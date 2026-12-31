//! Lifecycle hooks for the optional AI access (MCP) page.

use gpui_kit::{AnyElement, App, Context, Window};
use tterm_ui::tokens::theme::Theme;

use super::SettingsPage;
use super::tabs::SettingsTab;

impl SettingsPage {
    pub(super) fn open_mcp(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(setting) = &self.mcp {
            setting.update(cx, |setting, cx| setting.open_page(window, cx));
        }
    }

    pub(super) fn mcp_can_close(&self, cx: &App) -> bool {
        self.mcp
            .as_ref()
            .is_none_or(|setting| setting.read(cx).can_close())
    }

    pub(super) fn close_mcp(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.mcp
            .as_ref()
            .is_none_or(|setting| setting.update(cx, |setting, cx| setting.close_page(window, cx)))
    }

    pub(super) fn set_mcp_theme(&self, theme: Theme, cx: &mut Context<Self>) {
        if let Some(setting) = &self.mcp {
            setting.update(cx, |setting, cx| setting.set_theme(theme, cx));
        }
    }

    /// Switches the MCP page to the sub-tab that owns a search result title and
    /// returns focus to the page itself.
    pub(super) fn focus_mcp_search_result(
        &mut self,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(setting) = &self.mcp {
            setting.update(cx, |setting, cx| {
                setting.select_tab_for_search_title(title, cx);
                setting.focus_page(window, cx);
            });
        }
    }

    /// Offers Escape to the active MCP dialog. Returns whether it consumed it.
    pub(super) fn dismiss_mcp_dialog(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(setting) = &self.mcp else {
            return false;
        };
        setting.update(cx, |setting, cx| setting.dismiss_dialog(window, cx))
    }
}

/// The MCP modal, mounted above the page only while its tab is showing, so
/// Escape and tab switches never leave it over another page.
pub(super) fn mcp_dialog(
    page: &mut SettingsPage,
    window: &Window,
    cx: &mut Context<SettingsPage>,
) -> Option<AnyElement> {
    if page.active_tab != SettingsTab::Mcp {
        return None;
    }
    let setting = page.mcp.as_ref()?;
    setting.update(cx, |setting, cx| setting.dialog(window, cx))
}
