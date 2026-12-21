//! The paint phase: rectangles and glyphs only, no shaping and no model lock.

use gpui_kit::{
    BorderStyle, Bounds, Hsla, PathBuilder, Pixels, Point, Window, fill, outline, point, px, size,
};
use tterm_terminal::palette::{Rgba, TerminalPalette};
use tterm_terminal::selection::SelectionRange;
use tterm_terminal::snapshot::CursorShape;

use crate::glyphs::{GlyphFill, GlyphShape};

use super::font::CellGeometry;
use super::highlight::{VisibleHighlightSpan, VisibleHighlights, highlight_ink};
use super::link::{VisibleLink, VisibleLinkSpan};
use super::row::{PlacedGlyph, RowLayout, UnderlineSpan};
use super::search::{
    ACTIVE_MATCH_BACKGROUND, ACTIVE_MATCH_BORDER, MATCH_BACKGROUND, MATCH_BORDER, MATCH_FOREGROUND,
    VisibleSearch, VisibleSearchSpan,
};
use super::style::hsla;

/// Where the cursor is drawn, after focus and blink are applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CursorPaint {
    /// The screen row.
    pub row: usize,
    /// The first column.
    pub column: usize,
    /// How many columns the cursor covers; two for a wide character.
    pub width_cells: usize,
    /// The shape the program asked for.
    pub shape: CursorShape,
    /// Whether the terminal has focus.
    pub focused: bool,
}

impl CursorPaint {
    /// Whether this cursor is a filled block that hides the glyph beneath it.
    pub fn is_filled_block(&self) -> bool {
        self.focused && self.shape == CursorShape::Block
    }
}

/// Everything the paint phase reads for one frame.
pub struct PaintContext<'a> {
    /// The window being drawn into.
    pub window: &'a mut Window,
    /// The top-left corner of the grid.
    pub origin: Point<Pixels>,
    /// The current cell measurements.
    pub metrics: CellGeometry,
    /// The theme colors.
    pub palette: &'a TerminalPalette,
    /// The selection, in absolute grid coordinates.
    pub selection: Option<SelectionRange>,
    /// The snapshot's display offset.
    pub display_offset: usize,
    /// Whether the cursor is in its visible blink phase.
    pub show_cursor: bool,
    /// The cursor, when one is drawn.
    pub cursor: Option<CursorPaint>,
    /// Search matches clipped to the visible rows.
    pub search: Option<&'a VisibleSearch>,
    /// Keyword highlight spans clipped to the visible rows.
    pub highlights: Option<&'a VisibleHighlights>,
    /// The hovered link mapped onto the visible rows.
    pub hovered_link: Option<&'a VisibleLink>,
}

/// How far above the bottom of the cell the link underline is drawn.
const LINK_UNDERLINE_OFFSET: f32 = 2.0;

/// The height of the link underline, in logical pixels.
const LINK_UNDERLINE_THICKNESS: f32 = 1.0;

/// Whether one row has no overlays that require the per-cell paint path.
fn row_uses_plain_path(
    row_index: usize,
    selection: Option<SelectionRange>,
    cursor: Option<CursorPaint>,
    show_cursor: bool,
    search_spans: bool,
    highlight_spans: bool,
    link_span: bool,
) -> bool {
    selection.is_none()
        && !cursor.is_some_and(|cursor| {
            cursor.row == row_index && cursor.is_filled_block() && show_cursor
        })
        && !search_spans
        && !highlight_spans
        && !link_span
}

