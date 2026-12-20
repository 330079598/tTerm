//! Model-side command marks for the overview ruler.
//!
//! The parser's OSC handler does not expose OSC 133 or 633, so the model uses
//! the same bounded [`SessionReportScanner`] as the session layer and applies
//! a mark at the byte offset where Alacritty finished reading its control
//! string. The tracker itself is the existing [`CommandMarks`] state machine;
//! this module only adapts the model's grid to its viewport trait and caches
//! the read-only line list.

use std::ops::RangeInclusive;
use std::sync::Arc;

use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::grid::Scroll as AnsiScroll;
use alacritty_terminal::index::Line;
use alacritty_terminal::term::Term;
use alacritty_terminal::term::TermMode;

use crate::command_marks::{BufferLine, CommandMarkPosition, CommandMarkViewport, CommandMarks};
use crate::grid_text;
use crate::session_reports::{CommandMarkEvent, SessionReportScanner};

/// The model's implementation of the tracker's viewport.
///
/// Lines are stored from the oldest retained history row, while Alacritty
/// counts visible rows from the top of the screen and keeps history negative.
/// Adding the current history size converts one coordinate to the other; a
/// screen scroll changes both terms together, so a stored line stays on the
/// same content.
struct ModelViewport<'a, T: EventListener> {
    term: &'a mut Term<T>,
}

/// A read-only viewport for a question that cannot scroll.
///
/// The tracker asks such questions through the same trait as the scrolling
/// calls, so the scroll methods here are unreachable no-ops rather than a
/// second, weaker trait.
struct ModelReadViewport<'a, T: EventListener> {
    term: &'a Term<T>,
}

/// The number of retained history rows, in the tracker's coordinates.
fn model_history_size<T: EventListener>(term: &Term<T>) -> i64 {
    term.history_size() as i64
}

fn model_is_normal_screen<T: EventListener>(term: &Term<T>) -> bool {
    !term.mode().contains(TermMode::ALT_SCREEN)
}

fn model_cursor_line<T: EventListener>(term: &Term<T>) -> i64 {
    model_history_size(term) + term.grid().cursor.point.line.0 as i64
}

fn model_cursor_column<T: EventListener>(term: &Term<T>) -> usize {
    term.grid().cursor.point.column.0
}

fn model_viewport_line<T: EventListener>(term: &Term<T>) -> i64 {
    model_history_size(term) - term.grid().display_offset() as i64
}

/// One retained row as the tracker reads rows.
///
/// `line` counts from the oldest retained history row. `is_wrapped` is
/// xterm's `isWrapped`, which belongs to the continuation row, so it comes
/// from the row above; the oldest retained row has no visible predecessor.
fn model_line<T: EventListener>(term: &Term<T>, history: i64, line: i64) -> Option<BufferLine> {
    let grid = term.grid();
    let absolute = i32::try_from(line.checked_sub(history)?).ok()?;
    let top = grid.topmost_line().0;
    if absolute < top || absolute > grid.bottommost_line().0 {
        return None;
    }
    Some(BufferLine {
        is_wrapped: absolute > top && grid_text::row_wraps(&grid[Line(absolute - 1)]),
        text: grid_text::row_text(&grid[Line(absolute)], true),
    })
}

impl<T: EventListener> CommandMarkViewport for ModelViewport<'_, T> {
    fn is_normal_screen(&self) -> bool {
        model_is_normal_screen(self.term)
    }

    fn cursor_line(&self) -> i64 {
        model_cursor_line(self.term)
    }

    fn cursor_column(&self) -> usize {
        model_cursor_column(self.term)
    }

    fn viewport_line(&self) -> i64 {
        model_viewport_line(self.term)
    }

    fn base_line(&self) -> i64 {
        model_history_size(self.term)
    }

    fn scroll_to_line(&mut self, line: i64) {
        let history = model_history_size(self.term);
        let target = (history - line).clamp(0, history);
        let current = self.term.grid().display_offset() as i64;
        let delta = target - current;
        if delta != 0 {
            self.term.scroll_display(AnsiScroll::Delta(delta as i32));
        }
    }

    fn scroll_to_bottom(&mut self) {
        self.term.scroll_display(AnsiScroll::Bottom);
    }
}

impl<T: EventListener> CommandMarkViewport for ModelReadViewport<'_, T> {
    fn is_normal_screen(&self) -> bool {
        model_is_normal_screen(self.term)
    }

    fn cursor_line(&self) -> i64 {
        model_cursor_line(self.term)
    }

    fn cursor_column(&self) -> usize {
        model_cursor_column(self.term)
    }

    fn viewport_line(&self) -> i64 {
        model_viewport_line(self.term)
    }

    fn base_line(&self) -> i64 {
        model_history_size(self.term)
    }

    fn scroll_to_line(&mut self, _line: i64) {}

    fn scroll_to_bottom(&mut self) {}
}

