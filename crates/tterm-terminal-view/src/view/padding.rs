//! Padding changes refit the content rectangle without touching the session.

use gpui_kit::{Bounds, Context, Pixels};

use super::TerminalView;
use super::font::grid_for;
use super::layout::{self, TerminalPadding};

impl TerminalView {
    /// The inset content rectangle used by drawing and pointer input.
    ///
    /// It is `None` before the first prepared frame.
    pub fn content_bounds(&self) -> Option<Bounds<Pixels>> {
        self.last_bounds
            .map(|bounds| self.content_bounds_for(bounds))
    }

    /// The content rectangle for one element rectangle.
    ///
    /// It starts below the pinned-header band, so terminal rows and cell hit
    /// tests never use the space the header covers.
    pub(super) fn content_bounds_for(&self, bounds: Bounds<Pixels>) -> Bounds<Pixels> {
        layout::content_bounds_with_top(bounds, self.padding, self.top_inset)
    }

    /// The full-height scrollbar track rectangle.
    ///
    /// It ignores the top inset, so the track and thumb run to the element's
    /// top edge even while a pinned header covers that band.
    pub fn scrollbar_bounds(&self) -> Option<Bounds<Pixels>> {
        self.last_bounds
            .map(|bounds| layout::content_bounds(bounds, self.padding))
    }

    /// The pane surface rectangle below any pinned header.
    ///
    /// Overlays such as the search bar clamp themselves to this rectangle so
    /// they never slide under the header. Before the first frame it is `None`.
    pub fn bounds(&self) -> Option<Bounds<Pixels>> {
        self.last_bounds
            .map(|bounds| layout::surface_bounds(bounds, self.top_inset))
    }

    /// The space reserved at the top for a transparent pinned header.
    pub fn top_inset(&self) -> f32 {
        self.top_inset
    }

    /// Reserves top space for a pinned header and refits a visible pane.
    ///
    /// The inset only moves the grid and the overlays that clamp to
    /// [`Self::bounds`]; the terminal background and the scrollbar keep
    /// reaching the top edge. An unchanged inset returns before invalidating,
    /// so a frame that reasserts the same reserved band cannot loop.
    pub fn set_top_inset(&mut self, top_inset: f32, cx: &mut Context<Self>) {
        let top_inset = if top_inset.is_finite() {
            top_inset.max(0.0)
        } else {
            0.0
        };
        if (self.top_inset - top_inset).abs() < 1e-4 {
            return;
        }
        self.top_inset = top_inset;
        if self.visible {
            self.refit_grid();
        }
        self.invalidate(cx);
    }

    /// The padding this view draws and hit-tests with.
    pub fn padding(&self) -> TerminalPadding {
        self.padding
    }

    /// Replaces the content padding and refits a visible pane.
    ///
    /// A hidden pane keeps the new padding and measures when it is shown, as
    /// the font path does. A visible pane either recomputes its grid from the
    /// last measured cell and tells the session, or repaints when the grid did
    /// not change. The padding is never added anywhere else, so a pane cannot
    /// count it twice.
    pub fn set_padding(&mut self, padding: TerminalPadding, cx: &mut Context<Self>) {
        if self.padding == padding {
            return;
        }
        self.padding = padding;
        if self.visible {
            self.refit_grid();
        }
        self.invalidate(cx);
    }

    /// Repaints after a committed settings save changed a model option the
    /// view does not draw through its own configuration, such as the default
    /// cursor shape.
    pub fn notify_settings_changed(&mut self, cx: &mut Context<Self>) {
        self.invalidate(cx);
    }

    /// Recomputes the grid from a padding change without re-measuring the cell.
    ///
    /// This only runs for a visible pane. It keeps the session and the view in
    /// agreement before the next frame, including when the new grid is the
    /// same and only the content origin moved.
    fn refit_grid(&mut self) {
        self.reflow.cancel_wait();
        if self.reflow.preview().is_some() {
            return;
        }
        let (Some(bounds), Some(geometry)) = (self.last_bounds, self.geometry) else {
            return;
        };
        let content = self.content_bounds_for(bounds);
        let grid = grid_for(
            content.size.width,
            content.size.height,
            &geometry,
            self.terminal.scrollback() > 0,
        );
        if self.last_grid == Some(grid) {
            return;
        }
        self.terminal.resize(grid, geometry.model_cell_size());
        if let Some(resize) = &self.resize {
            resize(grid, geometry.model_cell_size());
        }
        self.last_grid = Some(grid);
        self.stats.resizes = self.stats.resizes.saturating_add(1);
        self.last_frame = None;
    }
}
