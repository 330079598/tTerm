//! The panel's CPU figure and history chart.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, FontWeight, div, px};
use tterm_core::i18n::keys;
use tterm_core::monitor::types::ServerMetricsSnapshot;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::super::{ServerMonitorView, rounded_percent};
use super::{PANEL_CPU_ID, ServerMonitorPanel};

impl ServerMonitorPanel<'_> {
    /// The CPU headline and its history chart.
    pub(super) fn cpu_body(
        &self,
        _snapshot: &ServerMetricsSnapshot,
        cx: &mut Context<ServerMonitorView>,
    ) -> AnyElement {
        let theme = self.view.theme;
        let history = &self.view.state.cpu_history;
        let chart = if history.len() >= 2 {
            super::super::charts::trend_chart(history, &[], Some(100.0), theme)
        } else {
            self.empty_label(cx, keys::server_monitor::NO_TREND)
        };
        div()
            .id(PANEL_CPU_ID)
            .debug_selector(|| PANEL_CPU_ID.to_string())
            .flex()
            .items_center()
            .gap(px(20.0))
            .h_full()
            .child(kpi_card(
                theme,
                self.view.text(cx, keys::server_monitor::TAB_CPU),
                rounded_percent(self.view.state.cpu_percent),
            ))
            .child(div().flex_1().min_w(px(0.0)).child(chart))
            .into_any_element()
    }
}

/// The CPU tab's large figure.
fn kpi_card(theme: Theme, label: String, value: String) -> AnyElement {
    let colors = theme.colors;
    div()
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .w(px(150.0))
        .pl(px(12.0))
        .child(
            div()
                .text_size(px(11.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(label),
        )
        .child(
            div()
                .text_size(px(30.0))
                .font_weight(FontWeight(700.0))
                .child(value),
        )
        .into_any_element()
}
