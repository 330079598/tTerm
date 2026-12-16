//! The title-bar button that opens the broadcast panel.
//!
//! The button always shows the radio tower, because broadcasting is available
//! from any window with a terminal. The open panel tints the button with the
//! primary colour, a running broadcast with the destructive one and its LIVE
//! label, and a picked selection with a small corner badge, so the one place
//! that says "every key you type reaches these tabs" is visible while it is
//! true without widening the title bar's row.

use std::rc::Rc;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, FontWeight, Role, div, px};
use tterm_core::i18n::keys;
use tterm_ui::components::icons::{RADIO_TOWER, icon};
use tterm_ui::tokens::gpui::hsla;

use super::BroadcastManagerView;

/// The title-bar broadcast button.
pub const BROADCAST_TRIGGER_ID: &str = "broadcast-trigger";
/// The badge inside the trigger.
pub const BROADCAST_TRIGGER_BADGE_ID: &str = "broadcast-trigger-badge";

/// The hit area and icon size the title bar's other actions use.
const TRIGGER_SIZE: f32 = 28.0;
const ICON_SIZE: f32 = 16.0;

impl BroadcastManagerView {
    /// The title-bar button that opens and closes the panel.
    pub(super) fn trigger_element(&self, cx: &Context<Self>) -> AnyElement {
        let colors = self.theme.colors;
        let label = self.trigger_label(cx);
        let tooltip = label.clone();
        let live = self.store.live_state().is_running();
        let open = self.open;
        let selected = self.store.selected_tab_ids().len();
        let (icon_color, background) = if live {
            (colors.destructive, Some(hsla(colors.destructive, 0.14)))
        } else if open {
            (colors.primary, Some(hsla(colors.primary, 0.12)))
        } else {
            (colors.muted_foreground, None)
        };
        let mut trigger = div()
            .id(BROADCAST_TRIGGER_ID)
            .debug_selector(|| BROADCAST_TRIGGER_ID.to_string())
            .relative()
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .gap(px(4.0))
            .min_w(px(TRIGGER_SIZE))
            .h(px(TRIGGER_SIZE))
            .px(px(if live { 7.0 } else { 4.0 }))
            .rounded(px(4.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label)
            .aria_expanded(open)
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_panel(window, cx)))
            .child(icon(RADIO_TOWER, hsla(icon_color, 1.0), ICON_SIZE));
        if let Some(background) = background {
            trigger = trigger.bg(background);
        } else {
            trigger = trigger.hover(move |style| style.bg(hsla(colors.muted, 1.0)));
        }
        if live {
            trigger = trigger.child(
                div()
                    .debug_selector(|| BROADCAST_TRIGGER_BADGE_ID.to_string())
                    .text_size(px(10.0))
                    .line_height(px(12.0))
                    .font_weight(FontWeight(800.0))
                    .text_color(hsla(colors.destructive, 1.0))
                    .child(self.text(cx, keys::broadcast::LIVE_BADGE)),
            );
        } else if selected > 0 {
            trigger = trigger.child(
                div()
                    .debug_selector(|| BROADCAST_TRIGGER_BADGE_ID.to_string())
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
                    .child(selected.to_string()),
            );
        }
        let view = cx.entity().downgrade();
        let measured = Rc::clone(&self.trigger_bounds);
        div()
            .on_children_prepainted(move |children, _, cx| {
                let next = children.first().copied();
                if measured.replace(next) != next {
                    let _ = view.update(cx, |view, cx| {
                        if view.open {
                            cx.notify();
                        }
                    });
                }
            })
            .child(trigger)
            .into_any_element()
    }

    /// The trigger's accessible name and tooltip, with its shortcut if known.
    fn trigger_label(&self, cx: &Context<Self>) -> String {
        let title = self.text(cx, keys::broadcast::TITLE);
        match self.shortcut_label.as_deref() {
            Some(shortcut) if !shortcut.is_empty() => format!("{title} ({shortcut})"),
            _ => title,
        }
    }
}
