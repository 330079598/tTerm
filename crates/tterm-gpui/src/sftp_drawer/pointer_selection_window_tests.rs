//! Drag-to-select over a live list that has scrolled away from its first row.
//!
//! GPUI reports a list scrolled down as a negative scroll offset, so the offset
//! has to turn around before it is added to the pointer's position. A sign
//! mistake only shows once the list is scrolled: the sweep then covers rows the
//! viewport no longer shows, or covers none at all.

use gpui_kit::TestAppContext;
use tterm_core::sftp::view::paths::join_remote_path;

use super::{Harness, MockSftp, START_DIR, file, small_preview};
use crate::sftp_drawer::panel::ROW_HEIGHT;

/// The rows the list scrolls down by, so the first one on screen is not the
/// content's first.
const SCROLLED_ROWS: usize = 3;
/// How many files the folder holds, enough to scroll a maximized window.
const ROW_COUNT: usize = 60;

/// The name of the row at `index`, zero padded so the folder sorts by index.
fn name(index: usize) -> String {
    format!("a{index:02}.txt")
}

/// The remote path of the row at `index`.
fn path(index: usize) -> String {
    join_remote_path(START_DIR, &name(index))
}

#[gpui_kit::test]
fn dragging_across_a_scrolled_list_selects_the_rows_it_shows(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(
        START_DIR,
        (0..ROW_COUNT)
            .map(|index| file(START_DIR, &name(index), index as u64))
            .collect(),
    );
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();

    let drawer = harness.drawer();
    let scrolled_y = -(SCROLLED_ROWS as f32) * ROW_HEIGHT;
    harness.visual.update(|_, cx| {
        drawer.update(cx, |drawer, cx| drawer.scroll_list_for_test(scrolled_y, cx));
    });
    harness.render();
    assert!(
        harness.bounds("sftp-row-0").is_none(),
        "the list has scrolled past its first row"
    );

    let first = harness
        .row_center(&tab_id, &name(SCROLLED_ROWS))
        .expect("the first row on screen");
    let last = harness
        .row_center(&tab_id, &name(SCROLLED_ROWS + 2))
        .expect("the third row on screen");
    harness.drag_between(first, last);

    let expected: Vec<String> = (SCROLLED_ROWS..=SCROLLED_ROWS + 2).map(path).collect();
    assert_eq!(
        harness.selection(&tab_id),
        expected,
        "the sweep covers the rows on screen rather than the first rows of the content"
    );
    assert_eq!(
        harness.active_path(&tab_id),
        Some(path(SCROLLED_ROWS + 2)),
        "the sweep ends on the row the pointer released over"
    );
}
