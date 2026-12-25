//! Mouse side-button navigation for the SFTP drawer over a live workspace
//! window.
//!
//! The drawer's Back and Forward buttons are driven through the production
//! window with real mouse down and up events, so the capture-phase press
//! listener, the outside-release cancel and the overlay guards run where they
//! run in the application.

use std::time::{Duration, Instant};

use gpui_kit::{MouseButton, NavigationDirection, Pixels, Point, TestAppContext};
use tterm_core::events::sftp::SftpEvent;
use tterm_core::events::sftp::external::{EditStatus, ExternalEdit};

use super::super::remote::sftp_panel::PEEK_BACKDROP_ID;
use super::{Harness, MockSftp, START_DIR, file, folder, small_preview};
use crate::sftp_drawer::dialog_state::SftpDialogState;
use crate::sftp_drawer::dialogs::CREATE_FOLDER_DIALOG_ID;
use crate::sftp_drawer::external_edits_menu::EXTERNAL_EDITS_MENU_ID;
use crate::sftp_drawer::header::NEW_FOLDER_ID;
use crate::sftp_drawer::panel::DRAWER_ID;

/// The folder the first navigation opens.
const DOCS_DIR: &str = "/home/user/docs";
/// The nested folder the second navigation opens.
const SUB_DIR: &str = "/home/user/docs/sub";
/// The id of the open copy the files menu lists.
const EDIT_ID: &str = "side-button-edit";

