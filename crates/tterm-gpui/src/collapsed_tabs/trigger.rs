//! The title-bar button that opens the collapsed-tabs panel.
//!
//! The button always shows the OneTab funnel, because putting tabs away is
//! available from any window. The open panel tints the button with the primary
//! colour, and a corner badge counts the sessions the sets still hold, so the
//! one place that says "these tabs are waiting" stays visible while it is true
//! without widening the title bar's row.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, FontWeight, Role, TestSupportExt as _, div, px};
use tterm_core::i18n::keys;
use tterm_core::workspace::collapsed_tabs::count_collapsed_tabs;
use tterm_ui::components::icons::{FUNNEL, icon};
use tterm_ui::tokens::gpui::hsla;

use super::CollapsedTabsView;

/// The title-bar collapsed-tabs button.
pub const COLLAPSED_TABS_TRIGGER_ID: &str = "collapsed-tabs-trigger";
/// The count badge inside the trigger.
pub const COLLAPSED_TABS_TRIGGER_BADGE_ID: &str = "collapsed-tabs-trigger-badge";

/// The hit area and icon size the title bar's other actions use.
const TRIGGER_SIZE: f32 = 28.0;
const ICON_SIZE: f32 = 16.0;

impl CollapsedTabsView {
    /// The title-bar button that opens and closes the panel.
    pub fn trigger_element(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = self.theme.colors;
        let label = self.text(cx, keys::collapsed_tabs::TITLE);
        let tooltip = label.clone();
        let open = self.open;
        let count = count_collapsed_tabs(&self.sets);
        let (icon_color, background) = if open {
            (colors.primary, Some(hsla(colors.primary, 0.12)))
        } else {
            (colors.muted_foreground, None)
        };
        let mut trigger = div()
            .id(COLLAPSED_TABS_TRIGGER_ID)
            .debug_selector(|| COLLAPSED_TABS_TRIGGER_ID.to_string())
            .relative()
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .min_w(px(TRIGGER_SIZE))
            .h(px(TRIGGER_SIZE))
            .px(px(4.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label)
            .aria_expanded(open)
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .on_click(cx.listener(|this, _, window, cx| this.toggle(window, cx)))
            .child(icon(FUNNEL, hsla(icon_color, 1.0), ICON_SIZE));
        if let Some(background) = background {
            trigger = trigger.bg(background);
        } else {
            trigger = trigger.hover(move |style| style.bg(hsla(colors.muted, 1.0)));
        }
        if count > 0 {
            let count = if count > 99 {
                "99+".to_owned()
            } else {
                count.to_string()
            };
            trigger = trigger.child(
                div()
                    .id(COLLAPSED_TABS_TRIGGER_BADGE_ID)
                    .debug_selector(|| COLLAPSED_TABS_TRIGGER_BADGE_ID.to_string())
                    .absolute()
                    .top(px(2.0))
                    .right(px(2.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(12.0))
                    .min_w(px(12.0))
                    .px(px(3.0))
                    .rounded_full()
                    .bg(hsla(colors.primary, 1.0))
                    .text_color(hsla(colors.primary_foreground, 1.0))
                    .text_size(px(8.0))
                    .line_height(px(12.0))
                    .font_weight(FontWeight(600.0))
                    .aria_label(count.clone())
                    .child(count)
                    .test_support(),
            );
        }
        trigger.into_any_element()
    }
}
