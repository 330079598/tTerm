//! Preparing a frame: measure, resize, take a snapshot, lay out rows.

use std::sync::Arc;

use gpui_kit::{Bounds, Context, Pixels, Window};
use tterm_terminal::damage::Damage;
use tterm_terminal::grid::GridSize;

use super::TerminalView;
use super::blink::{BLINK_INTERVAL, BlinkState};
use super::font::{FontSet, grid_for, measure_cell};
use super::frame::{FrameData, PreparedFrame, cursor_for};
use super::highlight::VisibleHighlights;
use super::layout;
use super::overview::{OverviewCache, OverviewLayout};
use super::paint::CursorPaint;
use super::predictive_echo::VisiblePrediction;
use super::row::row_hash;
use super::row::runs::FrameShaper;
use super::scrollbar::ScrollbarGeometry;
use super::search::VisibleSearch;
use super::smooth::SmoothFrameRequest;
use super::smooth_cursor::SmoothCursorFrameRequest;

struct FrameVisuals {
    search: VisibleSearch,
    highlights: Arc<VisibleHighlights>,
    cursor: Option<CursorPaint>,
    prediction: Option<Box<VisiblePrediction>>,
    show_cursor: bool,
}

impl TerminalView {
    /// Prepares one frame from the current model snapshot.
    ///
    /// The cell grid is measured only when the font or scale factor changes.
    /// A resize is sent to the model when the measured grid or cell size
    /// changes. The snapshot is then taken once, and every visible row either
    /// hits the content cache, is reused because Alacritty did not damage it,
    /// or is planned and shaped.
    pub(crate) fn prepare(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> PreparedFrame {
        self.stats.frames = self.stats.frames.saturating_add(1);
        let previous_bounds = self.last_bounds;
        self.last_bounds = Some(bounds);
        if !self.visible {
            self.smooth.cancel();
            self.smooth_cursor.cancel();
            return PreparedFrame::Empty {
                background: self.palette.background,
            };
        }
        // Preparing a visible frame consumes pending output.
        let output_pending = std::mem::take(&mut self.output_pending);
        let now = cx.background_executor().now();
        let bounds_changed = previous_bounds.is_some_and(|previous| previous.size != bounds.size);
        // The grid starts below the pinned-header band, while the scrollbar
        // track and the background keep the element's full height.
        let content = self.content_bounds_for(bounds);
        let scrollbar_bounds = layout::content_bounds(bounds, self.padding);

        let scale_factor = window.scale_factor();
        let text_system = window.text_system().clone();
        // Reflow holds the parser lock. Even reading the scrollback setting
        // here would stall painting until the worker releases it.
        let preview = self.reflow.preview().cloned();
        let (metrics, grid) = match &preview {
            Some(frame) => (frame.metrics, frame.grid()),
            None => self.measure_grid(content, &text_system, scale_factor, cx),
        };

        let focused = self.focus_handle.is_focused(window);
        let window_active = window.is_window_active();
        let previous_frame = self.last_frame.clone();
        let style_epoch = self.style_epoch;
        let scroll_animating = self.smooth.is_animating();
        let cursor_animating = self.smooth_cursor.is_animating();
        let continuation = !output_pending
            && (scroll_animating || cursor_animating)
            && previous_frame.as_ref().is_some_and(|frame| {
                frame.grid() == grid
                    && frame.style_epoch == style_epoch
                    && frame.metrics == metrics
                    && if scroll_animating {
                        !self.smooth_blocked(frame, cx, bounds_changed)
                    } else {
                        !bounds_changed && !cx.reduce_motion()
                    }
            });
        // A blink-only frame repaints the previous frame as it is, as long as
        // the grid and style epoch still match and no output is waiting.
        let blink_frame = if !continuation && self.blink_only && !output_pending {
            previous_frame
                .clone()
                .filter(|frame| frame.grid() == grid && frame.style_epoch == style_epoch)
        } else {
            None
        };
        self.blink_only = false;

        let reused = if preview.is_some() {
            preview.as_ref()
        } else if continuation {
            previous_frame.as_ref()
        } else {
            blink_frame.as_ref()
        };
        let data = match reused {
            Some(frame) => {
                if blink_frame.is_some() && preview.is_none() {
                    self.stats.blink_reuses = self.stats.blink_reuses.saturating_add(1);
                }
                Arc::clone(frame)
            }
            None => self.build_frame(grid, metrics, &text_system),
        };
        let smooth_paint = if continuation {
            if scroll_animating {
                self.smooth_continue(&data, now, scale_factor, window)
            } else {
                None
            }
        } else {
            self.smooth_after_data(
                SmoothFrameRequest {
                    previous: previous_frame.as_deref(),
                    data: &data,
                    output_pending,
                    bounds_changed,
                    now,
                    scale_factor,
                    window,
                },
                cx,
            )
        };
        let scroll_shift = if continuation {
            None
        } else {
            self.smooth.last_shift()
        };
        let FrameVisuals {
            search,
            highlights,
            cursor,
            prediction,
            show_cursor,
        } = self.prepare_visuals(&data, focused, window_active, &text_system, cx);

        let origin = layout::grid_origin(content, scale_factor);
        self.input_origin = Some(origin);
        self.composition.refresh(
            &data.snapshot,
            previous_frame.as_ref().map(|frame| &frame.snapshot),
            now,
        );
        self.prepare_ime(&data, content, origin, window, cx);
        let smooth_cursor_paint = self.smooth_cursor_frame(
            SmoothCursorFrameRequest {
                data: &data,
                cursor,
                prediction_cursor: prediction
                    .as_deref()
                    .and_then(|prediction| prediction.cursor),
                grid,
                bounds_changed,
                scroll_shift,
                focused,
                now,
                scale_factor,
            },
            window,
            cx,
        );
        let show_cursor = show_cursor || smooth_cursor_paint.is_some();
        let (scrollbar, overview) = self.prepare_chrome(&data, scrollbar_bounds);
        let hovered_link = self.visible_link().filter(|link| !link.is_empty());
        PreparedFrame::Full {
            data,
            content,
            scrollbar_bounds,
            origin,
            cursor,
            prediction,
            show_cursor,
            scrollbar,
            overview,
            search,
            highlights,
            hovered_link,
            smooth: smooth_paint.map(Box::new),
            smooth_cursor: smooth_cursor_paint.map(Box::new),
        }
    }

    /// Measures the cell grid and applies a model/grid resize when needed.
    fn measure_grid(
        &mut self,
        content: Bounds<Pixels>,
        text_system: &std::rc::Rc<gpui_kit::WindowTextSystem>,
        scale_factor: f32,
        cx: &mut Context<Self>,
    ) -> (super::font::CellGeometry, GridSize) {
        let mut metrics_changed = false;
        let metrics = match self.geometry {
            Some(geometry) if (self.geometry_scale - scale_factor).abs() <= 1e-4 => geometry,
            previous => {
                self.fonts = FontSet::resolve(&self.font, text_system);
                let geometry = measure_cell(text_system, &self.fonts, &self.font, scale_factor);
                self.stats.font_measurements = self.stats.font_measurements.saturating_add(1);
                if previous != Some(geometry) {
                    metrics_changed = true;
                    self.style_epoch = self.style_epoch.wrapping_add(1);
                    self.cache.clear();
                    self.last_frame = None;
                }
                self.geometry = Some(geometry);
                self.geometry_scale = scale_factor;
                geometry
            }
        };
        let grid = grid_for(
            content.size.width,
            content.size.height,
            &metrics,
            self.terminal.scrollback() > 0,
        );
        let cell_size = metrics.model_cell_size();
        if let Some(current) = self.defer_reflow(grid, cx) {
            return (metrics, current);
        }
        if metrics_changed || self.last_grid != Some(grid) {
            if self.last_grid.is_some_and(|previous| previous != grid) {
                // A grid resize renumbers the columns and lines the guesses
                // were placed on, so drop any stale prediction on the same
                // frame instead of letting it draw at the old coordinates.
                self.predictive_echo = None;
            }
            self.terminal.resize(grid, cell_size);
            if let Some(resize) = &self.resize {
                resize(grid, cell_size);
            }
            self.last_grid = Some(grid);
            self.stats.resizes = self.stats.resizes.saturating_add(1);
            self.last_frame = None;
        }
        (metrics, grid)
    }

    fn prepare_chrome(
        &mut self,
        data: &FrameData,
        scrollbar_bounds: Bounds<Pixels>,
    ) -> (Option<ScrollbarGeometry>, Arc<OverviewLayout>) {
        let scrollbar = (data.snapshot.history_size() > 0).then(|| {
            ScrollbarGeometry::new(
                scrollbar_bounds.size.height.as_f32(),
                data.snapshot.grid().screen_lines,
                data.snapshot.history_size(),
                data.snapshot.display_offset(),
            )
        });
        let overview = match scrollbar.as_ref() {
            Some(geometry) => {
                if let Some(cache) = self.overview_cache.as_ref()
                    && cache.matches(geometry, &data.snapshot, &self.search_marks)
                {
                    cache.layout()
                } else {
                    let cache = OverviewCache::build(geometry, &data.snapshot, &self.search_marks);
                    let layout = cache.layout();
                    self.overview_cache = Some(cache);
                    layout
                }
            }
            None => {
                self.overview_cache = None;
                Arc::new(OverviewLayout::default())
            }
        };
        self.stats.overview_marks = u64::try_from(overview.rects.len()).unwrap_or(u64::MAX);
        (scrollbar, overview)
    }

    fn prepare_visuals(
        &mut self,
        data: &FrameData,
        focused: bool,
        window_active: bool,
        text_system: &std::rc::Rc<gpui_kit::WindowTextSystem>,
        cx: &mut Context<Self>,
    ) -> FrameVisuals {
        if self.search_overlay.is_stale_for(&data.snapshot) {
            self.search_became_stale(cx);
        }
        let search = self.search_overlay.visible(&data.snapshot);
        self.stats.search_spans = u64::try_from(search.span_count()).unwrap_or(u64::MAX);
        self.stats.search_active_spans =
            u64::try_from(search.active_span_count()).unwrap_or(u64::MAX);
        self.stats.search_matches_visited = u64::try_from(search.visited()).unwrap_or(u64::MAX);
        let highlights = self
            .keyword_highlight
            .visible_rows(&data.snapshot, &data.row_keys);
        let text_input_enabled = self.text_input_enabled();
        // A disconnected pane whose text input is disabled should not draw a
        // cursor or a predicted echo while it waits for a reconnect key press.
        let cursor = if self.composition.active() || !text_input_enabled {
            None
        } else {
            cursor_for(&data.snapshot, focused)
        };
        let prediction = if text_input_enabled {
            self.prepare_prediction(data, focused, text_system)
                .map(Box::new)
        } else {
            None
        };
        // The prediction paints the cursor the echo leaves behind, so the
        // model's cursor would sit in the wrong column next to it.
        let cursor = if prediction.is_some() { None } else { cursor };
        let cursor_drawn = cursor.is_some() || prediction.is_some();
        let should_blink = self.visible
            && BlinkState::should_run(
                true,
                focused,
                window_active,
                cursor_drawn,
                data.snapshot.cursor().blinking,
            );
        self.update_blink(should_blink, cx);
        // Read the phase after the timer state is settled, so the frame that
        // loses focus shows the cursor instead of inheriting a hidden phase.
        let show_cursor = if data.snapshot.cursor().blinking && self.blink.running {
            self.blink.on
        } else {
            true
        };
        FrameVisuals {
            search,
            highlights,
            cursor,
            prediction,
            show_cursor,
        }
    }

    fn build_frame(
        &mut self,
        grid: GridSize,
        metrics: super::font::CellGeometry,
        text_system: &std::rc::Rc<gpui_kit::WindowTextSystem>,
    ) -> Arc<FrameData> {
        let snapshot = self.terminal.snapshot();
        self.stats.snapshots = self.stats.snapshots.saturating_add(1);
        let style_epoch = self.style_epoch;
        // Alacritty's damage covers the cells only, not a palette or font
        // change, so rows built under another style epoch are never reused.
        let previous = self.last_frame.clone().filter(|frame| {
            frame.grid() == grid
                && frame.style_epoch == style_epoch
                && frame.scrollback_generation() == snapshot.scrollback_generation()
        });
        let damaged = damaged_rows(snapshot.damage(), snapshot.line_count());
        let mut rows = Vec::with_capacity(snapshot.line_count());
        let mut row_keys = Vec::with_capacity(snapshot.line_count());
        let palette = &self.palette;
        let mut shaper = FrameShaper::new(text_system, &self.fonts, metrics.font_size);
        let cache = &mut self.cache;
        let cache_frame = self.cache_frame;
        let device_metrics = metrics.device_metrics();

        for (index, row) in snapshot.rows().iter().enumerate() {
            if !damaged[index]
                && let Some(frame) = &previous
                && let Some(previous_row) = frame.rows.get(index)
            {
                row_keys.push(frame.row_keys[index]);
                rows.push(Arc::clone(previous_row));
                cache.record_damage_reuse();
                self.stats.damage_reuses = self.stats.damage_reuses.saturating_add(1);
                continue;
            }
            let key = row_hash(row.cells(), style_epoch);
            row_keys.push(key);
            let (layout, hit) = cache.get_or_insert_with(key, cache_frame, || {
                shaper.shape(row.cells(), palette, device_metrics)
            });
            if hit {
                self.stats.cache_hits = self.stats.cache_hits.saturating_add(1);
            } else {
                self.stats.cache_misses = self.stats.cache_misses.saturating_add(1);
                self.stats.rows_laid_out = self.stats.rows_laid_out.saturating_add(1);
            }
            rows.push(layout);
        }
        self.cache_frame = self.cache_frame.wrapping_add(1);
        // `grid` is the size the model was just resized to; keep the warning
        // away when a future model revision reports it differently.
        debug_assert_eq!(snapshot.grid(), grid);

        let frame = Arc::new(FrameData {
            snapshot,
            rows,
            row_keys,
            metrics,
            palette: self.palette.clone(),
            style_epoch,
        });
        self.last_frame = Some(Arc::clone(&frame));
        frame
    }

    pub(crate) fn update_blink(&mut self, should_run: bool, cx: &mut Context<Self>) {
        if !should_run {
            if self.blink.set_running(false) {
                self.blink_task.take();
            }
            return;
        }
        self.blink.set_running(true);
        if self.blink_task.is_some() {
            return;
        }
        let task = cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor().timer(BLINK_INTERVAL).await;
                let keep_going = weak
                    .update(cx, |view, cx| {
                        if view.blink_task.is_none() {
                            return false;
                        }
                        view.blink.toggle();
                        view.stats.blink_toggles = view.stats.blink_toggles.saturating_add(1);
                        view.blink_only = true;
                        view.request_redraw(cx);
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        });
        self.blink_task = Some(task);
    }
}

fn damaged_rows(damage: &Damage, line_count: usize) -> Vec<bool> {
    let mut damaged = vec![false; line_count];
    match damage {
        Damage::Full => damaged.fill(true),
        Damage::Rows(rows) => {
            for row in rows {
                if let Some(entry) = damaged.get_mut(row.line) {
                    *entry = true;
                }
            }
        }
    }
    damaged
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_damage_marks_every_row() {
        assert_eq!(damaged_rows(&Damage::Full, 3), [true, true, true]);
    }

    #[test]
    fn partial_damage_marks_only_the_named_rows() {
        let damage = Damage::Rows(vec![
            tterm_terminal::damage::DamagedLine {
                line: 0,
                left: 0,
                right: 1,
            },
            tterm_terminal::damage::DamagedLine {
                line: 2,
                left: 4,
                right: 8,
            },
        ]);
        assert_eq!(damaged_rows(&damage, 3), [true, false, true]);
    }

    #[test]
    fn an_out_of_range_damage_row_is_ignored() {
        let damage = Damage::Rows(vec![tterm_terminal::damage::DamagedLine {
            line: 99,
            left: 0,
            right: 1,
        }]);
        assert_eq!(damaged_rows(&damage, 2), [false, false]);
    }
}
