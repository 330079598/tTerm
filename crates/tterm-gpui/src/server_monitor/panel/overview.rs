//! The panel's six headline figures.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, div, px};
use tterm_core::i18n::keys;
use tterm_core::monitor::compute::{
    format_latency, format_uptime, get_distro_label, select_most_used_disk,
};
use tterm_core::monitor::types::ServerMetricsSnapshot;
use tterm_ui::components::icons::{ACTIVITY, CPU, DOWNLOAD, HARD_DRIVE, MEMORY_STICK, UPLOAD};

use super::super::{ServerMonitorView, rounded_percent};
use super::{MonitorTab, PANEL_OVERVIEW_ID, ServerMonitorPanel, format_rate, stat_card};

impl ServerMonitorPanel<'_> {
    fn host_summary(
        &self,
        s: &ServerMetricsSnapshot,
        cx: &mut Context<ServerMonitorView>,
    ) -> AnyElement {
        let mut items = Vec::new();
        if s.distribution.is_some() {
            items.push(get_distro_label(s));
        }
        items.extend(s.kernel.clone());
        if !s.cpu_core_times.is_empty() {
            items.push(format!(
                "{} {}",
                self.view.text(cx, keys::server_monitor::CORES),
                s.cpu_core_times.len()
            ));
        }
        items.extend(s.primary_ip.clone());
        items.push(format!(
            "{} {}",
            self.view.text(cx, keys::server_monitor::UPTIME),
            format_uptime(s.uptime_secs)
        ));
        items.push(format!(
            "{} {}",
            self.view.text(cx, keys::server_monitor::CHANNEL),
            format_latency(s.network_latency_ms)
        ));
        div()
            .flex()
            .flex_wrap()
            .gap(px(16.))
            .text_size(px(11.))
            .text_color(tterm_ui::tokens::gpui::hsla(
                self.view.theme.colors.muted_foreground,
                1.,
            ))
            .children(items)
            .into_any_element()
    }

    /// The six headline figures.
    pub(super) fn overview(
        &self,
        snapshot: &ServerMetricsSnapshot,
        cx: &mut Context<ServerMonitorView>,
    ) -> AnyElement {
        let theme = self.view.theme;
        let primary = select_most_used_disk(snapshot);
        let memory_percent = snapshot.memory.as_ref().map(|memory| memory.used_percent);
        let rate = self.view.state.network_rate;
        let cells = [
            (
                "server-monitor-stat-cpu",
                CPU,
                self.view.text(cx, keys::server_monitor::TAB_CPU),
                rounded_percent(self.view.state.cpu_percent),
            ),
            (
                "server-monitor-stat-memory",
                MEMORY_STICK,
                self.view.text(cx, keys::server_monitor::TAB_MEMORY),
                rounded_percent(memory_percent),
            ),
            (
                "server-monitor-stat-download",
                DOWNLOAD,
                self.view.text(cx, keys::server_monitor::DOWNLOAD),
                format_rate(rate.map(|rate| rate.received_bytes_per_second)),
            ),
            (
                "server-monitor-stat-upload",
                UPLOAD,
                self.view.text(cx, keys::server_monitor::UPLOAD),
                format_rate(rate.map(|rate| rate.transmitted_bytes_per_second)),
            ),
            (
                "server-monitor-stat-load",
                ACTIVITY,
                self.view.text(cx, keys::server_monitor::LOAD_AVERAGE),
                snapshot
                    .load_average
                    .as_ref()
                    .map(|load| format!("{:.2} / {:.2} / {:.2}", load.one, load.five, load.fifteen))
                    .unwrap_or_else(|| "--".to_owned()),
            ),
            (
                "server-monitor-stat-disk",
                HARD_DRIVE,
                self.view.text(cx, keys::server_monitor::TAB_DISK),
                rounded_percent(primary.map(|disk| disk.used_percent)),
            ),
        ];
        let mut grid = div()
            .id(PANEL_OVERVIEW_ID)
            .debug_selector(|| PANEL_OVERVIEW_ID.to_string())
            .grid()
            .grid_cols(3)
            .content_center()
            .gap(px(4.0));
        for (index, (debug_id, icon_data, label, value)) in cells.into_iter().enumerate() {
            // Every cell but the last of each three-column row carries the
            // stylesheet's vertical rule.
            let divider = index % 3 != 2;
            let target = match index {
                0 | 4 => MonitorTab::Cpu,
                1 => MonitorTab::Memory,
                2 | 3 => MonitorTab::Network,
                _ => MonitorTab::Disk,
            };
            grid = grid.child(
                stat_card(theme, debug_id, icon_data, label, value, divider)
                    .id(debug_id)
                    .cursor_pointer()
                    .rounded(px(6.))
                    .hover(move |s| s.bg(tterm_ui::tokens::gpui::hsla(theme.colors.muted, 0.65)))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if target == MonitorTab::Network {
                            view.network_mode = super::super::NetworkMode::Traffic;
                        }
                        view.set_active_tab(target, cx);
                    })),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(self.host_summary(snapshot, cx))
            .child(grid)
            .when(
                snapshot
                    .kernel
                    .as_deref()
                    .is_some_and(|s| s.starts_with("Linux")),
                |d| {
                    d.child(self.io_summary(cx))
                        .child(self.processes(snapshot, true, cx))
                },
            )
            .into_any_element()
    }
}
