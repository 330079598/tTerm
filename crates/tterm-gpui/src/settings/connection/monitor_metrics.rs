//! The server monitor card: how often the host is sampled and which figures the
//! compact status bar shows.
//!
//! The list shows every metric tTerm knows: the selected ones first, in the
//! order the bar paints them, then the rest greyed out. A selected metric keeps
//! its move buttons so the order can be changed with the mouse or the keyboard,
//! the last selected metric cannot be turned off because the bar would show
//! nothing, and Restore defaults writes the list the page starts from.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Role, Stateful, TestSupportExt as _, div, px};
use tterm_core::config::connection_file::ConnectionSettingsEdit;
use tterm_core::config::monitor_metrics::{
    DEFAULT_MONITOR_VISIBLE_METRICS, MonitorMetricId, move_monitor_metric, toggle_monitor_metric,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{
    ACTIVITY, ARROW_DOWN, ARROW_UP, CHECK, CLOCK_3, CPU, GAUGE, HARD_DRIVE, MEMORY_STICK, NETWORK,
    ROTATE_CCW, icon,
};
use tterm_ui::components::settings_layout::{
    SettingsRowSpec, SettingsSectionSpec, settings_row, settings_section,
};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::numeric::NumericFieldId;
use super::view::NumericRow;
use super::{
    ConnectionSection, ConnectionSetting, ConnectionValues, MONITOR_INTERVAL_ROW_ID,
    MONITOR_METRICS_ROW_ID, MONITOR_SECTION_ID,
};

/// The debug selector of the metric list.
pub(crate) const LIST_ID: &str = "settings-connection-monitor-metrics";
/// The debug selector of the Restore defaults button.
pub(crate) const RESET_ID: &str = "settings-connection-monitor-reset";

/// The width the metric list keeps, like the reference page's `max-w-md`.
const LIST_WIDTH: f32 = 448.0;

/// The catalogue key that translates a figure's name.
fn metric_label_key(metric: MonitorMetricId) -> TranslationKey {
    match metric {
        MonitorMetricId::Cpu => keys::MONITOR_METRIC_CPU,
        MonitorMetricId::Memory => keys::MONITOR_METRIC_MEMORY,
        MonitorMetricId::Network => keys::MONITOR_METRIC_NETWORK,
        MonitorMetricId::Ip => keys::MONITOR_METRIC_IP,
        MonitorMetricId::Latency => keys::MONITOR_METRIC_LATENCY,
        MonitorMetricId::Disk => keys::MONITOR_METRIC_DISK,
        MonitorMetricId::Load => keys::MONITOR_METRIC_LOAD,
        MonitorMetricId::Uptime => keys::MONITOR_METRIC_UPTIME,
    }
}

/// The glyph that stands beside a figure's name.
fn metric_glyph(metric: MonitorMetricId) -> &'static [u8] {
    match metric {
        MonitorMetricId::Cpu => CPU,
        MonitorMetricId::Memory => MEMORY_STICK,
        MonitorMetricId::Network | MonitorMetricId::Ip => NETWORK,
        MonitorMetricId::Latency => GAUGE,
        MonitorMetricId::Disk => HARD_DRIVE,
        MonitorMetricId::Load => ACTIVITY,
        MonitorMetricId::Uptime => CLOCK_3,
    }
}

/// The debug selector of one metric's checkbox.
pub(crate) fn checkbox_id(metric: MonitorMetricId) -> String {
    format!("{LIST_ID}-{}-checkbox", metric.as_str())
}

/// The debug selector of one metric's move-up button.
pub(crate) fn up_id(metric: MonitorMetricId) -> String {
    format!("{LIST_ID}-{}-up", metric.as_str())
}

/// The debug selector of one metric's move-down button.
pub(crate) fn down_id(metric: MonitorMetricId) -> String {
    format!("{LIST_ID}-{}-down", metric.as_str())
}

/// The debug selector of one metric's label button.
pub(crate) fn label_id(metric: MonitorMetricId) -> String {
    format!("{LIST_ID}-{}-label", metric.as_str())
}

impl ConnectionSetting {
    /// The monitor card: the refresh interval and the status-bar metrics.
    pub(super) fn monitor_section(
        &mut self,
        values: &ConnectionValues,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let typography = self.typography(cx);
        let focus = self.focus_for(ConnectionSection::Monitor);
        let interval = self.numeric_row(
            NumericRow {
                row_id: MONITOR_INTERVAL_ROW_ID,
                field: NumericFieldId::MonitorRefreshInterval,
                title: self.text(cx, keys::CONNECTION_MONITOR_INTERVAL),
                description: self.text(cx, keys::CONNECTION_MONITOR_INTERVAL_DESC),
                unit: self.text(cx, keys::CONNECTION_MONITOR_SECONDS),
                range: self.text(cx, keys::connection::MONITOR_REFRESH_INTERVAL_RANGE),
                focus: &focus,
            },
            values,
            typography,
        );
        let metrics = self.metrics_row(values, typography, cx);
        settings_section(
            SettingsSectionSpec {
                id: MONITOR_SECTION_ID,
                icon: Some(ACTIVITY),
                title: self.text(cx, keys::CONNECTION_MONITOR),
                description: Some(self.text(cx, keys::CONNECTION_MONITOR_DESC)),
                theme: self.theme,
                typography,
            },
            vec![interval.into_any_element(), metrics.into_any_element()],
        )
        .track_focus(&focus)
    }

