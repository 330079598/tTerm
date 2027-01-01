//! Reuse repeated log fields even when a new timestamp defeats the row cache.

use std::collections::HashMap;

use gpui_kit::WindowTextSystem;
use tterm_terminal::cell::Cell;
use tterm_terminal::palette::{Rgba, TerminalPalette};

use super::{FontSet, PlacedGlyph, RowLayout, TextRunSpec, layout_with, plan_row, shape_run};
use crate::glyphs::CellMetrics;

mod plain;

// The cache lives for a single frame. Limit both the number and length of
// fields so random output cannot duplicate a whole screen of long lines.
const MAX_FIELDS_PER_FACE: usize = 128;
const MAX_FIELD_BYTES: usize = 96;

struct Field {
    start: usize,
    glyphs: Box<[PlacedGlyph]>,
}

impl Field {
    fn append(&self, start: usize, color: Rgba, glyphs: &mut Vec<PlacedGlyph>) {
        glyphs.extend(self.glyphs.iter().map(|glyph| PlacedGlyph {
            column: start + (glyph.column - self.start),
            color,
            ..*glyph
        }));
    }
}

/// Font family, scale and size cannot change inside one frame. Keep the four
/// bold/italic faces separate and apply foreground colors at each use.
pub(in crate::view) struct FrameShaper<'a> {
    text: &'a WindowTextSystem,
    fonts: &'a FontSet,
    size: f32,
    fields: [HashMap<String, Field>; 4],
}

impl<'a> FrameShaper<'a> {
    pub(in crate::view) fn new(text: &'a WindowTextSystem, fonts: &'a FontSet, size: f32) -> Self {
        Self {
            text,
            fonts,
            size,
            fields: Default::default(),
        }
    }

    pub(in crate::view) fn shape(
        &mut self,
        cells: &[Cell],
        palette: &TerminalPalette,
        metrics: CellMetrics,
    ) -> RowLayout {
        if let Some(layout) = self.plain_row(cells, palette) {
            return layout;
        }
        let plan = plan_row(cells, palette, metrics);
        layout_with(plan, |spec, glyphs| self.place(spec, glyphs))
    }

    fn place(&mut self, spec: TextRunSpec, glyphs: &mut Vec<PlacedGlyph>) {
        let Some(start) = field_start(&spec) else {
            return shape_run(&spec, self.text, self.fonts, self.size, glyphs);
        };
        let face = usize::from(spec.style.bold) + 2 * usize::from(spec.style.italic);
        let cache = &mut self.fields[face];
        if let Some(field) = cache.get(&spec.text) {
            field.append(start, spec.style.foreground, glyphs);
            return;
        }
        let before = glyphs.len();
        shape_run(&spec, self.text, self.fonts, self.size, glyphs);
        if cache.len() < MAX_FIELDS_PER_FACE {
            let field = Field {
                start,
                glyphs: glyphs[before..].into(),
            };
            cache.insert(spec.text, field);
        }
    }
}

/// Only translate runs with exactly one cell per byte. Combining marks,
/// wide cells and non-linear mappings retain the original cluster placement.
fn field_start(spec: &TextRunSpec) -> Option<usize> {
    if spec.text.len() > MAX_FIELD_BYTES
        || spec.text.len() != spec.bytes_to_columns.len()
        || !spec.text.is_ascii()
    {
        return None;
    }
    let start = spec.bytes_to_columns.first()?.1;
    spec.bytes_to_columns
        .iter()
        .enumerate()
        .all(|(i, &entry)| entry == (i, start + i))
        .then_some(start)
}

#[cfg(test)]
mod tests;
