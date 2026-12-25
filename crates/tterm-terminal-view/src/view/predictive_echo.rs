//! The predicted echo of typing, painted over the cells the remote has not
//! echoed yet.
//!
//! The prediction comes from [`tterm_terminal::predictive_echo`]. This module maps it
//! onto the visible rows and shapes its characters while the frame is
//! prepared, so the paint phase stays rectangles and glyphs with no shaping
//! and no model lock. The mapping mirrors
//! `src/components/TerminalTab/predictiveEchoOverlay.ts`: a prediction row counts
//! from the top of the retained history, so the viewport's first line is
//! subtracted before the prediction can be drawn.
//!
//! Every covered cell is filled with an opaque background first. The DOM
//! overlay takes the alpha off the theme background for the same reason: over
//! a window blur, a transparent theme would let the cells the prediction
//! replaces show through the predicted ones.

use gpui_kit::{
    Bounds, Context, Pixels, Point, SharedString, TextRun, WindowTextSystem, fill, point, px, size,
};
use tterm_terminal::palette::{Rgba, TerminalPalette};
use tterm_terminal::predictive_echo::PredictionView;
use tterm_terminal::snapshot::{CursorShape, Snapshot};

use super::TerminalView;
use super::font::{CellGeometry, FontSet};
use super::frame::FrameData;
use super::paint::{CursorPaint, PaintContext, cursor_bounds, thickness};
use super::row::PlacedGlyph;
use super::style::{ResolvedStyle, hsla};

impl TerminalView {
    /// Installs the predicted echo to draw, or clears it.
    ///
    /// An unchanged prediction asks for no frame: the predictor runs on every
    /// keystroke and every parsed output, so it has to be free when it has
    /// nothing new to say. [`TerminalView::invalidate`] also drops the blink-only
    /// flag, so the next frame prepares the rows instead of reusing the
    /// previous frame's.
    pub fn set_predictive_echo(&mut self, view: Option<PredictionView>, cx: &mut Context<Self>) {
        if self.predictive_echo == view {
            return;
        }
        self.predictive_echo = view;
        self.invalidate(cx);
    }

    /// The predicted echo currently drawn, or `None` when none is.
    pub fn predictive_echo(&self) -> Option<&PredictionView> {
        self.predictive_echo.as_ref()
    }

    /// Maps the stored prediction onto this frame's visible row and shapes it.
    ///
    /// Building it with the frame is what keeps the paint phase free of
    /// shaping, and the snapshot it reads is the frame's own copy, so the
    /// model is never locked here.
    pub(crate) fn prepare_prediction(
        &self,
        data: &FrameData,
        focused: bool,
        text_system: &WindowTextSystem,
    ) -> Option<VisiblePrediction> {
        VisiblePrediction::prepare(PredictionSource {
            snapshot: &data.snapshot,
            view: self.predictive_echo.as_ref()?,
            fonts: &self.fonts,
            text_system,
            metrics: data.metrics,
            palette: &data.palette,
            composed: self.composition.active(),
            focused,
        })
    }
}

/// The prediction mapped onto the visible rows of one frame.
///
/// The frame holds it, and the paint phase reads it without shaping or
/// locking the model.
pub struct VisiblePrediction {
    /// The visible screen row the prediction is drawn on.
    pub(crate) row: usize,
    /// The covered columns, each filled with the opaque background.
    pub(crate) columns: Vec<usize>,
    /// The columns whose echo is overdue, drawn with an underline.
    pub(crate) stalled: Vec<usize>,
    /// The shaped glyphs of the predicted cells.
    pub(crate) glyphs: Vec<PlacedGlyph>,
    /// The cursor the echo leaves behind, when it is inside the grid.
    pub(crate) cursor: Option<CursorPaint>,
    /// The glyph a filled block shows, in the cursor's accent color.
    pub(crate) cursor_glyph: Vec<PlacedGlyph>,
    /// The cell term's own cursor sits in, when the prediction hides it.
    pub(crate) covered: Option<CoveredCell>,
    /// The theme background, opaque so a translucent theme cannot show the
    /// cells the prediction replaces.
    pub(crate) background: Rgba,
    /// The ink of the predicted characters.
    pub(crate) foreground: Rgba,
}

/// A cell covered by the prediction whose glyph must stay visible.
pub(crate) struct CoveredCell {
    /// The column of the cell.
    pub(crate) column: usize,
    /// The glyphs of the cell, shaped at the cell's own origin.
    pub(crate) glyphs: Vec<PlacedGlyph>,
}

/// Everything one prediction is prepared from.
pub(crate) struct PredictionSource<'a> {
    /// The frame's snapshot.
    pub(crate) snapshot: &'a Snapshot,
    /// The prediction the predictor handed over.
    pub(crate) view: &'a PredictionView,
    /// The frame's font set.
    pub(crate) fonts: &'a FontSet,
    /// The window's text system, used for the shaping pass.
    pub(crate) text_system: &'a WindowTextSystem,
    /// The frame's cell measurements.
    pub(crate) metrics: CellGeometry,
    /// The frame's palette.
    pub(crate) palette: &'a TerminalPalette,
    /// Whether an IME composition anchors the cursor itself.
    pub(crate) composed: bool,
    /// Whether the terminal has focus.
    pub(crate) focused: bool,
}

