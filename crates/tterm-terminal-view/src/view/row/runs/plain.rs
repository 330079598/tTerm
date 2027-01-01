//! Plain ASCII rows have a direct byte-to-column mapping. Keep whitespace
//! in the column positions and shape missing fields with a word boundary.

use gpui_kit::px;
use tterm_terminal::cell::{Attributes, Cell};
use tterm_terminal::palette::TerminalPalette;

use super::FrameShaper;
use crate::view::row::{PlacedGlyph, RowLayout, TextRunSpec, shape_text};
use crate::view::style::{ResolvedStyle, TextStyle};

impl FrameShaper<'_> {
    pub(super) fn plain_row(
        &mut self,
        cells: &[Cell],
        palette: &TerminalPalette,
    ) -> Option<RowLayout> {
        let first = cells.first()?;
        let style = ResolvedStyle::for_cell(first, palette);
        if style.has_background(palette) {
            return None;
        }
        let mut text = String::with_capacity(cells.len());
        for cell in cells {
            if !matches!(cell.ch, ' '..='~')
                || cell.attributes != Attributes::default()
                || cell.foreground != first.foreground
                || cell.background != first.background
                || cell.zerowidth.is_some()
            {
                return None;
            }
            text.push(cell.ch);
        }
        let text = text.trim_end_matches(' ');
        let cache = &self.fields[0];
        // Learn recurring fields on the first row. Once several fields miss,
        // a single call avoids a separate platform layout for every new ID.
        let many_misses = !cache.is_empty()
            && text
                .split_ascii_whitespace()
                .filter(|field| !cache.contains_key(*field))
                .nth(3)
                .is_some();
        let mut layout = RowLayout::empty(cells.len());
        if many_misses {
            layout.glyphs = self.shape_missing_fields(text, style.text)?;
            return Some(layout);
        }
        layout.glyphs.reserve(text.len());
        let mut start = 0;
        for field in text.split(' ') {
            if !field.is_empty() {
                if let Some(cached) = self.fields[0].get(field) {
                    cached.append(start, style.text.foreground, &mut layout.glyphs);
                } else {
                    let spec = TextRunSpec {
                        text: field.to_owned(),
                        bytes_to_columns: (0..field.len()).map(|i| (i, start + i)).collect(),
                        style: style.text,
                    };
                    self.place(spec, &mut layout.glyphs);
                }
            }
            start += field.len() + 1;
        }
        Some(layout)
    }

    /// Keep cached fields out of the platform layout even if they occur
    /// between two new fields. The output follows the original column order.
    /// Only a one-to-one glyph stream can skip cluster positioning. Fallback
    /// emoji, ligatures and reordered runs keep the per-field shaping path.
    fn shape_missing_fields(&self, text: &str, style: TextStyle) -> Option<Vec<PlacedGlyph>> {
        let mut missing = String::with_capacity(text.len());
        let mut fields = Vec::new();
        let mut start = 0;
        for field in text.split(' ') {
            if !field.is_empty() {
                let cached = self.fields[0].get(field);
                if cached.is_none() {
                    if !missing.is_empty() {
                        missing.push(' ');
                    }
                    missing.push_str(field);
                }
                fields.push((start, field.len(), cached));
            }
            start += field.len() + 1;
        }
        let shaped = shape_text(&missing, style, self.text, self.fonts, self.size);
        let mut source = shaped
            .runs
            .iter()
            .flat_map(|run| run.glyphs.iter().map(move |g| (run.font_id, g)));
        let mut glyphs = Vec::with_capacity(text.len());
        let mut index = 0;
        for (start, len, cached) in fields {
            if let Some(field) = cached {
                field.append(start, style.foreground, &mut glyphs);
                continue;
            }
            if index > 0 {
                let (_, space) = source.next()?;
                if space.index != index || space.is_emoji {
                    return None;
                }
                index += 1;
            }
            for column in start..start + len {
                let (font_id, glyph) = source.next()?;
                if glyph.is_emoji || glyph.index != index {
                    return None;
                }
                glyphs.push(PlacedGlyph {
                    column,
                    offset_x: px(0.0),
                    font_id,
                    glyph_id: glyph.id,
                    font_size: px(self.size),
                    color: style.foreground,
                    is_emoji: false,
                });
                index += 1;
            }
        }
        (index == missing.len() && source.next().is_none()).then_some(glyphs)
    }
}