impl PaintContext<'_> {
    /// Whether this row has no overlays that need the per-cell path.
    fn can_paint_plain_row(&self, row_index: usize) -> bool {
        row_uses_plain_path(
            row_index,
            self.selection,
            self.cursor,
            self.show_cursor,
            self.search
                .is_some_and(|search| !search.row(row_index).is_empty()),
            self.highlights
                .is_some_and(|highlights| !highlights.row(row_index).is_empty()),
            self.hovered_link
                .is_some_and(|link| link.row(row_index).is_some()),
        )
    }

    /// Paints one row's backgrounds, selection, text and decorations.
    pub fn paint_row(&mut self, row_index: usize, row: &RowLayout) {
        if self.can_paint_plain_row(row_index) {
            self.paint_plain_row(row_index, row);
            return;
        }
        let origin = self.row_origin(row_index);
        let cursor_column = self
            .cursor
            .filter(|cursor| {
                cursor.row == row_index && cursor.is_filled_block() && self.show_cursor
            })
            .map(|cursor| cursor.column);
        let row_highlights = self
            .highlights
            .map_or(&[][..], |highlights| highlights.row(row_index));

        for background in &row.backgrounds {
            self.window.paint_quad(fill(
                Bounds {
                    origin: point(
                        origin.x + px(background.start as f32 * self.metrics.cell_width),
                        origin.y,
                    ),
                    size: size(
                        px(background.len as f32 * self.metrics.cell_width),
                        px(self.metrics.cell_height),
                    ),
                },
                hsla(background.color),
            ));
        }

        // Keyword highlights are a bottom layer: above the program's own
        // backgrounds, below the selection and the search marks.
        for span in row_highlights {
            let Some(background) = span.background else {
                continue;
            };
            self.window.paint_quad(fill(
                Bounds {
                    origin: point(
                        origin.x + px(span.start as f32 * self.metrics.cell_width),
                        origin.y,
                    ),
                    size: size(
                        px(span.len as f32 * self.metrics.cell_width),
                        px(self.metrics.cell_height),
                    ),
                },
                hsla(background),
            ));
        }

        for (start, len) in
            selection_spans(row_index, row.width, self.selection, self.display_offset)
        {
            self.window.paint_quad(fill(
                Bounds {
                    origin: point(
                        origin.x + px(start as f32 * self.metrics.cell_width),
                        origin.y,
                    ),
                    size: size(
                        px(len as f32 * self.metrics.cell_width),
                        px(self.metrics.cell_height),
                    ),
                },
                hsla(self.palette.selection_background),
            ));
        }

        let matches = self.search.map_or(&[][..], |search| search.row(row_index));
        for span in matches {
            self.paint_search_span(origin, span);
        }

        let selection_color = self.palette.selection_foreground;
        for glyph in &row.glyphs {
            if Some(glyph.column) == cursor_column {
                continue;
            }
            let selected =
                selection_contains(self.selection, row_index, glyph.column, self.display_offset);
            let color = cell_ink(
                glyph.column,
                glyph.color,
                selected,
                selection_color,
                row_highlights,
                matches,
            );
            self.paint_glyph(origin, glyph, color);
        }

        for builtin in &row.builtins {
            if Some(builtin.column) == cursor_column {
                continue;
            }
            let selected = selection_contains(
                self.selection,
                row_index,
                builtin.column,
                self.display_offset,
            );
            let color = cell_ink(
                builtin.column,
                builtin.color,
                selected,
                selection_color,
                row_highlights,
                matches,
            );
            self.paint_builtin(origin, builtin.column, &builtin.glyph, color);
        }

        for underline in &row.underlines {
            self.paint_underline(origin, underline);
        }
        if let Some(link) = self.hovered_link
            && let Some(span) = link.row(row_index)
        {
            self.paint_link_span(origin, span);
        }
        for strike in &row.strikes {
            self.window.paint_quad(fill(
                Bounds {
                    origin: point(
                        origin.x + px(strike.start as f32 * self.metrics.cell_width),
                        origin.y + px(self.metrics.cell_height * 0.55),
                    ),
                    size: size(
                        px(strike.len as f32 * self.metrics.cell_width),
                        px(thickness(self.metrics.cell_height)),
                    ),
                },
                hsla(strike.color),
            ));
        }
    }

    /// Paints the common row path without per-glyph overlay checks.
    fn paint_plain_row(&mut self, row_index: usize, row: &RowLayout) {
        let origin = self.row_origin(row_index);
        for background in &row.backgrounds {
            self.window.paint_quad(fill(
                Bounds {
                    origin: point(
                        origin.x + px(background.start as f32 * self.metrics.cell_width),
                        origin.y,
                    ),
                    size: size(
                        px(background.len as f32 * self.metrics.cell_width),
                        px(self.metrics.cell_height),
                    ),
                },
                hsla(background.color),
            ));
        }
        for glyph in &row.glyphs {
            self.paint_glyph(origin, glyph, glyph.color);
        }
        for builtin in &row.builtins {
            self.paint_builtin(origin, builtin.column, &builtin.glyph, builtin.color);
        }
        for underline in &row.underlines {
            self.paint_underline(origin, underline);
        }
        for strike in &row.strikes {
            self.window.paint_quad(fill(
                Bounds {
                    origin: point(
                        origin.x + px(strike.start as f32 * self.metrics.cell_width),
                        origin.y + px(self.metrics.cell_height * 0.55),
                    ),
                    size: size(
                        px(strike.len as f32 * self.metrics.cell_width),
                        px(thickness(self.metrics.cell_height)),
                    ),
                },
                hsla(strike.color),
            ));
        }
    }

    /// Paints the cursor over the finished rows.
    pub fn paint_cursor(&mut self, row: &RowLayout) {
        let Some(cursor) = self.cursor else {
            return;
        };
        if !self.show_cursor {
            return;
        }
        let bounds = cursor_bounds(self.origin, &cursor, &self.metrics);
        self.paint_cursor_shape(bounds, &cursor);
        if cursor.is_filled_block() {
            let accent = self
                .palette
                .cursor_accent
                .unwrap_or(self.palette.background);
            self.paint_cell_content(cursor.row, row, cursor.column, accent);
        }
    }

    /// Paints the cursor's own shape inside `bounds`.
    ///
    /// The frame paints the model's cursor with it, and the predictive echo
    /// paints the cursor the echo will leave behind, so both shapes match.
    pub(crate) fn paint_cursor_shape(&mut self, bounds: Bounds<Pixels>, cursor: &CursorPaint) {
        let origin = bounds.origin;
        let width = bounds.size.width.as_f32();
        let height = bounds.size.height.as_f32();
        let color = hsla(self.palette.cursor);
        let faded = color.opacity(0.55);

        match cursor.shape {
            CursorShape::Hidden => {}
            CursorShape::Block if cursor.focused => {
                self.window.paint_quad(fill(bounds, color));
            }
            CursorShape::Block => {
                self.paint_outline(bounds, faded);
            }
            CursorShape::Underline => {
                self.window.paint_quad(fill(
                    Bounds {
                        origin: point(origin.x, origin.y + px(height - 2.0)),
                        size: size(px(width), px(2.0)),
                    },
                    if cursor.focused { color } else { faded },
                ));
            }
            CursorShape::Beam => {
                self.window.paint_quad(fill(
                    Bounds {
                        origin,
                        size: size(px(2.0), px(height)),
                    },
                    if cursor.focused { color } else { faded },
                ));
            }
            CursorShape::HollowBlock => {
                self.paint_outline(bounds, faded);
            }
        }
    }

    fn paint_search_span(&mut self, origin: Point<Pixels>, span: &VisibleSearchSpan) {
        let (color, border) = if span.active {
            (ACTIVE_MATCH_BACKGROUND, ACTIVE_MATCH_BORDER)
        } else {
            (MATCH_BACKGROUND, MATCH_BORDER)
        };
        let length = span.end.saturating_sub(span.start).saturating_add(1) as f32;
        let bounds = Bounds {
            origin: point(
                origin.x + px(span.start as f32 * self.metrics.cell_width),
                origin.y,
            ),
            size: size(
                px(length * self.metrics.cell_width),
                px(self.metrics.cell_height),
            ),
        };
        self.window.paint_quad(fill(bounds, hsla(color)));
        self.window
            .paint_quad(outline(bounds, hsla(border), BorderStyle::default()));
    }

    fn paint_cell_content(
        &mut self,
        row_index: usize,
        row: &RowLayout,
        column: usize,
        color: tterm_terminal::palette::Rgba,
    ) {
        let row_origin = self.row_origin(row_index);
        for glyph in row.glyphs.iter().filter(|glyph| glyph.column == column) {
            self.paint_glyph(row_origin, glyph, color);
        }
        for builtin in row
            .builtins
            .iter()
            .filter(|builtin| builtin.column == column)
        {
            self.paint_builtin(row_origin, column, &builtin.glyph, color);
        }
    }

    fn paint_outline(&mut self, bounds: Bounds<Pixels>, color: Hsla) {
        let thickness = px(1.5);
        let width = bounds.size.width;
        let height = bounds.size.height;
        for piece in [
            Bounds {
                origin: bounds.origin,
                size: size(width, thickness),
            },
            Bounds {
                origin: point(bounds.origin.x, bounds.origin.y + height - thickness),
                size: size(width, thickness),
            },
            Bounds {
                origin: bounds.origin,
                size: size(thickness, height),
            },
            Bounds {
                origin: point(bounds.origin.x + width - thickness, bounds.origin.y),
                size: size(thickness, height),
            },
        ] {
            self.window.paint_quad(fill(piece, color));
        }
    }

    pub(crate) fn paint_glyph(
        &mut self,
        origin: Point<Pixels>,
        glyph: &PlacedGlyph,
        color: tterm_terminal::palette::Rgba,
    ) {
        let position = point(
            origin.x + px(glyph.column as f32 * self.metrics.cell_width) + glyph.offset_x,
            origin.y + px(self.metrics.baseline),
        );
        if glyph.is_emoji {
            let _ =
                self.window
                    .paint_emoji(position, glyph.font_id, glyph.glyph_id, glyph.font_size);
        } else {
            let _ = self.window.paint_glyph(
                position,
                glyph.font_id,
                glyph.glyph_id,
                glyph.font_size,
                hsla(color),
            );
        }
    }

    fn paint_builtin(
        &mut self,
        origin: Point<Pixels>,
        column: usize,
        glyph: &crate::glyphs::BuiltinGlyph,
        color: tterm_terminal::palette::Rgba,
    ) {
        let cell_origin = point(
            origin.x + px(column as f32 * self.metrics.cell_width),
            origin.y,
        );
        let color = match glyph.fill() {
            GlyphFill::Foreground => hsla(color),
            GlyphFill::ForegroundAlpha(coverage) => {
                hsla(color.with_alpha((u16::from(color.a) * u16::from(coverage) / 255) as u8))
            }
        };
        for shape in glyph.shapes() {
            match shape {
                GlyphShape::Rect(rect) => {
                    self.window.paint_quad(fill(
                        Bounds {
                            origin: point(
                                cell_origin.x + px(rect.x / self.metrics.scale_factor),
                                cell_origin.y + px(rect.y / self.metrics.scale_factor),
                            ),
                            size: size(
                                px(rect.width / self.metrics.scale_factor),
                                px(rect.height / self.metrics.scale_factor),
                            ),
                        },
                        color,
                    ));
                }
                GlyphShape::Polygon(points) => {
                    let Some(first) = points.first() else {
                        continue;
                    };
                    let mut builder = PathBuilder::fill();
                    builder.move_to(point(
                        cell_origin.x + px(first.x / self.metrics.scale_factor),
                        cell_origin.y + px(first.y / self.metrics.scale_factor),
                    ));
                    for glyph_point in &points[1..] {
                        builder.line_to(point(
                            cell_origin.x + px(glyph_point.x / self.metrics.scale_factor),
                            cell_origin.y + px(glyph_point.y / self.metrics.scale_factor),
                        ));
                    }
                    builder.close();
                    if let Ok(path) = builder.build() {
                        self.window.paint_path(path, color);
                    }
                }
            }
        }
    }

    fn paint_underline(&mut self, origin: Point<Pixels>, underline: &UnderlineSpan) {
        use tterm_terminal::cell::Underline;
        let width = underline.len as f32 * self.metrics.cell_width;
        let thickness = thickness(self.metrics.cell_height);
        let x = origin.x + px(underline.start as f32 * self.metrics.cell_width);
        let color = hsla(underline.color);
        match underline.kind {
            Underline::None => {}
            Underline::Single => {
                self.window.paint_quad(fill(
                    Bounds {
                        origin: point(x, origin.y + px(self.metrics.cell_height - thickness - 1.0)),
                        size: size(px(width), px(thickness)),
                    },
                    color,
                ));
            }
            Underline::Double => {
                for offset in [thickness + 1.0, thickness * 2.0 + 3.0] {
                    self.window.paint_quad(fill(
                        Bounds {
                            origin: point(x, origin.y + px(self.metrics.cell_height - offset)),
                            size: size(px(width), px(thickness)),
                        },
                        color,
                    ));
                }
            }
            Underline::Curly => {
                let y = origin.y + px(self.metrics.cell_height - 3.0);
                let mut builder = PathBuilder::stroke(px(thickness));
                let step = px(self.metrics.cell_width / 2.0);
                let amplitude = px(1.5);
                builder.move_to(point(x, y));
                let mut offset = 0.0;
                while offset < width {
                    let next = (offset + 3.0).min(width);
                    builder.line_to(point(x + px(next), y + amplitude));
                    offset = next;
                    if offset >= width {
                        break;
                    }
                    let next = (offset + 3.0).min(width);
                    builder.line_to(point(x + px(next), y - amplitude));
                    offset = next;
                }
                let _ = step;
                if let Ok(path) = builder.build() {
                    self.window.paint_path(path, color);
                }
            }
            Underline::Dotted => {
                let y = origin.y + px(self.metrics.cell_height - 2.0);
                let mut offset = 0.0;
                while offset < width {
                    self.window.paint_quad(fill(
                        Bounds {
                            origin: point(x + px(offset), y),
                            size: size(px(thickness), px(thickness)),
                        },
                        color,
                    ));
                    offset += 4.0;
                }
            }
            Underline::Dashed => {
                let y = origin.y + px(self.metrics.cell_height - 2.0);
                let mut offset = 0.0;
                while offset < width {
                    let length = 4.0_f32.min(width - offset);
                    self.window.paint_quad(fill(
                        Bounds {
                            origin: point(x + px(offset), y),
                            size: size(px(length), px(thickness)),
                        },
                        color,
                    ));
                    offset += 7.0;
                }
            }
        }
    }

    /// Paints the hover underline across one visible run of a link.
    ///
    /// A wrapped link is underlined once per row, so the line follows the
    /// text instead of jumping across the viewport.
    fn paint_link_span(&mut self, origin: Point<Pixels>, span: &VisibleLinkSpan) {
        let columns = span
            .end_col
            .saturating_sub(span.start_col)
            .saturating_add(1);
        self.window.paint_quad(fill(
            Bounds {
                origin: point(
                    origin.x + px(span.start_col as f32 * self.metrics.cell_width),
                    origin.y + px(self.metrics.cell_height - LINK_UNDERLINE_OFFSET),
                ),
                size: size(
                    px(columns as f32 * self.metrics.cell_width),
                    px(LINK_UNDERLINE_THICKNESS),
                ),
            },
            hsla(self.palette.foreground),
        ));
    }

    pub(crate) fn row_origin(&self, row: usize) -> Point<Pixels> {
        point(
            self.origin.x,
            self.origin.y + px(row as f32 * self.metrics.cell_height),
        )
    }
}

