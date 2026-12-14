//! Dragging rows out of the drawer over a live workspace window.
//!
//! A press becomes a native drag after four pixels, and the drop downloads the
//! rows through the same folder batch any other download uses. The drawer must
//! also ignore the file-drop events the window reports for its own drag, while
//! the native session runs and through the settle window after it. These tests
//! drive the production window with real pointer and file-drop events so the
//! press, the threshold and the suppression are exercised as they run.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use gpui_kit::{
    ExternalPaths, FileDropEvent, InputEvent as _, MouseButton, Pixels, Point, TestAppContext,
};
use tokio::sync::Notify;
use tterm_core::i18n::keys;
use tterm_core::sftp::internal::api::conflict::{ConflictReport, TransferConflict};
use tterm_platform::drag::{DragOutItem, DragOutResult};

use super::{Harness, MockSftp, START_DIR, file, select_modifier, small_preview};
use crate::locale::LocaleGlobal;
use crate::sftp_drawer::dialogs::CONFLICT_DIALOG_ID;
use crate::sftp_drawer::operations::extra::SftpExtraOperations;
use crate::sftp_drawer::panel::DRAWER_ID;
use crate::sftp_drawer::search_status::ERROR_ALERT_ID;
use crate::sftp_drawer::table::DRAG_OVERLAY_ID;

/// The folder a native drag reports when it is dropped on one.
const DROP_DIR: &str = "/local/drop";

/// The names and kinds one native drag was asked to carry.
type DragOutItems = Vec<(String, bool)>;

/// The drag-out requests the window's drawer made.
#[derive(Default)]
struct DragLog {
    /// Each native drag's items, in the order the drags started.
    starts: Mutex<Vec<DragOutItems>>,
    /// How many native sessions resolved.
    resolutions: Mutex<usize>,
    /// The folders the file manager was asked to list again.
    refreshes: Mutex<Vec<PathBuf>>,
}

