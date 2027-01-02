//! The server monitor strip under an SSH tab's terminal.
//!
//! The bar shows one line of figures at most, so every metric is a small
//! fixed-size item: an icon, a 10px label and a value in the severity's
//! shade. It is hidden without a trace, including its border, while the
//! monitor is turned off.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, FontWeight, Pixels, Role, SharedString, Stateful, div, px,
};
use tterm_core::config::monitor_metrics::{MonitorMetricId, normalize_monitor_visible_metrics};
use tterm_core::distro::detect_distro_id;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::monitor::compute::{
    MetricSeverity, format_kib_as_g, format_kib_compact, format_latency,
    format_network_rate_compact, format_uptime, get_distro_label, latency_severity,
    percent_severity, select_most_used_disk, unsupported_os_name,
};
use tterm_core::monitor::types::ServerMetricsSnapshot;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::icons::{
    ACTIVITY, CHEVRON_DOWN, CHEVRON_UP, CLOCK_3, CPU, DOWNLOAD, GAUGE, HARD_DRIVE, MEMORY_STICK,
    NETWORK, PAUSE, REFRESH_CCW, SERVER, UPLOAD, icon,
};
use tterm_ui::components::tab_icons::distro_icon;
use tterm_ui::tokens::gpui::hsla;

use super::state::MonitorStatus;
use super::{ServerMonitorView, rounded_percent, severity_color};
use crate::app_window::chrome::shell;

/// The bar's own debug selector.
pub const BAR_ID: &str = "server-monitor-bar";
/// The bar's status text, whichever state it shows.
pub const BAR_STATUS_ID: &str = "server-monitor-status";
/// The error message a failed sample shows.
pub const BAR_ERROR_ID: &str = "server-monitor-error";
/// The retry button beside a failed sample.
pub const BAR_RETRY_ID: &str = "server-monitor-retry";
/// The unsupported-host message.
pub const BAR_UNSUPPORTED_ID: &str = "server-monitor-unsupported";
/// The distribution icon and name.
pub const BAR_DISTRO_ID: &str = "server-monitor-distro";
/// The expand and collapse toggle.
pub const BAR_TOGGLE_ID: &str = "server-monitor-toggle";
/// The stale badge.
pub const BAR_STALE_ID: &str = "server-monitor-stale";
/// The clickable host address, which is also the IP metric's selector.
pub const BAR_IP_ID: &str = "server-monitor-metric-ip";
/// Reserve space for the server icon and toggle outside the scrollable row.
const END_WIDTH: f32 = 30.0;
const BAR_HEIGHT: f32 = 26.0;
const ITEM_HEIGHT: f32 = 20.0;

/// The widest the disk label may grow before its mount path is truncated.
const DISK_LABEL_MAX_WIDTH: f32 = 96.0;

/// The debug selector of one metric item.
pub fn metric_id(metric: MonitorMetricId) -> &'static str {
    match metric {
        MonitorMetricId::Cpu => "server-monitor-metric-cpu",
        MonitorMetricId::Memory => "server-monitor-metric-memory",
        MonitorMetricId::Network => "server-monitor-metric-network",
        MonitorMetricId::Ip => "server-monitor-metric-ip",
        MonitorMetricId::Latency => "server-monitor-metric-latency",
        MonitorMetricId::Disk => "server-monitor-metric-disk",
        MonitorMetricId::Load => "server-monitor-metric-load",
        MonitorMetricId::Uptime => "server-monitor-metric-uptime",
    }
}

/// The monitor strip itself.
pub struct ServerMonitorBar<'a> {
    /// The tab whose monitor the strip draws.
    pub(super) view: &'a ServerMonitorView,
}

impl ServerMonitorView {
    /// The frame gives up the same margin that the strip takes over, keeping
    /// the terminal and the top divider at their original positions.
    pub(crate) fn set_bottom_edge(
        &mut self,
        radius: Pixels,
        margin: Pixels,
        cx: &mut Context<Self>,
    ) {
        if (self.bottom_radius, self.bottom_margin) != (radius, margin) {
            self.bottom_radius = radius;
            self.bottom_margin = margin;
            cx.notify();
        }
    }

