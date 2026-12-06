//! The monitor bar's sparkline, the panel's trend chart and the usage bar.
//!
//! Every chart is painted from the history the monitor already keeps, so a
//! frame does no allocation beyond the paths it strokes. The drawing mirrors
//! `ServerMonitorMetrics.tsx` and `ServerMonitorPanel.tsx` in the WebView.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, BorderStyle, Bounds, Hsla, PathBuilder, Pixels, Point, Window, canvas, point, px,
    quad, size,
};
use tterm_core::monitor::compute::MetricSeverity;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

/// The sparkline's width, matching the WebView's 78px chart.
pub const SPARKLINE_WIDTH: f32 = 78.0;
/// The sparkline's height, matching the WebView's 16px chart.
pub const SPARKLINE_HEIGHT: f32 = 16.0;
/// The panel chart's height, matching the WebView's 94px chart.
pub const TREND_HEIGHT: f32 = 94.0;
/// How many of the busiest cores the sparkline draws.
const SPARKLINE_MAX_CORE_LINES: usize = 6;
/// The level the sparkline marks as worth watching.
const SPARKLINE_THRESHOLD_PERCENT: f64 = 70.0;
/// The inner margin both charts leave for their stroke.
const CHART_PADDING: f32 = 2.0;

/// The CPU sparkline: a subtle threshold, up to six core lines, the total
/// line and its newest dot.
pub fn cpu_sparkline(
    history: &[f64],
    core_history: &[Vec<(String, f64)>],
    theme: Theme,
) -> AnyElement {
    let colors = theme.colors;
    let values: Vec<f64> = history.to_vec();
    let cores: Vec<Vec<(String, f64)>> = core_history.to_vec();
    let threshold = hsla(colors.warning, 0.42);
    let primary = hsla(colors.primary, 1.0);
    let area = hsla(colors.primary, 0.18);
    let outline = hsla(colors.border, 0.58);
    let background = hsla(colors.background, 0.34);
    let grid = hsla(colors.border, 0.16);
    let placeholder = hsla(colors.muted_foreground, 0.32);
    let core_colors = [
        hsla(colors.primary, 0.48),
        hsla(colors.foreground, 0.34),
        hsla(colors.accent_foreground, 0.3),
    ];
    let muted_core = hsla(colors.muted_foreground, 0.32);
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            paint_sparkline_frame(bounds, background, outline, grid, window);
            paint_threshold(bounds, threshold, window);
            let points = sparkline_points(&values, bounds);
            if points.len() < 2 {
                paint_placeholder(bounds, placeholder, window);
                return;
            }
            for (index, series) in top_core_series(&cores, values.len())
                .into_iter()
                .enumerate()
            {
                let core_points = sparkline_points(&series, bounds);
                let color = core_colors.get(index).copied().unwrap_or(muted_core);
                paint_curve(&core_points, px(0.85), color, window);
            }
            paint_sparkline_area(&points, bounds, area, window);
            paint_curve(&points, px(1.8), primary, window);
            paint_dot(points[points.len() - 1], primary, window);
        },
    )
    .w(px(SPARKLINE_WIDTH))
    .h(px(SPARKLINE_HEIGHT))
    .flex_none()
    .into_any_element()
}

/// A two-line trend chart: the primary series and an optional dashed
/// secondary one, over three grid lines.
pub fn trend_chart(
    primary: &[f64],
    secondary: &[f64],
    max_value: Option<f64>,
    theme: Theme,
) -> AnyElement {
    let colors = theme.colors;
    let primary_values: Vec<f64> = primary.to_vec();
    let secondary_values: Vec<f64> = secondary.to_vec();
    let maximum = max_value.unwrap_or_else(|| {
        primary_values
            .iter()
            .chain(secondary_values.iter())
            .copied()
            .fold(0.0_f64, f64::max)
            .max(1.0)
    });
    let grid = hsla(colors.border, 0.56);
    let primary_color = hsla(colors.primary, 1.0);
    let secondary_color = hsla(colors.warning, 1.0);
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            for step in 1..4 {
                let y = bounds.origin.y + bounds.size.height * (step as f32 / 4.0);
                let mut builder = PathBuilder::stroke(px(1.0));
                builder.move_to(point(bounds.origin.x, y));
                builder.line_to(point(bounds.origin.x + bounds.size.width, y));
                if let Ok(path) = builder.build() {
                    window.paint_path(path, grid);
                }
            }
            paint_series(
                &trend_points(&secondary_values, maximum, bounds),
                px(1.8),
                Some(&[px(4.0), px(3.0)]),
                secondary_color,
                window,
            );
            paint_series(
                &trend_points(&primary_values, maximum, bounds),
                px(1.8),
                None,
                primary_color,
                window,
            );
        },
    )
    .w_full()
    .h(px(TREND_HEIGHT))
    .into_any_element()
}

