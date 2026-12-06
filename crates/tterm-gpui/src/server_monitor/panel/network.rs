//! The panel's throughput chart and interface counters.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, div, px};
use tterm_core::i18n::keys;
use tterm_core::monitor::compute::format_bytes;
use tterm_core::monitor::types::ServerMetricsSnapshot;
use tterm_ui::components::icons::{DOWNLOAD, NETWORK, UPLOAD};
use tterm_ui::tokens::color::Hsl;
use tterm_ui::tokens::gpui::hsla;

use super::super::{ServerMonitorView, charts};
use super::{PANEL_NETWORK_ID, ServerMonitorPanel, format_rate, stat_card};

impl ServerMonitorPanel<'_> {
    /// Throughput, its chart and the interface's counters.
    pub(super) fn network_body(
        &self,
        snapshot: &ServerMetricsSnapshot,
        cx: &mut Context<ServerMonitorView>,
    ) -> AnyElement {
        let theme = self.view.theme;
        let colors = theme.colors;
        let rate = self.view.state.network_rate;
        let network = snapshot.network.as_ref();
        let received: Vec<f64> = self
            .view
            .state
            .network_history
            .iter()
            .map(|rate| rate.received_bytes_per_second)
            .collect();
        let transmitted: Vec<f64> = self
            .view
            .state
            .network_history
            .iter()
            .map(|rate| rate.transmitted_bytes_per_second)
            .collect();
        let chart = if received.len() >= 2 {
            charts::trend_chart(&received, &transmitted, None, theme)
        } else {
            self.empty_label(cx, keys::server_monitor::NO_TREND)
        };
        let summary = div()
            .grid()
            .grid_cols(2)
            .gap(px(8.0))
            .w(px(260.0))
            .child(stat_card(
                theme,
                "server-monitor-network-download",
                DOWNLOAD,
                self.view.text(cx, keys::server_monitor::DOWNLOAD),
                format_rate(rate.map(|rate| rate.received_bytes_per_second)),
            ))
            .child(stat_card(
                theme,
                "server-monitor-network-upload",
                UPLOAD,
                self.view.text(cx, keys::server_monitor::UPLOAD),
                format_rate(rate.map(|rate| rate.transmitted_bytes_per_second)),
            ))
            .child(stat_card(
                theme,
                "server-monitor-network-interface",
                NETWORK,
                self.view.text(cx, keys::server_monitor::INTERFACE),
                network
                    .map(|network| network.interface.clone())
                    .unwrap_or_else(|| "--".to_owned()),
            ));
        let legend = div()
            .flex()
            .justify_end()
            .gap(px(16.0))
            .text_size(px(10.0))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .child(legend_item(
                colors.primary,
                self.view.text(cx, keys::server_monitor::DOWNLOAD),
            ))
            .child(legend_item(
                colors.warning,
                self.view.text(cx, keys::server_monitor::UPLOAD),
            ));
        let totals = div()
            .flex()
            .flex_wrap()
            .gap(px(24.0))
            .pt(px(8.0))
            .border_t(px(1.0))
            .border_color(hsla(colors.border, 0.64))
            .text_size(px(11.0))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .child(self.value_label(
                cx,
                keys::server_monitor::RECEIVED,
                format_bytes(network.map_or(0, |n| n.received_bytes) as f64, false),
            ))
            .child(self.value_label(
                cx,
                keys::server_monitor::TRANSMITTED,
                format_bytes(network.map_or(0, |n| n.transmitted_bytes) as f64, false),
            ))
            .child(self.value_label(
                cx,
                keys::server_monitor::ERRORS,
                format!(
                    "{}",
                    network.map_or(0, |n| n.receive_errors + n.transmit_errors)
                ),
            ))
            .child(self.value_label(
                cx,
                keys::server_monitor::DROPPED,
                format!(
                    "{}",
                    network.map_or(0, |n| n.receive_dropped + n.transmit_dropped)
                ),
            ));
        div()
            .id(PANEL_NETWORK_ID)
            .debug_selector(|| PANEL_NETWORK_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(8.0))
            .h_full()
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h(px(0.0))
                    .items_center()
                    .gap(px(24.0))
                    .child(summary)
                    .child(div().flex_1().min_w(px(0.0)).child(chart).child(legend)),
            )
            .child(totals)
            .into_any_element()
    }
}

/// One chart legend entry: a short line in the series' colour and its label.
fn legend_item(color: Hsl, label: String) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(5.0))
        .child(
            div()
                .w(px(14.0))
                .h(px(2.0))
                .rounded(px(1.0))
                .bg(hsla(color, 1.0)),
        )
        .child(label)
        .into_any_element()
}
