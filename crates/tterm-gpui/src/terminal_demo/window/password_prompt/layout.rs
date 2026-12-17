//! Where the password feedback and the saved-password bar go.
//!
//! Ported from `passwordPromptLayout.ts`. The cursor's own cell comes from the
//! terminal view, while the reference measures the cell after it, so [`after_cursor`] is
//! the one conversion every caller here makes first.

use tterm_terminal_view::view::cursor_box::CursorCellBox;

/// Cells the key icon and the gap after it take.
const ICON_CELLS: usize = 2;

/// Cells beside the cursor the stars need before they move off its row.
const MIN_INLINE_MARKS: usize = 8;

/// Cells a floating chip's padding takes, half on each side.
const CHIP_PADDING_CELLS: usize = 1;

/// Gap between the saved-password bar and the surface's edges.
pub(super) const PROMPT_BAR_INSET: f32 = 12.0;

const MAX_BAR_WIDTH: f32 = 480.0;
pub(super) const PROMPT_BAR_HEIGHT: f32 = 62.0;

/// Placement and painting must agree on how much space the actions occupy.
pub(super) struct PromptBarSize {
    pub width: f32,
    pub height: f32,
    pub stacked: bool,
}

pub(super) fn prompt_bar_size(content_width: f32, rejected: bool) -> PromptBarSize {
    let width = (content_width - 2.0 * PROMPT_BAR_INSET).clamp(0.0, MAX_BAR_WIDTH);
    let stacked = !rejected && width < 440.0;
    PromptBarSize {
        width,
        height: if stacked { 98.0 } else { PROMPT_BAR_HEIGHT },
        stacked,
    }
}

/// A rectangle within the terminal surface, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct SurfaceRect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

/// Where the feedback for a password prompt goes and what it shows.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct FeedbackLayout {
    /// On a chip of its own on the next row, because the cursor's row has no
    /// room left for it.
    pub floating: bool,
    pub left: f32,
    pub top: f32,
    /// Width in cells the feedback may take, a chip's padding included.
    pub cells: usize,
    /// What follows the icon: the stars, or a notice in their place.
    pub text: String,
    /// Whether `text` is a notice rather than the stars.
    pub notice: bool,
}

/// Which corner of the surface the saved-password bar takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PromptBarPlacement {
    BottomRight,
    TopRight,
}

/// The cursor's cell moved to the cell after it, as `useCursorCellBox.ts` names it.
pub(super) fn after_cursor(cursor: CursorCellBox) -> CursorCellBox {
    CursorCellBox {
        left: cursor.left + cursor.cell_width,
        col: (cursor.col + 1).min(cursor.columns),
        cells_left: cursor.cells_left.saturating_sub(1),
        ..cursor
    }
}

/// Whether `character` takes two terminal cells, as East Asian wide characters do.
///
/// The ranges are the ones `passwordPromptLayout.ts` lists in its `WIDE_CHAR`
/// expression, written out because the terminal crate's `regress` has no Unicode property
/// escapes.
fn is_wide(character: char) -> bool {
    matches!(
        character,
        '\u{1100}'..='\u{115f}'
            | '\u{2e80}'..='\u{a4cf}'
            | '\u{ac00}'..='\u{d7a3}'
            | '\u{f900}'..='\u{faff}'
            | '\u{fe30}'..='\u{fe4f}'
            | '\u{ff00}'..='\u{ff60}'
            | '\u{ffe0}'..='\u{ffe6}'
    )
}

/// How many terminal cells `text` occupies.
pub(super) fn text_cells(text: &str) -> usize {
    text.chars()
        .map(|character| if is_wide(character) { 2 } else { 1 })
        .sum()
}

/// A star per typed character, or as many stars as fit behind an ellipsis.
fn marks_for(typed: usize, room: usize) -> String {
    if typed > room {
        format!("…{}", "*".repeat(room.saturating_sub(1)))
    } else {
        "*".repeat(typed)
    }
}

fn text_for(typed: Option<usize>, notice: Option<&str>, room: usize) -> String {
    notice
        .map(str::to_owned)
        .unwrap_or_else(|| marks_for(typed.unwrap_or(0), room))
}

