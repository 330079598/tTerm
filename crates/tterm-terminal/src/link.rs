//! The link under the pointer: an OSC 8 hyperlink or a URL the text shows.
//!
//! Two rules decide what a click opens. An OSC 8 hyperlink the program set
//! wins over the text it covers, because that text may be a label for
//! somewhere else; a hyperlink whose URI is not safe is ignored entirely
//! instead of falling back to the label, so a spoofed link cannot be opened
//! by accident. Everything else is a URL found in the text of the logical
//! line under the pointer, using Alacritty's expression and
//! trailing-punctuation rules from [`crate::hint`].
//!
//! Only `http`, `https` and `mailto` links are reported. [`crate::hint`]
//! keeps recognizing every scheme Alacritty does, because a user may still
//! want to copy a `file:` or `git://` hint; handing one of those to the
//! operating system is what [`is_safe_link_uri`] stops.
//!
//! A link is reported in absolute grid coordinates, the same as a hint, so
//! the view can compare it with the pointer cell and with a selection.

use std::sync::OnceLock;

use regex::Regex;

use crate::cell::{Cell, Hyperlink};
use crate::grid::{GridPoint, GridRange};
use crate::snapshot::{Row, Snapshot};

/// What produced a link.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LinkKind {
    /// An OSC 8 hyperlink the program set on the cells.
    Osc8,
    /// A URL recognized in the text under the pointer.
    Url,
}

/// A link under the pointer, in absolute grid coordinates.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TerminalLink {
    /// The cells the link covers, both ends included.
    pub range: GridRange,
    /// The URI a click opens.
    pub uri: String,
    /// Whether the program set the URI or the text contained it.
    pub kind: LinkKind,
}

/// Whether `uri` is a link the operating system may be asked to open.
///
/// Only `http`, `https` and `mailto` are allowed, and the scheme is matched
/// case-insensitively because programs print `HTTPS://` too. Everything
/// else — `javascript:`, `file:`, `data:`, `vbscript:`, `cmd:`, `ssh:`,
/// `ftp:` and the rest — is refused: a terminal prints what a remote program
/// tells it to, so a link is not proof of where it goes. Control characters
/// and whitespace are refused anywhere in the URI so it cannot smuggle a
/// second argument or a line break to the handler, and a leading `-` is
/// refused so `open` or `xdg-open` cannot read the URI as one of its own
/// flags.
pub fn is_safe_link_uri(uri: &str) -> bool {
    if uri.is_empty() || uri.starts_with('-') {
        return false;
    }
    if uri
        .chars()
        .any(|character| character.is_control() || character.is_whitespace())
    {
        return false;
    }
    let Some((scheme, rest)) = split_scheme(uri) else {
        return false;
    };
    // A mail address is the whole remainder; a URL needs a host to open.
    if scheme == "mailto" {
        return !rest.is_empty();
    }
    !host(rest).is_empty()
}

/// The link under `point`, if a cell there belongs to one.
///
/// The point is an absolute grid coordinate, so a viewport scrolled back into
/// the history works the same as one showing the newest output. A click on
/// the placeholder column of a wide character reports the character before
/// it, and the returned range covers both columns.
pub fn link_at(snapshot: &Snapshot, point: GridPoint) -> Option<TerminalLink> {
    let row_index = snapshot.screen_row(point.line)?;
    let row = snapshot.row(row_index)?;
    let cell = row.cell(point.column)?;
    let column = if cell.attributes.wide_spacer && point.column > 0 {
        point.column - 1
    } else {
        point.column
    };
    // An unsafe hyperlink ends the search here: the text it covers is a
    // label for somewhere the program did not name truthfully, so treating
    // that text as a URL would open a link the user did not see.
    match row.cell(column)?.hyperlink.as_ref() {
        Some(hyperlink) => hyperlink_at(snapshot, row_index, column, hyperlink),
        None => url_at(snapshot, point),
    }
}