/// A rounded progress bar: the track, then the filled part in the severity's
/// shade.
pub fn usage_bar(percent: Option<f64>, severity: MetricSeverity, theme: Theme) -> AnyElement {
    let colors = theme.colors;
    let track = hsla(colors.muted, 1.0);
    let fill = match severity {
        MetricSeverity::Warning => hsla(colors.warning, 1.0),
        MetricSeverity::Critical => hsla(colors.destructive, 1.0),
        MetricSeverity::Muted | MetricSeverity::Normal => hsla(colors.primary, 1.0),
    };
    let percent = percent.unwrap_or(0.0).clamp(0.0, 100.0);
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let radius = bounds.size.height / 2.0;
            paint_rounded(bounds, radius, track, window);
            if percent <= 0.0 {
                return;
            }
            let filled = Bounds::new(
                bounds.origin,
                size(
                    bounds.size.width * (percent as f32 / 100.0),
                    bounds.size.height,
                ),
            );
            paint_rounded(filled, radius, fill, window);
        },
    )
    .w_full()
    .h(px(7.0))
    .into_any_element()
}

/// The sparkline's points in the bounds it was given.
pub(super) fn sparkline_points(values: &[f64], bounds: Bounds<Pixels>) -> Vec<Point<Pixels>> {
    if values.is_empty() {
        return Vec::new();
    }
    let plot_width = bounds.size.width - px(CHART_PADDING * 2.0);
    let plot_height = bounds.size.height - px(CHART_PADDING * 2.0);
    values
        .iter()
        .enumerate()
        .map(|(index, value)| {
            let x = if values.len() == 1 {
                bounds.origin.x + bounds.size.width / 2.0
            } else {
                bounds.origin.x
                    + px(CHART_PADDING)
                    + plot_width * (index as f32 / (values.len() - 1) as f32)
            };
            let y = bounds.origin.y
                + px(CHART_PADDING)
                + plot_height * (1.0 - (value.clamp(0.0, 100.0) as f32 / 100.0));
            point(x, y)
        })
        .collect()
}

/// The trend chart's points in the bounds it was given.
pub(super) fn trend_points(
    values: &[f64],
    maximum: f64,
    bounds: Bounds<Pixels>,
) -> Vec<Point<Pixels>> {
    if values.len() < 2 || maximum <= 0.0 {
        return Vec::new();
    }
    let plot_height = bounds.size.height - px(CHART_PADDING * 2.0);
    values
        .iter()
        .enumerate()
        .map(|(index, value)| {
            let x =
                bounds.origin.x + bounds.size.width * (index as f32 / (values.len() - 1) as f32);
            let clamped = value.clamp(0.0, maximum) / maximum;
            let y = bounds.origin.y + px(CHART_PADDING) + plot_height * (1.0 - clamped as f32);
            point(x, y)
        })
        .collect()
}

