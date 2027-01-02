//! The panel's throughput chart and interface counters.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, FontWeight, div, px};
use tterm_core::i18n::keys;
use tterm_core::monitor::types::ServerMetricsSnapshot;
use tterm_ui::components::icons::{DOWNLOAD, NETWORK, UPLOAD, icon};
use tterm_ui::tokens::gpui::hsla;

use super::super::{NetworkMode, ServerMonitorView};
use super::controls;
use super::{PANEL_NETWORK_ID, ServerMonitorPanel, format_rate, format_total};

impl ServerMonitorPanel<'_> {
    fn interfaces(
        &self,
        snapshot: &ServerMetricsSnapshot,
        cx: &mut Context<ServerMonitorView>,
    ) -> AnyElement {
        let theme = self.view.theme;
        let mut row = div()
            .id("monitor-nics")
            .flex()
            .items_center()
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
                controls::action_chip(("nic", i), format!("nic-{i}"), label, active, theme)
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
        let theme = self.view.theme;
        let mode = self.view.network_mode;
        let mut track = controls::segment_track(theme);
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
            track = track.child(
                controls::segment_button(
                    ("monitor-net-mode", choice as usize),
                    format!("monitor-net-{}", choice as usize),
                    label,
                    choice == mode,
                    theme,
                )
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
        let mut bar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(track);
        if mode == NetworkMode::Traffic && !snapshot.diagnostics.interfaces.is_empty() {
            bar = bar.child(self.interfaces(snapshot, cx));
        }
        bar.into_any_element()
    }

    /// Throughput, its chart and the interface's counters.
    pub(super) fn network_body(
        &self,
        snapshot: &ServerMetricsSnapshot,
        cx: &mut Context<ServerMonitorView>,
    ) -> AnyElement {
        let theme = self.view.theme;
        let colors = theme.colors;
        let network = snapshot.network.as_ref();
        let switch = self.network_controls(snapshot, cx);
        if self.view.network_mode == NetworkMode::Listeners {
            return div()
                .id(PANEL_NETWORK_ID)
                .debug_selector(|| PANEL_NETWORK_ID.to_string())
                .flex()
                .flex_col()
                .gap(px(10.0))
                .w_full()
                .child(switch)
                .child(self.listeners(snapshot, cx))
                .into_any_element();
        }
        let chart = self.trend(cx);
        let latency = self.view.network_mode == NetworkMode::Latency;
        let totals = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(18.0))
            .text_size(px(12.0))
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
            .when(!latency, |d| d.child(self.traffic_summary(snapshot, cx)))
            .child(controls::panel_card(theme).child(chart))
            .when(!latency, |d| d.child(totals))
            .into_any_element()
    }

    /// The rate icons double as the legend, leaving the full width for the plot.
    fn traffic_summary(
        &self,
        snapshot: &ServerMetricsSnapshot,
        cx: &mut Context<ServerMonitorView>,
    ) -> Div {
        let colors = self.view.theme.colors;
        let rate = self.view.state.network_rate;
        let mut row = div().flex().flex_wrap().items_center().gap(px(18.0));
        for (id, glyph, key, tint, value) in [
            (
                "server-monitor-network-download",
                DOWNLOAD,
                keys::server_monitor::DOWNLOAD,
                colors.primary,
                format_rate(rate.map(|r| r.received_bytes_per_second)),
            ),
            (
                "server-monitor-network-upload",
                UPLOAD,
                keys::server_monitor::UPLOAD,
                colors.warning,
                format_rate(rate.map(|r| r.transmitted_bytes_per_second)),
            ),
            (
                "server-monitor-network-interface",
                NETWORK,
                keys::server_monitor::INTERFACE,
                colors.muted_foreground,
                snapshot
                    .network
                    .as_ref()
                    .map_or_else(|| "--".to_owned(), |n| n.interface.clone()),
            ),
        ] {
            row = row.child(
                div()
                    .debug_selector(move || id.to_owned())
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(icon(glyph, hsla(tint, 1.0), 16.0))
                    .child(
                        div()
                            .text_color(hsla(colors.muted_foreground, 1.0))
                            .child(self.view.text(cx, key)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(14.0))
                            .line_height(px(20.0))
                            .font_weight(FontWeight(600.0))
                            .child(value),
                    ),
            );
        }
        row
    }
}
