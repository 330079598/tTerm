//! The title bar only indicates whether the panel is open. Saved tabs are history.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context};
use tterm_core::i18n::keys;
use tterm_ui::tokens::gpui::hsla;

use super::{COLLAPSED_TABS_ICON, CollapsedTabsView};
use crate::app_window::chrome::actions::action_button;

/// The title-bar collapsed-tabs button.
pub const COLLAPSED_TABS_TRIGGER_ID: &str = "collapsed-tabs-trigger";

impl CollapsedTabsView {
    /// The title-bar button that opens and closes the panel.
    pub fn trigger_element(&self, cx: &mut Context<Self>) -> AnyElement {
        let label = self.text(cx, keys::collapsed_tabs::TITLE);
        action_button(
            COLLAPSED_TABS_TRIGGER_ID,
            label,
            COLLAPSED_TABS_ICON,
            self.theme,
        )
        .aria_expanded(self.open)
        .on_click(cx.listener(|this, _, window, cx| this.toggle(window, cx)))
        .when(self.open, |button| {
            button.bg(hsla(self.theme.colors.primary, 0.12))
        })
        .into_any_element()
    }
}
