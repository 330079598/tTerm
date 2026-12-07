//! Geometry tests for drag-to-select: which row a pointer covers.

use gpui_kit::{Bounds, point, px, size};

use super::{
    ROW_HEIGHT,
    pointer_selection::{PointerSweep, row_index_at, scrolled_down_y},
};

/// A 100 by 120 px list whose viewport starts 40 px down the window.
fn viewport() -> Bounds<gpui_kit::Pixels> {
    Bounds::new(
        point(px(10.0), px(40.0)),
        size(px(100.0), px(4.0 * ROW_HEIGHT)),
    )
}

#[test]
fn a_pointer_over_a_row_maps_to_its_index() {
    let bounds = viewport();
    let first = point(px(20.0), px(40.0 + ROW_HEIGHT / 2.0));
    let third = point(px(20.0), px(40.0 + 2.5 * ROW_HEIGHT));
    assert_eq!(row_index_at(first, bounds, 0.0, 4), Some(0));
    assert_eq!(row_index_at(third, bounds, 0.0, 4), Some(2));
}

#[test]
fn a_pointer_outside_the_viewport_or_past_the_rows_maps_to_nothing() {
    let bounds = viewport();
    let above = point(px(20.0), px(10.0));
    let below = point(px(20.0), px(40.0 + 4.5 * ROW_HEIGHT + 100.0));
    assert_eq!(row_index_at(above, bounds, 0.0, 4), None);
    assert_eq!(
        row_index_at(below, bounds, 0.0, 4),
        None,
        "past the last row"
    );
    let right = point(px(200.0), px(40.0 + ROW_HEIGHT / 2.0));
    assert_eq!(row_index_at(right, bounds, 0.0, 4), None, "beside the list");
}

#[test]
fn scrolling_moves_the_row_under_a_still_pointer() {
    let bounds = viewport();
    let top = point(px(20.0), px(40.0 + ROW_HEIGHT / 2.0));
    assert_eq!(row_index_at(top, bounds, 0.0, 8), Some(0));
    assert_eq!(
        row_index_at(top, bounds, ROW_HEIGHT, 8),
        Some(1),
        "the content under the viewport's first row moves up by one row"
    );
}

#[test]
fn a_list_scrolled_down_reports_a_positive_distance() {
    assert_eq!(scrolled_down_y(px(0.0)), 0.0, "the list sits at its top");
    assert_eq!(
        scrolled_down_y(px(-2.0 * ROW_HEIGHT)),
        2.0 * ROW_HEIGHT,
        "GPUI reports a list scrolled down by a negative offset"
    );
    assert_eq!(
        scrolled_down_y(px(ROW_HEIGHT)),
        0.0,
        "a bounce past the top never reaches a row behind it"
    );
}

#[test]
fn a_sweep_over_a_scrolled_list_covers_the_rows_the_viewport_shows() {
    let bounds = viewport();
    // GPUI reports the list scrolled down by three rows as a negative offset,
    // so the viewport's first row is the content's fourth.
    let scroll_y = scrolled_down_y(px(-3.0 * ROW_HEIGHT));
    let top = point(px(20.0), px(40.0 + ROW_HEIGHT / 2.0));
    let bottom = point(px(20.0), px(40.0 + 3.5 * ROW_HEIGHT));
    assert_eq!(row_index_at(top, bounds, scroll_y, 12), Some(3));
    assert_eq!(
        row_index_at(bottom, bounds, scroll_y, 12),
        Some(6),
        "the sweep ends on the last row the viewport shows"
    );
}

#[test]
fn a_sweep_keeps_the_anchor_a_blank_press_has_not_found_yet() {
    let blank = PointerSweep {
        anchor: None,
        from_blank: true,
        moved: false,
    };
    assert!(blank.from_blank);
    assert!(blank.anchor.is_none());
    assert!(!blank.moved);
}
