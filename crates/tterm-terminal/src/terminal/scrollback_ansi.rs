//! Display-only ANSI text for restart snapshots.
//!
//! The export is the retained history and the visible primary grid as
//! characters, with SGR sequences generated from the cells' stored colors and
//! attributes. Foreground and background colors are emitted as ANSI named
//! colors (including bright), 256-color indexes or 24-bit RGB; bold, dim and
//! inverse are preserved. Raw PTY bytes, hyperlinks and modes are never
//! copied. Unstyled cells keep exactly the bytes of the older plain-text
//! snapshot, so a caller can switch formats without changing ordinary output.

use std::fmt::Write as _;

use alacritty_terminal::grid::{Dimensions, Grid, Row};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::{Cell as AnsiCell, Flags};
use alacritty_terminal::vte::ansi::{Color as AnsiColor, NamedColor as AnsiNamedColor};

use super::Terminal;
use crate::color::{Color, NamedColor};
use crate::grid_text;

impl Terminal {
    /// Serializes the retained history and primary screen for a restart.
    ///
    /// The whole grid is read while the model lock is held. A session on the
    /// alternate screen returns an empty string because its primary content
    /// cannot describe what the program drew.
    ///
    /// Logical lines end with CRLF, a wrapped row continues the line, and the
    /// top of the retained history comes first. SGR is generated only for
    /// foreground and background colors plus bold, dim and inverse; see the
    /// module documentation for the supported forms.
    pub fn scrollback_snapshot_ansi(&self) -> String {
        let state = self.state.lock();
        if state.term.mode().contains(TermMode::ALT_SCREEN) {
            return String::new();
        }
        serialize(state.term.grid())
    }
}

/// Serializes every retained row, with the same logical layout as
/// [`super::Terminal::buffer_text`].
fn serialize(grid: &Grid<AnsiCell>) -> String {
    let history = i64::try_from(grid.history_size()).unwrap_or(i64::MAX);
    let lines_range = grid.topmost_line().0..=grid.bottommost_line().0;
    let mut lines = Vec::new();
    let mut logical = String::new();
    let mut painter = Painter::default();
    for retained in 0..grid.total_lines() {
        let absolute = i64::try_from(retained)
            .ok()
            .and_then(|index| index.checked_sub(history))
            .and_then(|line| i32::try_from(line).ok());
        let Some(absolute) = absolute.filter(|line| lines_range.contains(line)) else {
            break;
        };
        let row = &grid[Line(absolute)];
        let continues = grid_text::row_wraps(row);
        let end = row_end(row, continues);
        painter.row(&mut logical, row, end);
        if !continues {
            painter.reset(&mut logical);
            lines.push(std::mem::take(&mut logical));
        }
    }
    if !logical.is_empty() {
        painter.reset(&mut logical);
        lines.push(logical);
    }
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    if lines.is_empty() {
        return String::new();
    }
    let mut text = lines.join("\r\n");
    text.push_str("\r\n");
    text
}

/// The columns worth writing for one row.
///
/// A wrapped row keeps its whole width because the line continues on the next
/// row. A hard row stops after the last visible cell; a blank cell is visible
/// only when its background or inverse attribute paints something.
fn row_end(row: &Row<AnsiCell>, wrapped: bool) -> usize {
    if wrapped {
        return row.len();
    }
    let mut end = 0;
    for column in 0..row.len() {
        let cell = &row[Column(column)];
        if is_spacer(cell) {
            continue;
        }
        if !is_blank(cell) || has_blank_appearance(cell) {
            end = column + 1;
        }
    }
    end
}

fn is_spacer(cell: &AnsiCell) -> bool {
    cell.flags
        .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
}

fn is_blank(cell: &AnsiCell) -> bool {
    cell.c == ' ' && cell.zerowidth().is_none_or(<[char]>::is_empty)
}

/// Whether a blank cell still paints a rectangle.
fn has_blank_appearance(cell: &AnsiCell) -> bool {
    !matches!(cell.bg, AnsiColor::Named(AnsiNamedColor::Background))
        || cell.flags.contains(Flags::INVERSE)
}

/// Emits style changes and cell text into one logical line.
#[derive(Default)]
struct Painter {
    active: Option<Style>,
}

impl Painter {
    fn row(&mut self, out: &mut String, row: &Row<AnsiCell>, end: usize) {
        for column in 0..end {
            let cell = &row[Column(column)];
            if is_spacer(cell) {
                continue;
            }
            self.apply(out, Style::from_cell(cell));
            // Alacritty records a tab as a literal HT marker in the cell where
            // the tab starts. The import parser does not move on HT, so one
            // space keeps the marker cell and every later column in place.
            out.push(if cell.c == '\t' { ' ' } else { cell.c });
            if let Some(marks) = cell.zerowidth() {
                out.extend(marks.iter().copied());
            }
        }
    }

