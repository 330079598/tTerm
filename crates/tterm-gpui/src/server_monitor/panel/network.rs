//! The panel's throughput chart and interface counters.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, div, px};
use tterm_core::i18n::keys;
use tterm_core::monitor::types::ServerMetricsSnapshot;
use tterm_ui::components::icons::{DOWNLOAD, NETWORK, UPLOAD};
use tterm_ui::tokens::color::Hsl;
use tterm_ui::tokens::gpui::hsla;

use super::super::{NetworkMode, ServerMonitorView};
use super::{PANEL_NETWORK_ID, ServerMonitorPanel, format_rate, format_total, stat_card};

impl ServerMonitorPanel<'_> {
    fn interfaces(
        &self,
        snapshot: &ServerMetricsSnapshot,
        cx: &mut Context<ServerMonitorView>,
    ) -> AnyElement {
        let colors = self.view.theme.colors;
        let mut row = div()
            .id("monitor-nics")
            .flex()
            .overflow_x_scroll()
            .min_w_0()
            .gap(px(5.));
        for (i, name) in std::iter::once(None)
            .chain(
                snapshot
                    .diagnostics
                    .interfaces
                    .iter()
                    .map(|n| Some(n.interface.clone())),
            )
            .enumerate()
        {
            let active = name == self.view.state.interface;
            let label = name
                .clone()
                .unwrap_or_else(|| self.view.text(cx, keys::server_monitor::AUTO));
            row = row.child(
                div()
                    .id(("nic", i))
                    .flex_none()
                    .px(px(6.))
                    .py(px(3.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .when(active, |s| s.bg(hsla(colors.muted, 1.)))
                    .child(label)
                    .on_click(cx.listener(move |v, _, _, cx| {
                        if v.state.interface == name {
                            return;
                        }
                        v.state.interface = name.clone();
                        // Update displayed interface counters immediately so even a paused
                        // view reflects the selected NIC instead of showing the previous one.
                        if let Some(snapshot) = v.state.snapshot.as_mut() {
                            let next_nic = match name.as_deref() {
                                Some(target) => snapshot
                                    .diagnostics
                                    .interfaces
                                    .iter()
                                    .find(|n| n.interface == target)
                                    .cloned(),
                                None => snapshot.diagnostics.interfaces.first().cloned(),
                            };
                            if let Some(nic) = next_nic
                                && snapshot
                                    .network
                                    .as_ref()
                                    .is_none_or(|old| old.interface != nic.interface)
                            {
                                snapshot.network = Some(nic);
                                v.state.network_rate = None;
                                v.state.network_history.clear();
                                for reading in &mut v.state.timeline {
                                    reading.network = None;
                                }
                                v.trend_cache = Default::default();
                                v.hover_sample = None;
                            }
                        }
                        v.request_details(cx);
                        cx.notify();
                    })),
            );
        }
        row.into_any_element()
    }

    fn network_controls(
        &self,
        snapshot: &ServerMetricsSnapshot,
        cx: &mut Context<ServerMonitorView>,
    ) -> AnyElement {
        let colors = self.view.theme.colors;
        let mode = self.view.network_mode;
        let mut switch = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .text_size(px(11.));
        for (choice, key) in [
            (NetworkMode::Traffic, keys::server_monitor::TAB_NETWORK),
            (NetworkMode::Latency, keys::server_monitor::CHANNEL),
            (NetworkMode::Listeners, keys::server_monitor::LISTENERS),
        ] {
            if choice == NetworkMode::Listeners
                && !snapshot
                    .kernel
                    .as_deref()
                    .is_some_and(|k| k.starts_with("Linux"))
            {
                continue;
            }
            let mut label = self.view.text(cx, key);
            if choice == NetworkMode::Latency {
                label.push_str(&format!(
                    "  {}",
                    tterm_core::monitor::compute::format_latency(snapshot.network_latency_ms)
                ));
            }
            switch = switch.child(
                div()
                    .id(("monitor-net-mode", choice as usize))
                    .debug_selector(move || format!("monitor-net-{}", choice as usize))
                    .px(px(7.))
                    .py(px(3.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .when(choice == mode, |s| {
                        s.bg(hsla(colors.primary, 0.14))
                            .text_color(hsla(colors.primary, 1.))
                    })
                    .child(label)
                    .on_click(cx.listener(move |v, _, _, cx| {
                        if v.network_mode == choice {
                            return;
                        }
                        v.network_mode = choice;
                        if choice != NetworkMode::Latency {
                            v.request_details(cx);
                        }
                        v.hover_sample = None;
                        cx.notify();
                    })),
            );
        }
        if mode == NetworkMode::Traffic && !snapshot.diagnostics.interfaces.is_empty() {
            switch = switch.child(self.interfaces(snapshot, cx));
        }
        switch.into_any_element()
    }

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
        let switch = self.network_controls(snapshot, cx);
        if self.view.network_mode == NetworkMode::Listeners {
            return div()
                .id(PANEL_NETWORK_ID)
                .debug_selector(|| PANEL_NETWORK_ID.to_string())
                .child(switch)
                .child(self.listeners(snapshot, cx))
                .into_any_element();
        }
        let chart = self.trend(cx);
        let latency = self.view.network_mode == NetworkMode::Latency;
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
                false,
            ))
            .child(stat_card(
                theme,
                "server-monitor-network-upload",
                UPLOAD,
                self.view.text(cx, keys::server_monitor::UPLOAD),
                format_rate(rate.map(|rate| rate.transmitted_bytes_per_second)),
                false,
            ))
            .child(
                // The interface name is long more often than not, so it takes
                // the whole row under the two rates.
                stat_card(
                    theme,
                    "server-monitor-network-interface",
                    NETWORK,
                    self.view.text(cx, keys::server_monitor::INTERFACE),
                    network
                        .map(|network| network.interface.clone())
                        .unwrap_or_else(|| "--".to_owned()),
                    false,
                )
                .col_span(2),
            );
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
                format_total(network.map(|network| network.received_bytes)),
            ))
            .child(self.value_label(
                cx,
                keys::server_monitor::TRANSMITTED,
                format_total(network.map(|network| network.transmitted_bytes)),
            ))
            .child(self.value_label(
                cx,
                keys::server_monitor::ERRORS,
                network.map_or_else(
                    || "--".to_owned(),
                    |n| {
                        n.receive_errors
                            .saturating_add(n.transmit_errors)
                            .to_string()
                    },
                ),
            ))
            .child(self.value_label(
                cx,
                keys::server_monitor::DROPPED,
                network.map_or_else(
                    || "--".to_owned(),
                    |n| {
                        n.receive_dropped
                            .saturating_add(n.transmit_dropped)
                            .to_string()
                    },
                ),
            ));
        div()
            .id(PANEL_NETWORK_ID)
            .debug_selector(|| PANEL_NETWORK_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(8.0))
            .w_full()
            .child(switch)
            .child(
                div()
                    .flex()
                    .min_h(px(0.0))
                    .items_center()
                    .gap(px(24.0))
                    .when(!latency, |d| d.child(summary))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .child(chart)
                            .when(!latency, |d| d.child(legend)),
                    ),
            )
            .when(!latency, |d| d.child(totals))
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
