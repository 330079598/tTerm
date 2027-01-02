//! Shared time axis for raw resource samples. A pause starts a new path.
use super::super::state::{MonitorState, Reading};
use super::controls;
use super::{MonitorTab, ServerMonitorPanel, ServerMonitorView};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Bounds, Context, Hsla, MouseMoveEvent, Path, PathBuilder, Pixels, Point, canvas,
    div, point, px,
};
use std::{cell::Cell, rc::Rc, time::Duration};
use tterm_core::i18n::keys::server_monitor as k;
use tterm_core::monitor::compute::format_bytes;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

/// Maximum per-core overlay curves painted behind the aggregate CPU line.
const MAX_CORE_OVERLAYS: usize = 6;

#[derive(Clone, Copy)]
struct Sample {
    reading: Reading,
    x: f32,
    values: Option<[f64; 2]>,
}

fn values(tab: MonitorTab, r: Reading) -> Option<[f64; 2]> {
    match tab {
        MonitorTab::Cpu => Some([r.cpu?, 0.]),
        MonitorTab::Memory => Some([r.memory?, 0.]),
        MonitorTab::Network => Some([
            r.network?.received_bytes_per_second,
            r.network?.transmitted_bytes_per_second,
        ]),
        MonitorTab::Disk => Some([r.disk?.read, r.disk?.write]),
        _ => None,
    }
}

fn nearest(samples: &[Sample], x: f32) -> Option<Sample> {
    let right = samples.partition_point(|s| s.x < x);
    let left = samples.get(right.saturating_sub(1))?;
    Some(
        *samples
            .get(right)
            .filter(|s| s.x - x < x - left.x)
            .unwrap_or(left),
    )
}

#[derive(Clone)]
struct CoreOverlay {
    id: String,
    pinned: bool,
    points: Vec<(std::time::Instant, f32, f64, bool)>,
}

/// Only the visible chart is cached. Hover and terminal repaints share its data.
#[derive(Default)]
pub(in crate::server_monitor) struct TrendCache(std::cell::RefCell<Option<Series>>);

#[derive(Clone)]
struct Series {
    key: (
        std::time::Instant,
        usize,
        MonitorTab,
        u64,
        bool,
        bool,
        Option<usize>,
    ),
    samples: Rc<Vec<Sample>>,
    core_overlays: Rc<Vec<CoreOverlay>>,
    geometry: Rc<std::cell::RefCell<Option<Geometry>>>,
    peak: [f64; 2],
    sum: [f64; 2],
    count: u32,
    dual: bool,
    start: usize,
}

// Each series has a fixed scale. Only a layout change requires rebuilding its
// paths between samples. GPUI shares the underlying curves when cloning a Path.
struct Geometry {
    bounds: Bounds<Pixels>,
    lines: Vec<(usize, Path, Point<Pixels>)>,
    core_lines: Vec<(usize, bool, Path)>,
}

impl Series {
    fn build_geometry(&self, b: Bounds<Pixels>, maximum: f64) -> Geometry {
        let coords = |x: f32, value: f64| {
            point(
                b.origin.x + b.size.width * x,
                b.origin.y
                    + px(2.)
                    + (b.size.height - px(4.)) * (1. - (value / maximum).clamp(0., 1.) as f32),
            )
        };
        let width = f32::from(b.size.width).max(1.);
        let draw = |path: &mut PathBuilder, (x, value, gap): (f32, f64, bool)| {
            let pt = coords(x, value);
            if gap {
                path.move_to(pt);
            } else {
                path.line_to(pt);
            }
        };
        let mut lines = Vec::new();
        for i in 0..=usize::from(self.dual) {
            let mut path = PathBuilder::stroke(px(1.6));
            let mut gap = true;
            let mut high = None;
            let points = self.samples.iter().filter_map(|sample| {
                let Some(pair) = sample.values else {
                    gap = true;
                    return None;
                };
                if high.is_none_or(|(value, _)| pair[i] > value) {
                    high = Some((pair[i], coords(sample.x, pair[i])));
                }
                Some((
                    sample.x,
                    pair[i],
                    std::mem::take(&mut gap) || sample.reading.gap,
                ))
            });
            envelope(points, width, |pt| draw(&mut path, pt));
            if let (Ok(path), Some((_, center))) = (path.build(), high) {
                lines.push((i, path, center));
            }
        }
        let mut core_lines = Vec::new();
        for (index, overlay) in self.core_overlays.iter().enumerate() {
            let stroke = if overlay.pinned { px(1.8) } else { px(1.0) };
            let mut path = PathBuilder::stroke(stroke);
            let points = overlay
                .points
                .iter()
                .map(|&(_, x, value, gap)| (x, value, gap));
            envelope(points, width, |pt| draw(&mut path, pt));
            if let Ok(built) = path.build() {
                core_lines.push((index, overlay.pinned, built));
            }
        }
        Geometry {
            bounds: b,
            lines,
            core_lines,
        }
    }
}