    fn apply(&mut self, out: &mut String, style: Style) {
        if self.active == Some(style) {
            return;
        }
        self.reset(out);
        if !style.is_default() {
            style.write_sgr(out);
            self.active = Some(style);
        }
    }

    fn reset(&mut self, out: &mut String) {
        if self.active.is_some() {
            out.push_str("\x1b[0m");
            self.active = None;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Style {
    foreground: Color,
    background: Color,
    bold: bool,
    dim: bool,
    inverse: bool,
}

impl Style {
    fn from_cell(cell: &AnsiCell) -> Self {
        Self {
            foreground: cell.fg.into(),
            background: cell.bg.into(),
            bold: cell.flags.contains(Flags::BOLD),
            dim: cell.flags.contains(Flags::DIM),
            inverse: cell.flags.contains(Flags::INVERSE),
        }
    }

    fn is_default(self) -> bool {
        self.foreground == Color::Named(NamedColor::Foreground)
            && self.background == Color::Named(NamedColor::Background)
            && !self.bold
            && !self.dim
            && !self.inverse
    }

    /// Writes a complete SGR for this style. The caller resets first.
    fn write_sgr(self, out: &mut String) {
        out.push_str("\x1b[");
        let mut first = true;
        if self.bold {
            push_code(out, &mut first, 1);
        }
        if self.dim {
            push_code(out, &mut first, 2);
        }
        if self.inverse {
            push_code(out, &mut first, 7);
        }
        if self.foreground != Color::Named(NamedColor::Foreground) {
            write_foreground(out, &mut first, self.foreground);
        }
        if self.background != Color::Named(NamedColor::Background) {
            write_background(out, &mut first, self.background);
        }
        out.push('m');
    }
}

fn write_foreground(out: &mut String, first: &mut bool, color: Color) {
    match color {
        Color::Named(named) => push_code(out, first, named_foreground(named)),
        Color::Indexed(index) => {
            push_code(out, first, 38);
            push_code(out, first, 5);
            push_code(out, first, u16::from(index));
        }
        Color::Spec(rgb) => {
            push_code(out, first, 38);
            push_code(out, first, 2);
            push_code(out, first, u16::from(rgb.r));
            push_code(out, first, u16::from(rgb.g));
            push_code(out, first, u16::from(rgb.b));
        }
    }
}

fn write_background(out: &mut String, first: &mut bool, color: Color) {
    match color {
        Color::Named(named) => push_code(out, first, named_background(named)),
        Color::Indexed(index) => {
            push_code(out, first, 48);
            push_code(out, first, 5);
            push_code(out, first, u16::from(index));
        }
        Color::Spec(rgb) => {
            push_code(out, first, 48);
            push_code(out, first, 2);
            push_code(out, first, u16::from(rgb.r));
            push_code(out, first, u16::from(rgb.g));
            push_code(out, first, u16::from(rgb.b));
        }
    }
}

/// The SGR code for one named foreground color.
///
/// The base and bright ANSI names map to their standard codes. The special
/// theme colors have no ANSI equivalent, so the dim variants use their base
/// color and the remaining names use the default foreground.
fn named_foreground(named: NamedColor) -> u16 {
    use NamedColor::*;
    match named {
        Black | DimBlack => 30,
        Red | DimRed => 31,
        Green | DimGreen => 32,
        Yellow | DimYellow => 33,
        Blue | DimBlue => 34,
        Magenta | DimMagenta => 35,
        Cyan | DimCyan => 36,
        White | DimWhite => 37,
        BrightBlack => 90,
        BrightRed => 91,
        BrightGreen => 92,
        BrightYellow => 93,
        BrightBlue => 94,
        BrightMagenta => 95,
        BrightCyan => 96,
        BrightWhite => 97,
        Foreground | BrightForeground | DimForeground | Background | Cursor => 39,
    }
}

/// The SGR code for one named background color.
///
/// It follows [`named_foreground`], with the special theme colors using the
/// default background where ANSI has no equivalent.
fn named_background(named: NamedColor) -> u16 {
    use NamedColor::*;
    match named {
        Black | DimBlack => 40,
        Red | DimRed => 41,
        Green | DimGreen => 42,
        Yellow | DimYellow => 43,
        Blue | DimBlue => 44,
        Magenta | DimMagenta => 45,
        Cyan | DimCyan => 46,
        White | DimWhite => 47,
        BrightBlack => 100,
        BrightRed => 101,
        BrightGreen => 102,
        BrightYellow => 103,
        BrightBlue => 104,
        BrightMagenta => 105,
        BrightCyan => 106,
        BrightWhite => 107,
        Background | Foreground | BrightForeground | DimForeground | Cursor => 49,
    }
}

fn push_code(out: &mut String, first: &mut bool, code: u16) {
    if !*first {
        out.push(';');
    }
    *first = false;
    let _ = write!(out, "{code}");
}

#[cfg(test)]
mod tests;
