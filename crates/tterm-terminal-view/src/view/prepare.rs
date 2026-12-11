//! Preparing a frame: measure, resize, take a snapshot, lay out rows.

use std::sync::Arc;

use gpui_kit::{Bounds, Context, Pixels, Window};
use tterm_terminal::damage::Damage;
use tterm_terminal::grid::GridSize;
use tterm_terminal::mode::Modes;

use super::TerminalView;
use super::blink::{BLINK_INTERVAL, BlinkState};
use super::font::{FontSet, grid_for, measure_cell};
use super::frame::{FrameData, PreparedFrame, cursor_for};
use super::layout;
use super::overview::{self, OverviewLayout};
use super::row::{plan_row, row_hash, shape_row};
use super::scrollbar::ScrollbarGeometry;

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
        self.last_bounds = Some(bounds);
        if !self.visible {
            return PreparedFrame::Empty {
                background: self.palette.background,
            };
        }
        let content = layout::content_bounds(bounds, self.padding);

        let scale_factor = window.scale_factor();
        let text_system = window.text_system().clone();
        let mut metrics_changed = false;
        let metrics = match self.geometry {
            Some(geometry) if (self.geometry_scale - scale_factor).abs() <= 1e-4 => geometry,
            previous => {
                self.fonts = FontSet::resolve(&self.font, &text_system);
                let geometry = measure_cell(&text_system, &self.fonts, &self.font, scale_factor);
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
        if metrics_changed || self.last_grid != Some(grid) {
            self.terminal.resize(grid, cell_size);
            if let Some(resize) = &self.resize {
                resize(grid, cell_size);
            }
            self.last_grid = Some(grid);
            self.stats.resizes = self.stats.resizes.saturating_add(1);
            self.last_frame = None;
        }

        let focused = self.focus_handle.is_focused(window);
        let window_active = window.is_window_active();
        // A blink-only frame repaints the previous frame as it is, as long as
        // the grid and style epoch still match.
        let blink_frame = if self.blink_only {
            let style_epoch = self.style_epoch;
            self.last_frame
                .clone()
                .filter(|frame| frame.grid() == grid && frame.style_epoch == style_epoch)
        } else {
            None
        };
        self.blink_only = false;

        let data = match blink_frame {
            Some(frame) => {
                self.stats.blink_reuses = self.stats.blink_reuses.saturating_add(1);
                frame
            }
            None => self.build_frame(grid, metrics, &text_system),
        };

        if self.search_overlay.is_stale_for(&data.snapshot) {
            self.search_became_stale(cx);
        }
        let search = self.search_overlay.visible(&data.snapshot);
        self.stats.search_spans = u64::try_from(search.span_count()).unwrap_or(u64::MAX);
        self.stats.search_active_spans =
            u64::try_from(search.active_span_count()).unwrap_or(u64::MAX);
        self.stats.search_matches_visited = u64::try_from(search.visited()).unwrap_or(u64::MAX);
        let highlights = self.keyword_highlight.visible(&data.snapshot);

        let cursor = if self.composition.active() {
            None
        } else {
            cursor_for(&data.snapshot, focused)
        };
        // The prediction paints the cursor the echo leaves behind, so the
        // model's cursor would sit in the wrong column next to it.
        let prediction = self
            .prepare_prediction(&data, focused, &text_system)
            .map(Box::new);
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

        let origin = layout::grid_origin(
            content,
            data.snapshot.grid(),
            &data.metrics,
            bottom_anchored(&data.snapshot),
            data.metrics.scale_factor,
        );
        self.input_origin = Some(origin);
        self.composition
            .refresh(&data.snapshot, cx.background_executor().now());
        self.prepare_ime(&data, content, origin, window, cx);
        let scrollbar = (data.snapshot.history_size() > 0).then(|| {
            ScrollbarGeometry::new(
                content.size.height.as_f32(),
                data.snapshot.grid().screen_lines,
                data.snapshot.history_size(),
                data.snapshot.display_offset(),
            )
        });
        let overview = scrollbar
            .as_ref()
            .map_or_else(OverviewLayout::default, |geometry| {
                overview::layout_for_snapshot(geometry, &data.snapshot, &self.search_marks)
            });
        self.stats.overview_marks = u64::try_from(overview.rects.len()).unwrap_or(u64::MAX);
        let hovered_link = self.visible_link().filter(|link| !link.is_empty());
        PreparedFrame::Full {
            data,
            content,
            origin,
            cursor,
            prediction,
            show_cursor,
            scrollbar,
            overview,
            search,
            highlights,
            hovered_link,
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
            frame.style_epoch == style_epoch
                && frame.scrollback_generation() == snapshot.scrollback_generation()
        });
        let damaged = damaged_rows(snapshot.damage(), snapshot.line_count());
        let mut rows = Vec::with_capacity(snapshot.line_count());
        let palette = &self.palette;
        let fonts = &self.fonts;
        let cache = &mut self.cache;
        let cache_frame = self.cache_frame;
        let device_metrics = metrics.device_metrics();
        let font_size = metrics.font_size;

        for (index, row) in snapshot.rows().iter().enumerate() {
            if !damaged[index]
                && let Some(previous_row) =
                    previous.as_ref().and_then(|frame| frame.rows.get(index))
            {
                rows.push(Arc::clone(previous_row));
                cache.record_damage_reuse();
                self.stats.damage_reuses = self.stats.damage_reuses.saturating_add(1);
                continue;
            }
            let key = row_hash(row.cells(), style_epoch);
            let (layout, hit) = cache.get_or_insert_with(key, cache_frame, || {
                let plan = plan_row(row.cells(), palette, device_metrics);
                shape_row(plan, text_system, fonts, font_size)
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

/// Whether the viewport should sit at the bottom of the element.
///
/// An ordinary shell keeps its prompt on the bottom edge once it has written
/// to the last row, so the partial row's leftover pixels stay above the grid.
/// A full-screen program owns every row and draws from the top, as xterm.js
/// does; anchoring the alternate screen at the bottom would instead push the
/// leftover above its first row and leave the gap the Tauri build lacks.
pub(crate) fn bottom_anchored(snapshot: &tterm_terminal::snapshot::Snapshot) -> bool {
    !snapshot.modes().contains(Modes::ALT_SCREEN) && snapshot.bottom_line_occupied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{point, px, size};
    use tterm_terminal::grid::{CellSize, GridSize};
    use tterm_terminal::terminal::{Config, Terminal};

    fn model() -> Terminal {
        Terminal::new(
            Config::default(),
            GridSize::new(20, 5),
            CellSize::new(8, 16),
        )
    }

    #[test]
    fn an_alt_screen_is_top_aligned_even_when_its_bottom_line_is_occupied() {
        let model = model();
        model.write(b"\x1b[?1049h\x1b[5;1Hstatus");
        let snapshot = model.snapshot();
        assert!(snapshot.modes().contains(Modes::ALT_SCREEN));
        assert!(snapshot.bottom_line_occupied());
        assert!(!bottom_anchored(&snapshot));
    }

    #[test]
    fn an_ordinary_shell_anchors_only_once_its_bottom_line_is_occupied() {
        let model = model();
        model.write(b"prompt");
        assert!(!bottom_anchored(&model.snapshot()));

        model.write(b"\x1b[5;1H$");
        assert!(bottom_anchored(&model.snapshot()));
    }

    #[test]
    fn an_alt_screen_leaves_the_partial_row_below_the_grid() {
        let model = model();
        model.write(b"\x1b[?1049h");
        let snapshot = model.snapshot();
        let content = Bounds {
            origin: point(px(20.0), px(30.0)),
            size: size(px(160.0), px(85.0)),
        };
        let metrics = super::super::font::CellGeometry {
            cell_width: 8.0,
            cell_height: 16.0,
            font_size: 14.0,
            baseline: 12.0,
            scale_factor: 1.0,
        };
        let grid =
            super::super::font::grid_for(content.size.width, content.size.height, &metrics, false);
        assert_eq!(grid.screen_lines, 5, "85 px holds five whole rows");

        let origin =
            super::layout::grid_origin(content, grid, &metrics, bottom_anchored(&snapshot), 1.0);
        assert_eq!(origin.y, content.origin.y);
        let grid_bottom = origin.y + px(grid.screen_lines as f32 * metrics.cell_height);
        assert_eq!((content.bottom() - grid_bottom).as_f32(), 5.0);
    }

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
