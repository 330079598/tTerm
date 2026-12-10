//! Resizing the viewport while keeping shell-owned prompt rows in place.

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::{Cell, Flags};

use super::{State, Terminal};
use crate::grid::{CellSize, GridSize};
use crate::history_release::ScrollRegion;

impl Terminal {
    /// Resizes the grid and remembers the cell size the view measured.
    ///
    /// The size is clamped like [`Terminal::new`] does, so a one-column or
    /// zero-row size built from the public fields cannot reach Alacritty.
    pub fn resize(&self, grid: GridSize, cell_size: CellSize) {
        let mut state = self.state.lock();
        let grid = grid.clamped();
        let current = GridSize::new(state.term.columns(), state.term.screen_lines());
        // Only a grid change can reflow rows or invalidate marks and damage.
        if grid == current {
            state.cell_size = cell_size;
            return;
        }
        state.word_drag = None;
        state.cell_size = cell_size;
        let prompt_height = state.prepare_prompt_resize(grid);
        state.command_marks.dispose_markers();
        state.content_version = state.content_version.wrapping_add(1);
        state.resize_viewport(grid);
        if let Some(height) = prompt_height {
            let start = state.term.grid().cursor.point.line.0 - height;
            if start >= 0 {
                state.command_marks.redraw_start =
                    Some(state.term.history_size() as i64 + i64::from(start));
            }
        }
        state.scroll_region = ScrollRegion::full(state.term.screen_lines());
    }
}

impl State {
    /// ZLE rewinds the old physical row count before repainting. Letting the
    /// old clock wrap or joining two editor rows changes where that rewind lands.
    fn prepare_prompt_resize(&mut self, size: GridSize) -> Option<i32> {
        if self.term.mode().contains(TermMode::ALT_SCREEN) {
            return None;
        }
        let grid = self.term.grid_mut();
        let start =
            i32::try_from(self.command_marks.redraw_start? - grid.history_size() as i64).ok()?;
        let cursor = grid.cursor.point;
        if start < 0 || start > cursor.line.0 {
            return None;
        }
        let width = size.columns;
        let old_width = grid.columns();
        if old_width != width {
            for line in start..=cursor.line.0 {
                let row = &mut grid[Line(line)];
                row[Column(old_width - 1)].flags.remove(Flags::WRAPLINE);
                if width < old_width {
                    if row[Column(width - 1)]
                        .flags
                        .intersects(Flags::WIDE_CHAR | Flags::LEADING_WIDE_CHAR_SPACER)
                    {
                        row[Column(width - 1)] = Cell::default();
                    }
                    row[Column(width)..].fill(Cell::default());
                }
            }
            grid.cursor.input_needs_wrap = false;
            grid.cursor.point.column = Column(cursor.column.0.min(width - 1));
        }
        Some(cursor.line.0 - start)
    }
}
