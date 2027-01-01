//! The immutable frame the element paints, and the paint entry point.

use std::sync::Arc;

use gpui_kit::{Bounds, ContentMask, Pixels, Point, Window};
use tterm_terminal::grid::GridSize;
use tterm_terminal::palette::{Rgba, TerminalPalette};
use tterm_terminal::snapshot::Snapshot;

use super::background::{BackgroundClip, is_translucent, padding_bounds};
use super::font::CellGeometry;
use super::highlight::VisibleHighlights;
use super::link::VisibleLink;
use super::overview::OverviewLayout;
use super::paint::{CursorPaint, PaintContext};
use super::predictive_echo::VisiblePrediction;
use super::row::RowLayout;
use super::scrollbar::{SCROLLBAR_THUMB, SCROLLBAR_TRACK, SCROLLBAR_WIDTH, ScrollbarGeometry};
use super::search::VisibleSearch;
use super::smooth::SmoothPaint;
use super::smooth_cursor::SmoothCursorPaint;
use super::style::hsla;

/// One snapshot plus its shaped rows.
pub struct FrameData {
    /// The snapshot the rows were built from.
    pub snapshot: Snapshot,
    /// One shaped layout per visible row.
    pub rows: Vec<Arc<RowLayout>>,
    /// Row cache keys in snapshot order, also used to look up wrapped highlights.
    pub(super) row_keys: Vec<u64>,
    /// The cell measurements used for this frame.
    pub metrics: CellGeometry,
    /// The palette used for this frame.
    pub palette: TerminalPalette,
    /// The view's style epoch when the rows were built. Rows carry resolved
    /// colors and shaped glyphs, so a later frame may reuse them only while
    /// the palette, font and metrics are unchanged.
    pub style_epoch: u64,
}

impl FrameData {
    /// The grid size of the snapshot.
    pub fn grid(&self) -> GridSize {
        self.snapshot.grid()
    }

    /// Whether this frame belongs to the same scrollback generation.
    pub fn scrollback_generation(&self) -> u64 {
        self.snapshot.scrollback_generation()
    }
}

/// What an element's prepaint found to paint.
pub enum PreparedFrame {
    /// The view is hidden; only the terminal background is painted.
    Empty {
        /// The palette's background.
        background: Rgba,
    },
    /// A full frame.
    Full {
        /// The snapshot and shaped rows.
        data: Arc<FrameData>,
        /// The element rectangle inside the pane padding.
        ///
        /// It starts below the top inset a pinned header reserves, so rows and
        /// cell hit tests never use that band.
        content: Bounds<Pixels>,
        /// The full-height scrollbar track rectangle.
        ///
        /// It ignores the top inset a pinned header reserves, so the track and
        /// the overview marks run from the element's top edge to its bottom.
        scrollbar_bounds: Bounds<Pixels>,
        /// The top-left corner of the grid.
        origin: Point<Pixels>,
        /// The cursor, after focus and blink, when one is drawn.
        cursor: Option<CursorPaint>,
        /// The predicted echo, when one is drawn over this frame. It is
        /// boxed so it does not enlarge every prepared frame.
        prediction: Option<Box<VisiblePrediction>>,
        /// Whether the cursor is in its visible blink phase.
        show_cursor: bool,
        /// The scrollbar geometry for the current snapshot.
        scrollbar: Option<ScrollbarGeometry>,
        /// Command and search marks inside the scrollbar track.
        overview: Arc<OverviewLayout>,
        /// Search matches clipped to the visible rows.
        search: VisibleSearch,
        /// Keyword highlight spans clipped to the visible rows.
        highlights: Arc<VisibleHighlights>,
        /// The hovered link mapped onto the visible rows, when one is hovered.
        hovered_link: Option<VisibleLink>,
        /// The downward offset and retained top rows of a smooth output scroll.
        /// It is boxed so it does not enlarge every prepared frame.
        smooth: Option<Box<SmoothPaint>>,
        /// The interpolated cursor and trail while a cursor animation is live.
        /// It is boxed so it does not enlarge every prepared frame.
        smooth_cursor: Option<Box<SmoothCursorPaint>>,
    },
}

