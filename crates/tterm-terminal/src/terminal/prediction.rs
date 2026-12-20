//! What predictive echo reads of the model, captured in one frame.

use alacritty_terminal::grid::Dimensions as _;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::TermMode;

use super::Terminal;
use crate::grid_text;
use crate::predictive_echo::{PredictionScreen, PredictiveEchoState};

/// The cells and mode bits predictive echo reads.
///
/// Rows use the retained-history coordinates of
/// [`crate::command_marks::CommandMarkPosition`]: zero is the oldest row the
/// model still holds, so `history_size + screen row` names a visible row. Of
/// the whole buffer only the visible rows are copied, because a guess is only
/// ever placed on the line the cursor is on.
pub struct TerminalPredictionScreen {
    history_size: i64,
    cursor_row: i64,
    cursor_col: usize,
    cols: usize,
    cursor_hidden: bool,
    normal_screen: bool,
    mouse_tracking: bool,
    scrollback_epoch: u64,
    content_version: u64,
    prompt_seq: Option<u64>,
    rows: Vec<Vec<String>>,
}

impl TerminalPredictionScreen {
    /// The rules state for this frame, given whether typing is at a prompt.
    pub fn state(&self, can_predict: bool) -> PredictiveEchoState {
        PredictiveEchoState {
            cursor_hidden: self.cursor_hidden,
            normal_screen: self.normal_screen,
            mouse_tracking: self.mouse_tracking,
            can_predict,
            prompt_seq: self.prompt_seq,
        }
    }

    /// The text version the cells were copied at.
    pub fn content_version(&self) -> u64 {
        self.content_version
    }

    /// The eviction count the rows were copied at.
    pub fn scrollback_epoch(&self) -> u64 {
        self.scrollback_epoch
    }

    /// The cursor's row, counting from the oldest retained one.
    pub fn cursor_row_abs(&self) -> i64 {
        self.cursor_row
    }

    /// The cursor's zero-based column.
    pub fn cursor_col_pos(&self) -> usize {
        self.cursor_col
    }

    /// Whether the cell under the cursor is blank.
    pub fn cursor_is_empty(&self) -> bool {
        self.char_at(self.cursor_row, self.cursor_col) == " "
    }
}

impl PredictionScreen for TerminalPredictionScreen {
    fn cursor_row(&self) -> i64 {
        self.cursor_row
    }

    fn scrollback_epoch(&self) -> u64 {
        self.scrollback_epoch
    }

    fn cursor_col(&self) -> usize {
        self.cursor_col
    }

    fn cols(&self) -> usize {
        self.cols
    }

    fn char_at(&self, row: i64, col: usize) -> String {
        let text = usize::try_from(row - self.history_size)
            .ok()
            .and_then(|screen_row| self.rows.get(screen_row))
            .and_then(|cells| cells.get(col));
        match text {
            Some(text) if !text.is_empty() => text.clone(),
            _ => " ".to_owned(),
        }
    }
}

impl Terminal {
    /// Captures what predictive echo reads of the terminal.
    ///
    /// The lock is held only long enough to copy the visible cells and the
    /// mode bits that decide whether a guess may be shown.
    pub fn prediction_screen(&self) -> TerminalPredictionScreen {
        let state = self.state.lock();
        let term = &state.term;
        let grid = term.grid();
        let mode = term.mode();
        let history_size = i64::try_from(grid.history_size()).unwrap_or(i64::MAX);
        let cursor = grid.cursor.point;
        let rows = (0..grid.screen_lines())
            .filter_map(|screen_line| {
                let row = &grid[Line(i32::try_from(screen_line).ok()?)];
                Some(
                    (0..grid.columns())
                        .map(|column| grid_text::cell_text(&row[Column(column)]))
                        .collect(),
                )
            })
            .collect();
        TerminalPredictionScreen {
            history_size,
            cursor_row: history_size + cursor.line.0 as i64,
            cursor_col: cursor.column.0,
            cols: grid.columns(),
            cursor_hidden: !mode.contains(TermMode::SHOW_CURSOR),
            normal_screen: !mode.contains(TermMode::ALT_SCREEN),
            mouse_tracking: mode.intersects(TermMode::MOUSE_MODE),
            scrollback_epoch: state.scrollback_evictions,
            content_version: state.content_version,
            prompt_seq: state.command_marks.prompt_seq(term),
            rows,
        }
    }
}