    /// The ground needs the strip's alpha only when it owns the bottom corners.
    pub(crate) fn bottom_edge_alpha(&self) -> Option<f32> {
        (self.visible && self.bottom_radius > px(0.)).then(|| self.bar_alpha())
    }

    fn bar_alpha(&self) -> f32 {
        if !self.window_blur {
            1.0
        } else if self.window_blur_cells {
            shell::titlebar_alpha(true, self.window_opacity_percent)
        } else {
            0.45
        }
    }
}

fn bar_slot() -> Div {
    div().flex().items_center().h_full()
}

impl ServerMonitorBar<'_> {
    /// Renders the strip, or an empty element while the monitor is hidden.
    pub fn render(&self, cx: &mut Context<ServerMonitorView>) -> AnyElement {
        let view = self.view;
        if !view.visible {
            return div().into_any_element();
        }
        let colors = view.theme.colors;
        let background_alpha = view.bar_alpha();
        div()
            .id(BAR_ID)
            .debug_selector(|| BAR_ID.to_string())
            .flex_none()
            .flex()
            .items_center()
            .relative()
            .h(px(BAR_HEIGHT) + view.bottom_margin)
            .rounded_b(view.bottom_radius)
            .bg(hsla(colors.titlebar, background_alpha))
            .text_size(px(11.0))
            .line_height(px(14.0))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .overflow_hidden()
            // Paint the divider without taking a pixel from the centered line box.
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(1.0))
                    .bg(hsla(colors.border, 0.72)),
            )
            .child(
                bar_slot()
                    .flex_none()
                    .w(px(END_WIDTH))
                    .justify_center()
                    .child(
                        icon(SERVER, hsla(colors.muted_foreground, 1.0), 14.0)
                            .debug_selector(|| "monitor-server-icon".to_owned()),
                    ),
            )
            .child(self.status_area(cx))
            .child(self.toggle_button(cx))
            .into_any_element()
    }

    /// Keep the first metric next to the server icon at every window width.
    fn status_area(&self, cx: &mut Context<ServerMonitorView>) -> AnyElement {
        bar_slot()
            .id(BAR_STATUS_ID)
            .debug_selector(|| BAR_STATUS_ID.to_string())
            .flex_1()
            .min_w_0()
            .overflow_x_scroll()
            .child(self.content(cx))
            .into_any_element()
    }

    /// The state-specific content between the two end slots.
    fn content(&self, cx: &mut Context<ServerMonitorView>) -> AnyElement {
        let view = self.view;
        if !view.connected {
            return self.message(cx, keys::server_monitor::DISCONNECTED);
        }
        match &view.state.status {
            MonitorStatus::Disconnected => self.message(cx, keys::server_monitor::DISCONNECTED),
            MonitorStatus::Loading => self.message(cx, keys::server_monitor::LOADING),
            MonitorStatus::Error(message) => self.error_content(message.clone(), cx),
            MonitorStatus::Ready => match view.state.snapshot.as_ref() {
                Some(snapshot) if snapshot.supported => self.ready_content(snapshot, cx),
                Some(snapshot) => self.unsupported_content(snapshot, cx),
                None => self.message(cx, keys::server_monitor::LOADING),
            },
        }
    }

    /// One translated status sentence.
    fn message(&self, cx: &App, key: TranslationKey) -> AnyElement {
        div()
            .min_w(px(0.0))
            .truncate()
            .child(self.view.text(cx, key))
            .into_any_element()
    }

    /// The failure message and its retry button.
    fn error_content(&self, message: String, cx: &mut Context<ServerMonitorView>) -> AnyElement {
        let colors = self.view.theme.colors;
        let retry_label = self.view.text(cx, keys::COMMON_RETRY);
        div()
            .flex()
            .min_w(px(0.0))
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .id(BAR_ERROR_ID)
                    .debug_selector(|| BAR_ERROR_ID.to_string())
                    .min_w(px(0.0))
                    .truncate()
                    .text_color(hsla(colors.destructive, 1.0))
                    .child(message),
            )
            .child(
                div()
                    .id(BAR_RETRY_ID)
                    .debug_selector(|| BAR_RETRY_ID.to_string())
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(18.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .role(Role::Button)
                    .aria_label(retry_label)
                    .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
                    .on_click(cx.listener(|this, _, _, cx| this.retry(cx)))
                    .action_icon(REFRESH_CCW, hsla(colors.muted_foreground, 1.0), 12.0),
            )
            .into_any_element()
    }

    /// The operating system the monitor cannot read, as the host names it.
    fn unsupported_content(&self, snapshot: &ServerMetricsSnapshot, cx: &App) -> AnyElement {
        let key = unsupported_os_name(snapshot);
        let text = match key {
            Some(os) => {
                let arguments = [("os", ArgumentValue::Text(os))];
                let request = TranslationRequest::new(keys::server_monitor::UNSUPPORTED_OS)
                    .arguments(&arguments);
                self.view.text_with(cx, request)
            }
            None => self.view.text(cx, keys::server_monitor::UNSUPPORTED),
        };
        div()
            .id(BAR_UNSUPPORTED_ID)
            .debug_selector(|| BAR_UNSUPPORTED_ID.to_string())
            .min_w(px(0.0))
            .truncate()
            .child(text)
            .into_any_element()
    }

    /// The distro chip, the configured metrics and the stale badge.
    fn ready_content(
        &self,
        snapshot: &ServerMetricsSnapshot,
        cx: &mut Context<ServerMonitorView>,
    ) -> AnyElement {
        let view = self.view;
        let colors = view.theme.colors;
        let metrics = normalize_monitor_visible_metrics(Some(&view.config.visible_metrics));
        let separator = || {
            div()
                .flex_none()
                .w(px(1.0))
                .h(px(12.0))
                .bg(hsla(colors.border, 0.68))
        };
        let pill_hover = hsla(colors.muted, 0.85);
        let mut row = div().flex().flex_none().items_center().gap(px(4.0)).child(
            div()
                .id("monitor-host")
                .flex_none()
                .flex()
                .items_center()
                .h(px(ITEM_HEIGHT))
                .px(px(5.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .hover(move |s| s.bg(pill_hover))
                .child(self.distro_chip(snapshot))
                .on_click(cx.listener(|v, _, _, cx| {
                    v.set_active_tab(super::panel::MonitorTab::Overview, cx);
                    v.set_panel_expanded(true, cx);
                })),
        );
        for metric in metrics {
            let content = self.metric(metric, snapshot, cx);
            row = row.child(separator());
            if metric == MonitorMetricId::Ip {
                row = row.child(content);
                continue;
            }
            row = row.child(
                div()
                    .id(("metric-link", metric as usize))
                    .flex_none()
                    .flex()
                    .items_center()
                    .h(px(ITEM_HEIGHT))
                    .px(px(5.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(pill_hover))
                    .child(content)
                    .on_click(cx.listener(move |v, _, _, cx| {
                        use super::panel::MonitorTab;
                        let tab = match metric {
                            MonitorMetricId::Cpu | MonitorMetricId::Load => MonitorTab::Cpu,
                            MonitorMetricId::Memory => MonitorTab::Memory,
                            MonitorMetricId::Network | MonitorMetricId::Latency => {
                                MonitorTab::Network
                            }
                            MonitorMetricId::Disk => MonitorTab::Disk,
                            _ => MonitorTab::Overview,
                        };
                        let is_network = tab == MonitorTab::Network;
                        let next_mode = if metric == MonitorMetricId::Latency {
                            super::NetworkMode::Latency
                        } else {
                            super::NetworkMode::Traffic
                        };
                        let mode_changed = is_network && v.network_mode != next_mode;
                        if is_network {
                            v.network_mode = next_mode;
                        }
                        let was_expanded = v.panel_expanded;
                        let was_same_tab = v.active_tab == tab;
                        v.set_active_tab(tab, cx);
                        v.set_panel_expanded(true, cx);
                        if mode_changed && was_expanded && was_same_tab {
                            v.hover_sample = None;
                            if next_mode != super::NetworkMode::Latency {
                                v.request_details(cx);
                            }
                        }
                        cx.notify();
                    })),
            );
        }
        if view.state.paused {
            row = row.child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(18.0))
                    .px(px(5.0))
                    .rounded(px(4.0))
                    .bg(hsla(colors.warning, 0.16))
                    .child(icon(PAUSE, hsla(colors.warning, 1.0), 10.0)),
            );
        }
        if view.state.stale {
            let label = stale_badge_label(&self.view.text(cx, keys::server_monitor::STALE));
            row = row.child(separator()).child(
                div()
                    .id(BAR_STALE_ID)
                    .debug_selector(|| BAR_STALE_ID.to_string())
                    .flex_none()
                    .text_size(px(10.0))
                    .font_weight(FontWeight(700.0))
                    .text_color(hsla(colors.warning, 1.0))
                    .child(label),
            );
        }
        row.into_any_element()
    }

    /// The distribution icon and its name.
    fn distro_chip(&self, snapshot: &ServerMetricsSnapshot) -> AnyElement {
        let colors = self.view.theme.colors;
        let distro = detect_distro_id(snapshot.distribution.as_ref());
        div()
            .id(BAR_DISTRO_ID)
            .debug_selector(|| BAR_DISTRO_ID.to_string())
            .flex_none()
            .flex()
            .items_center()
            .gap(px(5.0))
            .text_color(hsla(colors.foreground, 1.0))
            // The logo carries its own colors, so it is painted as an image
            // rather than as a one-color mask.
            .child(distro_icon(distro.as_str(), 18.0))
            .child(
                div()
                    .max_w(px(230.0))
                    .truncate()
                    .child(get_distro_label(snapshot)),
            )
            .into_any_element()
    }

    /// One configured metric in the bar.
    fn metric(
        &self,
        metric: MonitorMetricId,
        snapshot: &ServerMetricsSnapshot,
        cx: &mut Context<ServerMonitorView>,
    ) -> AnyElement {
        match metric {
            MonitorMetricId::Cpu => self.cpu_metric(snapshot),
            MonitorMetricId::Memory => self.memory_metric(snapshot),
            MonitorMetricId::Network => self.network_metric(),
            MonitorMetricId::Ip => self.ip_metric(snapshot, cx),
            MonitorMetricId::Latency => self.latency_metric(snapshot),
            MonitorMetricId::Disk => self.disk_metric(snapshot),
            MonitorMetricId::Load => self.load_metric(snapshot),
            MonitorMetricId::Uptime => self.uptime_metric(snapshot),
        }
    }

    /// CPU use with its sparkline.
    fn cpu_metric(&self, _snapshot: &ServerMetricsSnapshot) -> AnyElement {
        let view = self.view;
        let severity = percent_severity(view.state.cpu_percent);
        let sparkline = super::charts::cpu_sparkline(
            &view.state.cpu_history,
            view.state.core_series.clone(),
            severity,
            view.theme,
        );
        let value = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(sparkline)
            .child(rounded_percent_element(view.state.cpu_percent));
        self.metric_shell(
            MonitorMetricId::Cpu,
            CPU,
            "CPU",
            value.into_any_element(),
            severity,
            None,
        )
    }

    /// Memory use as used of total.
    fn memory_metric(&self, snapshot: &ServerMetricsSnapshot) -> AnyElement {
        let memory = snapshot.memory.as_ref();
        let severity = percent_severity(memory.map(|memory| memory.used_percent));
        let value = match memory {
            Some(memory) => format!(
                "{}/{}",
                format_kib_compact(memory.used_kib),
                format_kib_compact(memory.total_kib)
            ),
            None => "--".to_owned(),
        };
        let value = div()
            .font_weight(FontWeight(600.0))
            .child(value)
            .into_any_element();
        self.metric_shell(
            MonitorMetricId::Memory,
            MEMORY_STICK,
            "MEM",
            value,
            severity,
            None,
        )
    }

    /// Network throughput in both directions.
    fn network_metric(&self) -> AnyElement {
        let view = self.view;
        let colors = view.theme.colors;
        let rate = view.state.network_rate;
        let received = rate.map_or_else(
            || "--".to_owned(),
            |rate| format_network_rate_compact(rate.received_bytes_per_second),
        );
        let transmitted = rate.map_or_else(
            || "--".to_owned(),
            |rate| format_network_rate_compact(rate.transmitted_bytes_per_second),
        );
        let direction = |data: &'static [u8], text: String| {
            div()
                .flex()
                .items_center()
                .gap(px(2.0))
                .child(icon(data, hsla(colors.muted_foreground, 1.0), 12.0))
                .child(text)
                .into_any_element()
        };
        let value = div()
            .flex()
            .items_center()
            .gap(px(7.0))
            .font_weight(FontWeight(600.0))
            .child(direction(DOWNLOAD, received))
            .child(direction(UPLOAD, transmitted))
            .into_any_element();
        self.metric_shell(
            MonitorMetricId::Network,
            NETWORK,
            "NET",
            value,
            MetricSeverity::Normal,
            None,
        )
    }

    /// The host's address, which a click copies.
    fn ip_metric(
        &self,
        snapshot: &ServerMetricsSnapshot,
        cx: &mut Context<ServerMonitorView>,
    ) -> AnyElement {
        let view = self.view;
        let colors = view.theme.colors;
        let address = snapshot
            .primary_ip
            .as_deref()
            .map(str::trim)
            .filter(|address| !address.is_empty())
            .map(str::to_owned);
        let label = address.clone().unwrap_or_else(|| "--".to_owned());
        let copy_label = self.view.text(cx, keys::server_monitor::COPY_IP);
        let mut item = div()
            .id(BAR_IP_ID)
            .debug_selector(|| BAR_IP_ID.to_string())
            .flex_none()
            .flex()
            .items_center()
            .gap(px(5.0))
            .h(px(ITEM_HEIGHT))
            .px(px(5.0))
            .rounded(px(4.0))
            .text_color(hsla(colors.foreground, 1.0))
            .child(icon(NETWORK, hsla(colors.muted_foreground, 1.0), 14.0))
            .child(
                div()
                    .text_size(px(10.0))
                    .font_weight(FontWeight(700.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child("IP"),
            )
            .child(div().font_weight(FontWeight(600.0)).child(label));
        if let Some(address) = address {
            item = item
                .cursor_pointer()
                .role(Role::Button)
                .aria_label(copy_label)
                .hover(move |style| style.bg(hsla(colors.muted, 0.85)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.copy_ip(address.clone(), cx);
                }));
        }
        item.into_any_element()
    }

    /// The SSH round-trip time.
    fn latency_metric(&self, snapshot: &ServerMetricsSnapshot) -> AnyElement {
        let severity = latency_severity(snapshot.network_latency_ms);
        let value = div()
            .font_weight(FontWeight(600.0))
            .child(format_latency(snapshot.network_latency_ms))
            .into_any_element();
        self.metric_shell(
            MonitorMetricId::Latency,
            GAUGE,
            "RTT",
            value,
            severity,
            None,
        )
    }

    /// The fullest filesystem's use.
    fn disk_metric(&self, snapshot: &ServerMetricsSnapshot) -> AnyElement {
        let colors = self.view.theme.colors;
        let primary = select_most_used_disk(snapshot);
        let severity = percent_severity(primary.map(|disk| disk.used_percent));
        let label = primary
            .map(|disk| format!("DISK {}", disk.mount))
            .unwrap_or_else(|| "DISK".to_owned());
        let value = match primary {
            Some(disk) => div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .font_weight(FontWeight(600.0))
                        .child(format_kib_as_g(disk.used_kib))
                        .child(
                            // The stylesheet keeps the join muted and lighter
                            // than the figures it separates.
                            div()
                                .font_weight(FontWeight(500.0))
                                .text_color(hsla(colors.muted_foreground, 1.0))
                                .child(" / "),
                        )
                        .child(format_kib_as_g(disk.total_kib)),
                )
                .child(rounded_percent_element(Some(disk.used_percent)))
                .into_any_element(),
            None => div().child("--").into_any_element(),
        };
        self.metric_shell(
            MonitorMetricId::Disk,
            HARD_DRIVE,
            label,
            value,
            severity,
            Some(DISK_LABEL_MAX_WIDTH),
        )
    }

    /// The host's one-minute load average.
    fn load_metric(&self, snapshot: &ServerMetricsSnapshot) -> AnyElement {
        let value = match snapshot.load_average.as_ref() {
            Some(load) => format!("{:.2}", load.one),
            None => "--".to_owned(),
        };
        let value = div()
            .font_weight(FontWeight(600.0))
            .child(value)
            .into_any_element();
        self.metric_shell(
            MonitorMetricId::Load,
            ACTIVITY,
            "LOAD",
            value,
            MetricSeverity::Normal,
            None,
        )
    }

    /// How long the host has been up.
    fn uptime_metric(&self, snapshot: &ServerMetricsSnapshot) -> AnyElement {
        let value = div()
            .font_weight(FontWeight(600.0))
            .child(format_uptime(snapshot.uptime_secs))
            .into_any_element();
        self.metric_shell(
            MonitorMetricId::Uptime,
            CLOCK_3,
            "UP",
            value,
            MetricSeverity::Normal,
            None,
        )
    }

    /// One metric item's shared frame: separator, icon, label and value.
    fn metric_shell(
        &self,
        metric: MonitorMetricId,
        icon_data: &'static [u8],
        label: impl Into<SharedString>,
        value: AnyElement,
        severity: MetricSeverity,
        label_max_width: Option<f32>,
    ) -> AnyElement {
        let theme = self.view.theme;
        let colors = theme.colors;
        let mut label_element = div()
            .text_size(px(10.0))
            .font_weight(FontWeight(700.0))
            .text_color(hsla(colors.muted_foreground, 1.0));
        if let Some(max_width) = label_max_width {
            label_element = label_element.max_w(px(max_width)).truncate();
        }
        div()
            .id(metric_id(metric))
            .debug_selector(move || metric_id(metric).to_string())
            .flex_none()
            .flex()
            .items_center()
            .gap(px(5.0))
            .text_color(severity_color(severity, theme))
            .child(icon(icon_data, hsla(colors.muted_foreground, 1.0), 14.0))
            .child(label_element.child(label.into()))
            .child(
                div()
                    .debug_selector(move || format!("{}-value", metric_id(metric)))
                    .font_weight(FontWeight(600.0))
                    .child(value),
            )
            .into_any_element()
    }

    /// The expand and collapse toggle, disabled until a sample supports it.
    fn toggle_button(&self, cx: &mut Context<ServerMonitorView>) -> AnyElement {
        let view = self.view;
        let colors = view.theme.colors;
        let expanded = view.panel_expanded;
        let label = if expanded {
            self.view.text(cx, keys::server_monitor::COLLAPSE)
        } else {
            self.view.text(cx, keys::server_monitor::EXPAND)
        };
        let data = if expanded { CHEVRON_DOWN } else { CHEVRON_UP };
        let mut button: Stateful<Div> = bar_slot()
            .id(BAR_TOGGLE_ID)
            .debug_selector(|| BAR_TOGGLE_ID.to_string())
            .flex_none()
            .justify_center()
            .relative()
            .w(px(END_WIDTH))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(1.0))
                    .bg(hsla(colors.border, 0.74)),
            )
            .role(Role::Button)
            .aria_label(label);
        if view.can_expand() {
            button = button
                .cursor_pointer()
                .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.restore_panel(window, cx);
                    this.toggle_panel(cx);
                }));
        } else {
            button = button.opacity(0.38);
        }
        let glyph = icon(data, hsla(colors.muted_foreground, 1.0), 14.0)
            .flex_none()
            .debug_selector(|| "monitor-toggle-icon".to_owned());
        if view.can_expand() {
            button.action_glyph(glyph, data)
        } else {
            button.child(glyph)
        }
        .into_any_element()
    }
}

/// A percentage in the bar, or a dash when it is unknown. The surrounding
/// metric carries the severity's colour.
fn rounded_percent_element(value: Option<f64>) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_end()
        .min_w(px(24.0))
        .font_weight(FontWeight(600.0))
        .child(rounded_percent(value))
        .into_any_element()
}

/// The stale badge's text, which the WebView's stylesheet uppercases.
pub(super) fn stale_badge_label(text: &str) -> String {
    text.to_uppercase()
}
