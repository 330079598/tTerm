//! The immutable frame the element paints, and the paint entry point.

use std::sync::Arc;

use gpui_kit::{Bounds, ContentMask, Pixels, Point, Window};
use tterm_terminal::grid::GridSize;
use tterm_terminal::palette::{Rgba, TerminalPalette};
use tterm_terminal::snapshot::Snapshot;

use super::font::CellGeometry;
use super::highlight::VisibleHighlights;
use super::link::VisibleLink;
use super::overview::OverviewLayout;
use super::paint::{CursorPaint, PaintContext};
use super::predictive_echo::VisiblePrediction;
use super::row::RowLayout;
use super::scrollbar::{SCROLLBAR_THUMB, SCROLLBAR_TRACK, ScrollbarGeometry};
use super::search::VisibleSearch;
use super::style::hsla;

/// One snapshot plus its shaped rows.
pub struct FrameData {
    /// The snapshot the rows were built from.
    pub snapshot: Snapshot,
    /// One shaped layout per visible row.
    pub rows: Vec<Arc<RowLayout>>,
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
        content: Bounds<Pixels>,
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
        overview: OverviewLayout,
        /// Search matches clipped to the visible rows.
        search: VisibleSearch,
        /// Keyword highlight spans clipped to the visible rows.
        highlights: Arc<VisibleHighlights>,
        /// The hovered link mapped onto the visible rows, when one is hovered.
        hovered_link: Option<VisibleLink>,
    },
}

impl PreparedFrame {
    /// Paints the frame into `bounds`.
    pub fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window) {
        match self {
            Self::Empty { background } => {
                window.paint_quad(gpui_kit::fill(bounds, hsla(*background)));
            }
            Self::Full {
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
            } => {
                // The padding shows the terminal background, not empty window color.
                window.paint_quad(gpui_kit::fill(bounds, hsla(data.palette.background)));
                let mask = ContentMask { bounds: *content };
                window.with_content_mask(Some(mask), |window| {
                    let mut context = PaintContext {
                        window,
                        origin: *origin,
                        metrics: data.metrics,
                        palette: &data.palette,
                        selection: data.snapshot.selection(),
                        display_offset: data.snapshot.display_offset(),
                        show_cursor: *show_cursor,
                        cursor: *cursor,
                        search: Some(search),
                        highlights: Some(highlights.as_ref()),
                        hovered_link: hovered_link.as_ref(),
                    };
                    for (index, row) in data.rows.iter().enumerate() {
                        context.paint_row(index, row);
                    }
                    if let Some(cursor) = context.cursor
                        && let Some(row) = data.rows.get(cursor.row)
                    {
                        context.paint_cursor(row);
                    }
                    if let Some(prediction) = prediction {
                        context.paint_prediction(prediction);
                    }
                    if let Some(scrollbar) = scrollbar
                        && content.size.width >= gpui_kit::px(10.0)
                    {
                        let track = Bounds {
                            origin: gpui_kit::point(
                                content.right() - gpui_kit::px(10.0),
                                content.origin.y,
                            ),
                            size: gpui_kit::size(gpui_kit::px(10.0), gpui_kit::px(scrollbar.track)),
                        };
                        window.paint_quad(gpui_kit::fill(track, hsla(SCROLLBAR_TRACK)));
                        for mark in &overview.rects {
                            if mark.height <= 0.0 {
                                continue;
                            }
                            let mark_bounds = Bounds {
                                origin: gpui_kit::point(
                                    track.origin.x + gpui_kit::px(mark.x),
                                    track.origin.y + gpui_kit::px(mark.y),
                                ),
                                size: gpui_kit::size(
                                    gpui_kit::px(mark.width),
                                    gpui_kit::px(mark.height),
                                ),
                            };
                            window.paint_quad(gpui_kit::fill(mark_bounds, hsla(mark.color)));
                        }
                        let thumb = Bounds {
                            origin: gpui_kit::point(
                                track.origin.x,
                                track.origin.y + gpui_kit::px(scrollbar.top),
                            ),
                            size: gpui_kit::size(gpui_kit::px(10.0), gpui_kit::px(scrollbar.thumb)),
                        };
                        window.paint_quad(gpui_kit::fill(thumb, hsla(SCROLLBAR_THUMB)));
                    }
                });
            }
        }
    }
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
