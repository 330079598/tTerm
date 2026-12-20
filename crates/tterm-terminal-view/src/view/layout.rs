//! The inset content rectangle the grid is drawn and hit-tested in.
//!
//! The reference client gives the terminal page left, right and bottom padding
//! and no top padding. Drawing, the scrollbar and pointer input all read the
//! same [`content_bounds`] so a pointer in the padding can never become a
//! phantom cell or an outgoing mouse report. A view may additionally reserve a
//! top inset for a transparent pinned header: the grid starts below that band
//! while the terminal background and the scrollbar keep the element's full
//! height.

use gpui_kit::{Bounds, Pixels, Point, point, px, size};
use tterm_terminal::grid::GridSize;

use super::font::CellGeometry;

/// Padding around the cell grid, in logical pixels.
///
/// It mirrors the three page-padding settings. The top edge is deliberately
/// absent: the reference client has no top padding, so the grid starts at the
/// element's top edge. A view that needs top space for a pinned header passes
/// a separate top inset to [`content_bounds_with_top`] instead.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TerminalPadding {
    /// Space between the element's left edge and the grid.
    pub left: u16,
    /// Space between the grid and the element's right edge.
    pub right: u16,
    /// Space below the grid.
    pub bottom: u16,
}

impl TerminalPadding {
    /// Creates padding from the three page-padding settings.
    pub const fn new(left: u16, right: u16, bottom: u16) -> Self {
        Self {
            left,
            right,
            bottom,
        }
    }
}

/// The element rectangle left for the grid after padding.
///
/// A view can be narrower or shorter than its configured padding. The insets
/// are clamped so the rectangle never leaves the element: the left inset wins
/// first, then the right and the bottom, and the content may collapse to a
/// zero-sized rectangle. The minimum grid still keeps a tiny view alive, and
/// the hit test intersects with this rectangle.
pub fn content_bounds(bounds: Bounds<Pixels>, padding: TerminalPadding) -> Bounds<Pixels> {
    content_bounds_with_top(bounds, padding, 0.0)
}

/// The element rectangle left for the grid after padding and a top inset.
///
/// The top inset is the band a transparent pinned header covers. It is
/// clamped the way the other insets are: the left inset wins first, then the
/// right, the top and the bottom, so the rectangle never leaves the element.
/// A non-finite inset is treated as zero instead of poisoning the rectangle.
pub fn content_bounds_with_top(
    bounds: Bounds<Pixels>,
    padding: TerminalPadding,
    top_inset: f32,
) -> Bounds<Pixels> {
    let width = bounds.size.width.as_f32().max(0.0);
    let height = bounds.size.height.as_f32().max(0.0);
    let left = f32::from(padding.left).min(width);
    let right = f32::from(padding.right).min(width - left);
    let top = finite_inset(top_inset).min(height);
    let bottom = f32::from(padding.bottom).min(height - top);
    Bounds {
        origin: point(bounds.origin.x + px(left), bounds.origin.y + px(top)),
        size: size(px(width - left - right), px(height - top - bottom)),
    }
}

/// The pane surface rectangle below a pinned header.
///
/// The terminal background, the scrollbar and the rows still start at the
/// element's top edge; only overlays such as the search bar clamp to this
/// rectangle, so they never slide under the header. The origin x and the
/// width are preserved so a surface and its element stay horizontally aligned.
pub fn surface_bounds(bounds: Bounds<Pixels>, top_inset: f32) -> Bounds<Pixels> {
    let height = bounds.size.height.as_f32().max(0.0);
    let top = finite_inset(top_inset).min(height);
    Bounds {
        origin: point(bounds.origin.x, bounds.origin.y + px(top)),
        size: size(bounds.size.width, px(height - top)),
    }
}

/// Clamps an inset to a finite, non-negative number of logical pixels.
fn finite_inset(inset: f32) -> f32 {
    if inset.is_finite() {
        inset.max(0.0)
    } else {
        0.0
    }
}