/// Lays out the key and stars, or a notice, after the cursor.
///
/// `cursor` is the cell after the terminal cursor, as [`after_cursor`] returns it. Near
/// the end of the row, where the feedback would be cut off at the term's
/// edge, it moves onto a chip on the row above, or below when the cursor is
/// on the first row. The cursor stays put while a password is typed, so the
/// stars keep their place for the whole prompt.
pub(super) fn feedback_layout(
    cursor: CursorCellBox,
    typed: Option<usize>,
    notice: Option<&str>,
) -> FeedbackLayout {
    let needed = match (notice, typed) {
        (Some(notice), _) => text_cells(notice),
        (None, Some(_)) => MIN_INLINE_MARKS,
        (None, None) => 0,
    };
    let inline_room = cursor.cells_left.saturating_sub(ICON_CELLS);
    if inline_room >= needed {
        return FeedbackLayout {
            floating: false,
            left: cursor.left,
            top: cursor.top,
            cells: cursor.cells_left,
            text: text_for(typed, notice, inline_room),
            notice: notice.is_some(),
        };
    }
    let row_right = cursor.left + cursor.cells_left as f32 * cursor.cell_width;
    let row_left = cursor.content_left;
    let row_cells = row_width_cells(row_right, row_left, cursor.cell_width);
    let text = text_for(
        typed,
        notice,
        row_cells.saturating_sub(ICON_CELLS + CHIP_PADDING_CELLS),
    );
    let cells = row_cells.min(ICON_CELLS + text_cells(&text) + CHIP_PADDING_CELLS);
    // It starts over the cursor, pulled left as far as it must to end within
    // the row.
    let left = row_left
        .max((cursor.left - cursor.cell_width).min(row_right - cells as f32 * cursor.cell_width));
    let top = if cursor.top >= cursor.cell_height {
        cursor.top - cursor.cell_height
    } else {
        cursor.top + cursor.cell_height
    };
    FeedbackLayout {
        floating: true,
        left,
        top,
        cells,
        text,
        notice: notice.is_some(),
    }
}

/// How many cells the row from `left` to `right` holds.
fn row_width_cells(right: f32, left: f32, cell_width: f32) -> usize {
    if cell_width <= 0.0 {
        return 0;
    }
    let cells = ((right - left) / cell_width).round();
    if cells <= 0.0 { 0 } else { cells as usize }
}

/// Where the user reads the prompt and looks for feedback: the prompt line
/// through the key after the cursor, and a floating chip if there is one.
pub(super) fn prompt_input_rect(cursor: CursorCellBox, feedback: &FeedbackLayout) -> SurfaceRect {
    let line = SurfaceRect {
        left: cursor.content_left,
        top: cursor.top,
        right: cursor.left + ICON_CELLS as f32 * cursor.cell_width,
        bottom: cursor.top + cursor.cell_height,
    };
    if !feedback.floating {
        return line;
    }
    SurfaceRect {
        left: line.left.min(feedback.left),
        top: line.top.min(feedback.top),
        right: line
            .right
            .max(feedback.left + feedback.cells as f32 * cursor.cell_width),
        bottom: line.bottom.max(feedback.top + cursor.cell_height),
    }
}

fn overlaps(a: SurfaceRect, b: SurfaceRect) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

/// Keeps the saved-password bar in the bottom-right corner unless it would
/// cover the prompt line, which in a narrow pane it often does; then it moves
/// to the top-right corner. It stays at the bottom when the top would cover
/// the line too, as in a pane only a few rows tall.
pub(super) fn prompt_bar_placement(
    cursor: CursorCellBox,
    typed: usize,
    bar: &PromptBarSize,
) -> PromptBarPlacement {
    let box_after = after_cursor(cursor);
    let input = prompt_input_rect(box_after, &feedback_layout(box_after, Some(typed), None));
    let surface = SurfaceRect {
        left: cursor.content_left,
        top: cursor.content_top,
        right: cursor.content_left + cursor.content_width,
        bottom: cursor.content_top + cursor.content_height,
    };
    let right = surface.right - PROMPT_BAR_INSET;
    let left = right - bar.width;
    let at_bottom = SurfaceRect {
        left,
        right,
        top: surface.bottom - PROMPT_BAR_INSET - bar.height,
        bottom: surface.bottom - PROMPT_BAR_INSET,
    };
    let at_top = SurfaceRect {
        left,
        right,
        top: surface.top + PROMPT_BAR_INSET,
        bottom: surface.top + PROMPT_BAR_INSET + bar.height,
    };
    if overlaps(at_bottom, input) && !overlaps(at_top, input) {
        PromptBarPlacement::TopRight
    } else {
        PromptBarPlacement::BottomRight
    }
}