/// The cells the cursor covers, relative to the grid origin.
///
/// Every cursor shape is drawn inside these bounds, so they carry both the
/// row and the column; a wide character makes them two cells wide.
pub(crate) fn cursor_bounds(
    grid_origin: Point<Pixels>,
    cursor: &CursorPaint,
    metrics: &CellGeometry,
) -> Bounds<Pixels> {
    Bounds {
        origin: point(
            grid_origin.x + px(cursor.column as f32 * metrics.cell_width),
            grid_origin.y + px(cursor.row as f32 * metrics.cell_height),
        ),
        size: size(
            px(cursor.width_cells as f32 * metrics.cell_width),
            px(metrics.cell_height),
        ),
    }
}

pub(crate) fn thickness(cell_height: f32) -> f32 {
    (cell_height / 14.0).max(1.0).round()
}

pub(crate) fn match_ink(matches: &[VisibleSearchSpan], column: usize, otherwise: Rgba) -> Rgba {
    let next = matches.partition_point(|span| span.end < column);
    if matches.get(next).is_some_and(|span| span.start <= column) {
        MATCH_FOREGROUND
    } else {
        otherwise
    }
}

/// Resolves one cell's ink in the view's priority order.
///
/// The cursor is painted over the finished rows by
/// [`PaintContext::paint_cursor`]; for a glyph the order is a search match,
/// then the selection, then a keyword highlight, then the cell's own color.
pub(crate) fn cell_ink(
    column: usize,
    cell_color: Rgba,
    selected: bool,
    selection_color: Option<Rgba>,
    highlights: &[VisibleHighlightSpan],
    matches: &[VisibleSearchSpan],
) -> Rgba {
    let ink = if selected {
        selection_color.unwrap_or(cell_color)
    } else {
        highlight_ink(highlights, column, cell_color)
    };
    match_ink(matches, column, ink)
}

