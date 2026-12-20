//! The cursor cell, for overlays that draw next to the terminal cursor.
//!
//! Password prompts, the saved-password bar and the predictive echo overlay
//! place themselves on the cursor. The React client measures that cell from
//! the rendered screen in `useCursorCellBox.ts`; the GPUI view already knows
//! the same numbers from its last prepared frame, so it reports them without
//! a second layout pass.

use super::TerminalView;
use super::layout;

/// Where the cursor cell sits inside the terminal element, in logical pixels.
///
/// Every coordinate is relative to the pane surface's top-left corner, which
/// is the element's own corner until a pinned header reserves a top inset,
/// and what an absolutely positioned overlay inside the pane's surface
/// container is measured from. The content rectangle comes along so an
/// overlay can stay inside the padded grid instead of sliding under the
/// scrollbar gutter.
///
/// This names the cursor's own cell, while `useCursorCellBox.ts` names the one
/// after it. The React layout moved there because the stars it draws follow
/// the last character; a caller here adds `cell_width` when it wants that
/// cell, and `cells_left` already counts the cells from the cursor rightwards.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CursorCellBox {
    /// Top-left of the cursor cell in view-local logical pixels (relative to
    /// the element origin).
    pub left: f32,
    pub top: f32,
    /// Width and height of one terminal cell in logical pixels.
    pub cell_width: f32,
    pub cell_height: f32,
    /// The terminal content rectangle in view-local pixels (relative to element origin).
    pub content_left: f32,
    pub content_top: f32,
    pub content_width: f32,
    pub content_height: f32,
    /// 0-based cursor column and visible screen row.
    pub col: usize,
    pub row: usize,
    /// Total grid columns and screen rows.
    pub columns: usize,
    pub rows: usize,
    /// Cells remaining to the right of the cursor on this row
    /// (`columns.saturating_sub(col)`).
    pub cells_left: usize,
}