/// The tracker, its scanner and the cached read-only line list.
pub(crate) struct CommandMarkState {
    marks: CommandMarks,
    scanner: SessionReportScanner,
    positions: Arc<[CommandMarkPosition]>,
    positions_revision: u64,
    /// Retained start row of an editable prompt whose shell promises to redraw it.
    pub(crate) redraw_start: Option<i64>,
}

impl CommandMarkState {
    /// Creates an empty tracker.
    pub(crate) fn new() -> Self {
        let marks = CommandMarks::new();
        Self {
            positions_revision: marks.revision(),
            redraw_start: None,
            marks,
            scanner: SessionReportScanner::for_command_marks(),
            positions: Arc::from(Vec::new()),
        }
    }

    /// Finds the command marks completed by this write, without applying them.
    pub(crate) fn scan(&mut self, bytes: &[u8]) -> Vec<CommandMarkEvent> {
        self.scanner.scan_command_marks(bytes)
    }

    /// Applies one mark after the parser has consumed its bytes.
    pub(crate) fn handle_event<T: EventListener>(
        &mut self,
        event: CommandMarkEvent,
        term: &mut Term<T>,
    ) {
        if model_is_normal_screen(term) {
            self.redraw_start = event.redraw_prompt.then(|| model_cursor_line(term));
        }
        self.marks
            .handle_parsed_mark(event.mark, &mut ModelViewport { term });
        self.refresh();
    }

    /// Handles Enter at the prompt for shells that send no output mark.
    pub(crate) fn handle_enter<T: EventListener>(&mut self, term: &mut Term<T>) -> bool {
        self.redraw_start = None;
        let handled = self.marks.handle_enter(&mut ModelViewport { term });
        self.refresh();
        handled
    }

    /// Whether the shell waits at a prompt, for shells that mark finished
    /// commands.
    pub(crate) fn is_at_prompt<T: EventListener>(&self, term: &Term<T>) -> bool {
        self.marks.is_at_prompt(&ModelReadViewport { term })
    }

    /// The sequence number of the current prompt when the shell waits at one.
    pub(crate) fn prompt_seq<T: EventListener>(&self, term: &Term<T>) -> Option<u64> {
        self.marks.prompt_seq(&ModelReadViewport { term })
    }

    /// Scrolls the viewport to the previous prompt, if one is known.
    pub(crate) fn scroll_to_previous_prompt<T: EventListener>(
        &mut self,
        term: &mut Term<T>,
    ) -> bool {
        self.marks
            .scroll_to_previous_prompt(&mut ModelViewport { term })
    }

    /// Scrolls the viewport to the next prompt, or past the last one to the
    /// bottom.
    pub(crate) fn scroll_to_next_prompt<T: EventListener>(&mut self, term: &mut Term<T>) -> bool {
        self.marks
            .scroll_to_next_prompt(&mut ModelViewport { term })
    }

    /// Whether a finished command's output can be copied or selected.
    pub(crate) fn has_last_output(&self) -> bool {
        self.marks.last_output_range().is_some()
    }

    /// The retained-history line range of the last finished command's output.
    pub(crate) fn last_output_range(&self) -> Option<RangeInclusive<i64>> {
        self.marks.last_output_range()
    }

    /// Text of the last finished command's output, read from the grid.
    pub(crate) fn last_output_text<T: EventListener>(&self, term: &Term<T>) -> Option<String> {
        let history = model_history_size(term);
        self.marks
            .last_output_text(|line| model_line(term, history, line))
    }

    /// Disposes every mark, as clearing the main history does.
    pub(crate) fn dispose_markers(&mut self) {
        self.redraw_start = None;
        self.marks.dispose_markers();
        self.refresh();
    }

    /// Moves marks after a known number of oldest history rows was removed.
    pub(crate) fn trim_scrollback(&mut self, lines: usize) {
        self.redraw_start = self.redraw_start.and_then(|start| {
            let remaining = start - i64::try_from(lines).unwrap_or(i64::MAX);
            (remaining >= 0).then_some(remaining)
        });
        self.marks.trim_scrollback(lines);
        self.refresh();
    }

    /// The current read-only marks, cheaply shared with a frame.
    pub(crate) fn positions(&self) -> Arc<[CommandMarkPosition]> {
        Arc::clone(&self.positions)
    }

    fn refresh(&mut self) {
        let revision = self.marks.revision();
        if revision == self.positions_revision {
            return;
        }
        self.positions = self.marks.overview_marks().into();
        self.positions_revision = revision;
    }
}