/// Builds per-core curves for the visible CPU window: busiest cores plus any pinned core.
fn build_core_overlays(state: &MonitorState, samples: &[Sample]) -> Vec<CoreOverlay> {
    let show_cores = state.cpu_chart.show_cores;
    let pinned_idx = state
        .cpu_chart
        .selected_core
        .as_deref()
        .and_then(|id| state.cores.slot(id));
    let mut chosen = if show_cores {
        state.cores.busiest(MAX_CORE_OVERLAYS)
    } else {
        Vec::new()
    };
    // Keep a pinned core's historical segment even if it has gone offline.
    if let Some(slot) = pinned_idx {
        chosen.retain(|&id| id != slot);
        chosen.truncate(MAX_CORE_OVERLAYS - 1);
        chosen.push(slot);
    }
    chosen
        .into_iter()
        .filter_map(|slot| {
            let id = state.cores.name(slot)?.to_owned();
            let pinned = Some(slot) == pinned_idx;
            let mut points = Vec::new();
            state.cores.visit(slot, samples.len(), |index, value, gap| {
                let sample = samples[index];
                points.push((
                    sample.reading.at,
                    sample.x,
                    value,
                    gap || sample.reading.gap,
                ));
            });
            (points.len() >= 2 || (pinned && !points.is_empty())).then_some(CoreOverlay {
                id,
                pinned,
                points,
            })
        })
        .collect()
}

/// Derives distinct, theme-aware shades for overlaid per-core CPU curves.
fn core_overlay_color(index: usize, pinned: bool, has_pinned: bool, theme: Theme) -> Hsla {
    let colors = theme.colors;
    if pinned {
        return hsla(colors.warning, 1.);
    }
    let alpha = if has_pinned { 0.18 } else { 0.48 };
    let shades = [
        colors.warning,
        colors.destructive,
        colors.accent_foreground,
        colors.foreground,
        colors.primary,
        colors.muted_foreground,
    ];
    hsla(shades[index % shades.len()], alpha)
}

impl TrendCache {
    fn series(
        &self,
        state: &MonitorState,
        tab: MonitorTab,
        minutes: u64,
        last: &Reading,
        latency: bool,
    ) -> Series {
        let history = &state.timeline;
        let show_cores = tab == MonitorTab::Cpu && !latency && state.cpu_chart.show_cores;
        let selected_core_idx = if tab == MonitorTab::Cpu && !latency {
            state
                .cpu_chart
                .selected_core
                .as_deref()
                .and_then(|id| state.cores.slot(id))
        } else {
            None
        };
        let key = (
            last.at,
            history.len(),
            tab,
            minutes,
            latency,
            show_cores,
            selected_core_idx,
        );
        if let Some(series) = self.0.borrow().as_ref().filter(|s| s.key == key) {
            return series.clone();
        }
        let range = Duration::from_secs(minutes * 60);
        let start = history.partition_point(|r| last.at.saturating_duration_since(r.at) > range);
        let span = last
            .at
            .saturating_duration_since(history[start].at)
            .as_secs_f32()
            .max(0.001);
        let samples = Rc::new(
            history
                .range(start..)
                .map(|r| Sample {
                    reading: *r,
                    x: 1. - last.at.saturating_duration_since(r.at).as_secs_f32() / span,
                    values: if latency {
                        r.latency.map(|ms| [ms as f64, 0.])
                    } else {
                        values(tab, *r)
                    },
                })
                .collect::<Vec<_>>(),
        );
        let core_overlays = if tab == MonitorTab::Cpu && !latency {
            Rc::new(build_core_overlays(state, &samples))
        } else {
            Rc::new(Vec::new())
        };
        let dual = !latency && matches!(tab, MonitorTab::Network | MonitorTab::Disk);
        let mut peak = [0_f64; 2];
        let mut sum = peak;
        let mut count = 0;
        for pair in samples.iter().filter_map(|s| s.values) {
            for i in 0..2 {
                peak[i] = peak[i].max(pair[i]);
                sum[i] += pair[i];
            }
            count += 1;
        }

        let series = Series {
            key,
            geometry: Default::default(),
            samples,
            core_overlays,
            peak,
            sum,
            count,
            dual,
            start,
        };
        self.0.replace(Some(series.clone()));
        series
    }
}

