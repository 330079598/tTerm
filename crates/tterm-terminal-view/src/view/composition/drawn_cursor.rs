//! Some terminal applications leave DECTCEM off and paint a single glyph
//! as their caret. This is a hint for text input only. It must never change
//! the terminal's cursor, replies to position queries, or mouse reporting.

use tterm_terminal::cell::Cell;
use tterm_terminal::color::{Color, NamedColor};
use tterm_terminal::grid::GridPoint;
use tterm_terminal::snapshot::{Row, Snapshot};

/// A prompt can distinguish an input caret from a shortcut in a status bar.
/// Equally plausible cells are ambiguous, even if one is closer to the bottom.
#[derive(Clone, Copy, Default)]
struct Candidates {
    best: Option<GridPoint>,
    prompt: bool,
    ambiguous: bool,
}

impl Candidates {
    fn merge(&mut self, other: Self) {
        if other.best.is_none() {
            return;
        }
        if self.best.is_none() || (!self.prompt && other.prompt) {
            *self = other;
        } else if self.prompt == other.prompt {
            self.ambiguous = true;
        }
    }

    /// Keep the caret through the dark phase of a blink only while the
    /// prompt and its text still match. A new mark always takes priority.
    fn keep_blink(self, last: Self, previous: Option<&Snapshot>, rows: &[Row]) -> Self {
        if self.best.is_none()
            && last.prompt
            && let Some(point) = last.unique()
            && let Ok(line) = usize::try_from(point.line)
            && let Some(before) = previous.and_then(|frame| frame.row(line))
            && let Some(after) = rows.get(line)
            && same_input(before, after, point.column)
        {
            return last;
        }
        self
    }

    fn unique(self) -> Option<GridPoint> {
        self.best.filter(|_| !self.ambiguous)
    }
}

/// Only damaged rows need checking when a spinner redraws above the input.
#[derive(Default)]
pub(super) struct DrawnCursor {
    rows: Vec<Candidates>,
    version: Option<u64>,
    current: Candidates,
}

impl DrawnCursor {
    pub(super) fn refresh(
        &mut self,
        snapshot: &Snapshot,
        previous: Option<&Snapshot>,
    ) -> Option<GridPoint> {
        if snapshot.cursor().is_visible() || snapshot.is_scrolled_back() {
            self.rows.clear();
            self.version = None;
            self.current = Candidates::default();
            return None;
        }
        if self.version == Some(snapshot.version()) {
            return self.current.unique();
        }
        let rows = snapshot.rows();
        // Another consumer may have taken a snapshot and drained its damage.
        let consecutive = self.version == Some(snapshot.version().wrapping_sub(1));
        if !consecutive || self.rows.len() != rows.len() || snapshot.damage().is_full() {
            self.rows.clear();
            self.rows.extend(rows.iter().enumerate().map(candidates));
        } else {
            for damage in snapshot.damage().rows() {
                if let Some(row) = rows.get(damage.line) {
                    self.rows[damage.line] = candidates((damage.line, row));
                }
            }
        }
        self.current = resolve(self.rows.iter().copied()).keep_blink(self.current, previous, rows);
        self.version = Some(snapshot.version());
        self.current.unique()
    }

    /// Pending output has no damage list until the frame consumes it.
    pub(super) fn pending(&self, rows: &[Row], previous: &Snapshot) -> Option<GridPoint> {
        resolve(rows.iter().enumerate().map(candidates))
            .keep_blink(self.current, Some(previous), rows)
            .unique()
    }
}

fn resolve(rows: impl Iterator<Item = Candidates>) -> Candidates {
    let mut result = Candidates::default();
    for row in rows {
        result.merge(row);
    }
    result
}

fn same_input(before: &Row, after: &Row, column: usize) -> bool {
    if before.len() != after.len() {
        return false;
    }
    before
        .cells()
        .iter()
        .zip(after.cells())
        .enumerate()
        .all(|(index, (a, b))| {
            if column == index {
                (a.ch == b.ch && a.zerowidth == b.zerowidth) || (block(a.ch) && b.is_blank())
            } else {
                a == b
            }
        })
}

fn block(c: char) -> bool {
    matches!(c, '█' | '▌' | '▏' | '▎' | '▍' | '▐' | '▉')
}

fn candidates((index, row): (usize, &Row)) -> Candidates {
    let mut result = Candidates::default();
    let Ok(line) = i32::try_from(index) else {
        return result;
    };
    let cells = row.cells();
    let mut leader = None;
    for (column, cell) in cells.iter().enumerate() {
        let attr = cell.attributes;
        if attr.hidden || attr.wide_spacer || attr.leading_wide_spacer {
            continue;
        }
        let prompt = matches!(leader, Some('>' | '❯' | '›' | '»' | '❱' | '➜' | '$'));
        if is_caret(cells, column, cell, prompt) {
            result.merge(Candidates {
                best: Some(GridPoint::new(line, column)),
                prompt,
                ambiguous: false,
            });
        }
        if leader.is_none() && !matches!(cell.ch, ' ' | '│' | '┃' | '┆' | '║') {
            leader = Some(cell.ch);
        }
    }
    result
}

/// Test the neighbours of the whole glyph. The second cell of a wide
/// character belongs to the same highlight, not to a selection beside it.
fn is_caret(cells: &[Cell], column: usize, cell: &Cell, prompt: bool) -> bool {
    let colored = cell.background != Color::Named(NamedColor::Background);
    if !cell.attributes.inverse && !colored && !block(cell.ch) {
        return false;
    }
    let left = column.checked_sub(1).and_then(|i| cells.get(i));
    let right = cells.get(column + 1 + usize::from(cell.attributes.wide));
    let mut neighbours = left.into_iter().chain(right);
    if cell.attributes.inverse {
        // A lone reversed shortcut label (for instance "? help") does
        // not give an input position.
        return (prompt
            || cell.is_blank()
            || neighbours
                .clone()
                .any(|c| !c.is_blank() || c.attributes.wide_spacer))
            && neighbours.all(|next| !next.attributes.inverse);
    }
    // A block in a chart or a coloured space in a table is weak evidence
    // outside a prompt. Require an isolated mark at the end of actual text.
    let after_text = left.is_some_and(|c| !c.is_blank() || c.attributes.wide_spacer)
        && right.is_none_or(Cell::is_blank);
    if block(cell.ch) {
        return (prompt || after_text) && neighbours.all(|next| !block(next.ch));
    }
    colored
        && (prompt || (cell.is_blank() && after_text))
        && neighbours.all(|next| next.background != cell.background)
}
