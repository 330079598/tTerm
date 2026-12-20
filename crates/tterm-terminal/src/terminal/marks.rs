//! Runtime control and bookkeeping for shell-integration marks.

use alacritty_terminal::grid::Dimensions as _;

use super::State;
use super::Terminal;
use crate::command_marks::overview::CommandMarkState;
use crate::grid::GridPoint;
use crate::history_release::MarkChanges;
use crate::selection::{SelectionRange, word};
use crate::session_reports::CommandMarkEvent;

impl Terminal {
    /// Notes Enter at the prompt for shells that send no output mark.
    ///
    /// Returns whether Enter started a command the marks did not announce, as
    /// xterm's `CommandMarks.handleEnter` does. Nothing is tracked while command
    /// marks are off, so this is false then.
    pub fn note_command_enter(&self) -> bool {
        let mut state = self.state.lock();
        if !state.command_marks_enabled {
            return false;
        }
        let State {
            command_marks,
            term,
            ..
        } = &mut *state;
        command_marks.handle_enter(term)
    }

    /// Whether the shell waits at its prompt.
    ///
    /// Only a shell that marks finished commands reports enough to tell, so
    /// this is false for one that sends prompt marks alone, and for every
    /// shell until its first finished-command mark arrives.
    pub fn is_at_prompt(&self) -> bool {
        let state = self.state.lock();
        let State {
            command_marks,
            term,
            ..
        } = &*state;
        command_marks.is_at_prompt(term)
    }

    /// Scrolls the previous prompt to the top of the viewport.
    ///
    /// Returns whether any prompt is known, matching the frontend's
    /// `scrollToPreviousPrompt()`: at the bottom the jump goes one prompt
    /// further back, because the latest one is already in view.
    pub fn scroll_to_previous_prompt(&self) -> bool {
        let mut state = self.state.lock();
        let State {
            command_marks,
            term,
            ..
        } = &mut *state;
        command_marks.scroll_to_previous_prompt(term)
    }

    /// Scrolls the next prompt to the top of the viewport, or to the bottom
    /// past the last one.
    ///
    /// Returns whether any prompt is known.
    pub fn scroll_to_next_prompt(&self) -> bool {
        let mut state = self.state.lock();
        let State {
            command_marks,
            term,
            ..
        } = &mut *state;
        command_marks.scroll_to_next_prompt(term)
    }

    /// Whether the last finished command has output to copy or select.
    pub fn has_last_command_output(&self) -> bool {
        self.state.lock().command_marks.has_last_output()
    }

    /// Text of the last finished command's output.
    ///
    /// Empty when the command printed nothing, and none when no command has
    /// both an output mark and the status that finishes it.
    pub fn last_command_output_text(&self) -> Option<String> {
        let state = self.state.lock();
        let State {
            command_marks,
            term,
            ..
        } = &*state;
        command_marks.last_output_text(term)
    }

    /// Selects the last finished command's output, whole lines included.
    ///
    /// The marks count rows from the oldest retained one while Alacritty
    /// counts them from the top of the screen, so both ends of the range move
    /// into the grid's coordinates before the selection is written. Returns
    /// false when no command finished, when its range is empty, or when the
    /// range no longer fits the grid.
    pub fn select_last_command_output(&self) -> bool {
        let mut state = self.state.lock();
        let State {
            command_marks,
            term,
            word_selection,
            word_drag,
            ..
        } = &mut *state;
        let Some(range) = command_marks.last_output_range() else {
            return false;
        };
        let grid = term.grid();
        let history = grid.history_size() as i64;
        let columns = grid.columns();
        if columns == 0 || range.end() < range.start() {
            return false;
        }
        let lines = grid.topmost_line().0..=grid.bottommost_line().0;
        let to_grid_line = |line: i64| -> Option<i32> {
            let grid_line = i32::try_from(line.checked_sub(history)?).ok()?;
            lines.contains(&grid_line).then_some(grid_line)
        };
        let (Some(start), Some(end)) = (to_grid_line(*range.start()), to_grid_line(*range.end()))
        else {
            return false;
        };
        word::set_range(
            term,
            SelectionRange {
                start: GridPoint::new(start, 0),
                end: GridPoint::new(end, columns.saturating_sub(1)),
                block: false,
            },
        );
        *word_selection = false;
        *word_drag = None;
        true
    }

    /// Turns shell-integration marks on or off at runtime.
    ///
    /// Turning them off drops every position already collected, so the
    /// overview ruler and command navigation cannot keep stale entries. New
    /// output while they are off creates no positions; turning them back on
    /// starts collecting from the next prompt. An unchanged value is a no-op.
    pub fn set_command_marks_enabled(&self, enabled: bool) {
        let mut state = self.state.lock();
        if state.command_marks_enabled == enabled {
            return;
        }
        state.command_marks_enabled = enabled;
        if !enabled {
            state.command_marks = CommandMarkState::new();
        }
    }

    /// Whether shell-integration marks are currently collected.
    pub fn command_marks_enabled(&self) -> bool {
        self.state.lock().command_marks_enabled
    }
}

impl State {
    /// Scans a batch for shell-integration marks when collection is enabled.
    pub(super) fn scan_command_marks(&mut self, bytes: &[u8]) -> Vec<CommandMarkEvent> {
        if self.command_marks_enabled {
            self.command_marks.scan(bytes)
        } else {
            Vec::new()
        }
    }
}

/// Applies the history changes the parser made during one slice.
///
/// A change to the oldest retained rows also moves every absolute line, so it
/// counts as an eviction for readers that cache a row.
pub(super) fn apply_mark_changes(
    command_marks: &mut CommandMarkState,
    scrollback_evictions: &mut u64,
    changes: MarkChanges,
) {
    if changes.dispose {
        command_marks.dispose_markers();
        *scrollback_evictions = scrollback_evictions.wrapping_add(1);
    } else if changes.shift > 0 {
        command_marks.trim_scrollback(changes.shift);
        *scrollback_evictions = scrollback_evictions.wrapping_add(1);
    }
}
