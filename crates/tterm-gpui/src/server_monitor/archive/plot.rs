//! Group narrow intervals by pixel, draw the full spread behind the mean,
//! and never connect across an empty interval. Cache paths across mouse moves.
use super::{Page, ServerMonitorView, k};
use crate::server_monitor::panel::controls::{panel_card, segment_button, segment_track};
use gpui_kit::prelude::*;
use gpui_kit::{
    Bounds, Context, Div, MouseMoveEvent, Path, PathBuilder, Pixels, canvas, div, point, px,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};
use tterm_core::monitor::compute::format_bytes;
use tterm_ui::tokens::gpui::hsla;

pub(super) fn time(stamp: i64, fmt: &str) -> String {
    chrono::DateTime::from_timestamp(stamp, 0)
        .map(|t| t.with_timezone(&chrono::Local).format(fmt).to_string())
        .unwrap_or_default()
}

#[derive(Default, Clone)]
pub(super) struct Cache(Rc<RefCell<Option<Geometry>>>);

struct Geometry {
    bounds: Bounds<Pixels>,
    metric: usize,
    average: Option<Path>,
    spread: Option<Path>,
}

fn format(metric: usize, v: f64) -> String {
    match metric {
        2..=5 => format_bytes(v, true),
        6 => format!("{v:.1} ms"),
        _ => format!("{v:.1}%"),
    }
}

fn position(page: &Page, stamp: i64) -> f32 {
    ((stamp - page.start) as f64 / (page.end - page.start) as f64).clamp(0., 1.) as f32
}

fn axis_maximum(page: &Page, metric: usize) -> f64 {
    if matches!(metric, 0 | 1 | 7) {
        100.
    } else {
        page.totals[metric].high.max(1.)
    }
}

fn geometry(page: &Page, b: Bounds<Pixels>, metric: usize) -> Geometry {
    let mut spread = PathBuilder::stroke(px(1.4));
    let mut average = PathBuilder::stroke(px(2.));
    let width = f32::from(b.size.width).max(1.);
    let maximum = axis_maximum(page, metric);
    let y = |value: f64| {
        b.origin.y
            + px(2.)
            + (b.size.height - px(4.)) * (1. - (value / maximum).clamp(0., 1.) as f32)
    };
    let mut points = page
        .rows
        .iter()
        .filter(|r| r.metrics[metric].count > 0)
        .peekable();
    while let Some(bucket) = points.next() {
        let x = position(page, bucket.stamp) * width;
        let mut right = position(page, bucket.stamp + bucket.step) * width;
        let stats = bucket.metrics[metric];
        let mut low = stats.low;
        let mut high = stats.high;
        let mut count = stats.count;
        let mut sum = stats.average().unwrap_or_default() * count as f64;
        while let Some(next) =
            points.next_if(|p| (position(page, p.stamp) * width).floor() == x.floor())
        {
            let stat = next.metrics[metric];
            low = low.min(stat.low);
            high = high.max(stat.high);
            sum += stat.average().unwrap_or_default() * stat.count as f64;
            count += stat.count;
            right = position(page, next.stamp + next.step) * width;
        }
        let mid = b.origin.x + px((x + right) * 0.5);
        if low != high {
            spread.move_to(point(mid, y(low)));
            spread.line_to(point(mid, y(high)));
        }
        let mean = y(sum / count as f64);
        average.move_to(point(b.origin.x + px(x.min(width - 1.)), mean));
        average.line_to(point(b.origin.x + px(right.max(x + 1.).min(width)), mean));
    }
    Geometry {
        bounds: b,
        metric,
        average: average.build().ok(),
        spread: spread.build().ok(),
    }
}

