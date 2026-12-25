//! Whole-terminal actions: recovering a garbled screen, clearing what the
//! model holds, and exporting it as text.

use alacritty_terminal::grid::{Dimensions, Scroll as AnsiScroll};
use alacritty_terminal::index::Line;
use alacritty_terminal::term::TermMode;
use alacritty_terminal::vte::ansi::{ClearMode, Handler};

use super::{Scroll, State, Terminal};
use crate::grid_text;
use crate::mouse_reporting::MOUSE_REPORTING_OFF;

/// Leaves the alternate screen, so the normal screen and its history show.
const LEAVE_ALTERNATE_SCREEN: &[u8] = b"\x1b[?1049l";

/// DECSTR, the soft terminal reset, and the state it resets that the pinned
/// parser does not understand.
///
/// The frontend writes `CSI ! p` and lets xterm reset the character sets,
/// the attributes, the modes, the scroll region and the cursor visibility.
/// The pinned `vte` has no handler for DECSTR, and Alacritty's own reset,
/// which RIS reaches as well, clears the grid and drops its history. A soft
/// reset must keep both, so the sequence spells out the same resets with
/// sequences the parser does understand; `CSI ! p` itself stays for parity
/// with the frontend.
const SOFT_RESET: &[u8] = b"\x1b[!p\
\x1b[?25h\x1b[0 q\x1b[0m\x1b[59m\x1b]8;;\x07\
\x1b[4l\x1b[?1l\x1b>\x1b[?5l\x1b[?2004l\x1b[?1004l\
\x1b[?6l\x1b[?7h\x1b[r\
\x1b(B\x1b)B\x0f";

impl Terminal {
    /// Recovers a terminal left garbled by stray control sequences.
    ///
    /// Mirrors `resetTerminalState`: it leaves the alternate screen when one
    /// is active, resets what a program can leave behind, and turns mouse
    /// reporting off. Unlike a full reset it keeps the normal screen, the
    /// scrollback and the cursor's position, which is what makes it safe to
    /// use after `cat` printed a binary file.
    pub fn soft_reset(&self) {
        // Leaving the alternate screen restores the normal screen's saved
        // cursor, so it has to happen before that position is read and kept.
        let alternate = {
            let state = self.state.lock();
            state.term.mode().contains(TermMode::ALT_SCREEN)
        };
        if alternate {
            self.write(LEAVE_ALTERNATE_SCREEN);
        }
        let (line, column) = {
            let state = self.state.lock();
            let point = state.term.grid().cursor.point;
            (point.line.0, point.column.0)
        };
        let mut bytes = Vec::with_capacity(SOFT_RESET.len() + MOUSE_REPORTING_OFF.len());
        bytes.extend_from_slice(SOFT_RESET);
        bytes.extend_from_slice(MOUSE_REPORTING_OFF);
        self.write(&bytes);
        // `CSI r` homes the cursor in Alacritty, while xterm's soft reset
        // leaves it alone, so the position the screen was left at is put back.
        let mut state = self.state.lock();
        Handler::goto(&mut state.term, line, column);
        drop(state);
        self.scroll(Scroll::Bottom);
    }

    /// Clears the scrollback and the visible screen.
    ///
    /// Mirrors `clearTerminalHistory`: the terminal's own clear followed
    /// by the scrollback release. Alacritty's `ED 2` scrolls the non-empty
    /// viewport rows into the history while it clears them, so the
    /// saved-history clear follows it; the frontend writes the two the other
    /// way round only because xterm erases the viewport in place. The cached
    /// rows are freed the same way the session's history release frees them.
    ///
    /// Like xterm's `ED 3`, this clears the active grid: while a full-screen
    /// program has the alternate screen, the hidden main history is left for
    /// the shell it returns to.
    pub fn clear_history(&self) {
        let mut state = self.state.lock();
        let State {
            term,
            command_marks,
            word_selection,
            word_drag,
            scrollback_generation,
            scrollback_evictions,
            content_version,
            ..
        } = &mut *state;
        Handler::clear_screen(&mut *term, ClearMode::All);
        Handler::clear_screen(&mut *term, ClearMode::Saved);
        term.grid_mut().truncate();
        Handler::goto(&mut *term, 0, 0);
        term.scroll_display(AnsiScroll::Bottom);
        term.selection = None;
        *word_selection = false;
        *word_drag = None;
        command_marks.dispose_markers();
        *scrollback_generation = scrollback_generation.wrapping_add(1);
        *scrollback_evictions = scrollback_evictions.wrapping_add(1);
        *content_version = content_version.wrapping_add(1);
    }

    /// The whole buffer as text: history, screen, and the rows they wrap.
    ///
    /// Mirrors `terminalBufferText`. A wrapped row keeps its trailing blanks,
    /// because the line continues on the next row, and only the last row of a
    /// logical line is trimmed. Trailing blank lines are dropped and a single
    /// newline ends the text, so an empty terminal exports nothing at all.
    pub fn buffer_text(&self) -> String {
        let state = self.state.lock();
        let grid = state.term.grid();
        let history = i64::try_from(grid.history_size()).unwrap_or(i64::MAX);
        let lines_range = grid.topmost_line().0..=grid.bottommost_line().0;
        let mut lines = Vec::new();
        let mut logical = String::new();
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
            logical.push_str(&grid_text::row_text(row, !continues));
            if !continues {
                lines.push(std::mem::take(&mut logical));
            }
        }
        if !logical.is_empty() {
            lines.push(logical);
        }
        while lines.last().is_some_and(String::is_empty) {
            lines.pop();
        }
        if lines.is_empty() {
            return String::new();
        }
        let mut text = lines.join("\n");
        text.push('\n');
        text
    }

    /// Sets the viewport's display offset directly under the model lock.
    ///
    /// A pointer drag can deliver several moves between two frames, and every
    /// move is a relative scroll. Comparing the requested offset with the one
    /// the grid holds right now, rather than with the frame the view last
    /// drew, stops those moves from stacking stale deltas and leaving the
    /// viewport somewhere the pointer never was.
    pub fn scroll_to_offset(&self, offset: usize) -> bool {
        let mut state = self.state.lock();
        let history = state.term.history_size();
        let target = offset.min(history);
        let current = state.term.grid().display_offset();
        if target == current {
            return false;
        }
        let scroll = if target == 0 {
            AnsiScroll::Bottom
        } else if target == history {
            AnsiScroll::Top
        } else {
            let delta =
                (target as i64 - current as i64).clamp(i64::from(i32::MIN), i64::from(i32::MAX));
            AnsiScroll::Delta(delta as i32)
        };
        state.term.scroll_display(scroll);
        true
    }
}
