//! Read-only process rankings, with the sort applied on the server.
use super::{MonitorTab, ServerMonitorPanel, ServerMonitorView};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, div, px};
use tterm_core::i18n::keys::server_monitor as k;
use tterm_core::monitor::compute::format_kib_compact;
use tterm_core::monitor::diagnostics::Rank;
use tterm_core::monitor::types::ServerMetricsSnapshot;
use tterm_ui::tokens::gpui::hsla;

impl ServerMonitorPanel<'_> {
    pub(super) fn processes(
        &self,
        snapshot: &ServerMetricsSnapshot,
        compact: bool,
        cx: &mut Context<ServerMonitorView>,
    ) -> AnyElement {
        let colors = self.view.theme.colors;
        let data = &snapshot.diagnostics;
        let rank = if compact { Rank::Cpu } else { self.view.rank };
        let mut header = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .text_color(hsla(colors.muted_foreground, 1.))
            .child(div().w(px(65.)).child("PID"))
            .child(
                div()
                    .flex_1()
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
            header = header.child(
                div()
                    .id(id)
                    .w(px(if order == Rank::Cpu { 158. } else { 112. }))
                    .text_right()
                    .cursor_pointer()
                    .when(selected, |d| d.text_color(hsla(colors.primary, 1.)))
                    .child(format!(
                        "{}{}",
                        self.view.text(cx, key),
                        if selected { " ↓" } else { "" }
                    ))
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
            return table
                .child(
                    div()
                        .py(px(8.))
                        .text_color(hsla(colors.muted_foreground, 1.))
                        .child(self.view.text(cx, key)),
                )
                .into_any_element();
        }
        for row in data.processes.iter().take(if compact { 3 } else { 10 }) {
            let pid = row.pid;
            table = table.child(
                div()
                    .id(("server-monitor-proc", pid as usize))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .py(px(4.))
                    .px(px(2.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hsla(colors.muted, 0.55)))
                    .border_b_1()
                    .border_color(hsla(colors.border, 0.45))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(pid.to_string()));
                    }))
                    .child(
                        div()
                            .w(px(65.))
                            .text_color(hsla(colors.muted_foreground, 1.))
                            .child(pid.to_string()),
                    )
                    .child(div().min_w_0().flex_1().truncate().child(row.name.clone()))
                    .child(
                        div()
                            .w(px(158.))
                            .text_right()
                            .child(format!("{:.1}%", row.cpu)),
                    )
                    .child(
                        div()
                            .w(px(112.))
                            .text_right()
                            .child(format_kib_compact(row.rss)),
                    ),
            );
        }
        table.into_any_element()
    }
}
