//! Submit adjacent glyphs together so GPUI can determine their draw order once.

use gpui_kit::{Hsla, Pixels, Point, Window, point, px};
use tterm_terminal::palette::Rgba;

use super::{CellGeometry, PlacedGlyph, hsla};

/// A layer is sorted by primitive type and atlas texture. Keep color, font
/// and sprite kind boundaries intact, including the ink chosen by overlays.
pub(super) fn paint_run<'a>(
    window: &mut Window,
    origin: Point<Pixels>,
    metrics: CellGeometry,
    glyphs: impl Iterator<Item = (&'a PlacedGlyph, Rgba)>,
) {
    let mut glyphs = glyphs.peekable();
    while let Some((first, ink)) = glyphs.next() {
        let color = hsla(ink);
        let compatible = |(glyph, next_ink): &(&PlacedGlyph, Rgba)| {
            !glyph.is_emoji
                && *next_ink == ink
                && glyph.font_id == first.font_id
                && glyph.font_size == first.font_size
        };
        if first.is_emoji || !glyphs.peek().is_some_and(compatible) {
            paint_one(window, origin, metrics, first, color);
            continue;
        }
        window.paint_layer(|window| {
            paint_one(window, origin, metrics, first, color);
            while let Some((glyph, _)) = glyphs.next_if(compatible) {
                paint_one(window, origin, metrics, glyph, color);
            }
        });
    }
}

pub(super) fn paint_one(
    window: &mut Window,
    origin: Point<Pixels>,
    metrics: CellGeometry,
    glyph: &PlacedGlyph,
    color: Hsla,
) {
    let position = point(
        origin.x + px(glyph.column as f32 * metrics.cell_width) + glyph.offset_x,
        origin.y + px(metrics.baseline),
    );
    if glyph.is_emoji {
        let _ = window.paint_emoji(position, glyph.font_id, glyph.glyph_id, glyph.font_size);
    } else {
        let _ = window.paint_glyph(
            position,
            glyph.font_id,
            glyph.glyph_id,
            glyph.font_size,
            color,
        );
    }
}