impl DragLog {
    fn starts(&self) -> Vec<DragOutItems> {
        self.starts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn resolutions(&self) -> usize {
        *self
            .resolutions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn refreshes(&self) -> Vec<PathBuf> {
        self.refreshes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// The answers the mocked drag-out operations give.
struct DragAnswers {
    /// What the native session answers once it resolves.
    drag: Result<DragOutResult, String>,
    /// Whether the platform reports the folder a drag was dropped on.
    supports: bool,
    /// Holds the native session open until the test releases it.
    gate: Option<Arc<Notify>>,
}

impl Default for DragAnswers {
    fn default() -> Self {
        Self {
            drag: Ok(DragOutResult::Dropped {
                directory: DROP_DIR.to_owned(),
            }),
            supports: true,
            gate: None,
        }
    }
}

/// Builds the extra operations a drag-out needs, logging every request.
fn drag_out_operations(log: Arc<DragLog>, answers: DragAnswers) -> SftpExtraOperations {
    let mut extra = SftpExtraOperations::unavailable();
    extra.supports_drag_out = answers.supports;

    let answer = answers.drag.clone();
    let gate = answers.gate.clone();
    let logging = Arc::clone(&log);
    extra.start_drag_out = Arc::new(move |items: Vec<DragOutItem>| {
        logging
            .starts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(
                items
                    .into_iter()
                    .map(|item| (item.name, item.is_dir))
                    .collect(),
            );
        let answer = answer.clone();
        let gate = gate.clone();
        let resolved = Arc::clone(&logging);
        Box::pin(async move {
            if let Some(gate) = gate {
                gate.notified().await;
            }
            *resolved
                .resolutions
                .lock()
                .unwrap_or_else(PoisonError::into_inner) += 1;
            answer
        })
    });

    extra.refresh_drop_folder = Arc::new(move |directory: PathBuf| {
        log.refreshes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(directory);
        Box::pin(async { Ok(()) })
    });
    extra
}

/// A window whose drawer answers drag-outs, and the log of what it asked for.
fn open_with_drag_out<'a>(
    cx: &'a mut TestAppContext,
    mock: &MockSftp,
    answers: DragAnswers,
) -> (Harness<'a>, Arc<DragLog>) {
    let mut harness = Harness::new(cx, mock, small_preview());
    let log = Arc::new(DragLog::default());
    harness.set_extra_operations(drag_out_operations(Arc::clone(&log), answers));
    (harness, log)
}

/// A local path collection shaped like the platform reports one.
fn external_paths() -> ExternalPaths {
    let mut paths = ExternalPaths::default();
    paths.0.push(PathBuf::from("/local/upload.txt"));
    paths
}

/// Presses the left button at `from`, moves to `to` with it held, and releases.
fn press_and_drag(harness: &mut Harness<'_>, from: Point<Pixels>, to: Point<Pixels>) {
    harness
        .visual
        .simulate_mouse_down(from, MouseButton::Left, Default::default());
    harness
        .visual
        .simulate_mouse_move(to, Some(MouseButton::Left), Default::default());
    harness
        .visual
        .simulate_mouse_up(to, MouseButton::Left, Default::default());
    harness.render();
}

/// The center of the drawer, in window coordinates.
fn drawer_center(harness: &mut Harness<'_>) -> Point<Pixels> {
    harness
        .bounds(DRAWER_ID)
        .expect("the drawer is laid out")
        .center()
}

/// Sends the file-drop events a local drag over the drawer produces.
fn dispatch_file_drop(harness: &mut Harness<'_>, position: Point<Pixels>) {
    harness.visual.update(|window, cx| {
        window.dispatch_event(
            FileDropEvent::Entered {
                position,
                paths: external_paths(),
            }
            .to_platform_input(),
            cx,
        );
        window.dispatch_event(FileDropEvent::Pending { position }.to_platform_input(), cx);
        window.dispatch_event(FileDropEvent::Submit { position }.to_platform_input(), cx);
    });
    harness.render();
}

/// Sends the hover events a local drag makes while it stays over the drawer.
fn dispatch_file_hover(harness: &mut Harness<'_>, position: Point<Pixels>) {
    harness.visual.update(|window, cx| {
        window.dispatch_event(
            FileDropEvent::Entered {
                position,
                paths: external_paths(),
            }
            .to_platform_input(),
            cx,
        );
        window.dispatch_event(FileDropEvent::Pending { position }.to_platform_input(), cx);
    });
    harness.render();
}

/// Gives a file drop that must be ignored time to reach the operation log.
///
/// The upload pre-flight starts on the controller's runtime, so a guard that
/// let the drop through would log its request a moment later; waiting out that
/// window keeps the negative assertions honest.
fn let_the_drop_settle(harness: &mut Harness<'_>) {
    let deadline = Instant::now() + Duration::from_millis(150);
    while Instant::now() < deadline {
        harness.visual.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The pre-flight report of one download collision.
fn one_conflict() -> ConflictReport {
    ConflictReport {
        total: 1,
        file_count: 1,
        conflicts: vec![TransferConflict {
            source_path: "/home/user/a.txt".to_owned(),
            target_path: "/local/drop/a.txt".to_owned(),
            source_size: 1,
            source_mtime: Some(1_700_000_000_000),
            target_size: 1,
            target_mtime: Some(1_700_000_000_000),
            target_is_dir: false,
        }],
    }
}

/// The localized message a drag that found no target folder reports.
fn unknown_target_message(harness: &mut Harness<'_>) -> String {
    harness.visual.update(|_, cx| {
        LocaleGlobal::get(cx)
            .expect("the window installs its locale")
            .read(cx)
            .text(keys::sftp::ERRORS_DRAG_OUT_UNKNOWN_TARGET)
            .expect("the drag-out message is translated")
    })
}

#[gpui_kit::test]
fn a_dropped_row_downloads_through_a_folder_batch_and_refreshes_it(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(
        START_DIR,
        vec![file(START_DIR, "a.txt", 1), file(START_DIR, "b.txt", 2)],
    );
    let (mut harness, log) = open_with_drag_out(cx, &mock, DragAnswers::default());
    let tab_id = harness.open_drawer();

    // A plain click highlights the row; only a press on the highlighted row
    // starts the drag, as the WebView's `isActive` check decides.
    assert!(harness.click_row(&tab_id, "a.txt"));
    let center = harness
        .row_center(&tab_id, "a.txt")
        .expect("the row is laid out");
    press_and_drag(
        &mut harness,
        center,
        gpui_kit::point(center.x + gpui_kit::px(20.0), center.y + gpui_kit::px(2.0)),
    );

    harness.wait_until("the native drag to start", |_| log.starts().len() == 1);
    assert_eq!(log.starts(), vec![vec![("a.txt".to_owned(), false)]]);
    harness.wait_until("the drop target to be listed again", |_| {
        !log.refreshes().is_empty()
    });

    let downloads = harness.ops.log.download_batches();
    assert_eq!(downloads.len(), 1, "one drop is one folder batch");
    assert_eq!(
        downloads[0].remote_paths,
        vec!["/home/user/a.txt".to_owned()]
    );
    assert_eq!(downloads[0].local_parent_path, DROP_DIR);
    assert!(
        harness.ops.log.download_files().is_empty(),
        "a drag-out downloads through the folder batch, even for one file"
    );
    assert_eq!(log.refreshes(), vec![PathBuf::from(DROP_DIR)]);
}

#[gpui_kit::test]
fn dragging_a_selected_row_carries_the_whole_selection(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(
        START_DIR,
        vec![file(START_DIR, "a.txt", 1), file(START_DIR, "b.txt", 2)],
    );
    let (mut harness, log) = open_with_drag_out(cx, &mock, DragAnswers::default());
    let tab_id = harness.open_drawer();

    assert!(harness.click_row_with(&tab_id, "a.txt", select_modifier()));
    assert!(harness.click_row_with(&tab_id, "b.txt", select_modifier()));
    assert_eq!(
        harness.selection(&tab_id),
        vec!["/home/user/a.txt".to_owned(), "/home/user/b.txt".to_owned()]
    );

    let center = harness
        .row_center(&tab_id, "a.txt")
        .expect("the selected row is laid out");
    press_and_drag(
        &mut harness,
        center,
        gpui_kit::point(center.x + gpui_kit::px(20.0), center.y + gpui_kit::px(2.0)),
    );

    harness.wait_until("the native drag to start", |_| log.starts().len() == 1);
    assert_eq!(
        log.starts(),
        vec![vec![
            ("a.txt".to_owned(), false),
            ("b.txt".to_owned(), false)
        ]],
        "one press on a selected row drags every selected row"
    );
    harness.wait_until("the drop target to be listed again", |_| {
        !log.refreshes().is_empty()
    });
    let downloads = harness.ops.log.download_batches();
    assert_eq!(downloads.len(), 1);
    assert_eq!(
        downloads[0].remote_paths,
        vec!["/home/user/a.txt".to_owned(), "/home/user/b.txt".to_owned()]
    );
}

#[gpui_kit::test]
fn a_failed_download_still_refreshes_the_drop_target(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "a.txt", 1)]);
    let (mut harness, log) = open_with_drag_out(cx, &mock, DragAnswers::default());
    let tab_id = harness.open_drawer();
    harness.ops.log.fail_downloads("connection lost");

    assert!(harness.click_row(&tab_id, "a.txt"));
    let center = harness
        .row_center(&tab_id, "a.txt")
        .expect("the row is laid out");
    press_and_drag(
        &mut harness,
        center,
        gpui_kit::point(center.x + gpui_kit::px(20.0), center.y + gpui_kit::px(2.0)),
    );

    harness.wait_until("the download to fail", |harness| {
        harness
            .state(&tab_id, |state| {
                state.error.as_deref() == Some("connection lost")
            })
            .unwrap_or(false)
    });
    harness.wait_until("the drop target to be listed again", |_| {
        !log.refreshes().is_empty()
    });

    assert_eq!(harness.ops.log.download_batches().len(), 1);
    assert_eq!(log.refreshes(), vec![PathBuf::from(DROP_DIR)]);
}

#[gpui_kit::test]
fn a_press_that_stays_within_the_threshold_is_still_a_click(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(
        START_DIR,
        vec![
            file(START_DIR, "a.txt", 1),
            file(START_DIR, "b.txt", 2),
            file(START_DIR, "c.txt", 3),
        ],
    );
    let (mut harness, log) = open_with_drag_out(cx, &mock, DragAnswers::default());
    let tab_id = harness.open_drawer();

    assert!(harness.click_row_with(&tab_id, "a.txt", select_modifier()));
    let center = harness
        .row_center(&tab_id, "b.txt")
        .expect("the row is laid out");
    // A nudge shorter than the four-pixel threshold keeps the press a click.
    press_and_drag(
        &mut harness,
        center,
        gpui_kit::point(center.x + gpui_kit::px(2.0), center.y + gpui_kit::px(1.0)),
    );
    assert_eq!(
        harness.selection(&tab_id),
        vec!["/home/user/a.txt".to_owned(), "/home/user/b.txt".to_owned()],
        "the click that ended the press toggled the row"
    );

    // A move without the button must not revive the press or its suppression.
    harness.visual.simulate_mouse_move(
        gpui_kit::point(center.x + gpui_kit::px(70.0), center.y + gpui_kit::px(70.0)),
        None,
        Default::default(),
    );
    harness.render();
    assert!(harness.click_row_with(&tab_id, "c.txt", Default::default()));
    assert_eq!(
        harness.selection(&tab_id),
        vec![
            "/home/user/a.txt".to_owned(),
            "/home/user/b.txt".to_owned(),
            "/home/user/c.txt".to_owned(),
        ],
        "a later click is not suppressed by the aborted drag"
    );

    assert!(log.starts().is_empty(), "a short press never drags");
    assert!(harness.ops.log.download_batches().is_empty());
    assert!(log.refreshes().is_empty());
}

#[gpui_kit::test]
fn an_unknown_target_reports_the_localized_message(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "a.txt", 1)]);
    let answers = DragAnswers {
        drag: Ok(DragOutResult::UnknownTarget),
        ..DragAnswers::default()
    };
    let (mut harness, log) = open_with_drag_out(cx, &mock, answers);
    let tab_id = harness.open_drawer();
    let expected = unknown_target_message(&mut harness);

    assert!(harness.click_row(&tab_id, "a.txt"));
    let center = harness
        .row_center(&tab_id, "a.txt")
        .expect("the row is laid out");
    press_and_drag(
        &mut harness,
        center,
        gpui_kit::point(center.x + gpui_kit::px(20.0), center.y + gpui_kit::px(2.0)),
    );

    harness.wait_until("the unknown target to be reported", |harness| {
        harness
            .state(&tab_id, |state| {
                state.error.as_deref() == Some(expected.as_str())
            })
            .unwrap_or(false)
    });
    assert_eq!(
        expected, "Drop the files on a folder or on the desktop to download them there.",
        "the test reads the English locale the window installed"
    );
    assert!(harness.shown(ERROR_ALERT_ID));
    let checks = harness.ops.log.download_checks();
    assert!(checks.is_empty(), "no folder batch starts without a target");
    assert!(harness.ops.log.download_batches().is_empty());
    assert!(log.refreshes().is_empty());
}