impl VisiblePrediction {
    /// Maps `source` onto the visible rows and shapes its cells.
    ///
    /// Returns `None` when the predicted row is scrolled out of the viewport,
    /// and while an IME composition owns the cursor: the composition is drawn
    /// where the cursor is, so a prediction would put it in the wrong place.
    pub(crate) fn prepare(source: PredictionSource<'_>) -> Option<Self> {
        let row = visible_row(source.snapshot, source.view.row, source.composed)?;
        let columns = source.snapshot.grid().columns;
        let foreground = source.palette.foreground;
        let shaper = Shaper {
            text_system: source.text_system,
            fonts: source.fonts,
            font_size: source.metrics.font_size,
        };
        let mut covered_columns = Vec::with_capacity(source.view.cells.len());
        let mut stalled = Vec::new();
        let mut glyphs = Vec::new();
        for cell in &source.view.cells {
            if cell.col >= columns {
                continue;
            }
            covered_columns.push(cell.col);
            if cell.stalled {
                stalled.push(cell.col);
            }
            if let Some(character) = predicted_char(&cell.char) {
                glyphs.extend(shaper.cell(character, cell.col, foreground));
            }
        }
        let cursor = (source.view.cursor_col < columns).then(|| CursorPaint {
            row,
            column: source.view.cursor_col,
            width_cells: 1,
            shape: source.snapshot.cursor().shape,
            focused: source.focused,
        });
        let accent = source
            .palette
            .cursor_accent
            .unwrap_or(cover_background(source.palette));
        let cursor_glyph = cursor.map_or_else(Vec::new, |cursor| {
            block_glyph(&source, row, cursor, &shaper, accent)
        });
        let covered = real_cursor_cover(&source, row, &covered_columns, &shaper);
        Some(Self {
            row,
            columns: covered_columns,
            stalled,
            glyphs,
            cursor,
            cursor_glyph,
            covered,
            background: cover_background(source.palette),
            foreground,
        })
    }
}

impl PaintContext<'_> {
    /// Paints the prediction over the finished rows.
    ///
    /// It runs after the rows and the model's cursor, and before the
    /// scrollbar and the IME preedit, which is the layer order the DOM
    /// overlay uses.
    pub(crate) fn paint_prediction(&mut self, prediction: &VisiblePrediction) {
        let origin = self.row_origin(prediction.row);
        let background = hsla(prediction.background);
        for column in &prediction.columns {
            self.window
                .paint_quad(fill(cell_bounds(origin, *column, self.metrics), background));
        }
        if let Some(covered) = &prediction.covered {
            self.window.paint_quad(fill(
                cell_bounds(origin, covered.column, self.metrics),
                background,
            ));
            let cell_origin = cell_origin(origin, covered.column, self.metrics);
            for glyph in &covered.glyphs {
                self.paint_glyph(cell_origin, glyph, glyph.color);
            }
        }
        for glyph in &prediction.glyphs {
            self.paint_glyph(origin, glyph, glyph.color);
        }
        let underline = thickness(self.metrics.cell_height);
        for column in &prediction.stalled {
            let cell = cell_bounds(origin, *column, self.metrics);
            self.window.paint_quad(fill(
                Bounds {
                    origin: point(cell.origin.x, cell.bottom() - px(underline + 1.0)),
                    size: size(px(self.metrics.cell_width), px(underline)),
                },
                hsla(prediction.foreground),
            ));
        }
        if !self.show_cursor {
            return;
        }
        let Some(cursor) = prediction.cursor else {
            return;
        };
        if let Some(smooth) = self.smooth_cursor {
            self.paint_smooth_prediction_cursor(&cursor, smooth, &prediction.cursor_glyph);
            return;
        }
        let bounds = cursor_bounds(self.origin, &cursor, &self.metrics);
        self.paint_cursor_shape(bounds, &cursor);
        if cursor.is_filled_block() {
            for glyph in &prediction.cursor_glyph {
                self.paint_glyph(bounds.origin, glyph, glyph.color);
            }
        }
    }
}

/// Shapes the single characters a prediction adds.
struct Shaper<'a> {
    text_system: &'a WindowTextSystem,
    fonts: &'a FontSet,
    font_size: f32,
}