impl ServerMonitorPanel<'_> {
    fn range_header(&self, cx: &mut Context<ServerMonitorView>) -> gpui_kit::Div {
        let view = self.view;
        let theme = view.theme;
        let mut header = controls::segment_track(theme);
        for minutes in [1u64, 5, 15, 60] {
            header = header.child(
                controls::segment_button(
                    ("monitor-range", minutes),
                    format!("monitor-range-{minutes}"),
                    format!("{minutes}m"),
                    minutes == view.range_minutes,
                    theme,
                )
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.range_minutes = minutes;
                    view.hover_sample = None;
                    cx.notify();
                })),
            );
        }
        header
    }

    pub(super) fn trend(&self, cx: &mut Context<ServerMonitorView>) -> AnyElement {
        let view = self.view;
        let colors = view.theme.colors;
        let header = self.range_header(cx);
        let history = &view.state.timeline;
        let Some(last) = history.back() else {
            return header.into_any_element();
        };
        let latency = view.active_tab == MonitorTab::Network
            && view.network_mode == super::super::NetworkMode::Latency;
        let series = view.trend_cache.series(
            &view.state,
            view.active_tab,
            view.range_minutes,
            last,
            latency,
        );
        let Series {
            ref samples,
            ref core_overlays,
            peak,
            sum,
            count,
            dual,
            start,
            ..
        } = series;
        if count < 2 {
            return div()
                .child(header)
                .child(self.empty_label(cx, k::NO_TREND))
                .into_any_element();
        }
        let display = |pair: [f64; 2]| {
            if latency {
                format!("{:.1} ms", pair[0])
            } else if dual {
                format!(
                    "{} / {}",
                    format_bytes(pair[0], true),
                    format_bytes(pair[1], true)
                )
            } else {
                format!("{:.1}%", pair[0])
            }
        };
        let selected = view
            .hover_sample
            .and_then(|at| samples.binary_search_by_key(&at, |s| s.reading.at).ok())
            .map(|i| samples[i]);
        let caption = if let Some(s) = selected {
            let core_note = hovered_core_reading(core_overlays, s.reading.at)
                .map(|(id, val)| format!("  ·  {id} {val:.1}%"))
                .unwrap_or_default();
            format!(
                "{}   {}{core_note}",
                s.reading.time.format("%H:%M:%S"),
                s.values.map_or_else(|| "—".to_owned(), display)
            )
        } else {
            format!(
                "{}  {}    {}  {}",
                view.text(cx, k::AVERAGE),
                display(sum.map(|v| v / f64::from(count))),
                view.text(cx, k::PEAK),
                display(peak)
            )
        };
        let maximum = if dual || latency {
            peak[0].max(peak[1]).max(1.)
        } else {
            100.
        };
        let legend = (!core_overlays.is_empty()).then(|| self.cpu_core_legend(core_overlays, cx));
        let plot = self.plot(series, maximum, selected, cx);
        let actual_secs = last
            .at
            .saturating_duration_since(history[start].at)
            .as_secs();
        let window_secs = view.range_minutes * 60;
        let start_label = if view.range_minutes > 1 && actual_secs + 15 < window_secs {
            let captured = if actual_secs >= 60 {
                format!("{}m", actual_secs / 60)
            } else {
                format!("{actual_secs}s")
            };
            format!(
                "{} ({captured} / {}m)",
                history[start].time.format("%H:%M:%S"),
                view.range_minutes
            )
        } else {
            history[start].time.format("%H:%M:%S").to_string()
        };
        div()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .mb(px(8.0))
                    .child(header)
                    .child(
                        div()
                            .text_color(hsla(colors.muted_foreground, 1.))
                            .child(caption),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .justify_between()
                            .w(px(52.0))
                            .flex_none()
                            .items_end()
                            .pr(px(4.0))
                            .text_size(px(10.))
                            .text_color(hsla(colors.muted_foreground, 1.))
                            .children([maximum, maximum / 2., 0.].map(|v| {
                                if dual {
                                    format_bytes(v, true)
                                } else {
                                    display([v, 0.])
                                }
                            })),
                    )
                    .child(div().flex_1().min_w_0().child(plot)),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .pl(px(58.0))
                    .text_size(px(10.))
                    .text_color(hsla(colors.muted_foreground, 1.))
                    .child(start_label)
                    .child(last.time.format("%H:%M:%S").to_string()),
            )
            .children(legend)
            .into_any_element()
    }

    fn cpu_core_legend(
        &self,
        overlays: &[CoreOverlay],
        cx: &mut Context<ServerMonitorView>,
    ) -> AnyElement {
        let theme = self.view.theme;
        let colors = theme.colors;
        let has_pinned = overlays.iter().any(|o| o.pinned);
        let mut row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(5.))
            .pt(px(2.))
            .text_size(px(10.))
            .text_color(hsla(colors.muted_foreground, 1.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        div()
                            .w(px(12.))
                            .h(px(2.))
                            .rounded(px(1.))
                            .bg(hsla(colors.primary, 1.)),
                    )
                    .child(self.view.text(cx, k::CPU_TOTAL)),
            );
        for (index, overlay) in overlays.iter().enumerate() {
            let color = core_overlay_color(index, overlay.pinned, has_pinned, theme);
            let id = overlay.id.clone();
            let pinned = overlay.pinned;
            row = row.child(
                div()
                    .id(("cpu-legend-core", index))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .px(px(4.))
                    .h(px(controls::BUTTON_HEIGHT))
                    .justify_center()
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .rounded(px(5.))
                    .cursor_pointer()
                    .when(pinned, |d| {
                        d.bg(hsla(colors.warning, 0.14))
                            .text_color(hsla(colors.foreground, 1.))
                    })
                    .hover(move |d| d.bg(hsla(colors.muted, 0.8)))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if view.state.cpu_chart.selected_core.as_deref() == Some(id.as_str()) {
                            view.state.cpu_chart.selected_core = None;
                        } else {
                            view.state.cpu_chart.selected_core = Some(id.clone());
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w(px(10.))
                            .h(px(if pinned { 2. } else { 1.5 }))
                            .rounded(px(1.))
                            .bg(color),
                    )
                    .child(overlay.id.clone()),
            );
        }
        row.into_any_element()
    }

    fn plot(
        &self,
        series: Series,
        maximum: f64,
        selected: Option<Sample>,
        cx: &mut Context<ServerMonitorView>,
    ) -> AnyElement {
        let theme = self.view.theme;
        let colors = theme.colors;
        let area = Rc::new(Cell::new((0_f32, 0_f32)));
        let bounds = area.clone();
        let samples = series.samples.clone();
        let overlays = series.core_overlays.clone();
        let has_pinned = overlays.iter().any(|o| o.pinned);
        let chart = canvas(
            move |b, _, _| bounds.set((b.origin.x.into(), b.size.width.into())),
            move |b, (), window, _| {
                let x = |fraction: f32| b.origin.x + b.size.width * fraction;
                let y = |fraction: f32| b.origin.y + px(2.) + (b.size.height - px(4.)) * fraction;
                let mut grid = PathBuilder::stroke(px(1.));
                for row in 0..=4 {
                    let line = y(row as f32 / 4.);
                    grid.move_to(point(x(0.), line));
                    grid.line_to(point(x(1.), line));
                }
                if let Ok(path) = grid.build() {
                    window.paint_path(path, hsla(colors.border, 0.30));
                }
                if let Some(s) = selected {
                    let mut cursor = PathBuilder::stroke(px(1.));
                    cursor.move_to(point(x(s.x), y(0.)));
                    cursor.line_to(point(x(s.x), y(1.)));
                    if let Ok(path) = cursor.build() {
                        window.paint_path(path, hsla(colors.border, 0.75));
                    }
                }
                let mut geometry = series.geometry.borrow_mut();
                if geometry.as_ref().is_none_or(|cached| cached.bounds != b) {
                    *geometry = Some(series.build_geometry(b, maximum));
                }
                if let Some(cached) = geometry.as_ref() {
                    for (index, pinned, path) in &cached.core_lines {
                        let color = core_overlay_color(*index, *pinned, has_pinned, theme);
                        window.paint_path(path.clone(), color);
                    }
                    let palette = [colors.primary, colors.warning];
                    for (i, path, peak_center) in &cached.lines {
                        let color = hsla(palette[*i], 1.);
                        window.paint_path(path.clone(), color);
                        // Highlight the hovered intersection when scrubbing; otherwise mark the peak.
                        if let Some(s) = selected {
                            if let Some(pair) = s.values {
                                let center = point(
                                    x(s.x),
                                    y(1. - (pair[*i] / maximum).clamp(0., 1.) as f32),
                                );
                                super::super::charts::paint_dot(center, color, window);
                            }
                        } else {
                            super::super::charts::paint_dot(*peak_center, color, window);
                        }
                    }
                    if let Some(s) = selected
                        && let Some((index, pinned, val)) =
                            hovered_core_point(&overlays, s.reading.at)
                    {
                        let color = core_overlay_color(index, pinned, has_pinned, theme);
                        let center = point(x(s.x), y(1. - (val / maximum).clamp(0., 1.) as f32));
                        super::super::charts::paint_dot(center, color, window);
                    }
                }
            },
        )
        .size_full();
        div()
            .id("monitor-plot")
            .w_full()
            .h(px(if self.view.maximized {
                210.
            } else {
                super::super::charts::TREND_HEIGHT
            }))
            .on_mouse_move(cx.listener(move |view, event: &MouseMoveEvent, _, cx| {
                let (left, width) = area.get();
                let at = nearest(
                    &samples,
                    (f32::from(event.position.x) - left) / width.max(1.),
                )
                .map(|s| s.reading.at);
                if at != view.hover_sample {
                    view.hover_sample = at;
                    cx.notify();
                }
            }))
            .on_hover(cx.listener(|view, over: &bool, _, cx| {
                if !over && view.hover_sample.take().is_some() {
                    cx.notify();
                }
            }))
            .child(chart)
            .into_any_element()
    }
}

