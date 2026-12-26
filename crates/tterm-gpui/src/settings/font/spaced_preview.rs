//! Shaped-glyph painting for previews with non-zero letter spacing.

use gpui_kit::{Bounds, FontFeatures, Hsla, Pixels, TextRun, Window, font, point, px};

/// Paints shaped lines with an extra gap after every character.
///
/// GPUI has no letter-spacing style. Shaping the whole line once preserves the
/// font's kerning, then each decoded glyph is painted at its shaped position
/// plus `letter_spacing` times the number of characters before it. Counting
/// characters, not just painted glyphs, keeps word spaces in the gap and lets a
/// negative value pull the glyphs back together.
pub(super) struct SpacedPreview<'a> {
    pub(super) lines: &'a [String],
    pub(super) family: &'a str,
    pub(super) font_size: f32,
    pub(super) line_height: f32,
    pub(super) letter_spacing: f32,
    pub(super) color: Hsla,
}

impl SpacedPreview<'_> {
    /// Paints every line inside `bounds`, one line box per input line.
    pub(super) fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window) {
        let mut face = font(self.family.to_string());
        // Letter spacing applies between characters; a ligature would collapse
        // several of them into one glyph and receive only one gap.
        face.features = FontFeatures::disable_ligatures();
        let font_size = px(self.font_size);
        for (index, text) in self.lines.iter().enumerate() {
            let run = TextRun {
                len: text.len(),
                font: face.clone(),
                color: self.color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line =
                window
                    .text_system()
                    .shape_line(text.clone().into(), font_size, &[run], None);
            let top = bounds.origin.y + px(self.line_height * index as f32);
            let padding_top = (px(self.line_height) - line.ascent - line.descent) / 2.0;
            let baseline = top + padding_top + line.ascent;
            for run in &line.runs {
                for glyph in &run.glyphs {
                    let characters_before = text
                        .get(..glyph.index)
                        .map(|prefix| prefix.chars().count() as f32)
                        .unwrap_or(0.0);
                    let origin = point(
                        bounds.origin.x
                            + glyph.position.x
                            + px(self.letter_spacing * characters_before),
                        baseline + glyph.position.y,
                    );
                    let _ = if glyph.is_emoji {
                        window.paint_emoji(origin, run.font_id, glyph.id, line.font_size)
                    } else {
                        window.paint_glyph(
                            origin,
                            run.font_id,
                            glyph.id,
                            line.font_size,
                            self.color,
                        )
                    };
                }
            }
        }
    }
}
