//! Navigation and per-session sampling controls share one compact toolbar.

use super::controls::BUTTON_HEIGHT;
use super::controls::panel_button;
use super::{
    MonitorTab, PANEL_COLLAPSE_ID, PANEL_HEADER_ID, ServerMonitorPanel, ServerMonitorView,
};
use crate::server_monitor::interval::interval_menu;
use gpui_kit::component::button::{Button as MenuButton, ButtonVariants};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, div, px};
use tterm_core::i18n::keys::server_monitor as k;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::icons::{
    CHEVRON_DOWN, MAXIMIZE_2, MINIMIZE_2, PAUSE, PLAY, REFRESH_CCW, icon,
};
use tterm_ui::components::tabs::segmented::{Segment, SegmentedControl};
use tterm_ui::tokens::gpui::hsla;

// The bottom divider adds the last pixel of the 40 px header.
const ROW_HEIGHT: f32 = 39.0;

impl ServerMonitorPanel<'_> {
    pub(super) fn header(&self, cx: &mut Context<ServerMonitorView>) -> AnyElement {
        let view = self.view;
        let colors = view.theme.colors;
        let paused = view.state.paused;
        let (pause_label, pause_icon) = if paused {
            (k::RESUME, PLAY)
        } else {
            (k::PAUSE, PAUSE)
        };
        let (size_label, size_icon) = if view.maximized {
            (k::RESTORE, MINIMIZE_2)
        } else {
            (k::MAXIMIZE, MAXIMIZE_2)
        };
        let button = |id: &'static str, label: String, glyph, highlighted| {
            let tint = if highlighted {
                colors.warning
            } else {
                colors.muted_foreground
            };
            panel_button(id)
                .debug_selector(move || id.to_owned())
                .accessibility_label(label.clone())
                .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
                .flex_none()
                .size(px(BUTTON_HEIGHT))
                .rounded(px(5.0))
                .cursor_pointer()
                .when(highlighted, |b| b.bg(hsla(tint, 0.12)))
                .hover(move |s| s.bg(hsla(colors.muted, 0.85)))
                .focus_visible(move |s| s.bg(hsla(colors.primary, 0.18)))
                .action_icon(glyph, hsla(tint, 1.0), 16.0)
        };
        let pause = button(
            "monitor-pause",
            view.text(cx, pause_label),
            pause_icon,
            paused,
        )
        .on_click(cx.listener(|view, _, _, cx| {
            view.state.paused = !view.state.paused;
            view.state.mark_resuming();
            if view.state.paused {
                view.cancel_polling();
            } else if !view.state.in_flight {
                view.start_polling(cx);
            }
            cx.notify();
        }));
        let refresh = button(
            "monitor-refresh",
            view.text(cx, k::REFRESH),
            REFRESH_CCW,
            false,
        )
        .on_click(cx.listener(|view, _, _, cx| {
            if view.state.in_flight {
                return;
            }
            view.cancel_polling();
            view.state.manual = true;
            view.state.manual_followup = false;
            view.start_polling(cx);
            cx.notify();
        }));
        let maximize = button(
            "monitor-maximize",
            view.text(cx, size_label),
            size_icon,
            false,
        )
        .on_click(cx.listener(|view, _, window, cx| {
            if view.maximized {
                view.restore_panel(window, cx);
            } else {
                view.previous_focus = window.focused(cx).map(|h| h.downgrade());
                view.maximized = true;
                window.focus(&view.panel_focus, cx);
                cx.notify();
            }
        }));
        let collapse = button(
            PANEL_COLLAPSE_ID,
            view.text(cx, k::COLLAPSE),
            CHEVRON_DOWN,
            false,
        )
        .on_click(cx.listener(|view, _, window, cx| {
            view.restore_panel(window, cx);
            view.set_panel_expanded(false, cx);
        }));
        div()
            .id(PANEL_HEADER_ID)
            .debug_selector(|| PANEL_HEADER_ID.to_owned())
            .flex_none()
            .flex()
            // Keep the tabs next to the content when the actions need a second row.
            .flex_wrap_reverse()
            .items_center()
            .justify_end()
            .px(px(16.0))
            .text_size(px(12.0))
            .line_height(px(16.0))
            .border_b_1()
            .border_color(hsla(colors.border, 0.72))
            .child(self.navigation(cx))
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .h(px(ROW_HEIGHT))
                    .items_center()
                    .gap(px(2.0))
                    .child(self.status(cx))
                    .child(self.interval(cx))
                    .child(pause)
                    .child(refresh)
                    .child(
                        div()
                            .w(px(1.0))
                            .h(px(14.0))
                            .mx(px(4.0))
                            .bg(hsla(colors.border, 0.75)),
                    )
                    .child(maximize)
                    .child(collapse),
            )
            .into_any_element()
    }

    fn navigation(&self, cx: &mut Context<ServerMonitorView>) -> impl IntoElement + use<> {
        let mut tabs = SegmentedControl::toolbar("monitor-tabs", self.view.theme);
        for tab in MonitorTab::ALL {
            if tab == MonitorTab::Processes && !self.is_linux() {
                continue;
            }
            let label = self.view.text(cx, tab.label_key());
            tabs = tabs.option(
                Segment::new(tab.debug_id(), label, self.view.active_tab == tab),
                cx.listener(move |view, _, _, cx| view.set_active_tab(tab, cx)),
            );
        }
        div()
            .id("monitor-tabs-scroll")
            .flex()
            .flex_basis(px(320.0))
            .flex_grow(1.0)
            .min_w_0()
            .h(px(ROW_HEIGHT))
            .items_center()
            .overflow_x_scroll()
            .child(tabs)
    }

    fn status(&self, cx: &Context<ServerMonitorView>) -> impl IntoElement + use<> {
        let view = self.view;
        let colors = view.theme.colors;
        let state = &view.state;
        let (key, tint) = if state.paused {
            (k::PAUSED, colors.warning)
        } else if state.stale {
            (k::STALE, colors.warning)
        } else {
            (k::LIVE, colors.success)
        };
        let cost = format!("{} {} ms", view.text(cx, k::COST), state.cost_ms);
        div()
            .id("monitor-status")
            .mx(px(6.0))
            .debug_selector(|| "monitor-status".to_owned())
            .flex()
            .items_center()
            .min_w_0()
            .gap(px(6.0))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .tooltip(move |window, cx| Tooltip::new(cost.clone()).build(window, cx))
            .child(
                div()
                    .flex_none()
                    .size(px(6.0))
                    .rounded_full()
                    .bg(hsla(tint, 1.0)),
            )
            .child(div().flex_none().child(view.text(cx, key)))
            .when_some(state.timeline.back(), |row, sample| {
                row.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(sample.time.format("%H:%M:%S").to_string()),
                )
            })
    }

    fn interval(&self, cx: &mut Context<ServerMonitorView>) -> Div {
        let colors = self.view.theme.colors;
        let seconds = self.view.state.interval_ms / 1000;
        let label = self.view.text(cx, k::INTERVAL);
        let id = "monitor-interval";
        let trigger = MenuButton::new(id)
            .ghost()
            .h(px(BUTTON_HEIGHT))
            .w(px(56.0))
            .px(px(4.0))
            .rounded(px(5.0))
            .bg(hsla(colors.muted, 0.52))
            .text_color(hsla(colors.foreground, 1.0))
            .accessibility_label(format!("{label} {seconds} s"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(4.0))
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .child(format!("{seconds} s"))
                    .child(icon(CHEVRON_DOWN, hsla(colors.muted_foreground, 1.0), 12.0)),
            );
        interval_menu(id, trigger, seconds, cx, |view, choice, cx| {
            if !view.state.set_interval(choice * 1000) {
                return;
            }
            if !view.state.paused && !view.state.in_flight {
                view.cancel_polling();
                view.start_polling(cx);
            }
            cx.notify();
        })
    }
}