    /// The row that holds the metric list and the Restore defaults button.
    fn metrics_row(
        &mut self,
        values: &ConnectionValues,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let list = self.metrics_list(values, typography, cx);
        let reset = self.reset_button(values, cx);
        let body = div()
            .w(px(LIST_WIDTH))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(list)
            .child(reset);
        settings_row(SettingsRowSpec {
            id: MONITOR_METRICS_ROW_ID,
            title: self.text(cx, keys::CONNECTION_MONITOR_METRICS),
            // The shared description still tells the reader to drag, and this
            // list reorders with the arrow buttons, so the row names those
            // buttons instead of promising a gesture it does not offer.
            description: Some(self.reorder_hint(cx)),
            icon: None,
            action: None,
            body: Some(body.into_any_element()),
            theme: self.theme,
            typography,
        })
    }

    /// The translated names of the two arrow buttons, used as the row's hint.
    fn reorder_hint(&self, cx: &Context<Self>) -> String {
        let up = self.text(cx, keys::highlight::MOVE_UP);
        let down = self.text(cx, keys::highlight::MOVE_DOWN);
        format!("{up} / {down}")
    }

    /// Every metric, the selected ones first in their saved order.
    fn metrics_list(
        &self,
        values: &ConnectionValues,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let selected = &values.monitor_visible_metrics;
        let ordered = selected.iter().copied().chain(
            MonitorMetricId::ALL
                .into_iter()
                .filter(|metric| !selected.contains(metric)),
        );
        let mut list = div()
            .id(LIST_ID)
            .debug_selector(|| LIST_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(8.0))
            .role(Role::List);
        for metric in ordered {
            let checked = selected.contains(&metric);
            let index = selected.iter().position(|showing| *showing == metric);
            list =
                list.child(self.metric_row(metric, checked, index, selected.len(), typography, cx));
        }
        list
    }

