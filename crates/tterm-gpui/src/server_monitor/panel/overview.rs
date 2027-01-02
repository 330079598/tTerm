//! Host identity, resource trends and shortcuts to the detail pages.

use super::controls::panel_button;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, FontWeight, div, px};
use tterm_core::i18n::keys;
use tterm_core::monitor::compute::{
    format_bytes, format_latency, format_uptime, get_distro_label, select_most_used_disk,
    usage_bar_severity,
};
use tterm_core::monitor::types::ServerMetricsSnapshot;
use tterm_ui::components::icons::{
    ACTIVITY, CHEVRON_RIGHT, CPU, DOWNLOAD, HARD_DRIVE, MEMORY_STICK, UPLOAD, icon,
};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::super::{ServerMonitorView, charts, rounded_percent};
use super::controls::{panel_card, section_header};
use super::{MonitorTab, PANEL_OVERVIEW_ID, ServerMonitorPanel, format_rate, kib_bytes};

impl ServerMonitorPanel<'_> {
    fn host_summary(
        &self,
        s: &ServerMetricsSnapshot,
        cx: &mut Context<ServerMonitorView>,
    ) -> AnyElement {
        let colors = self.view.theme.colors;
        let mut items: Vec<(Option<String>, String, bool)> = Vec::new();
        if s.distribution.is_some() {
            items.push((None, get_distro_label(s), true));
        }
        if s.distribution.is_none()
            && let Some(kernel) = s.kernel.clone()
        {
            items.push((None, kernel, true));
        }
        if !s.cpu_core_times.is_empty() {
            items.push((
                Some(self.view.text(cx, keys::server_monitor::CORES)),
                s.cpu_core_times.len().to_string(),
                false,
            ));
        }
        if let Some(ip) = s.primary_ip.clone() {
            items.push((None, ip, true));
        }
        items.push((
            Some(self.view.text(cx, keys::server_monitor::UPTIME)),
            format_uptime(s.uptime_secs),
            false,
        ));
        items.push((
            Some(self.view.text(cx, keys::server_monitor::CHANNEL)),
            format_latency(s.network_latency_ms),
            false,
        ));
        let mut strip = div()
            .id("monitor-host")
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(12.0))
            .text_size(px(12.0))
            .line_height(px(16.0))
            .when_some(s.kernel.clone(), |d, kernel| {
                d.tooltip(move |window, cx| Tooltip::new(kernel.clone()).build(window, cx))
            });
        for (label, value, strong) in items {
            let mut item = div().min_w_0().flex().items_center().gap(px(5.0));
            if let Some(label) = label {
                item = item.child(
                    div()
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(label),
                );
            }
            item = item.child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight(if strong { 500.0 } else { 400.0 }))
                    .text_color(hsla(
                        if strong {
                            colors.foreground
                        } else {
                            colors.muted_foreground
                        },
                        1.0,
                    ))
                    .child(value),
            );
            strip = strip.child(item);
        }
        strip.into_any_element()
    }

    /// Keep the three resources visible together at the default panel height.
    pub(super) fn overview(
        &self,
        snapshot: &ServerMetricsSnapshot,
        cx: &mut Context<ServerMonitorView>,
    ) -> AnyElement {
        let theme = self.view.theme;
        let colors = theme.colors;
        let disk = select_most_used_disk(snapshot);
        let mut grid = div()
            .id(PANEL_OVERVIEW_ID)
            .debug_selector(|| PANEL_OVERVIEW_ID.to_string())
            .grid()
            .grid_cols(3)
            .gap(px(8.0));
        for (id, tab, glyph, percent, tint) in [
            (
                "server-monitor-stat-cpu",
                MonitorTab::Cpu,
                CPU,
                self.view.state.cpu_percent,
                colors.primary,
            ),
            (
                "server-monitor-stat-memory",
                MonitorTab::Memory,
                MEMORY_STICK,
                snapshot.memory.as_ref().map(|m| m.used_percent),
                colors.success,
            ),
            (
                "server-monitor-stat-disk",
                MonitorTab::Disk,
                HARD_DRIVE,
                disk.map(|d| d.used_percent),
                colors.primary,
            ),
        ] {
            let label = self.view.text(cx, tab.label_key());
            let value = rounded_percent(percent);
            let chart = if tab == MonitorTab::Disk {
                let capacity = disk.map_or_else(
                    || "--".to_owned(),
                    |d| {
                        format!(
                            "{} / {}",
                            format_bytes(kib_bytes(d.used_kib), false),
                            format_bytes(kib_bytes(d.total_kib), false)
                        )
                    },
                );
                div()
                    .flex()
                    .flex_col()
                    .justify_between()
                    .h(px(28.0))
                    .child(charts::usage_bar(
                        percent,
                        usage_bar_severity(percent),
                        theme,
                    ))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(11.0))
                            .text_color(hsla(colors.muted_foreground, 1.0))
                            .child(capacity),
                    )
                    .into_any_element()
            } else {
                // A pause or a missing metric ends the contiguous series.
                let mut values = Vec::new();
                for r in self.view.state.timeline.iter().rev().take(60) {
                    let Some(value) = (if tab == MonitorTab::Cpu {
                        r.cpu
                    } else {
                        r.memory
                    }) else {
                        break;
                    };
                    values.push(value);
                    if r.gap {
                        break;
                    }
                }
                values.reverse();
                charts::overview_curve(values, tint)
            };
            let card = panel_card(theme)
                .flex()
                .flex_col()
                .gap(px(4.0))
                .w_full()
                .min_w_0()
                .hover(move |s| {
                    s.bg(hsla(colors.muted, 0.44))
                        .border_color(hsla(colors.primary, 0.4))
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(icon(glyph, hsla(tint, 1.0), 14.0))
                        .child(label.clone()),
                )
                .child(
                    div()
                        .text_size(px(21.0))
                        .line_height(px(26.0))
                        .font_weight(FontWeight(600.0))
                        .child(value.clone()),
                )
                .child(chart);
            grid = grid.child(
                panel_button(id)
                    .debug_selector(move || id.to_owned())
                    .accessibility_label(format!("{label} {value}"))
                    .min_w_0()
                    .cursor_pointer()
                    .line_height(px(16.0))
                    .focus_visible(move |s| s.bg(hsla(colors.primary, 0.12)))
                    .child(card)
                    .on_click(cx.listener(move |view, _, _, cx| view.set_active_tab(tab, cx))),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(self.host_summary(snapshot, cx))
            .child(grid)
            .child(self.activity_row(snapshot, cx))
            .when(self.is_linux(), |d| {
                d.child(self.linux_cards(snapshot, theme, cx))
            })
            .into_any_element()
    }

    fn activity_row(
        &self,
        snapshot: &ServerMetricsSnapshot,
        cx: &mut Context<ServerMonitorView>,
    ) -> Div {
        let colors = self.view.theme.colors;
        let rate = self.view.state.network_rate;
        let mut row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(14.0))
            .ml(px(-5.0));
        for (id, glyph, key, value, tab) in [
            (
                "server-monitor-stat-download",
                DOWNLOAD,
                keys::server_monitor::DOWNLOAD,
                format_rate(rate.map(|r| r.received_bytes_per_second)),
                MonitorTab::Network,
            ),
            (
                "server-monitor-stat-upload",
                UPLOAD,
                keys::server_monitor::UPLOAD,
                format_rate(rate.map(|r| r.transmitted_bytes_per_second)),
                MonitorTab::Network,
            ),
            (
                "server-monitor-stat-load",
                ACTIVITY,
                keys::server_monitor::LOAD_AVERAGE,
                snapshot.load_average.as_ref().map_or_else(
                    || "--".to_owned(),
                    |l| format!("{:.2} / {:.2} / {:.2}", l.one, l.five, l.fifteen),
                ),
                MonitorTab::Cpu,
            ),
        ] {
            let label = self.view.text(cx, key);
            row = row.child(
                panel_button(id)
                    .debug_selector(move || id.to_owned())
                    .accessibility_label(format!("{label} {value}"))
                    .h(px(super::controls::BUTTON_HEIGHT))
                    .px(px(5.0))
                    .gap(px(6.0))
                    .line_height(px(16.0))
                    .rounded(px(5.0))
                    .cursor_pointer()
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .hover(move |s| s.bg(hsla(colors.muted, 0.5)))
                    .focus_visible(move |s| s.bg(hsla(colors.primary, 0.12)))
                    .child(icon(glyph, hsla(colors.muted_foreground, 1.0), 14.0))
                    .child(label)
                    .child(
                        div()
                            .font_weight(FontWeight(500.0))
                            .text_color(hsla(colors.foreground, 1.0))
                            .child(value),
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if tab == MonitorTab::Network {
                            view.network_mode = super::super::NetworkMode::Traffic;
                        }
                        view.set_active_tab(tab, cx);
                    })),
            );
        }
        row
    }

    /// The disk and process summaries shown under the headline figures on Linux.
    fn linux_cards(
        &self,
        snapshot: &ServerMetricsSnapshot,
        theme: Theme,
        cx: &mut Context<ServerMonitorView>,
    ) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .border_t_1()
                    .border_color(hsla(theme.colors.border, 0.55))
                    .pt(px(8.0))
                    .id("overview-disk-card")
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .cursor_pointer()
                    .hover(move |s| {
                        s.bg(hsla(theme.colors.muted, 0.42))
                            .border_color(hsla(theme.colors.primary, 0.35))
                    })
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.set_active_tab(MonitorTab::Disk, cx);
                    }))
                    .child(section_header(
                        self.view.text(cx, keys::server_monitor::TAB_DISK),
                        theme,
                    ))
                    .child(self.io_summary(cx)),
            )
            .child(
                div()
                    .border_t_1()
                    .border_color(hsla(theme.colors.border, 0.55))
                    .pt(px(6.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        section_header(self.view.text(cx, keys::server_monitor::PROCESSES), theme)
                            .child(
                                div()
                                    .id("overview-processes-link")
                                    .size(px(super::controls::BUTTON_HEIGHT))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(4.0))
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(hsla(theme.colors.muted, 0.6)))
                                    .child(icon(
                                        CHEVRON_RIGHT,
                                        hsla(theme.colors.muted_foreground, 1.0),
                                        16.0,
                                    ))
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        view.set_active_tab(MonitorTab::Processes, cx);
                                    })),
                            ),
                    )
                    .child(self.processes(snapshot, true, cx)),
            )
    }
}
