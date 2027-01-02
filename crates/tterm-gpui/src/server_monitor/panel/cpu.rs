//! The panel's CPU figure and history chart.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Bounds, Context, Div, FontWeight, Pixels, Point, div, point, px, size};
use tterm_core::i18n::keys;
use tterm_core::monitor::types::ServerMetricsSnapshot;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::super::{ServerMonitorView, rounded_percent};
use super::controls;
use super::{PANEL_CPU_ID, ServerMonitorPanel};

impl ServerMonitorPanel<'_> {
    fn cpu_mode_controls(
        &self,
        snapshot: &ServerMetricsSnapshot,
        cx: &mut Context<ServerMonitorView>,
    ) -> Option<AnyElement> {
        if snapshot.cpu_core_times.is_empty() {
            return None;
        }
        let theme = self.view.theme;
        let colors = theme.colors;
        let chart = &self.view.state.cpu_chart;
        let multi_active = chart.show_cores || chart.selected_core.is_some();
        let total_label = self.view.text(cx, keys::server_monitor::CPU_TOTAL);
        let multi_label = self.view.text(cx, keys::server_monitor::CPU_MULTI_CORE);
        let track = controls::segment_track(theme)
            .child(
                controls::segment_button(
                    "monitor-cpu-total",
                    "monitor-cpu-total".to_owned(),
                    total_label,
                    !multi_active,
                    theme,
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    view.state.cpu_chart.show_cores = false;
                    view.state.cpu_chart.selected_core = None;
                    cx.notify();
                })),
            )
            .child(
                controls::segment_button(
                    "monitor-cpu-multicore",
                    "monitor-cpu-multicore".to_owned(),
                    multi_label,
                    multi_active,
                    theme,
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    view.state.cpu_chart.show_cores = true;
                    cx.notify();
                })),
            );
        let mut row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .child(track);
        if let Some(pinned) = chart.selected_core.clone() {
            row = row.child(
                controls::text_button(
                    "monitor-cpu-clear-core",
                    "monitor-cpu-clear-core".to_owned(),
                    format!("{pinned} ×"),
                    theme,
                )
                .bg(hsla(colors.warning, 0.12))
                .text_color(hsla(colors.foreground, 1.0))
                .hover(move |style| style.bg(hsla(colors.warning, 0.22)))
                .on_click(cx.listener(|view, _, _, cx| {
                    view.state.cpu_chart.selected_core = None;
                    cx.notify();
                })),
            );
        }
        Some(row.into_any_element())
    }

    /// The CPU headline and its history chart.
    pub(super) fn cpu_body(
        &self,
        snapshot: &ServerMetricsSnapshot,
        cx: &mut Context<ServerMonitorView>,
    ) -> AnyElement {
        let theme = self.view.theme;
        let mut page = div()
            .id(PANEL_CPU_ID)
            .debug_selector(|| PANEL_CPU_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(10.))
            .text_size(px(12.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(kpi_card(
                        theme,
                        self.view.text(cx, keys::server_monitor::TAB_CPU),
                        rounded_percent(self.view.state.cpu_percent),
                    ))
                    .children(self.cpu_mode_controls(snapshot, cx)),
            )
            .child(controls::panel_card(theme).child(self.trend(cx)));
        if let Some(strip) = self.cpu_metrics_strip(snapshot, theme, cx) {
            page = page.child(strip);
        }
        if let Some(cores) = self.cpu_cores_section(theme, cx) {
            page = page.child(cores);
        }
        page.into_any_element()
    }

    fn cpu_metrics_strip(
        &self,
        snapshot: &ServerMetricsSnapshot,
        theme: Theme,
        cx: &mut Context<ServerMonitorView>,
    ) -> Option<Div> {
        let colors = theme.colors;
        let muted = hsla(colors.muted_foreground, 1.0);
        let load = snapshot.load_average.as_ref();
        let linux = snapshot
            .kernel
            .as_deref()
            .is_some_and(|k| k.starts_with("Linux"));
        let parts = self.view.state.parts.filter(|_| linux);
        if load.is_none() && parts.is_none() {
            return None;
        }
        let mut strip = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(18.0))
            .text_size(px(12.0));
        if let Some(load) = load {
            let cores = snapshot.cpu_core_times.len() as f64;
            let mut group = div().flex().flex_wrap().items_center().gap(px(10.0)).child(
                div()
                    .text_color(muted)
                    .child(self.view.text(cx, keys::server_monitor::LOAD_AVERAGE)),
            );
            for (minutes, value) in [(1, load.one), (5, load.five), (15, load.fifteen)] {
                let tint = if cores > 0. && value >= cores {
                    colors.warning
                } else {
                    colors.foreground
                };
                group = group.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .child(div().text_color(muted).child(format!("{minutes}m")))
                        .child(
                            div()
                                .font_weight(FontWeight(600.0))
                                .text_color(hsla(tint, 1.0))
                                .child(format!("{value:.2}")),
                        ),
                );
            }
            strip = strip.child(group);
        }
        if let Some(parts) = parts {
            let mut group = div().flex().flex_wrap().items_center().gap(px(12.0));
            for (key, value) in [
                keys::server_monitor::CPU_USER,
                keys::server_monitor::CPU_SYSTEM,
                keys::server_monitor::CPU_IOWAIT,
                keys::server_monitor::CPU_STEAL,
            ]
            .into_iter()
            .zip(parts)
            {
                let name = self.view.text(cx, key);
                group = group.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .child(div().text_color(muted).child(name))
                        .child(
                            div()
                                .font_weight(FontWeight(600.0))
                                .text_color(hsla(colors.foreground, 1.0))
                                .child(format!("{value:.1}%")),
                        ),
                );
            }
            strip = strip.child(group);
        }
        Some(strip)
    }

    fn cpu_cores_section(
        &self,
        theme: Theme,
        cx: &mut Context<ServerMonitorView>,
    ) -> Option<AnyElement> {
        let colors = theme.colors;
        let cores = &self.view.state.current_cores;
        if cores.is_empty() {
            return None;
        }
        let selected_core = self.view.state.cpu_chart.selected_core.as_deref();
        let content = if cores.len() > 16 {
            compact_core_bars(cores, selected_core, theme, cx)
        } else {
            let mut grid = div().flex().flex_wrap().gap(px(8.));
            for (index, (id, value)) in cores.iter().enumerate() {
                let is_pinned = selected_core == Some(id.as_str());
                let core_id = id.clone();
                let selector = format!("monitor-cpu-core-{id}");
                grid = grid.child(
                    div()
                        .id(("monitor-cpu-core", index))
                        .debug_selector(move || selector.clone())
                        .w(px(116.))
                        .p(px(7.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .border(px(1.))
                        .border_color(if is_pinned {
                            hsla(colors.warning, 0.9)
                        } else {
                            hsla(colors.border, 0.0)
                        })
                        .bg(hsla(colors.muted, if is_pinned { 0.68 } else { 0.4 }))
                        .hover(move |s| s.bg(hsla(colors.muted, 0.72)))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if view.state.cpu_chart.selected_core.as_deref()
                                == Some(core_id.as_str())
                            {
                                view.state.cpu_chart.selected_core = None;
                            } else {
                                view.state.cpu_chart.selected_core = Some(core_id.clone());
                            }
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .mb(px(5.))
                                .child(id.clone())
                                .child(format!("{value:.1}%")),
                        )
                        .child(super::super::charts::usage_bar(
                            Some(*value),
                            tterm_core::monitor::compute::usage_bar_severity(Some(*value)),
                            theme,
                        )),
                );
            }
            grid.into_any_element()
        };
        Some(
            controls::panel_card(theme)
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(content)
                .into_any_element(),
        )
    }
}