#[gpui_kit::test]
fn an_unsupported_platform_falls_back_to_the_pointer_sweep(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(
        START_DIR,
        vec![
            file(START_DIR, "a.txt", 1),
            file(START_DIR, "b.txt", 2),
            file(START_DIR, "c.txt", 3),
        ],
    );
    let answers = DragAnswers {
        supports: false,
        ..DragAnswers::default()
    };
    let (mut harness, log) = open_with_drag_out(cx, &mock, answers);
    let tab_id = harness.open_drawer();

    assert!(harness.click_row(&tab_id, "a.txt"));
    let start = harness
        .row_center(&tab_id, "a.txt")
        .expect("the first row is laid out");
    let end = harness
        .row_center(&tab_id, "c.txt")
        .expect("the third row is laid out");
    harness.drag_between(start, end);

    assert!(
        log.starts().is_empty(),
        "a platform without drag-out never starts a drag"
    );
    assert_eq!(
        harness.selection(&tab_id),
        vec![
            "/home/user/a.txt".to_owned(),
            "/home/user/b.txt".to_owned(),
            "/home/user/c.txt".to_owned(),
        ]
    );
    assert_eq!(
        harness.state(&tab_id, |state| state.selection_mode),
        Some(true)
    );
}

#[gpui_kit::test]
fn a_file_drop_that_matches_a_drag_out_is_ignored_until_it_settles(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "a.txt", 1)]);
    let gate = Arc::new(Notify::new());
    let answers = DragAnswers {
        drag: Ok(DragOutResult::Cancelled),
        gate: Some(Arc::clone(&gate)),
        ..DragAnswers::default()
    };
    let (mut harness, log) = open_with_drag_out(cx, &mock, answers);
    let tab_id = harness.open_drawer();
    let controller = harness.controller();

    assert!(harness.click_row(&tab_id, "a.txt"));
    let center = harness
        .row_center(&tab_id, "a.txt")
        .expect("the row is laid out");
    press_and_drag(
        &mut harness,
        center,
        gpui_kit::point(center.x + gpui_kit::px(20.0), center.y + gpui_kit::px(2.0)),
    );
    assert!(
        controller.is_drag_out_active(),
        "the gated native session counts as active"
    );

    // The file manager reports the drawer's own drag as an external drop a
    // moment before the native session answers.
    let center = drawer_center(&mut harness);
    dispatch_file_drop(&mut harness, center);
    let_the_drop_settle(&mut harness);
    assert!(!harness.shown(DRAG_OVERLAY_ID));
    assert!(
        harness.ops.log.upload_checks().is_empty(),
        "a self-drop never checks for upload conflicts"
    );
    assert!(
        harness.ops.log.uploads().is_empty(),
        "a self-drop never starts an upload"
    );

    // The window keeps ignoring the drop while the settle window is open.
    gate.notify_one();
    harness.wait_until("the native session to resolve", |_| log.resolutions() == 1);
    assert!(
        controller.is_drag_out_active(),
        "the settle window is still open right after the native session answers"
    );
    dispatch_file_drop(&mut harness, center);
    let_the_drop_settle(&mut harness);
    assert!(!harness.shown(DRAG_OVERLAY_ID));
    assert!(harness.ops.log.upload_checks().is_empty());
    assert!(harness.ops.log.uploads().is_empty());

    // Once the draw settled, an external drag shows the hint again.
    harness.wait_until("the drag-out to settle", |harness| {
        !harness.controller().is_drag_out_active()
    });
    dispatch_file_hover(&mut harness, center);
    assert!(
        harness.shown(DRAG_OVERLAY_ID),
        "a normal external drag shows the upload hint again"
    );
    harness.visual.update(|window, cx| {
        window.dispatch_event(FileDropEvent::Exited.to_platform_input(), cx);
    });
}