/// Splits a whitelisted scheme off the front of `uri`.
///
/// The comparison is case-insensitive and works on a byte prefix, which is
/// why it goes through [`str::get`]: a non-ASCII URI must not panic here.
fn split_scheme(uri: &str) -> Option<(&'static str, &str)> {
    const SCHEMES: [(&str, &str); 3] = [
        ("https://", "https"),
        ("http://", "http"),
        ("mailto:", "mailto"),
    ];
    for (prefix, name) in SCHEMES {
        let Some(candidate) = uri.get(..prefix.len()) else {
            continue;
        };
        if candidate.eq_ignore_ascii_case(prefix) {
            return Some((name, uri.get(prefix.len()..)?));
        }
    }
    None
}

/// The authority part of a URL: everything before the path, query or
/// fragment.
///
/// `https://` and `http:///path` have no host, so handing them to the
/// operating system would open a blank window at best.
fn host(rest: &str) -> &str {
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    rest.get(..end).unwrap_or_default()
}

/// Builds the link an OSC 8 hyperlink covers, if its URI is safe to open.
fn hyperlink_at(
    snapshot: &Snapshot,
    row_index: usize,
    column: usize,
    hyperlink: &Hyperlink,
) -> Option<TerminalLink> {
    if !is_safe_link_uri(hyperlink.uri()) {
        return None;
    }
    let (start_row, start_column) = expand_start(snapshot, row_index, column, hyperlink)?;
    let (end_row, end_column) = expand_end(snapshot, row_index, column, hyperlink)?;
    Some(TerminalLink {
        range: GridRange::new(
            GridPoint::new(snapshot.grid_line(start_row)?, start_column),
            GridPoint::new(snapshot.grid_line(end_row)?, end_column),
        ),
        uri: hyperlink.uri().to_string(),
        kind: LinkKind::Osc8,
    })
}

/// Whether `cell` continues `hyperlink`.
///
/// Both the identifier and the URI have to match: a program may reuse one
/// identifier for several links, and two separate OSC 8 runs with the same
/// identifier are still the same link.
fn same_link(cell: &Cell, hyperlink: &Hyperlink) -> bool {
    cell.hyperlink.as_ref() == Some(hyperlink)
}

/// The first cell of the hyperlink that covers `(row_index, column)`.
fn expand_start(
    snapshot: &Snapshot,
    row_index: usize,
    column: usize,
    hyperlink: &Hyperlink,
) -> Option<(usize, usize)> {
    let mut row_index = row_index;
    let mut column = column;
    loop {
        if column > 0 {
            let row = snapshot.row(row_index)?;
            if row
                .cell(column - 1)
                .is_some_and(|cell| same_link(cell, hyperlink))
            {
                column -= 1;
                continue;
            }
        }
        // A link may continue across a soft wrap, but only from the first
        // column of a row and only when the previous row wrapped into it.
        if column == 0 {
            let Some(previous) = row_index.checked_sub(1) else {
                break;
            };
            let row = snapshot.row(previous)?;
            let continues = row.len().checked_sub(1).is_some_and(|last| {
                row.cell(last)
                    .is_some_and(|cell| cell.attributes.wrapline && same_link(cell, hyperlink))
            });
            if !continues {
                break;
            }
            row_index = previous;
            column = row.len() - 1;
            continue;
        }
        break;
    }
    Some((row_index, column))
}

/// The last cell of the hyperlink that covers `(row_index, column)`.
fn expand_end(
    snapshot: &Snapshot,
    row_index: usize,
    column: usize,
    hyperlink: &Hyperlink,
) -> Option<(usize, usize)> {
    let mut row_index = row_index;
    let mut column = column;
    loop {
        let row = snapshot.row(row_index)?;
        if column + 1 < row.len() {
            if row
                .cell(column + 1)
                .is_some_and(|cell| same_link(cell, hyperlink))
            {
                column += 1;
                continue;
            }
            break;
        }
        // The link continues onto the next row only when this row wraps.
        if !row
            .cell(column)
            .is_some_and(|cell| cell.attributes.wrapline)
        {
            break;
        }
        let next = snapshot.row(row_index + 1)?;
        if !next.cell(0).is_some_and(|cell| same_link(cell, hyperlink)) {
            break;
        }
        row_index += 1;
        column = 0;
    }
    // The placeholder column after a wide character belongs to that
    // character visually, so underlining has to cover both columns even when
    // the placeholder itself does not carry the hyperlink.
    let row = snapshot.row(row_index)?;
    let wide = row.cell(column).is_some_and(|cell| cell.attributes.wide)
        && row
            .cell(column + 1)
            .is_some_and(|cell| cell.attributes.wide_spacer);
    Some((row_index, if wide { column + 1 } else { column }))
}