/// Renders high core counts on one canvas to avoid dozens of nested bar canvases.
fn compact_core_bars(
    cores: &std::rc::Rc<Vec<(String, f64)>>,
    selected_core: Option<&str>,
    theme: Theme,
    cx: &mut Context<ServerMonitorView>,
) -> AnyElement {
    use gpui_kit::{BorderStyle, Hsla, MouseButton, MouseDownEvent, canvas, quad};
    use std::{cell::Cell, rc::Rc};
    use tterm_core::monitor::compute::{MetricSeverity, usage_bar_severity};

    let colors = theme.colors;
    let count = cores.len();
    let ids = Rc::clone(cores);
    let pinned_idx = selected_core.and_then(|s| cores.iter().position(|(id, _)| id == s));
    let track = hsla(colors.muted, 0.55);
    let normal = hsla(colors.primary, 1.);
    let warning = hsla(colors.warning, 1.);
    let critical = hsla(colors.destructive, 1.);
    let area = Rc::new(Cell::new(None));
    let bounds_cell = area.clone();
    let painted = Rc::clone(cores);
    let plot = canvas(
        move |b, _, _| {
            let grid = CoreGrid::new(b, count);
            bounds_cell.set(grid);
            grid
        },
        move |_, grid, window, _| {
            let Some(grid) = grid else { return };
            for (index, (_, percent)) in painted.iter().enumerate() {
                let percent = percent.clamp(0., 100.);
                let is_pinned = pinned_idx == Some(index);
                let slot = grid.bar(index);
                window.paint_quad(quad(
                    slot,
                    px(1.5),
                    if is_pinned {
                        hsla(colors.warning, 0.2)
                    } else {
                        track
                    },
                    px(0.),
                    Hsla { a: 0., ..track },
                    BorderStyle::default(),
                ));
                if percent > 0. {
                    let h = slot.size.height * (percent as f32 / 100.);
                    let fill = if is_pinned {
                        warning
                    } else {
                        match usage_bar_severity(Some(percent)) {
                            MetricSeverity::Critical => critical,
                            MetricSeverity::Warning => warning,
                            MetricSeverity::Normal | MetricSeverity::Muted => normal,
                        }
                    };
                    let filled = Bounds::new(
                        point(slot.origin.x, slot.origin.y + slot.size.height - h),
                        size(slot.size.width, h),
                    );
                    window.paint_quad(quad(
                        filled,
                        px(1.5),
                        fill,
                        px(0.),
                        Hsla { a: 0., ..fill },
                        BorderStyle::default(),
                    ));
                }
            }
        },
    )
    .size_full();
    div()
        .id("monitor-cpu-compact-cores")
        .debug_selector(|| "monitor-cpu-compact-cores".to_owned())
        .w_full()
        .h(px(40. * cores.len().div_ceil(128) as f32))
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, event: &MouseDownEvent, _, cx| {
                if let Some(idx) = area.get().and_then(|grid| grid.hit(event.position))
                    && let Some((id, _)) = ids.get(idx)
                {
                    if view.state.cpu_chart.selected_core.as_deref() == Some(id.as_str()) {
                        view.state.cpu_chart.selected_core = None;
                    } else {
                        view.state.cpu_chart.selected_core = Some(id.clone());
                    }
                    cx.notify();
                }
            }),
        )
        .child(plot)
        .into_any_element()
}