impl Shaper<'_> {
    /// Shapes `character` and places it in `column`.
    ///
    /// A predicted cell holds one character, so one cell is one shaping call,
    /// and every call happens while the frame is prepared. The offsets are
    /// taken from the first glyph so a combining mark stays on its base.
    fn cell(&self, character: char, column: usize, color: Rgba) -> Vec<PlacedGlyph> {
        let run = TextRun {
            len: character.len_utf8(),
            font: self.fonts.regular().clone(),
            color: hsla(color),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = self.text_system.shape_line(
            SharedString::from(character.to_string()),
            px(self.font_size),
            &[run],
            None,
        );
        let base = line
            .runs
            .iter()
            .flat_map(|run| run.glyphs.iter())
            .next()
            .map_or(px(0.0), |glyph| glyph.position.x);
        let mut placed = Vec::new();
        for shaped_run in &line.runs {
            for glyph in &shaped_run.glyphs {
                placed.push(PlacedGlyph {
                    column,
                    offset_x: glyph.position.x - base,
                    font_id: shaped_run.font_id,
                    glyph_id: glyph.id,
                    font_size: px(self.font_size),
                    color,
                    is_emoji: glyph.is_emoji,
                });
            }
        }
        placed
    }
}

/// The visible screen row of a retained-history row, when it is on screen.
///
/// A prediction row counts from the top of the retained history, as
/// `predictiveEchoOverlay.ts` reads xterm's `buffer.active.viewportY`: the
/// viewport's first line is the retained history minus how far it is scrolled
/// back. A row above it is history the user scrolled away from, and a row
/// below the screen does not exist yet, so neither is drawn.
pub(crate) fn visible_row(snapshot: &Snapshot, row: i64, composed: bool) -> Option<usize> {
    if composed {
        return None;
    }
    let offset = i64::try_from(snapshot.display_offset()).ok()?;
    let viewport_top = i64::try_from(snapshot.history_size())
        .ok()?
        .checked_sub(offset)?;
    let screen_row = row.checked_sub(viewport_top)?;
    let lines = i64::try_from(snapshot.grid().screen_lines).ok()?;
    if (0..lines).contains(&screen_row) {
        usize::try_from(screen_row).ok()
    } else {
        None
    }
}

/// The theme background at full opacity.
pub(crate) fn cover_background(palette: &TerminalPalette) -> Rgba {
    palette.background.with_alpha(255)
}

/// The character a predicted cell draws, or `None` for a blank erase cell.
///
/// A blank cell only needs its opaque background: shaping a space would draw
/// nothing and cost a shaping call.
pub(crate) fn predicted_char(value: &str) -> Option<char> {
    value
        .chars()
        .next()
        .filter(|character| !matches!(character, ' ' | '\t'))
}

/// The glyph a filled block shows in its accent color.
///
/// A predicted cell at the cursor column wins, because that is what the echo
/// leaves there; otherwise the block shows the cell the model still holds.
fn block_glyph(
    source: &PredictionSource<'_>,
    row: usize,
    cursor: CursorPaint,
    shaper: &Shaper<'_>,
    accent: Rgba,
) -> Vec<PlacedGlyph> {
    if !source.focused || source.snapshot.cursor().shape != CursorShape::Block {
        return Vec::new();
    }
    let character = match source
        .view
        .cells
        .iter()
        .find(|cell| cell.col == cursor.column)
    {
        Some(cell) => predicted_char(&cell.char),
        None => source
            .snapshot
            .row(row)
            .and_then(|row| row.cell(cursor.column))
            .filter(|cell| !cell.is_blank())
            .map(|cell| cell.ch),
    };
    character.map_or_else(Vec::new, |character| shaper.cell(character, 0, accent))
}

/// The cell term's own cursor sits in, when the prediction hides it.
///
/// The view never paints the model's cursor next to a prediction, so the only
/// thing left to hide is a glyph in that cell: the cell gets the opaque cover
/// and the glyph is drawn again on top of it. Like the DOM overlay, the cover
/// needs the real cursor on the predicted row, in another column, which no
/// predicted cell already covers.
fn real_cursor_cover(
    source: &PredictionSource<'_>,
    row: usize,
    columns: &[usize],
    shaper: &Shaper<'_>,
) -> Option<CoveredCell> {
    let cursor = source.snapshot.cursor();
    if !cursor.is_visible()
        || source.snapshot.screen_row(cursor.point.line) != Some(row)
        || cursor.point.column == source.view.cursor_col
        || cursor.point.column >= source.snapshot.grid().columns
        || columns.contains(&cursor.point.column)
    {
        return None;
    }
    let cell = source.snapshot.row(row)?.cell(cursor.point.column)?;
    if cell.is_blank() {
        return None;
    }
    let color = ResolvedStyle::for_cell(cell, source.palette)
        .text
        .foreground;
    Some(CoveredCell {
        column: cursor.point.column,
        glyphs: shaper.cell(cell.ch, 0, color),
    })
}

/// The top-left corner of one cell on a row.
fn cell_origin(origin: Point<Pixels>, column: usize, metrics: CellGeometry) -> Point<Pixels> {
    point(origin.x + px(column as f32 * metrics.cell_width), origin.y)
}

/// The bounds of one cell on a row.
fn cell_bounds(origin: Point<Pixels>, column: usize, metrics: CellGeometry) -> Bounds<Pixels> {
    Bounds {
        origin: cell_origin(origin, column, metrics),
        size: size(px(metrics.cell_width), px(metrics.cell_height)),
    }
}