    /// One metric: its checkbox, its glyph, its name and, while it is selected,
    /// the two buttons that move it.
    fn metric_row(
        &self,
        metric: MonitorMetricId,
        checked: bool,
        index: Option<usize>,
        selected_count: usize,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let (body_size, body_line) = typography.sm();
        let label = self.text(cx, metric_label_key(metric));
        let last_selected = checked && selected_count <= 1;
        let checkbox = self.metric_checkbox(metric, checked, last_selected, &label, cx);
        let mut row = div()
            .id(format!("{LIST_ID}-{}-row", metric.as_str()))
            .flex()
            .items_center()
            .gap(px(8.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .bg(hsla(colors.background, 1.0))
            .px(px(8.0))
            .py(px(6.0))
            .role(Role::ListItem)
            .child(checkbox)
            .action_icon_if(
                !self.saving,
                metric_glyph(metric),
                hsla(colors.muted_foreground, 1.0),
                15.0,
            )
            .child(
                div()
                    .id(label_id(metric))
                    .debug_selector(move || label_id(metric))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .cursor_pointer()
                    .text_size(body_size)
                    .line_height(body_line)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_metric(metric, !checked, cx);
                    }))
                    .child(label),
            );
        if let Some(index) = index {
            row = row
                .child(self.move_button(metric, -1, index == 0, typography, MetricMove::Up, cx))
                .child(self.move_button(
                    metric,
                    1,
                    index + 1 >= selected_count,
                    typography,
                    MetricMove::Down,
                    cx,
                ));
        }
        row
    }

    /// The checkbox of one metric, which cannot turn the last one off.
    fn metric_checkbox(
        &self,
        metric: MonitorMetricId,
        checked: bool,
        disabled: bool,
        label: &str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = self.theme.colors;
        let disabled = disabled || self.saving;
        let aria = label.to_string();
        let id = checkbox_id(metric);
        let mut box_view = div()
            .id(id.clone())
            .debug_selector(move || id.clone())
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .size(px(16.0))
            .rounded(px(4.0))
            .border(px(1.0))
            .border_color(hsla(
                if checked {
                    colors.primary
                } else {
                    colors.input
                },
                1.0,
            ))
            .bg(hsla(colors.primary, if checked { 1.0 } else { 0.0 }))
            .role(Role::CheckBox)
            .aria_label(aria)
            .aria_selected(checked)
            .when(disabled, |view| view.opacity(0.5))
            .when(!disabled, |view| {
                view.cursor_pointer().on_click(
                    cx.listener(move |this, _, _, cx| this.toggle_metric(metric, !checked, cx)),
                )
            });
        if checked {
            box_view = box_view.child(icon(CHECK, hsla(colors.primary_foreground, 1.0), 12.0));
        }
        box_view.test_support()
    }

    /// One move button, disabled at either end of the selected list.
    fn move_button(
        &self,
        metric: MonitorMetricId,
        offset: isize,
        disabled: bool,
        typography: UiTypography,
        direction: MetricMove,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = self.theme.colors;
        let disabled = disabled || self.saving;
        let (id, glyph) = match direction {
            MetricMove::Up => (up_id(metric), ARROW_UP),
            MetricMove::Down => (down_id(metric), ARROW_DOWN),
        };
        let label = self.metric_text(cx, metric);
        // The reference page drags, but this list moves with arrow buttons, so
        // each button names its own direction instead of both saying "drag".
        let direction_label = match direction {
            MetricMove::Up => self.text(cx, keys::highlight::MOVE_UP),
            MetricMove::Down => self.text(cx, keys::highlight::MOVE_DOWN),
        };
        let aria = format!("{direction_label} {label}");
        let selector = id.clone();
        button(
            id,
            "",
            Variant::Ghost,
            ButtonSize::IconXs,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(move || selector.clone())
        .role(Role::Button)
        .aria_label(aria)
        .when(!disabled, |view| {
            view.cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.move_metric(metric, offset, cx)))
        })
        .action_icon_if(
            !disabled,
            glyph,
            hsla(
                if disabled {
                    colors.muted_foreground
                } else {
                    colors.foreground
                },
                1.0,
            ),
            14.0,
        )
        .text_size(typography.px(12.0))
        .test_support()
    }

    /// The Restore defaults button, which writes the list the page starts from.
    fn reset_button(
        &self,
        values: &ConnectionValues,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = self.theme.colors;
        let label = self.text(cx, keys::connection::MONITOR_RESET_METRICS);
        let disabled =
            self.saving || values.monitor_visible_metrics == DEFAULT_MONITOR_VISIBLE_METRICS;
        // The icon goes before the label, so the button text is added as a
        // child after the glyph rather than through the label argument.
        let mut reset = button(
            RESET_ID,
            "",
            Variant::Ghost,
            ButtonSize::Xs,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(|| RESET_ID.to_string())
        .role(Role::Button)
        .aria_label(label.clone())
        .action_icon_if(
            !disabled,
            ROTATE_CCW,
            hsla(
                if disabled {
                    colors.muted_foreground
                } else {
                    colors.foreground
                },
                1.0,
            ),
            14.0,
        )
        .child(label)
        .test_support();
        if !disabled {
            reset = reset
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.reset_metrics(cx)));
        }
        reset
    }

    /// Adds or removes one metric, keeping at least one visible.
    fn toggle_metric(&mut self, metric: MonitorMetricId, checked: bool, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let current = self.values(cx).monitor_visible_metrics;
        if checked == current.contains(&metric) {
            return;
        }
        let next = toggle_monitor_metric(&current, metric);
        if next == current {
            return;
        }
        self.save_metrics(next, cx);
    }

    /// Moves one selected metric one place up or down.
    fn move_metric(&mut self, metric: MonitorMetricId, offset: isize, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let current = self.values(cx).monitor_visible_metrics;
        let Some(index) = current.iter().position(|showing| *showing == metric) else {
            return;
        };
        let target = index as isize + offset;
        if target < 0 || target as usize >= current.len() {
            return;
        }
        let next = move_monitor_metric(&current, index, target as usize);
        if next == current {
            return;
        }
        self.save_metrics(next, cx);
    }

    /// Restores the metrics the monitor bar shows by default.
    fn reset_metrics(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let next = DEFAULT_MONITOR_VISIBLE_METRICS.to_vec();
        if next == self.values(cx).monitor_visible_metrics {
            return;
        }
        self.save_metrics(next, cx);
    }

    /// Writes the whole metric list as one edit.
    fn save_metrics(&mut self, metrics: Vec<MonitorMetricId>, cx: &mut Context<Self>) {
        self.save_edit(
            ConnectionSettingsEdit {
                monitor_visible_metrics: Some(
                    metrics
                        .into_iter()
                        .map(|metric| metric.as_str().to_owned())
                        .collect(),
                ),
                ..ConnectionSettingsEdit::default()
            },
            cx,
        );
    }

    /// One metric's translated name.
    fn metric_text(&self, cx: &mut Context<Self>, metric: MonitorMetricId) -> String {
        self.text(cx, metric_label_key(metric))
    }
}

/// Which way a move button sends its metric.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MetricMove {
    Up,
    Down,
}