/// The URL under `point` on the logical line that contains its row.
fn url_at(snapshot: &Snapshot, point: GridPoint) -> Option<TerminalLink> {
    let row_index = snapshot.screen_row(point.line)?;
    let (first_row, last_row) = logical_rows(snapshot, row_index)?;
    let line = LogicalLine::from_rows(snapshot, first_row, last_row);
    url_matches(&line.text)
        .into_iter()
        .find_map(|(start, end)| {
            let link = line.link(start, end)?;
            link.range.contains(point).then_some(link)
        })
}

/// The first and last rows of the logical line that contains `row_index`.
///
/// A soft-wrapped line is one line to the user, so a URL may run across the
/// row boundary. Only the rows that carry this line are joined, never the
/// whole viewport, so the cost of a click does not grow with the window or
/// with the scrollback.
fn logical_rows(snapshot: &Snapshot, row_index: usize) -> Option<(usize, usize)> {
    let mut first = row_index;
    while first > 0 && snapshot.row(first - 1).is_some_and(soft_wraps) {
        first -= 1;
    }
    let mut last = row_index;
    while snapshot.row(last).is_some_and(soft_wraps) && snapshot.row(last + 1).is_some() {
        last += 1;
    }
    snapshot.row(first).map(|_| (first, last))
}

/// Whether `row` continues on the next row instead of ending in a newline.
fn soft_wraps(row: &Row) -> bool {
    row.cells()
        .last()
        .is_some_and(|cell| cell.attributes.wrapline)
}

/// The text of one logical line and where every character sits on the grid.
struct LogicalLine {
    text: String,
    /// For every character, its byte offset in `text`.
    offsets: Vec<usize>,
    /// For every character, the cell it was written to.
    cells: Vec<CellSpan>,
}

/// One character's cell: where it starts and the last column it covers.
#[derive(Clone, Copy)]
struct CellSpan {
    point: GridPoint,
    end_column: usize,
}

impl LogicalLine {
    /// Joins the rows of one logical line without a separator.
    fn from_rows(snapshot: &Snapshot, first_row: usize, last_row: usize) -> Self {
        let mut line = Self {
            text: String::new(),
            offsets: Vec::new(),
            cells: Vec::new(),
        };
        for row_index in first_row..=last_row {
            let Some(row) = snapshot.row(row_index) else {
                continue;
            };
            let Some(grid_line) = snapshot.grid_line(row_index) else {
                continue;
            };
            for (column, cell) in row.cells().iter().enumerate() {
                // The placeholder of a wide character draws nothing; the
                // character itself carries the coverage of both columns.
                if cell.attributes.wide_spacer || cell.attributes.leading_wide_spacer {
                    continue;
                }
                let span = CellSpan {
                    point: GridPoint::new(grid_line, column),
                    end_column: visual_end(row, column),
                };
                line.push(cell.ch, span);
                for character in cell.zerowidth.iter().flatten() {
                    line.push(*character, span);
                }
            }
        }
        line
    }

    fn push(&mut self, character: char, span: CellSpan) {
        self.offsets.push(self.text.len());
        self.cells.push(span);
        self.text.push(character);
    }

