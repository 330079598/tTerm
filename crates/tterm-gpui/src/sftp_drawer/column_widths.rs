//! The file table's column widths, from
//! `src/components/SftpDrawer/useSftpColumnWidths.ts`.
//!
//! The table grows each column in proportion to its weight, so a weight is
//! not a width in pixels. Dragging a divider moves weight between the two
//! columns it separates and leaves their sum where it was, and no column
//! shrinks past its own minimum. The transitions are pure and live here, so
//! a drag can be tested without a window.

use tterm_core::sftp::view::sort::{SFTP_SORT_COLUMNS, SftpSortColumn};

/// The number of columns the file table shows.
pub const SFTP_COLUMN_COUNT: usize = 6;

/// One drag of a column divider, measured from the press that started it.
#[derive(Debug, Clone, Copy)]
pub(super) struct ColumnResizeDrag {
    /// The position of the column whose right edge is dragged, which is also
    /// the one its weight moves out of.
    pub(super) index: usize,
    /// Where the pointer went down, in window coordinates.
    pub(super) start_x: f32,
    /// The weights the drag started from, so every move is measured from the
    /// press instead of accumulating rounding.
    pub(super) start_weights: [f32; SFTP_COLUMN_COUNT],
    /// How many pixels one unit of weight takes on screen, which never
    /// changes during one drag.
    pub(super) pixels_per_weight: f32,
}

/// The weight each column starts with, in table order.
pub const SFTP_COLUMN_DEFAULT_WEIGHTS: [f32; SFTP_COLUMN_COUNT] =
    [300.0, 170.0, 100.0, 100.0, 126.0, 148.0];

/// The smallest weight each column may shrink to, in table order.
pub const SFTP_COLUMN_MIN_WEIGHTS: [f32; SFTP_COLUMN_COUNT] =
    [180.0, 130.0, 78.0, 70.0, 92.0, 110.0];

/// Rounds a weight to the tenth a drag reports, as the WebView's
/// `Math.round(weight * 10) / 10` does.
pub fn normalize_column_weight(weight: f32) -> f32 {
    (weight * 10.0).round() / 10.0
}

/// The position of `column` in the table, which is also its position in
/// [`SFTP_COLUMN_DEFAULT_WEIGHTS`] and [`SFTP_COLUMN_MIN_WEIGHTS`].
pub fn column_index(column: SftpSortColumn) -> usize {
    SFTP_SORT_COLUMNS
        .iter()
        .position(|candidate| *candidate == column)
        .unwrap_or(0)
}

/// Moves `delta_weight` between the column at `index` and its right
/// neighbour, keeping their sum and each column's minimum.
///
/// An index without a right neighbour changes nothing, so a divider that has
/// no pair beside it is harmless. When the pair cannot hold both minimums,
/// the right column keeps its own and the left takes the rest.
pub fn resize_column_pair(
    weights: [f32; SFTP_COLUMN_COUNT],
    index: usize,
    delta_weight: f32,
) -> [f32; SFTP_COLUMN_COUNT] {
    if index >= SFTP_COLUMN_COUNT - 1 {
        return weights;
    }
    let pair_total = weights[index] + weights[index + 1];
    let right_min = SFTP_COLUMN_MIN_WEIGHTS[index + 1];
    let smallest_left = SFTP_COLUMN_MIN_WEIGHTS[index].min(pair_total - right_min);
    let largest_left = smallest_left.max(pair_total - right_min);
    let requested_left = weights[index] + delta_weight;
    let next_left = requested_left.max(smallest_left).min(largest_left);

    let mut next_weights = weights;
    next_weights[index] = normalize_column_weight(next_left);
    next_weights[index + 1] = normalize_column_weight(pair_total - next_left);
    next_weights
}

/// The weights a saved layout restores: a value below its minimum is raised
/// to it, a value that is not a finite number keeps its default, and a saved
/// list of the wrong length is ignored whole.
pub fn sanitize_stored_weights(stored: &[f32]) -> [f32; SFTP_COLUMN_COUNT] {
    if stored.len() != SFTP_COLUMN_COUNT {
        return SFTP_COLUMN_DEFAULT_WEIGHTS;
    }
    let mut weights = SFTP_COLUMN_DEFAULT_WEIGHTS;
    for (index, stored_weight) in stored.iter().enumerate() {
        if stored_weight.is_finite() {
            weights[index] =
                normalize_column_weight(*stored_weight).max(SFTP_COLUMN_MIN_WEIGHTS[index]);
        }
    }
    weights
}

/// One drawer's column weights, in table order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SftpColumnWidths {
    weights: [f32; SFTP_COLUMN_COUNT],
}

impl Default for SftpColumnWidths {
    fn default() -> Self {
        Self {
            weights: SFTP_COLUMN_DEFAULT_WEIGHTS,
        }
    }
}

impl SftpColumnWidths {
    /// The widths a saved layout restores, with every weight inside its
    /// bounds.
    pub fn restored(stored: &[f32]) -> Self {
        Self {
            weights: sanitize_stored_weights(stored),
        }
    }

    /// Every column's weight, in table order.
    pub fn weights(&self) -> [f32; SFTP_COLUMN_COUNT] {
        self.weights
    }

    /// The weight of `column`.
    pub fn weight(&self, column: SftpSortColumn) -> f32 {
        self.weights[column_index(column)]
    }

    /// Drags the divider after the column at `index`: the pair keeps its
    /// sum and every column its minimum.
    pub fn resize_pair(&mut self, index: usize, delta_weight: f32) {
        self.weights = resize_column_pair(self.weights, index, delta_weight);
    }

    /// The sum the columns share: one column's fraction of the table is its
    /// weight over this total.
    pub fn total_weight(&self) -> f32 {
        self.weights.iter().sum()
    }
}