/// The grid's top-left corner inside the content rectangle.
///
/// Both coordinates are snapped to device pixels. The grid always grows down
/// from that fixed corner, so any unused height below whole rows stays at the
/// bottom of the content rectangle.
pub fn grid_origin(content: Bounds<Pixels>, scale_factor: f32) -> Point<Pixels> {
    let snap = |value: f32| (value * scale_factor).round() / scale_factor;
    Point::new(
        px(snap(content.origin.x.as_f32())),
        px(snap(content.origin.y.as_f32())),
    )
}

/// The cell under a pointer position, or `None` outside the grid.
///
/// The check is deliberately exclusive at the bottom and right edges: the
/// padding, the scrollbar gutter and the unused remainder of a partial cell
/// are not cells. Returning `None` there is what keeps pointer input from
/// inventing a cell or reporting a mouse event to the program.
pub(super) fn cell_at(
    content: Bounds<Pixels>,
    origin: Point<Pixels>,
    grid: GridSize,
    metrics: &CellGeometry,
    position: Point<Pixels>,
) -> Option<(usize, usize)> {
    if content.size.width <= px(0.0) || content.size.height <= px(0.0) {
        return None;
    }
    let grid_right = origin.x + px(grid.columns as f32 * metrics.cell_width);
    let grid_bottom = origin.y + px(grid.screen_lines as f32 * metrics.cell_height);
    let inside_content = position.x >= content.origin.x
        && position.x < content.right()
        && position.y >= content.origin.y
        && position.y < content.bottom();
    let inside_grid = position.x >= origin.x
        && position.x < grid_right
        && position.y >= origin.y
        && position.y < grid_bottom;
    if !inside_content || !inside_grid {
        return None;
    }
    let column = ((position.x - origin.x).as_f32() / metrics.cell_width).floor();
    let row = ((position.y - origin.y).as_f32() / metrics.cell_height).floor();
    let column = column.clamp(0.0, (grid.columns - 1) as f32) as usize;
    let row = row.clamp(0.0, (grid.screen_lines - 1) as f32) as usize;
    Some((row, column))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{point, px, size};

    fn element() -> Bounds<Pixels> {
        Bounds {
            origin: point(px(20.0), px(30.0)),
            size: size(px(800.0), px(600.0)),
        }
    }

    fn metrics() -> CellGeometry {
        CellGeometry {
            cell_width: 8.0,
            cell_height: 16.0,
            font_size: 14.0,
            baseline: 12.0,
            scale_factor: 1.0,
        }
    }

    #[test]
    fn asymmetric_padding_leaves_the_expected_content_rectangle() {
        let content = content_bounds(element(), TerminalPadding::new(11, 7, 5));
        assert_eq!(content.origin, point(px(31.0), px(30.0)));
        assert_eq!(content.size, size(px(782.0), px(595.0)));
        let grid = super::super::font::grid_for(
            content.size.width,
            content.size.height,
            &metrics(),
            false,
        );
        assert_eq!((grid.columns, grid.screen_lines), (97, 37));
        assert_eq!(grid_origin(content, 1.0), point(px(31.0), px(30.0)));
    }

    #[test]
    fn fractional_scale_snaps_the_grid_origin_to_device_pixels() {
        let scale = 1.5;
        let content = Bounds {
            origin: point(px(10.4), px(20.2)),
            size: size(px(782.0), px(601.0)),
        };
        let origin = grid_origin(content, scale);
        assert!((origin.x.as_f32() * scale - 16.0).abs() < 1e-4);
        assert!((origin.y.as_f32() * scale - 30.0).abs() < 1e-4);
        assert_ne!(origin.x, content.origin.x);
        assert_ne!(origin.y, content.origin.y);
    }

    #[test]
    fn top_alignment_leaves_the_partial_row_below_the_grid() {
        let content = Bounds {
            origin: point(px(30.0), px(30.0)),
            size: size(px(782.0), px(601.0)),
        };
        // 601 px holds 37 whole rows, so nine pixels are left over.
        let grid = super::super::font::grid_for(
            content.size.width,
            content.size.height,
            &metrics(),
            false,
        );
        assert_eq!(grid.screen_lines, 37);

        let origin = grid_origin(content, 1.0);
        assert_eq!(origin.y, content.origin.y);
        let grid_bottom = origin.y + px(grid.screen_lines as f32 * metrics().cell_height);
        assert_eq!(grid_bottom, px(622.0));
        assert_eq!((content.bottom() - grid_bottom).as_f32(), 9.0);
    }

    #[test]
    fn tiny_views_clamp_the_insets_instead_of_leaving_the_element() {
        let tiny = Bounds {
            origin: point(px(0.0), px(0.0)),
            size: size(px(10.0), px(6.0)),
        };
        let content = content_bounds(tiny, TerminalPadding::new(20, 20, 20));
        assert_eq!(content.origin, point(px(10.0), px(0.0)));
        assert_eq!(content.size, size(px(0.0), px(0.0)));
        assert_eq!(
            cell_at(
                content,
                content.origin,
                GridSize::new(2, 1),
                &metrics(),
                point(px(9.0), px(1.0))
            ),
            None
        );
    }

    #[test]
    fn a_top_inset_reserves_a_band_above_the_grid() {
        let padding = TerminalPadding::new(11, 7, 5);
        let content = content_bounds_with_top(element(), padding, 28.0);
        assert_eq!(content.origin, point(px(31.0), px(58.0)));
        assert_eq!(content.size, size(px(782.0), px(567.0)));

        // The surface only gives up the header band: it keeps the full width
        // and the element's left edge, which is what overlays clamp to.
        let surface = surface_bounds(element(), 28.0);
        assert_eq!(surface.origin, point(px(20.0), px(58.0)));
        assert_eq!(surface.size, size(px(800.0), px(572.0)));

        // A zero inset is exactly the inset-free rectangle.
        assert_eq!(
            content_bounds_with_top(element(), padding, 0.0),
            content_bounds(element(), padding)
        );
    }

    #[test]
    fn a_top_inset_taller_than_the_element_collapses_the_rectangles() {
        let tiny = Bounds {
            origin: point(px(0.0), px(0.0)),
            size: size(px(10.0), px(6.0)),
        };
        let content = content_bounds_with_top(tiny, TerminalPadding::new(20, 20, 20), 100.0);
        assert_eq!(content.origin, point(px(10.0), px(6.0)));
        assert_eq!(content.size, size(px(0.0), px(0.0)));

        let surface = surface_bounds(tiny, 100.0);
        assert_eq!(surface.origin, point(px(0.0), px(6.0)));
        assert_eq!(surface.size, size(px(10.0), px(0.0)));
        assert_eq!(surface_bounds(tiny, 1_000.0), surface);

        // A non-finite inset must not produce a non-finite rectangle.
        let nan = content_bounds_with_top(tiny, TerminalPadding::default(), f32::NAN);
        assert_eq!(nan.origin, tiny.origin);
        assert_eq!(nan.size, tiny.size);
        assert_eq!(surface_bounds(tiny, f32::INFINITY), tiny);
    }

    #[test]
    fn padding_and_partial_cells_are_not_hit_as_cells() {
        let content = content_bounds(element(), TerminalPadding::new(11, 7, 5));
        // 782 is not a multiple of 8, so the last six content pixels are slack
        // between the grid's right edge and the content rectangle.
        let grid = super::super::font::grid_for(
            content.size.width,
            content.size.height,
            &metrics(),
            false,
        );
        let origin = grid_origin(content, 1.0);
        let inside =
            |x: f32, y: f32| cell_at(content, origin, grid, &metrics(), point(px(x), px(y)));
        assert_eq!(inside(20.0, 30.0), None, "left padding");
        assert_eq!(inside(815.0, 30.0), None, "right padding");
        assert_eq!(inside(31.0, 625.0), None, "bottom padding");
        assert_eq!(inside(780.0, 100.0), Some((4, 93)), "inside the grid");
        assert_eq!(
            inside(810.0, 100.0),
            None,
            "the unused remainder is not a phantom cell"
        );
        assert_eq!(
            inside(780.0, 623.0),
            None,
            "the unused bottom remainder is not a phantom cell"
        );
    }
}