#[gpui_kit::test]
fn confirming_a_conflict_after_a_drop_downloads_and_refreshes(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "a.txt", 1)]);
    let (mut harness, log) = open_with_drag_out(cx, &mock, DragAnswers::default());
    harness
        .ops
        .log
        .set_reports(ConflictReport::default(), one_conflict());
    let tab_id = harness.open_drawer();

    assert!(harness.click_row(&tab_id, "a.txt"));
    let center = harness
        .row_center(&tab_id, "a.txt")
        .expect("the row is laid out");
    press_and_drag(
        &mut harness,
        center,
        gpui_kit::point(center.x + gpui_kit::px(20.0), center.y + gpui_kit::px(2.0)),
    );

    harness.wait_until("the conflict prompt", |harness| {
        harness.shown(CONFLICT_DIALOG_ID)
    });
    assert!(
        harness.ops.log.download_batches().is_empty(),
        "a collision holds the batch back until the prompt is answered"
    );
    assert!(log.refreshes().is_empty());

    harness.press("enter");
    harness.wait_until("the download batch to start", |harness| {
        !harness.ops.log.download_batches().is_empty()
    });
    harness.wait_until("the drop target to be listed again", |_| {
        !log.refreshes().is_empty()
    });

    let downloads = harness.ops.log.download_batches();
    assert_eq!(downloads.len(), 1);
    assert_eq!(
        downloads[0].remote_paths,
        vec!["/home/user/a.txt".to_owned()]
    );
    assert_eq!(downloads[0].local_parent_path, DROP_DIR);
    assert_eq!(log.refreshes(), vec![PathBuf::from(DROP_DIR)]);
}
