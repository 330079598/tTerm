//! Painting the animated cursor, its smear trail and masked block glyphs.

use std::sync::Arc;

use gpui_kit::{Bounds, ContentMask, PathBuilder, Pixels, point, px, size};
use tterm_terminal::palette::Rgba;

use super::super::paint::{CursorPaint, PaintContext};
use super::super::row::{PlacedGlyph, RowLayout};
use super::super::style::{block_cursor_accent, hsla};
use super::{CursorRect, SmoothCursorPaint};

impl PaintContext<'_> {
    /// Paints the trailing polygon of a moving cursor.
    fn paint_cursor_trail(&mut self, smooth: &SmoothCursorPaint) {
        let Some(trail) = &smooth.trail else {
            return;
        };
        if trail.polygon.len() < 3 || trail.opacity < 0.01 {
            return;
        }
        let mut builder = PathBuilder::fill();
        let first = trail.polygon[0];
        builder.move_to(point(
            self.origin.x + px(first.0),
            self.origin.y + px(first.1),
        ));
        for &(x, y) in &trail.polygon[1..] {
            builder.line_to(point(self.origin.x + px(x), self.origin.y + px(y)));
        }
        builder.close();
        if let Ok(path) = builder.build() {
            let color = hsla(self.palette.cursor).opacity(trail.opacity);
            self.window.paint_path(path, color);
        }
    }

    /// The screen bounds of a grid-relative cursor rectangle.
    fn smooth_cursor_bounds(&self, rect: CursorRect) -> Bounds<Pixels> {
        Bounds {
            origin: point(self.origin.x + px(rect.x), self.origin.y + px(rect.y)),
            size: size(px(rect.width), px(rect.height)),
        }
    }

    /// Paints the animated cursor, its trail and the masked block glyphs.
    pub(in crate::view) fn paint_smooth_cursor(
        &mut self,
        cursor: &CursorPaint,
        smooth: &SmoothCursorPaint,
        rows: &[Arc<RowLayout>],
    ) {
        if !self.show_cursor {
            return;
        }
        self.paint_cursor_trail(smooth);
        let bounds = self.smooth_cursor_bounds(smooth.rect);
        self.paint_cursor_shape(bounds, cursor);
        if cursor.is_filled_block() {
            let color = block_cursor_accent(self.palette);
            self.paint_masked_block_glyphs(bounds, smooth.rect, rows, color);
        }
    }

    /// Re-paints the cell glyphs clipped to a moving filled block cursor.
    pub(in crate::view) fn paint_masked_block_glyphs(
        &mut self,
        bounds: Bounds<Pixels>,
        rect: CursorRect,
        rows: &[Arc<RowLayout>],
        color: Rgba,
    ) {
        let origin = self.origin;
        let metrics = self.metrics;
        let palette = self.palette;
        let display_offset = self.display_offset;
        let window = &mut *self.window;
        window.with_content_mask(Some(ContentMask { bounds }), |masked_window| {
            let mut inner = PaintContext {
                window: masked_window,
                background_clip: self.background_clip,
                origin,
                metrics,
                palette,
                selection: None,
                display_offset,
                show_cursor: false,
                cursor: None,
                search: None,
                highlights: None,
                hovered_link: None,
                smooth_cursor: None,
            };
            inner.paint_block_glyph_region(rect, rows, color);
        });
    }

    fn paint_block_glyph_region(&mut self, rect: CursorRect, rows: &[Arc<RowLayout>], color: Rgba) {
        let cell_width = self.metrics.cell_width;
        let cell_height = self.metrics.cell_height;
        if cell_width <= 0.0 || cell_height <= 0.0 {
            return;
        }
        let start_row = (rect.y / cell_height).floor().max(0.0) as usize;
        let end_row = ((rect.y + rect.height) / cell_height).ceil().max(0.0) as usize;
        // Include one preceding column so a wide glyph whose trailing cell
        // overlaps the block still gets inverted inside the content mask.
        let start_column = ((rect.x / cell_width).floor().max(0.0) as usize).saturating_sub(1);
        let end_column = ((rect.x + rect.width) / cell_width).ceil().max(0.0) as usize;
        for row_index in start_row..end_row {
            let Some(row) = rows.get(row_index) else {
                continue;
            };
            let row_origin = self.row_origin(row_index);
            for glyph in &row.glyphs {
                if glyph.column >= start_column && glyph.column < end_column {
                    self.paint_glyph(row_origin, glyph, color);
                }
            }
            for builtin in &row.builtins {
                if builtin.column >= start_column && builtin.column < end_column {
                    self.paint_builtin(row_origin, builtin.column, &builtin.glyph, color);
                }
            }
        }
    }

    /// Paints an animated prediction cursor and its trail over the prediction.
    pub(in crate::view) fn paint_smooth_prediction_cursor(
        &mut self,
        cursor: &CursorPaint,
        smooth: &SmoothCursorPaint,
        glyphs: &[PlacedGlyph],
    ) {
        if !self.show_cursor {
            return;
        }
        self.paint_cursor_trail(smooth);
        let bounds = self.smooth_cursor_bounds(smooth.rect);
        self.paint_cursor_shape(bounds, cursor);
        if !cursor.is_filled_block() || glyphs.is_empty() {
            return;
        }
        let glyph_origin = bounds.origin;
        let origin = self.origin;
        let metrics = self.metrics;
        let palette = self.palette;
        let display_offset = self.display_offset;
        let window = &mut *self.window;
        window.with_content_mask(Some(ContentMask { bounds }), |masked_window| {
            let mut inner = PaintContext {
                window: masked_window,
                background_clip: self.background_clip,
                origin,
                metrics,
                palette,
                selection: None,
                display_offset,
                show_cursor: false,
                cursor: None,
                search: None,
                highlights: None,
                hovered_link: None,
                smooth_cursor: None,
            };
            for glyph in glyphs {
                inner.paint_glyph(glyph_origin, glyph, glyph.color);
            }
        });
    }
}
