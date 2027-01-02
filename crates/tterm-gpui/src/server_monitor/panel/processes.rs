//! Read-only process rankings, with the sort applied on the server.
use super::controls::panel_button;
use super::{MonitorTab, ServerMonitorPanel, ServerMonitorView};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, FontWeight, div, px};
use tterm_core::i18n::keys::server_monitor as k;
use tterm_core::monitor::compute::format_kib_compact;
use tterm_core::monitor::diagnostics::Rank;
use tterm_core::monitor::types::ServerMetricsSnapshot;
use tterm_ui::tokens::gpui::hsla;

use super::controls;

const CPU_WIDTH: f32 = 164.0;
const RSS_WIDTH: f32 = 116.0;

impl ServerMonitorPanel<'_> {
    pub(super) fn processes(
        &self,
        snapshot: &ServerMetricsSnapshot,
        compact: bool,
        cx: &mut Context<ServerMonitorView>,
    ) -> AnyElement {
        let theme = self.view.theme;
        let colors = theme.colors;
        let data = &snapshot.diagnostics;
        let rank = if compact { Rank::Cpu } else { self.view.rank };
        let mut header = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .px(px(6.0))
            .pb(px(6.0))
            .mb(px(4.0))
            .border_b_1()
            .border_color(hsla(colors.border, 0.5))
            .text_size(px(12.0))
            .font_weight(FontWeight(600.0))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .child(div().w(px(60.0)).flex_none().child("PID"))
            .child(
                div()
                    .flex_1()
                    .min_w(px(48.0))
                    .truncate()
                    .child(self.view.text(cx, k::PROCESSES)),
            );
        for (id, order, key) in [
            (
                "rank-cpu",
                Rank::Cpu,
                if data.live { k::LIVE_CPU } else { k::RANK_CPU },
            ),
            ("rank-rss", Rank::Memory, k::RANK_MEMORY),
        ] {
            let selected = rank == order;
            let label = self.view.text(cx, key);
            header = header.child(
                panel_button(id)
                    .debug_selector(move || id.to_owned())
                    .accessibility_label(label.clone())
                    .w(px(if order == Rank::Cpu {
                        CPU_WIDTH
                    } else {
                        RSS_WIDTH
                    }))
                    .min_w_0()
                    .h(px(controls::BUTTON_HEIGHT))
                    .px(px(4.0))
                    .line_height(px(16.0))
                    .rounded(px(5.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hsla(colors.muted, 0.55)))
                    .focus_visible(move |s| s.bg(hsla(colors.primary, 0.16)))
                    .when(selected, |d| d.text_color(hsla(colors.primary, 1.0)))
                    .child(div().min_w_0().truncate().child(label.clone()))
                    .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
                    .when(selected, |d| d.child(" ↓"))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let changed = view.rank != order;
                        view.rank = order;
                        if view.active_tab != MonitorTab::Processes {
                            view.set_active_tab(MonitorTab::Processes, cx);
                        } else if changed {
                            view.request_details(cx);
                        }
                        cx.notify();
                    })),
            );
        }
        let mut table = div()
            .id("server-monitor-processes")
            .debug_selector(|| "server-monitor-processes".to_owned())
            .text_size(px(12.))
            .child(header);
        if data.rank != Some(rank) || data.processes.is_empty() {
            let key = if snapshot
                .kernel
                .as_deref()
                .is_some_and(|k| k.starts_with("Linux"))
                && data.rank != Some(rank)
            {
                k::LOADING
            } else {
                k::UNAVAILABLE
            };
            table = table.child(
                div()
                    .py(px(8.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(self.view.text(cx, key)),
            );
        } else {
            for row in data.processes.iter().take(if compact { 3 } else { 10 }) {
                let pid = row.pid;
                table = table.child(
                    div()
                        .id(("server-monitor-proc", pid as usize))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .py(px(5.0))
                        .px(px(6.0))
                        .rounded(px(4.0))
                        .cursor_pointer()
                        .hover(move |s| s.bg(hsla(colors.muted, 0.55)))
                        .border_b_1()
                        .border_color(hsla(colors.border, 0.45))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
                                pid.to_string(),
                            ));
                        }))
                        .child(
                            div()
                                .w(px(60.0))
                                .flex_none()
                                .text_color(hsla(colors.muted_foreground, 1.0))
                                .child(pid.to_string()),
                        )
                        .child(
                            div()
                                .min_w(px(48.0))
                                .flex_1()
                                .truncate()
                                .child(row.name.clone()),
                        )
                        .child(
                            div()
                                .w(px(CPU_WIDTH))
                                .min_w_0()
                                .truncate()
                                .text_center()
                                .child(format!("{:.1}%", row.cpu)),
                        )
                        .child(
                            div()
                                .w(px(RSS_WIDTH))
                                .min_w_0()
                                .truncate()
                                .text_center()
                                .child(format_kib_compact(row.rss)),
                        ),
                );
            }
        }
        table.into_any_element()
    }
}