    /// The text of the character range, which is half-open.
    fn text_of(&self, start: usize, end: usize) -> Option<&str> {
        let start_byte = *self.offsets.get(start)?;
        // `end` is exclusive; when it is the last character of the line
        // there is no offsets[end], so use the string's end.
        let end_byte = if end == self.offsets.len() {
            self.text.len()
        } else {
            *self.offsets.get(end)?
        };
        self.text.get(start_byte..end_byte)
    }

    /// Builds the link for a character range, if it is safe to open.
    fn link(&self, start: usize, end: usize) -> Option<TerminalLink> {
        let text = self.text_of(start, end)?;
        if !is_safe_link_uri(text) {
            return None;
        }
        let first = self.cells.get(start)?;
        let last = self.cells.get(end.checked_sub(1)?)?;
        Some(TerminalLink {
            range: GridRange::new(
                first.point,
                GridPoint::new(last.point.line, last.end_column),
            ),
            uri: text.to_string(),
            kind: LinkKind::Url,
        })
    }
}

/// The last column a cell covers: a wide character also covers the spacer
/// cell after it.
fn visual_end(row: &Row, column: usize) -> usize {
    let wide = row.cell(column).is_some_and(|cell| cell.attributes.wide)
        && row
            .cell(column + 1)
            .is_some_and(|cell| cell.attributes.wide_spacer);
    if wide { column + 1 } else { column }
}

/// The URL schemes a click may open, matched case-insensitively.
///
/// The character class after the scheme is the one in `hint::url`: control
/// characters, angle brackets, quotes, whitespace, the `{-}` range (`{`, `|`
/// and `}`), `^`, the Powerline angle brackets, backticks and backslashes
/// end a match.
const LINK_PATTERN: &str = r#"(?i:(?:https?)://|mailto:)[^\x00-\x1F\x7F-\x9F<>"\s{-}\^⟨⟩`\\]+"#;

/// The compiled expression, or `None` if it cannot be compiled.
///
/// A constant pattern cannot fail in practice, but the crate does not panic
/// in production code, so a failure simply reports no links.
fn regex() -> Option<&'static Regex> {
    static REGEX: OnceLock<Option<Regex>> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(LINK_PATTERN).ok()).as_ref()
}

/// Finds every URL in `text`, as character-index ranges.
fn url_matches(text: &str) -> Vec<(usize, usize)> {
    let Some(regex) = regex() else {
        return Vec::new();
    };
    regex
        .find_iter(text)
        .filter_map(|found| {
            let (start, end) = trim(text, found.start(), found.end())?;
            Some((char_index(text, start), char_index(text, end)))
        })
        .collect()
}

/// Removes the characters Alacritty's post-processor removes.
///
/// This is the rule `hint::url::trim` applies, repeated here because the hint
/// module is private to its own tree: an unmatched `)` or `]` ends the
/// match, so `https://example.org/a(b)` is kept whole while the closing
/// bracket of `(https://example.org/a)` is not. Trailing `.`, `,`, `:`, `;`,
/// `?`, `!`, `(`, `[` and `'` are then trimmed.
fn trim(text: &str, start: usize, end: usize) -> Option<(usize, usize)> {
    let mut end = end;
    let mut open_parentheses = 0i32;
    let mut open_brackets = 0i32;
    for (offset, character) in text.get(start..end)?.char_indices() {
        match character {
            '(' => open_parentheses += 1,
            '[' => open_brackets += 1,
            ')' => {
                if open_parentheses == 0 {
                    end = start + offset;
                    break;
                }
                open_parentheses -= 1;
            }
            ']' => {
                if open_brackets == 0 {
                    end = start + offset;
                    break;
                }
                open_brackets -= 1;
            }
            _ => (),
        }
    }
    while let Some(last) = text.get(start..end)?.chars().next_back() {
        if matches!(last, '.' | ',' | ':' | ';' | '?' | '!' | '(' | '[' | '\'') {
            end -= last.len_utf8();
        } else {
            break;
        }
    }
    (end > start).then_some((start, end))
}

/// The character index of a byte offset in `text`.
fn char_index(text: &str, byte: usize) -> usize {
    text.get(..byte)
        .map(|prefix| prefix.chars().count())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests;