impl ServerMonitorView {
    pub(super) fn archive_plot(&self, page: &Arc<Page>, cx: &mut Context<Self>) -> Div {
        let metric = self.archive.metric;
        let mut metrics = segment_track(self.theme).self_start().max_w_full();
        for (i, key) in [
            k::TAB_CPU,
            k::TAB_MEMORY,
            k::DOWNLOAD,
            k::UPLOAD,
            k::READ,
            k::WRITE,
            k::NETWORK_LATENCY,
            k::ARCHIVE_ROOT,
        ]
        .into_iter()
        .enumerate()
        {
            metrics = metrics.child(
                segment_button(
                    ("archive-metric", i),
                    format!("archive-metric-{i}"),
                    self.text(cx, key),
                    metric == i,
                    self.theme,
                )
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.archive.metric = i;
                    v.archive.screen.hovered = None;
                    cx.notify();
                })),
            );
        }
        let colors = self.theme.colors;
        let mut content = panel_card(self.theme)
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(metrics);
        if page.totals[metric].count == 0 {
            return content.child(
                div()
                    .py(px(8.))
                    .text_color(hsla(colors.muted_foreground, 1.))
                    .child(self.text(cx, k::EMPTY_ARCHIVE)),
            );
        }
        let hover = self.archive.screen.hovered.and_then(|i| page.rows.get(i));
        let stat = hover.map_or(page.totals[metric], |b| b.metrics[metric]);
        let when = hover.map_or_else(String::new, |b| {
            format!("{} · {}m    ", time(b.stamp, "%m-%d %H:%M"), b.step / 60)
        });
        let summary = stat.average().map_or_else(
            || format!("{when}—"),
            |avg| {
                format!(
                    "{when}{} {}     {} {}     {} {}",
                    self.text(cx, k::AVERAGE),
                    format(metric, avg),
                    self.text(cx, k::MINIMUM),
                    format(metric, stat.low),
                    self.text(cx, k::PEAK),
                    format(metric, stat.high)
                )
            },
        );
        let maximum = axis_maximum(page, metric);
        let axis = div()
            .w(px(54.0))
            .flex_none()
            .flex()
            .flex_col()
            .justify_between()
            .items_end()
            .pr(px(4.0))
            .text_size(px(10.0))
            .line_height(px(12.0))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .children([maximum, maximum / 2.0, 0.0].map(|v| format(metric, v)));
        content = content
            .child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(summary),
            )
            .child(
                div().flex().gap(px(6.0)).child(axis).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(self.archive_canvas(page, metric, cx)),
                ),
            );
        content.child(
            div()
                .flex()
                .justify_between()
                .pl(px(60.0))
                .text_size(px(11.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(time(page.start, "%Y-%m-%d %H:%M"))
                .child(time(page.end, "%Y-%m-%d %H:%M")),
        )
    }

    fn archive_canvas(
        &self,
        page: &Arc<Page>,
        metric: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let cache = self.archive.screen.geometry.clone();
        let colors = self.theme.colors;
        let extent = Rc::new(Cell::new((0_f32, 1_f32)));
        let area = extent.clone();
        let data = page.clone();
        let hover = self.archive.screen.hovered;
        let chart = canvas(
            move |b, _, _| area.set((b.origin.x.into(), b.size.width.into())),
            move |b, (), window, _| {
                let mut cached = cache.0.borrow_mut();
                if cached
                    .as_ref()
                    .is_none_or(|g| g.bounds != b || g.metric != metric)
                {
                    *cached = Some(geometry(&data, b, metric));
                }
                let mut grid = PathBuilder::stroke(px(1.));
                for line in 0..=4 {
                    let y = b.origin.y + b.size.height * (line as f32 / 4.);
                    grid.move_to(point(b.origin.x, y));
                    grid.line_to(point(b.origin.x + b.size.width, y));
                }
                if let Ok(path) = grid.build() {
                    window.paint_path(path, hsla(colors.border, 0.28));
                }
                if let Some(row) = hover.and_then(|i| data.rows.get(i)) {
                    let x = b.origin.x + b.size.width * position(&data, row.stamp + row.step / 2);
                    let mut crosshair = PathBuilder::stroke(px(1.));
                    crosshair.move_to(point(x, b.origin.y));
                    crosshair.line_to(point(x, b.origin.y + b.size.height));
                    if let Ok(path) = crosshair.build() {
                        window.paint_path(path, hsla(colors.foreground, 0.35));
                    }
                }
                if let Some(g) = cached.as_ref() {
                    if let Some(path) = &g.spread {
                        window.paint_path(path.clone(), hsla(colors.primary, 0.4));
                    }
                    if let Some(path) = &g.average {
                        window.paint_path(path.clone(), hsla(colors.primary, 1.));
                    }
                }
            },
        )
        .size_full();
        let page = page.clone();
        div()
            .id("archive-plot")
            .w_full()
            .h(px(if self.maximized { 210. } else { 78. }))
            .on_mouse_move(cx.listener(move |view, event: &MouseMoveEvent, _, cx| {
                let (left, width) = extent.get();
                let x = ((f32::from(event.position.x) - left) / width.max(1.)).clamp(0., 1.);
                let t = page.start + ((page.end - page.start) as f64 * f64::from(x)) as i64;
                let idx = page
                    .rows
                    .partition_point(|r| r.stamp <= t)
                    .checked_sub(1)
                    .filter(|&i| t < page.rows[i].stamp + page.rows[i].step);
                if view.archive.screen.hovered != idx {
                    view.archive.screen.hovered = idx;
                    cx.notify();
                }
            }))
            .on_hover(cx.listener(|v, over: &bool, _, cx| {
                if !over && v.archive.screen.hovered.take().is_some() {
                    cx.notify();
                }
            }))
            .child(chart)
    }
}