/// The CPU tab's large figure.
fn kpi_card(theme: Theme, label: String, value: String) -> AnyElement {
    let colors = theme.colors;
    div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .child(
            div()
                .text_size(px(11.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(label),
        )
        .child(
            div()
                .text_size(px(21.0))
                .line_height(px(28.0))
                .font_weight(FontWeight(600.0))
                .child(value),
        )
        .into_any_element()
}

/// Both painting and hit testing use these same cells, including the partial last row.
#[derive(Clone, Copy)]
struct CoreGrid {
    bounds: Bounds<Pixels>,
    count: usize,
    columns: usize,
    width: f32,
    height: f32,
}

impl CoreGrid {
    fn new(bounds: Bounds<Pixels>, count: usize) -> Option<Self> {
        let w = f32::from(bounds.size.width);
        let h = f32::from(bounds.size.height);
        if w <= 0. || h <= 0. || count == 0 {
            return None;
        }
        let rows = count.div_ceil(((w / 4.) as usize).max(1));
        let columns = count.div_ceil(rows);
        Some(Self {
            bounds,
            count,
            columns,
            width: w / columns as f32,
            height: h / rows as f32,
        })
    }

    fn bar(self, index: usize) -> Bounds<Pixels> {
        let x = (index % self.columns) as f32 * self.width;
        let y = (index / self.columns) as f32 * self.height;
        let pad = (self.width * 0.25).min(1.);
        let height = self.height - (self.height * 0.1).min(2.);
        Bounds::new(
            self.bounds.origin + point(px(x + pad), px(y)),
            size(px(self.width - 2. * pad), px(height)),
        )
    }

    fn hit(self, pos: Point<Pixels>) -> Option<usize> {
        let p = pos - self.bounds.origin;
        if p.x < px(0.)
            || p.x >= self.bounds.size.width
            || p.y < px(0.)
            || p.y >= self.bounds.size.height
        {
            return None;
        }
        let col = (f32::from(p.x) / self.width) as usize;
        let row = (f32::from(p.y) / self.height) as usize;
        let index = row * self.columns + col;
        (index < self.count).then_some(index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_painted_core_is_clickable_in_narrow_panes() {
        for (w, n) in [(320., 128), (720., 256), (317., 513), (640., 128)] {
            let bounds = Bounds::new(point(px(20.), px(30.)), size(px(w), px(80.)));
            let grid = CoreGrid::new(bounds, n).unwrap();
            for i in 0..n {
                let bar = grid.bar(i);
                assert!(bar.origin.x + bar.size.width <= bounds.origin.x + bounds.size.width);
                assert_eq!(grid.hit(bar.center()), Some(i));
            }
            assert!(grid.hit(point(px(19.), px(31.))).is_none());
        }
    }
}