impl TerminalView {
    /// The cell under the cursor, in view-local logical pixels.
    ///
    /// The cursor position is read live from the model without taking a
    /// snapshot or consuming pending damage, so an overlay stays aligned on
    /// the same frame as new output, such as remote `pwfeedback` stars. If the
    /// live grid size no longer matches the last prepared frame, the frame's
    /// own cursor is used so the cell and its metrics agree until the next
    /// frame. It is `None` before the first frame and while the viewport is
    /// scrolled back far enough that the cursor sits below it; an overlay has
    /// nowhere to draw in that case.
    ///
    /// A hidden cursor still has a cell. `DECTCEM` only stops the cursor from
    /// being painted while `cursor.point` keeps moving with the output, and
    /// the password prompts place their feedback on the character the program
    /// is waiting for, so the cell is reported either way.
    pub fn cursor_cell_box(&self) -> Option<CursorCellBox> {
        let frame = self.last_frame.as_ref()?;
        let bounds = self.last_bounds?;
        let origin = self.input_origin?;
        let (row, col, grid) = match self.terminal.cursor_screen_position()? {
            (row, col, grid) if grid == frame.snapshot.grid() => (row, col, grid),
            _ => {
                let snapshot = &frame.snapshot;
                let cursor = snapshot.cursor();
                let row = snapshot.screen_row(cursor.point.line)?;
                (row, cursor.point.column, snapshot.grid())
            }
        };
        let metrics = frame.metrics;
        let content = self.content_bounds_for(bounds);
        // A pinned header overlays the top of the element, so the surface the
        // cursor and its overlay live on starts below the reserved band.
        let surface = layout::surface_bounds(bounds, self.top_inset);
        let origin_left = origin.x.as_f32() - surface.origin.x.as_f32();
        let origin_top = origin.y.as_f32() - surface.origin.y.as_f32();
        Some(CursorCellBox {
            left: origin_left + col as f32 * metrics.cell_width,
            top: origin_top + row as f32 * metrics.cell_height,
            cell_width: metrics.cell_width,
            cell_height: metrics.cell_height,
            content_left: content.origin.x.as_f32() - surface.origin.x.as_f32(),
            content_top: content.origin.y.as_f32() - surface.origin.y.as_f32(),
            content_width: content.size.width.as_f32(),
            content_height: content.size.height.as_f32(),
            col,
            row,
            columns: grid.columns,
            rows: grid.screen_lines,
            cells_left: grid.columns.saturating_sub(col),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::input_tests::Harness;
    use super::super::layout::TerminalPadding;
    use super::CursorCellBox;
    use gpui_kit::TestAppContext;
    use tterm_terminal::grid::{CellSize, GridSize};
    use tterm_terminal::terminal::Scroll;

    /// The grid numbers one assertion set is written against.
    struct Metrics {
        origin_left: f32,
        origin_top: f32,
        cell_width: f32,
        cell_height: f32,
        columns: usize,
        rows: usize,
    }

    fn metrics(h: &Harness, cx: &mut TestAppContext) -> Metrics {
        h.view.read_with(cx, |view, _| {
            let origin = view.input_origin.expect("a prepared grid origin");
            let bounds = view.last_bounds.expect("prepared element bounds");
            let cell = view.cell_geometry().expect("measured cell metrics");
            let grid = view.grid_size().expect("a fitted grid");
            Metrics {
                origin_left: origin.x.as_f32() - bounds.origin.x.as_f32(),
                origin_top: origin.y.as_f32() - bounds.origin.y.as_f32(),
                cell_width: cell.cell_width,
                cell_height: cell.cell_height,
                columns: grid.columns,
                rows: grid.screen_lines,
            }
        })
    }

    fn cell_box(h: &Harness, cx: &mut TestAppContext) -> Option<CursorCellBox> {
        h.view.read_with(cx, |view, _| view.cursor_cell_box())
    }

    fn close(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 1e-3,
            "{actual} is not {expected}"
        );
    }

    #[gpui_kit::test]
    fn the_cell_starts_at_the_origin_and_follows_the_cursor(cx: &mut TestAppContext) {
        let h = Harness::new(cx);
        let start = metrics(&h, cx);
        let first = cell_box(&h, cx).expect("the fresh cursor is on screen");
        assert_eq!((first.col, first.row), (0, 0));
        assert_eq!((first.columns, first.rows), (start.columns, start.rows));
        assert_eq!(first.cells_left, start.columns);
        close(first.left, start.origin_left);
        close(first.top, start.origin_top);
        close(first.cell_width, start.cell_width);
        close(first.cell_height, start.cell_height);

        h.output(cx, b"abc");
        let advanced = cell_box(&h, cx).expect("the cursor is still on the first row");
        let after_text = metrics(&h, cx);
        assert_eq!((advanced.col, advanced.row), (3, 0));
        assert_eq!(advanced.cells_left, start.columns - 3);
        close(
            advanced.left,
            after_text.origin_left + 3.0 * start.cell_width,
        );
        close(advanced.top, after_text.origin_top);

        h.output(cx, b"\r\nx");
        let next_row = cell_box(&h, cx).expect("the cursor is on the second row");
        let after_newline = metrics(&h, cx);
        assert_eq!((next_row.col, next_row.row), (1, 1));
        assert_eq!(next_row.cells_left, start.columns - 1);
        close(next_row.left, after_newline.origin_left + start.cell_width);
        close(next_row.top, after_newline.origin_top + start.cell_height);
    }

    #[gpui_kit::test]
    fn padding_moves_the_cell_and_the_content_rectangle(cx: &mut TestAppContext) {
        let padding = TerminalPadding::new(11, 7, 5);
        let h = Harness::with_padding(cx, padding);
        let (bounds, content, first) = h.view.read_with(cx, |view, _| {
            let bounds = view.bounds().expect("prepared element bounds");
            let content = view.content_bounds().expect("a content rectangle");
            let cell = view.cursor_cell_box().expect("the fresh cursor");
            (bounds, content, cell)
        });
        let bounds_width = bounds.size.width.as_f32();
        let bounds_height = bounds.size.height.as_f32();

        // The cursor starts at the grid's top-left corner, and the grid starts
        // under the left padding with no top padding at all.
        close(first.content_left, 11.0);
        close(first.content_top, 0.0);
        close(first.left, 11.0);
        close(first.top, 0.0);
        close(first.content_width, bounds_width - 11.0 - 7.0);
        close(first.content_height, bounds_height - 5.0);
        close(
            first.content_left,
            content.origin.x.as_f32() - bounds.origin.x.as_f32(),
        );
        close(
            first.content_top,
            content.origin.y.as_f32() - bounds.origin.y.as_f32(),
        );

        h.output(cx, b"ab");
        let moved = cell_box(&h, cx).expect("the cursor after two cells");
        assert_eq!(moved.col, 2);
        close(moved.left, 11.0 + 2.0 * moved.cell_width);
        close(moved.top, 0.0);
    }

    #[gpui_kit::test]
    fn a_scrolled_back_cursor_has_no_cell_until_it_returns(cx: &mut TestAppContext) {
        let h = Harness::with_scrollback(cx, 10);
        // Fill every row first: the viewport is taller than the test window's
        // initial 24 rows, and only output past it leaves history to scroll.
        let mut output = Vec::new();
        for index in 0..200 {
            output.extend_from_slice(format!("line-{index:03}\r\n").as_bytes());
        }
        h.output(cx, &output);
        assert!(
            cell_box(&h, cx).is_some(),
            "the cursor is on the newest row before scrolling"
        );

        h.terminal.scroll(Scroll::Delta(1));
        h.draw(cx);
        assert_eq!(
            cell_box(&h, cx),
            None,
            "one line back puts the cursor below the viewport"
        );

        h.terminal.scroll(Scroll::Delta(-1));
        h.draw(cx);
        assert!(
            cell_box(&h, cx).is_some(),
            "returning to the newest output brings the cell back"
        );
    }

    #[gpui_kit::test]
    fn a_hidden_cursor_still_reports_its_cell(cx: &mut TestAppContext) {
        let h = Harness::new(cx);
        h.output(cx, b"\x1b[?25lab");
        assert!(
            !h.terminal.snapshot().cursor().is_visible(),
            "DECTCEM hid the cursor"
        );
        let hidden = cell_box(&h, cx).expect("a hidden cursor keeps its cell");
        assert_eq!((hidden.col, hidden.row), (2, 0));
        close(
            hidden.left,
            metrics(&h, cx).origin_left + 2.0 * hidden.cell_width,
        );
    }

    #[gpui_kit::test]
    fn the_cell_reads_live_output_before_the_next_frame(cx: &mut TestAppContext) {
        let h = Harness::new(cx);
        // Write straight to the model, as remote pwfeedback stars do, without
        // preparing another frame.
        h.terminal.write(b"***");
        let live = cell_box(&h, cx).expect("the live cursor is on screen");
        assert_eq!((live.col, live.row), (3, 0));
        close(
            live.left,
            metrics(&h, cx).origin_left + 3.0 * live.cell_width,
        );

        let snapshot = h.terminal.snapshot();
        let damage = snapshot.damage();
        assert!(
            damage.is_full() || !damage.rows().is_empty(),
            "reading the live cursor must leave pending damage intact"
        );
    }

    #[gpui_kit::test]
    fn a_resize_before_the_next_frame_keeps_the_cell_consistent(cx: &mut TestAppContext) {
        let h = Harness::new(cx);
        h.terminal.write(b"ab");
        h.draw(cx);
        let before = metrics(&h, cx);
        h.terminal
            .resize(GridSize::new(40, 12), CellSize::new(8, 16));
        let resized = cell_box(&h, cx).expect("the frame cursor is still on screen");
        assert_eq!(
            (resized.columns, resized.rows),
            (before.columns, before.rows),
            "the cell keeps the last prepared frame's grid size"
        );
        assert_eq!((resized.col, resized.row), (2, 0));
        close(resized.left, before.origin_left + 2.0 * resized.cell_width);
    }
}
