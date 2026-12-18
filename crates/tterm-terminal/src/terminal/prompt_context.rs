//! Non-destructive prompt-line reading for password-prompt detection.
//!
//! Password-prompt checks run after every SSH output batch, outside the view's
//! render loop. Calling [`Terminal::snapshot`] there would consume Alacritty's
//! pending damage (`Damage::take` calls `term.reset_damage()`), leaving the
//! next frame with an empty damage set and blank rows on screen. Reading the
//! cursor line and its preceding lines straight from the grid avoids both the
//! full-viewport copy and the damage reset.

use alacritty_terminal::grid::{Dimensions as _, Grid, Row};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell as AnsiCell, Flags};

use super::Terminal;
use crate::grid::GridSize;
use crate::grid_text;
use crate::js_text::{js_trim, utf16_len};
use crate::sudo_prompt::context::{MAX_CONTEXT_LINES, MAX_SCAN_ROWS};
use crate::sudo_prompt::{MAX_PROMPT_CHARS, PromptLineContext};

impl Terminal {
    /// Reads the cursor line and the non-empty logical lines immediately above
    /// it without copying the full viewport or consuming the grid's damage.
    pub fn prompt_context(&self) -> PromptLineContext {
        let state = self.state.lock();
        let grid = state.term.grid();
        let top_line = -i32::try_from(grid.history_size()).unwrap_or(i32::MAX);
        let cursor = grid.cursor.point;
        // A cursor waiting to wrap sits past its last column, so the row still
        // holds the character at `cursor.column` that the prompt ends with.
        let cursor_end = if grid.cursor.input_needs_wrap {
            cursor.column.0.saturating_add(1)
        } else {
            cursor.column.0
        };
        let (line, top_row) = read_cursor_logical_line(grid, top_line, cursor.line.0, cursor_end);
        let mut preceding_lines = Vec::new();
        let mut row = top_row;
        let mut scanned = 0;
        while row > top_line && preceding_lines.len() < MAX_CONTEXT_LINES && scanned < MAX_SCAN_ROWS
        {
            row -= 1;
            scanned += 1;
            let (logical, start_row) = read_logical_row(grid, top_line, row);
            scanned += usize::try_from(row - start_row).unwrap_or(MAX_SCAN_ROWS);
            row = start_row;
            let trimmed = js_trim(&logical);
            if !trimmed.is_empty() {
                preceding_lines.push(trimmed.to_owned());
            }
        }
        PromptLineContext {
            line,
            preceding_lines,
        }
    }

    /// Returns the cursor's visible screen row and column with the grid size.
    ///
    /// The position is read live from the grid under the lock, without copying
    /// the viewport or consuming pending damage, so an overlay follows output
    /// in the same frame. It returns `None` when the viewport is scrolled back
    /// far enough that the cursor row is below it.
    pub fn cursor_screen_position(&self) -> Option<(usize, usize, GridSize)> {
        let state = self.state.lock();
        let grid = state.term.grid();
        let size = GridSize::new(grid.columns(), grid.screen_lines());
        let cursor = grid.cursor.point;
        let row =
            crate::snapshot::screen_row(cursor.line.0, grid.display_offset(), size.screen_lines)?;
        Some((row, cursor.column.0, size))
    }
}

fn read_cursor_logical_line(
    grid: &Grid<AnsiCell>,
    top_line: i32,
    cursor_line: i32,
    cursor_col: usize,
) -> (String, i32) {
    let mut text = row_text_prefix(&grid[Line(cursor_line)], cursor_col, true);
    let mut current_row = cursor_line;
    while current_row > top_line
        && utf16_len(&text) <= MAX_PROMPT_CHARS
        && grid_text::row_wraps(&grid[Line(current_row - 1)])
    {
        current_row -= 1;
        text = format!(
            "{}{}",
            row_text_prefix(&grid[Line(current_row)], usize::MAX, false),
            text
        );
    }
    (text, current_row)
}