fn selection_contains(
    selection: Option<SelectionRange>,
    row: usize,
    column: usize,
    display_offset: usize,
) -> bool {
    let Some(selection) = selection else {
        return false;
    };
    let Some(line) = i32::try_from(row)
        .ok()
        .and_then(|row| row.checked_sub(i32::try_from(display_offset).ok()?))
    else {
        return false;
    };
    selection.contains(tterm_terminal::grid::GridPoint::new(line, column))
}

pub(crate) fn selection_spans(
    row: usize,
    width: usize,
    selection: Option<SelectionRange>,
    display_offset: usize,
) -> Vec<(usize, usize)> {
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for column in 0..width {
        if selection_contains(selection, row, column, display_offset) {
            if let Some(last) = spans.last_mut()
                && last.0 + last.1 == column
            {
                last.1 += 1;
                continue;
            }
            spans.push((column, 1));
        }
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cursor(row: usize, shape: CursorShape, focused: bool) -> CursorPaint {
        CursorPaint {
            row,
            column: 0,
            width_cells: 1,
            shape,
            focused,
        }
    }

    #[test]
    fn focused_block_cursor_only_blocks_its_own_row() {
        let cursor = Some(cursor(5, CursorShape::Block, true));
        for row in (0..=10).filter(|row| *row != 5) {
            assert!(
                row_uses_plain_path(row, None, cursor, true, false, false, false),
                "row {row} should keep the plain path"
            );
        }
        assert!(!row_uses_plain_path(
            5, None, cursor, true, false, false, false
        ));
    }

    #[test]
    fn a_hidden_cursor_blink_keeps_the_plain_path() {
        let cursor = Some(cursor(5, CursorShape::Block, true));
        assert!(row_uses_plain_path(
            5, None, cursor, false, false, false, false
        ));
    }

    #[test]
    fn non_filled_cursors_keep_the_plain_path() {
        for cursor in [
            cursor(5, CursorShape::Block, false),
            cursor(5, CursorShape::Beam, true),
            cursor(5, CursorShape::Underline, true),
        ] {
            assert!(row_uses_plain_path(
                5,
                None,
                Some(cursor),
                true,
                false,
                false,
                false
            ));
        }
    }

    #[test]
    fn per_row_overlays_only_block_the_row_they_cover() {
        let cursor = Some(cursor(5, CursorShape::Block, true));
        for row in 0..10 {
            let blocked = [2, 4, 5, 7].contains(&row);
            assert_eq!(
                row_uses_plain_path(row, None, cursor, true, row == 2, row == 4, row == 7),
                !blocked,
                "row {row}"
            );
        }
    }
}