/// Builds a two-level folder tree with a row for the context menu.
fn setup<'a>(cx: &'a mut TestAppContext) -> (Harness<'a>, MockSftp, String) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![folder(START_DIR, "docs")])
        .with_dir(
            DOCS_DIR,
            vec![folder(DOCS_DIR, "sub"), file(DOCS_DIR, "app.log", 1)],
        )
        .with_dir(SUB_DIR, vec![file(SUB_DIR, "deep.txt", 2)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    (harness, mock, tab_id)
}

/// The directory the drawer currently shows.
fn current_path(harness: &mut Harness<'_>, tab_id: &str) -> String {
    harness
        .state(tab_id, |state| state.current_path.clone())
        .expect("the drawer keeps state for the active tab")
}

/// Waits until the drawer shows `expected` and its request has finished.
fn wait_for_path(harness: &mut Harness<'_>, tab_id: &str, expected: &str) {
    let expected = expected.to_owned();
    harness.wait_until("the drawer to list the expected folder", |harness| {
        harness
            .state(tab_id, |state| {
                !state.loading && state.current_path == expected
            })
            .unwrap_or(false)
    });
    harness.render();
}

/// Opens the row named `row` and waits for `expected` to list.
fn open_folder(harness: &mut Harness<'_>, tab_id: &str, row: &str, expected: &str) {
    assert!(harness.click_row(tab_id, row), "the {row} row is laid out");
    harness.press("enter");
    wait_for_path(harness, tab_id, expected);
}

/// The center of the drawer, in window coordinates.
fn drawer_center(harness: &mut Harness<'_>) -> Point<Pixels> {
    harness
        .bounds(DRAWER_ID)
        .expect("the drawer is laid out")
        .center()
}

/// A header point inside the drawer and clear of a row menu opened on a row.
fn drawer_corner(harness: &mut Harness<'_>) -> Point<Pixels> {
    let drawer = harness.bounds(DRAWER_ID).expect("the drawer is laid out");
    gpui_kit::point(
        drawer.left() + gpui_kit::px(12.0),
        drawer.top() + gpui_kit::px(12.0),
    )
}

/// The center of the peek strip above the drawer, in window coordinates.
fn peek_center(harness: &mut Harness<'_>) -> Point<Pixels> {
    harness
        .bounds(PEEK_BACKDROP_ID)
        .expect("the peek strip is laid out")
        .center()
}

/// The mouse button for one side-button direction.
fn side_button(direction: NavigationDirection) -> MouseButton {
    MouseButton::Navigate(direction)
}

/// Sends the press half of a side-button click at `position`.
fn press_side_button(
    harness: &mut Harness<'_>,
    position: Point<Pixels>,
    direction: NavigationDirection,
) {
    harness
        .visual
        .simulate_mouse_down(position, side_button(direction), Default::default());
    harness.render();
}

/// Sends the release half of a side-button click at `position`.
fn release_side_button(
    harness: &mut Harness<'_>,
    position: Point<Pixels>,
    direction: NavigationDirection,
) {
    harness
        .visual
        .simulate_mouse_up(position, side_button(direction), Default::default());
    harness.render();
}

/// Presses and releases one side button at `position`.
fn click_side_button(
    harness: &mut Harness<'_>,
    position: Point<Pixels>,
    direction: NavigationDirection,
) {
    press_side_button(harness, position, direction);
    release_side_button(harness, position, direction);
}

/// Gives a request a mistaken navigation started time to reach the mock.
fn let_side_button_settle(harness: &mut Harness<'_>) {
    let deadline = Instant::now() + Duration::from_millis(100);
    while Instant::now() < deadline {
        harness.visual.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    harness.render();
}

/// Confirms a side-button press left the drawer on `expected` with no fetch.
fn assert_stayed_at(
    harness: &mut Harness<'_>,
    mock: &MockSftp,
    tab_id: &str,
    expected: &str,
    fetches: usize,
    why: &str,
) {
    let_side_button_settle(harness);
    assert_eq!(current_path(harness, tab_id), expected, "{why}");
    assert!(
        !harness.state(tab_id, |state| state.loading).unwrap_or(true),
        "{why}: the drawer must stay idle"
    );
    assert_eq!(
        mock.fetch_count(),
        fetches,
        "{why}: no directory request should start"
    );
}

/// One open copy the files menu lists for `tab_id`.
fn external_edit(tab_id: &str) -> ExternalEdit {
    ExternalEdit {
        id: EDIT_ID.to_owned(),
        tab_id: tab_id.to_owned(),
        remote_path: format!("{DOCS_DIR}/app.log"),
        file_name: "app.log".to_owned(),
        local_path: "/tmp/side-button-edit/app.log".to_owned(),
        status: EditStatus::Modified,
        error: None,
    }
}

#[gpui_kit::test]
fn back_and_forward_side_buttons_walk_the_drawer_history(cx: &mut TestAppContext) {
    let (mut harness, _mock, tab_id) = setup(cx);
    assert_eq!(current_path(&mut harness, &tab_id), START_DIR);
    open_folder(&mut harness, &tab_id, "docs", DOCS_DIR);
    open_folder(&mut harness, &tab_id, "sub", SUB_DIR);

    let center = drawer_center(&mut harness);
    click_side_button(&mut harness, center, NavigationDirection::Back);
    wait_for_path(&mut harness, &tab_id, DOCS_DIR);
    click_side_button(&mut harness, center, NavigationDirection::Back);
    wait_for_path(&mut harness, &tab_id, START_DIR);
    click_side_button(&mut harness, center, NavigationDirection::Forward);
    wait_for_path(&mut harness, &tab_id, DOCS_DIR);
}

#[gpui_kit::test]
fn a_stray_side_button_release_does_not_navigate_or_fetch(cx: &mut TestAppContext) {
    let (mut harness, mock, tab_id) = setup(cx);
    open_folder(&mut harness, &tab_id, "docs", DOCS_DIR);
    let fetches = mock.fetch_count();
    let center = drawer_center(&mut harness);

    // A release with no press has no pending press to finish, so it must be
    // ignored without starting a request.
    release_side_button(&mut harness, center, NavigationDirection::Back);
    assert_stayed_at(
        &mut harness,
        &mock,
        &tab_id,
        DOCS_DIR,
        fetches,
        "a stray release leaves the drawer where it is",
    );
}

#[gpui_kit::test]
fn a_press_inside_released_outside_cancels_the_side_button_navigation(cx: &mut TestAppContext) {
    let (mut harness, mock, tab_id) = setup(cx);
    open_folder(&mut harness, &tab_id, "docs", DOCS_DIR);
    let fetches = mock.fetch_count();
    let inside = drawer_center(&mut harness);
    let outside = peek_center(&mut harness);

    press_side_button(&mut harness, inside, NavigationDirection::Back);
    release_side_button(&mut harness, outside, NavigationDirection::Back);

    // The outside release cancelled the pending press, so even a later
    // release inside the drawer cannot navigate.
    release_side_button(&mut harness, inside, NavigationDirection::Back);
    assert_stayed_at(
        &mut harness,
        &mock,
        &tab_id,
        DOCS_DIR,
        fetches,
        "a release outside the drawer cancels its press",
    );
}

#[gpui_kit::test]
fn back_over_a_context_menu_only_dismisses_it_before_navigating(cx: &mut TestAppContext) {
    let (mut harness, mock, tab_id) = setup(cx);
    open_folder(&mut harness, &tab_id, "docs", DOCS_DIR);
    assert!(harness.right_click_row(&tab_id, "app.log"));
    assert_eq!(
        harness.state(&tab_id, |state| state.context_menu.is_some()),
        Some(true),
        "the row menu is open"
    );

    let fetches = mock.fetch_count();
    let safe = drawer_corner(&mut harness);
    click_side_button(&mut harness, safe, NavigationDirection::Back);
    harness.wait_until("the row menu to close", |harness| {
        harness
            .state(&tab_id, |state| state.context_menu.is_none())
            .unwrap_or(false)
    });
    assert_stayed_at(
        &mut harness,
        &mock,
        &tab_id,
        DOCS_DIR,
        fetches,
        "the first back press only dismisses the context menu",
    );

    // The menu is gone, so a second Back press navigates the drawer normally.
    click_side_button(&mut harness, safe, NavigationDirection::Back);
    wait_for_path(&mut harness, &tab_id, START_DIR);
}

#[gpui_kit::test]
fn a_modal_dialog_blocks_side_button_navigation(cx: &mut TestAppContext) {
    let (mut harness, mock, tab_id) = setup(cx);
    open_folder(&mut harness, &tab_id, "docs", DOCS_DIR);
    assert!(harness.click(NEW_FOLDER_ID));
    assert!(matches!(
        harness.dialog(&tab_id),
        SftpDialogState::CreateFolder { .. }
    ));
    assert!(harness.shown(CREATE_FOLDER_DIALOG_ID));

    let fetches = mock.fetch_count();
    let center = drawer_center(&mut harness);
    click_side_button(&mut harness, center, NavigationDirection::Back);
    assert_stayed_at(
        &mut harness,
        &mock,
        &tab_id,
        DOCS_DIR,
        fetches,
        "a modal dialog blocks back navigation",
    );
    assert!(
        matches!(
            harness.dialog(&tab_id),
            SftpDialogState::CreateFolder { .. }
        ),
        "the dialog stays open"
    );
    assert!(
        harness.shown(CREATE_FOLDER_DIALOG_ID),
        "the dialog stays on screen"
    );
}

#[gpui_kit::test]
fn the_external_edits_menu_blocks_side_button_navigation(cx: &mut TestAppContext) {
    let (mut harness, mock, tab_id) = setup(cx);
    open_folder(&mut harness, &tab_id, "docs", DOCS_DIR);
    let edit = external_edit(&tab_id);
    let controller = harness.controller();
    controller.handle_sftp_event(&SftpEvent::ExternalEditChanged(edit));
    controller.toggle_external_edits_menu(&tab_id);
    harness.render();
    assert!(harness.shown(EXTERNAL_EDITS_MENU_ID));

    let fetches = mock.fetch_count();
    let safe = drawer_corner(&mut harness);
    click_side_button(&mut harness, safe, NavigationDirection::Back);
    assert_stayed_at(
        &mut harness,
        &mock,
        &tab_id,
        DOCS_DIR,
        fetches,
        "the external edits menu blocks back navigation",
    );
}

#[gpui_kit::test]
fn a_side_button_outside_the_drawer_does_not_navigate(cx: &mut TestAppContext) {
    let (mut harness, mock, tab_id) = setup(cx);
    open_folder(&mut harness, &tab_id, "docs", DOCS_DIR);
    let fetches = mock.fetch_count();
    let backdrop = peek_center(&mut harness);

    click_side_button(&mut harness, backdrop, NavigationDirection::Back);
    assert_stayed_at(
        &mut harness,
        &mock,
        &tab_id,
        DOCS_DIR,
        fetches,
        "the peek strip is outside the drawer's history",
    );
    assert!(
        harness.shown(DRAWER_ID),
        "the side button does not close the drawer"
    );
}
