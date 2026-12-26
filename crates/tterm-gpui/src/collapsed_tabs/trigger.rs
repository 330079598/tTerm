//! The title bar only indicates whether the panel is open. Saved tabs are history.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, div};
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
        self.trigger_element_with_label(label, cx)
    }

    /// The title-bar button with an explicit accessible label, so the window
    /// can include the shortcut chord its keymap binds.
    pub fn trigger_element_with_label(&self, label: String, cx: &mut Context<Self>) -> AnyElement {
        let button = action_button(
            COLLAPSED_TABS_TRIGGER_ID,
            label,
            COLLAPSED_TABS_ICON,
            self.theme,
        )
        .aria_expanded(self.open)
        .on_click(cx.listener(|this, _, window, cx| this.toggle(window, cx)))
        .when(self.open, |button| {
            button.bg(hsla(self.theme.colors.primary, 0.12))
        });
        let view = cx.entity().downgrade();
        let measured = Rc::clone(&self.trigger_bounds);
        div()
            .on_children_prepainted(move |children, _, cx| {
                let next = children.first().copied();
                if measured.replace(next) != next {
                    let _ = view.update(cx, |_, cx| cx.notify());
                }
            })
            .child(button)
            .into_any_element()
    }
}