/// Returns the pinned core's value at `at`, or the busiest overlaid core at `at`.
fn hovered_core_reading(overlays: &[CoreOverlay], at: std::time::Instant) -> Option<(&str, f64)> {
    hovered_core_point(overlays, at).map(|(index, _, val)| (overlays[index].id.as_str(), val))
}

fn hovered_core_point(
    overlays: &[CoreOverlay],
    at: std::time::Instant,
) -> Option<(usize, bool, f64)> {
    if let Some((index, pinned)) = overlays.iter().enumerate().find(|(_, o)| o.pinned) {
        return pinned
            .points
            .binary_search_by_key(&at, |&(t, _, _, _)| t)
            .ok()
            .map(|pos| (index, true, pinned.points[pos].2));
    }
    let mut best: Option<(usize, f64)> = None;
    for (index, overlay) in overlays.iter().enumerate() {
        if let Ok(pos) = overlay.points.binary_search_by_key(&at, |&(t, _, _, _)| t) {
            let val = overlay.points[pos].2;
            if best.is_none_or(|(_, top)| val > top) {
                best = Some((index, val));
            }
        }
    }
    best.map(|(index, val)| (index, false, val))
}

/// Emit the extrema of each pixel column in time order. Keep both ends of
/// each continuous path, even if two segments meet inside the same column.
/// Hover and statistics still operate on the unthinned series.
fn envelope(
    points: impl Iterator<Item = (f32, f64, bool)>,
    width: f32,
    mut emit: impl FnMut((f32, f64, bool)),
) {
    let mut points = points.enumerate().peekable();
    let column = |x: f32| (x * width).floor().min(width - 1.);
    while let Some(first) = points.next() {
        let col = column(first.1.0);
        let mut lo = first;
        let mut hi = first;
        let mut last = first;
        while let Some(next) = points.next_if(|(_, (x, _, gap))| !gap && column(*x) == col) {
            if next.1.1 < lo.1.1 {
                lo = next;
            }
            if next.1.1 > hi.1.1 {
                hi = next;
            }
            last = next;
        }
        if lo.0 > hi.0 {
            std::mem::swap(&mut hi, &mut lo);
        }
        if first.1.2 && first.0 < lo.0 {
            emit(first.1);
        }
        emit(lo.1);
        if hi.0 > lo.0 {
            emit(hi.1);
        }
        if last.0 > hi.0 && points.peek().is_none_or(|(_, p)| p.2) {
            emit(last.1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_columns_keep_temporal_extrema_and_separate_segments() {
        let mut out = Vec::new();
        envelope(
            [10., 90., 30., 0., 55., 65., 45.]
                .into_iter()
                .enumerate()
                .map(|(i, v)| (i as f32 / 7., v, i == 0 || i == 5)),
            1.,
            |p| out.push((p.1, p.2)),
        );
        assert_eq!(
            out,
            [
                (10., true),
                (90., false),
                (0., false),
                (55., false),
                (65., true),
                (45., false)
            ]
        );
    }

    #[test]
    fn an_hour_of_points_costs_at_most_two_extrema_per_column_plus_endpoints() {
        let mut out = Vec::new();
        envelope(
            (0..=3600).map(|i| {
                (
                    i as f32 / 3600.,
                    if i == 1717 { 99. } else { (i % 30) as f64 },
                    i == 0,
                )
            }),
            320.,
            |p| out.push(p),
        );
        assert!(out.len() <= 642);
        assert!(out.iter().any(|p| p.1 == 99.));
        assert_eq!(out.last().unwrap().0, 1.);
    }
}
