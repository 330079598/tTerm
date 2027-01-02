//! Temporary controls apply to this tab only.
use super::{ServerMonitorPanel, ServerMonitorView};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Role, div, px};
use tterm_core::i18n::keys::server_monitor as k;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::icons::{PAUSE, PLAY, REFRESH_CCW};
use tterm_ui::tokens::gpui::hsla;

impl ServerMonitorPanel<'_> {
    pub(super) fn controls(&self, cx: &mut Context<ServerMonitorView>) -> AnyElement {
        let view = self.view;
        let colors = view.theme.colors;
        let state = &view.state;
        let paused = state.paused;
        let fg = hsla(colors.muted_foreground, 1.);
        let time = state
            .timeline
            .back()
            .map_or_else(String::new, |r| r.time.format("%H:%M:%S").to_string());
        let stats = format!("{time}  {} {}ms", view.text(cx, k::COST), state.cost_ms);
        let button = |id: &'static str, key| {
            div()
                .id(id)
                .debug_selector(move || id.to_owned())
                .role(Role::Button)
                .aria_label(view.text(cx, key))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .h(px(26.))
                .px(px(6.))
                .rounded(px(4.))
                .cursor_pointer()
                .hover(move |s| s.bg(hsla(colors.muted, 1.)))
        };
        div()
            .flex()
            .items_center()
            .text_size(px(11.))
            .text_color(fg)
            .child(div().min_w_0().truncate().child(stats))
            .child(
                button("monitor-interval", k::INTERVAL)
                    .child(format!("{}s ↻", state.interval_ms / 1000))
                    .on_click(cx.listener(|view, _, _, cx| {
                        let next = [1000, 2000, 5000, 10000, 15000, 30000, 60000]
                            .into_iter()
                            .find(|ms| *ms > view.state.interval_ms)
                            .unwrap_or(1000);
                        view.state.set_interval(next);
                        if !view.state.paused && !view.state.in_flight {
                            view.cancel_polling();
                            view.start_polling(cx);
                        }
                        cx.notify();
                    })),
            )
            .child(
                button("monitor-pause", if paused { k::RESUME } else { k::PAUSE })
                    .action_icon(
                        if paused { PLAY } else { PAUSE },
                        if paused { hsla(colors.warning, 1.) } else { fg },
                        14.,
                    )
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.state.paused = !view.state.paused;
                        if view.state.paused {
                            view.state.mark_resuming();
                            view.cancel_polling();
                        } else {
                            view.state.mark_resuming();
                            if !view.state.in_flight {
                                view.start_polling(cx);
                            }
                        }
                        cx.notify();
                    })),
            )
            .child(
                button("monitor-refresh", k::REFRESH)
                    .action_icon(REFRESH_CCW, fg, 14.)
                    .on_click(cx.listener(|view, _, _, cx| {
                        if view.state.in_flight {
                            return;
                        }
                        view.cancel_polling();
                        view.state.manual = true;
                        view.state.manual_followup = false;
                        view.start_polling(cx);
                        cx.notify();
                    })),
            )
            .into_any_element()
    }
}