fn read_logical_row(grid: &Grid<AnsiCell>, top_line: i32, row: i32) -> (String, i32) {
    let mut text = row_text_prefix(&grid[Line(row)], usize::MAX, true);
    let mut current_row = row;
    while current_row > top_line
        && utf16_len(&text) <= MAX_PROMPT_CHARS
        && grid_text::row_wraps(&grid[Line(current_row - 1)])
    {
        current_row -= 1;
        text = format!(
            "{}{}",
            row_text_prefix(&grid[Line(current_row)], usize::MAX, false),
            text
        );
    }
    (text, current_row)
}

fn row_text_prefix(row: &Row<AnsiCell>, end: usize, trim_right: bool) -> String {
    let end = end.min(row.len());
    let mut text = String::new();
    for column in 0..end {
        let cell = &row[Column(column)];
        if cell
            .flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }
        text.push(cell.c);
        if let Some(zerowidth) = cell.zerowidth() {
            text.extend(zerowidth.iter().copied());
        }
    }
    if trim_right {
        text = text.trim_end_matches([' ', '\t']).to_owned();
    }
    text
}

#[cfg(test)]
mod tests {
    use crate::damage::Damage;
    use crate::grid::{CellSize, GridSize};
    use crate::terminal::{Config, Scroll, Terminal};

    fn terminal(columns: usize, lines: usize) -> Terminal {
        Terminal::new(
            Config::default(),
            GridSize::new(columns, lines),
            CellSize::new(8, 16),
        )
    }

    #[test]
    fn prompt_context_preserves_pending_damage_for_the_next_snapshot() {
        let model = terminal(80, 24);
        // Drain initial full-screen damage so the next write produces incremental damage.
        let _ = model.snapshot();

        model.write(b"stone@host:~$ ll\r\ntotal 42\r\ndrwxr-xr-x 2 stone stone 4096 app\r\n");
        let context = model.prompt_context();
        assert_eq!(context.line, "");
        assert_eq!(
            context.preceding_lines,
            vec![
                "drwxr-xr-x 2 stone stone 4096 app",
                "total 42",
                "stone@host:~$ ll",
            ]
        );

        let frame = model.snapshot();
        assert!(
            frame.damage().is_full()
                || [0, 1, 2]
                    .iter()
                    .all(|row| frame.damage().rows().iter().any(|d| d.line == *row)),
            "reading prompt context must not consume the view's pending damage: {:?}",
            frame.damage()
        );
    }

    #[test]
    fn prompt_context_reads_wrapped_sudo_prompt_and_preceding_command() {
        let model = terminal(20, 6);
        let _ = model.snapshot();

        model.write(b"$ sudo -i\r\n[sudo] password for stone: ");
        let context = model.prompt_context();
        assert_eq!(context.line, "[sudo] password for stone:");
        assert_eq!(context.preceding_lines, vec!["$ sudo -i"]);

        let frame = model.snapshot();
        assert!(
            !matches!(frame.damage(), Damage::Rows(rows) if rows.is_empty()),
            "reading a wrapped prompt must leave damage intact for rendering"
        );
    }

    #[test]
    fn prompt_context_keeps_the_last_column_of_a_full_row() {
        let model = terminal(20, 6);
        let _ = model.snapshot();

        // Twenty characters fill the row exactly, so Alacritty leaves the
        // cursor on the last column waiting to wrap.
        model.write(b"[sudo] password for:");
        let context = model.prompt_context();
        assert_eq!(context.line, "[sudo] password for:");
        assert!(context.preceding_lines.is_empty());
    }

    #[test]
    fn cursor_screen_position_reads_live_output_without_consuming_damage() {
        let model = terminal(80, 24);
        let _ = model.snapshot();

        model.write(b"hello\r\nwor");
        assert_eq!(
            model.cursor_screen_position(),
            Some((1, 3, GridSize::new(80, 24)))
        );
        let frame = model.snapshot();
        assert!(
            !matches!(frame.damage(), Damage::Rows(rows) if rows.is_empty()),
            "reading the cursor position must leave pending damage intact"
        );

        model.write(b"\r\n");
        for index in 0..30 {
            model.write(format!("line-{index:02}\r\n").as_bytes());
        }
        model.scroll(Scroll::Delta(1));
        assert_eq!(
            model.cursor_screen_position(),
            None,
            "scrolling back puts the cursor below the viewport"
        );
    }
}
