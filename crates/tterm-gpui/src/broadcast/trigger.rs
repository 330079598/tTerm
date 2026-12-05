//! The title-bar button that opens the broadcast panel.
//!
//! The button always shows the radio tower, because broadcasting is available
//! from any window with a terminal. A running broadcast takes the LIVE badge where
//! the selected-target count sits otherwise, so the one place that says
//! "every key you type reaches these tabs" is visible while it is true.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Role, div, px};
use tterm_core::i18n::keys;
use tterm_ui::components::badge::{BadgeVariant, badge};
use tterm_ui::components::icons::{RADIO_TOWER, icon};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::ui_scale::UiTypography;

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
        let selected = self.store.selected_tab_ids().len();
        let mut trigger = div()
            .id(BROADCAST_TRIGGER_ID)
            .debug_selector(|| BROADCAST_TRIGGER_ID.to_string())
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .gap(px(4.0))
            .min_w(px(TRIGGER_SIZE))
            .h(px(TRIGGER_SIZE))
            .px(px(4.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label)
            .aria_expanded(self.open)
            .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_panel(window, cx)))
            .child(icon(
                RADIO_TOWER,
                hsla(
                    if live {
                        colors.primary
                    } else {
                        colors.muted_foreground
                    },
                    1.0,
                ),
                ICON_SIZE,
            ));
        if live {
            trigger = trigger.child(
                badge(
                    self.text(cx, keys::broadcast::LIVE_BADGE),
                    BadgeVariant::Destructive,
                    self.theme,
                    UiTypography::default(),
                )
                .debug_selector(|| BROADCAST_TRIGGER_BADGE_ID.to_string())
                .h(px(16.0))
                .px(px(5.0)),
            );
        } else if selected > 0 {
            trigger = trigger.child(
                badge(
                    selected.to_string(),
                    BadgeVariant::Secondary,
                    self.theme,
                    UiTypography::default(),
                )
                .debug_selector(|| BROADCAST_TRIGGER_BADGE_ID.to_string())
                .h(px(16.0))
                .min_w(px(16.0))
                .px(px(5.0)),
            );
        }
        trigger.into_any_element()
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