/// The cores whose newest reading is highest, up to the number the sparkline
/// draws, in descending order. Every series covers the same sampled points.
fn top_core_series(core_history: &[Vec<(String, f64)>], sample_count: usize) -> Vec<Vec<f64>> {
    let mut by_core: Vec<(String, Vec<f64>)> = Vec::new();
    for (sample_index, sample) in core_history.iter().enumerate() {
        for (id, percent) in sample {
            let index = match by_core.iter().position(|(known, _)| known == id) {
                Some(index) => index,
                None => {
                    by_core.push((id.clone(), vec![0.0; sample_count]));
                    by_core.len() - 1
                }
            };
            if let Some(slot) = by_core[index].1.get_mut(sample_index) {
                *slot = *percent;
            }
        }
    }
    by_core.sort_by(|(_, first), (_, second)| {
        latest(second)
            .partial_cmp(&latest(first))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    by_core
        .into_iter()
        .take(SPARKLINE_MAX_CORE_LINES)
        .map(|(_, series)| series)
        .collect()
}

/// A series' newest value, or zero when it has none.
fn latest(series: &[f64]) -> f64 {
    series.last().copied().unwrap_or(0.0)
}

/// The sparkline's background, outline and vertical grid lines.
fn paint_sparkline_frame(
    bounds: Bounds<Pixels>,
    background: Hsla,
    outline: Hsla,
    grid: Hsla,
    window: &mut Window,
) {
    window.paint_quad(quad(
        bounds,
        px(4.0),
        background,
        px(1.0),
        outline,
        BorderStyle::default(),
    ));
    let mut vertical = PathBuilder::stroke(px(1.0));
    let mut x = bounds.origin.x + px(17.0);
    while x < bounds.origin.x + bounds.size.width {
        vertical.move_to(point(x, bounds.origin.y));
        vertical.line_to(point(x, bounds.origin.y + bounds.size.height));
        x += px(17.0);
    }
    if let Ok(path) = vertical.build() {
        window.paint_path(path, grid);
    }
}

/// The sparkline's dashed 70% threshold line.
fn paint_threshold(bounds: Bounds<Pixels>, color: Hsla, window: &mut Window) {
    let plot_height = bounds.size.height - px(CHART_PADDING * 2.0);
    let y = bounds.origin.y
        + px(CHART_PADDING)
        + plot_height * (1.0 - (SPARKLINE_THRESHOLD_PERCENT as f32 / 100.0));
    let mut builder = PathBuilder::stroke(px(1.0)).dash_array(&[px(2.0), px(3.0)]);
    builder.move_to(point(bounds.origin.x + px(CHART_PADDING), y));
    builder.line_to(point(
        bounds.origin.x + bounds.size.width - px(CHART_PADDING),
        y,
    ));
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

/// The underline a sparkline shows before it has two samples.
fn paint_placeholder(bounds: Bounds<Pixels>, color: Hsla, window: &mut Window) {
    let y = bounds.origin.y + bounds.size.height / 2.0;
    let mut builder = PathBuilder::stroke(px(1.4)).dash_array(&[px(3.0), px(4.0)]);
    builder.move_to(point(bounds.origin.x + px(4.0), y));
    builder.line_to(point(bounds.origin.x + bounds.size.width - px(14.0), y));
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

/// Fills the area under the sparkline's curve.
fn paint_sparkline_area(
    points: &[Point<Pixels>],
    bounds: Bounds<Pixels>,
    color: Hsla,
    window: &mut Window,
) {
    let (Some(first), Some(last)) = (points.first().copied(), points.last().copied()) else {
        return;
    };
    let bottom = bounds.origin.y + bounds.size.height - px(CHART_PADDING / 2.0);
    let mut fill = PathBuilder::fill();
    fill.move_to(first);
    for pair in points.windows(2) {
        fill.curve_to(pair[1], midpoint_x(pair[0], pair[1]));
    }
    fill.line_to(point(last.x, bottom));
    fill.line_to(point(first.x, bottom));
    if let Ok(path) = fill.build() {
        window.paint_path(path, color);
    }
}

/// Strokes a smooth curve through `points`.
fn paint_series(
    points: &[Point<Pixels>],
    width: Pixels,
    dash_array: Option<&[Pixels]>,
    color: Hsla,
    window: &mut Window,
) {
    let Some(first) = points.first().copied() else {
        return;
    };
    let mut builder = PathBuilder::stroke(width);
    if let Some(dash_array) = dash_array {
        builder = builder.dash_array(dash_array);
    }
    builder.move_to(first);
    for pair in points.windows(2) {
        builder.curve_to(pair[1], midpoint_x(pair[0], pair[1]));
    }
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

/// Strokes a smooth curve through `points`.
fn paint_curve(points: &[Point<Pixels>], width: Pixels, color: Hsla, window: &mut Window) {
    paint_series(points, width, None, color, window);
}

/// The newest sample's dot on the sparkline.
fn paint_dot(center: Point<Pixels>, color: Hsla, window: &mut Window) {
    let radius = px(1.8);
    let bounds = Bounds::new(
        point(center.x - radius, center.y - radius),
        size(radius * 2.0, radius * 2.0),
    );
    paint_rounded(bounds, radius, color, window);
}

/// A filled rounded rectangle.
fn paint_rounded(bounds: Bounds<Pixels>, radius: Pixels, color: Hsla, window: &mut Window) {
    window.paint_quad(quad(
        bounds,
        radius,
        color,
        px(0.0),
        Hsla { a: 0.0, ..color },
        BorderStyle::default(),
    ));
}

/// The point both control points of a curve share between two neighbours.
fn midpoint_x(first: Point<Pixels>, second: Point<Pixels>) -> Point<Pixels> {
    point((first.x + second.x) / 2.0, first.y)
}