impl PreparedFrame {
    /// Paints the frame into `bounds`.
    pub(super) fn paint(&self, bounds: Bounds<Pixels>, clip: BackgroundClip, window: &mut Window) {
        match self {
            Self::Empty { background } => {
                clip.paint(window, bounds, hsla(*background));
            }
            Self::Full {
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
                smooth,
                smooth_cursor,
            } => {
                let smooth_cursor_paint = smooth_cursor.as_deref();
                let grid = data.grid();
                let rows_bounds = Bounds {
                    origin: *origin,
                    size: gpui_kit::size(
                        gpui_kit::px(grid.columns as f32 * data.metrics.cell_width),
                        gpui_kit::px(grid.screen_lines as f32 * data.metrics.cell_height),
                    ),
                };
                if is_translucent(data.palette.background) {
                    // Each row paints its own background once, so the padding
                    // must only cover the area outside the grid rows.
                    for padding in padding_bounds(bounds, rows_bounds) {
                        clip.paint(window, padding, hsla(data.palette.background));
                    }
                } else {
                    // The padding shows the terminal background, not empty window color.
                    clip.paint(window, bounds, hsla(data.palette.background));
                }
                let row_mask = ContentMask {
                    bounds: if smooth.is_some() {
                        rows_bounds
                    } else {
                        *content
                    },
                };
                window.with_content_mask(Some(row_mask), |window| {
                    let mut context = PaintContext {
                        window,
                        background_clip: clip,
                        origin: *origin,
                        metrics: data.metrics,
                        palette: &data.palette,
                        selection: if smooth.is_some() {
                            None
                        } else {
                            data.snapshot.selection()
                        },
                        display_offset: data.snapshot.display_offset(),
                        show_cursor: *show_cursor,
                        cursor: *cursor,
                        search: if smooth.is_none() && !search.is_empty() {
                            Some(search)
                        } else {
                            None
                        },
                        highlights: if smooth.is_some() || highlights.is_empty() {
                            None
                        } else {
                            Some(highlights.as_ref())
                        },
                        hovered_link: if smooth.is_some() {
                            None
                        } else {
                            hovered_link.as_ref()
                        },
                        smooth_cursor: smooth_cursor_paint,
                    };
                    if let Some(smooth) = smooth {
                        let rows = smooth.top_rows.len();
                        context.cursor = None;
                        for (index, row) in smooth.top_rows.iter().enumerate() {
                            let y = origin.y + smooth.offset
                                - gpui_kit::px((rows - index) as f32 * data.metrics.cell_height);
                            context.origin = gpui_kit::point(origin.x, y);
                            context.paint_row(0, row);
                        }
                        context.origin = gpui_kit::point(origin.x, origin.y + smooth.offset);
                        context.cursor = *cursor;
                    }
                    for (index, row) in data.rows.iter().enumerate() {
                        context.paint_row(index, row);
                    }
                    if let Some(cursor) = context.cursor {
                        if let Some(animated) = smooth_cursor_paint {
                            context.paint_smooth_cursor(&cursor, animated, &data.rows);
                        } else if let Some(row) = data.rows.get(cursor.row) {
                            context.paint_cursor(row);
                        }
                    }
                    if smooth.is_none()
                        && let Some(prediction) = prediction
                    {
                        context.paint_prediction(prediction);
                    }
                });
                if let Some(scrollbar) = scrollbar
                    && scrollbar_bounds.size.width >= gpui_kit::px(SCROLLBAR_WIDTH)
                {
                    paint_scrollbar(scrollbar, *scrollbar_bounds, overview, clip, window);
                }
            }
        }
    }
}

/// Paints the scrollbar track, overview marks and thumb inside `scrollbar_bounds`.
fn paint_scrollbar(
    scrollbar: &ScrollbarGeometry,
    scrollbar_bounds: Bounds<Pixels>,
    overview: &OverviewLayout,
    clip: BackgroundClip,
    window: &mut Window,
) {
    let mask = ContentMask {
        bounds: scrollbar_bounds,
    };
    window.with_content_mask(Some(mask), |window| {
        let track = Bounds {
            origin: gpui_kit::point(
                scrollbar_bounds.right() - gpui_kit::px(SCROLLBAR_WIDTH),
                scrollbar_bounds.origin.y,
            ),
            size: gpui_kit::size(gpui_kit::px(SCROLLBAR_WIDTH), gpui_kit::px(scrollbar.track)),
        };
        clip.paint(window, track, hsla(SCROLLBAR_TRACK));
        for mark in &overview.rects {
            if mark.height <= 0.0 {
                continue;
            }
            let mark_bounds = Bounds {
                origin: gpui_kit::point(
                    track.origin.x + gpui_kit::px(mark.x),
                    track.origin.y + gpui_kit::px(mark.y),
                ),
                size: gpui_kit::size(gpui_kit::px(mark.width), gpui_kit::px(mark.height)),
            };
            clip.paint(window, mark_bounds, hsla(mark.color));
        }
        let thumb = Bounds {
            origin: gpui_kit::point(track.origin.x, track.origin.y + gpui_kit::px(scrollbar.top)),
            size: gpui_kit::size(gpui_kit::px(SCROLLBAR_WIDTH), gpui_kit::px(scrollbar.thumb)),
        };
        clip.paint(window, thumb, hsla(SCROLLBAR_THUMB));
    });
}

/// Builds the cursor from a snapshot, when it falls inside the viewport.
pub fn cursor_for(snapshot: &Snapshot, focused: bool) -> Option<CursorPaint> {
    let cursor = snapshot.cursor();
    if !cursor.is_visible() {
        return None;
    }
    let row = snapshot.screen_row(cursor.point.line)?;
    let grid = snapshot.grid();
    if cursor.point.column >= grid.columns {
        return None;
    }
    let width_cells = snapshot
        .row(row)
        .and_then(|row| row.cell(cursor.point.column))
        .map(|cell| if cell.attributes.wide { 2 } else { 1 })
        .unwrap_or(1)
        .min(grid.columns.saturating_sub(cursor.point.column).max(1));
    Some(CursorPaint {
        row,
        column: cursor.point.column,
        width_cells,
        shape: cursor.shape,
        focused,
    })
}
