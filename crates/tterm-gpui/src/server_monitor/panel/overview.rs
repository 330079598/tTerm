//! The panel's six headline figures.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, div, px};
use tterm_core::i18n::keys;
use tterm_core::monitor::compute::select_most_used_disk;
use tterm_core::monitor::types::ServerMetricsSnapshot;
use tterm_ui::components::icons::{ACTIVITY, CPU, DOWNLOAD, HARD_DRIVE, MEMORY_STICK, UPLOAD};

use super::super::{ServerMonitorView, rounded_percent};
use super::{PANEL_OVERVIEW_ID, ServerMonitorPanel, format_rate, stat_card};

impl ServerMonitorPanel<'_> {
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
                    .map(|load| format!("{:.2}", load.one))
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
            .gap(px(8.0))
            .h_full();
        for (index, (debug_id, icon_data, label, value)) in cells.into_iter().enumerate() {
            // Every cell but the last of each three-column row carries the
            // stylesheet's vertical rule.
            let divider = index % 3 != 2;
            grid = grid.child(stat_card(theme, debug_id, icon_data, label, value, divider));
        }
        grid.into_any_element()
    }
}
