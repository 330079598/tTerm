//! Reading retained grid rows as the text the interface shows.
//!
//! xterm's `translateToString` is the reference for this conversion: a row is
//! its cells' characters, a wide character's placeholder column draws nothing,
//! a zero-width cluster keeps its marks after the base character, and trailing
//! blanks are dropped on request.
//!
//! The two terminals disagree about where a wrapped row is marked. Alacritty
//! sets [`Flags::WRAPLINE`] on the last cell of the row that continues on the
//! next one, while xterm's `isWrapped` belongs to the continuation row.
//! Every conversion between the two conventions lives here.

use alacritty_terminal::grid::Row;
use alacritty_terminal::index::Column;
use alacritty_terminal::term::cell::{Cell as AnsiCell, Flags};

/// The row's text, its trailing blanks removed when `trim_right` is set.
pub(crate) fn row_text(row: &Row<AnsiCell>, trim_right: bool) -> String {
    let mut text = String::with_capacity(row.len());
    let mut content_end = 0;
    for column in 0..row.len() {
        let cell = &row[Column(column)];
        if is_spacer(cell) {
            continue;
        }
        text.push(cell.c);
        for &character in cell.zerowidth().unwrap_or_default() {
            text.push(character);
        }
        if !is_blank(cell) {
            content_end = text.len();
        }
    }
    if trim_right {
        text.truncate(content_end);
    }
    text
}

/// Whether the row continues on the next one, in Alacritty's convention.
pub(crate) fn row_wraps(row: &Row<AnsiCell>) -> bool {
    row.len()
        .checked_sub(1)
        .is_some_and(|last| row[Column(last)].flags.contains(Flags::WRAPLINE))
}

/// One cell's text, or an empty string for a blank or placeholder cell.
pub(crate) fn cell_text(cell: &AnsiCell) -> String {
    if is_spacer(cell) || is_blank(cell) {
        return String::new();
    }
    let mut text = String::with_capacity(1);
    text.push(cell.c);
    for &character in cell.zerowidth().unwrap_or_default() {
        text.push(character);
    }
    text
}

fn is_spacer(cell: &AnsiCell) -> bool {
    cell.flags
        .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
}

fn is_blank(cell: &AnsiCell) -> bool {
    cell.c == ' ' && cell.zerowidth().is_none_or(<[char]>::is_empty)
}
