//! Starting a native drag of remote rows and downloading them where they
//! were dropped.
//!
//! The native session starts while the mouse button that began the press is
//! still held, so a drag begins counting before this module returns. Once it
//! resolves, the count keeps a short settle window because the window and the
//! file manager can report the drop a moment later. A drop downloads through
//! the folder batch, even for one file, so the conflict prompt and the
//! transfer list behave as they do for any other download.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use tokio::runtime::Handle;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::sftp::entry::SftpDirectoryEntry;
use tterm_platform::drag::DragOutResult;

use super::super::drag_out::drag_out_items;
use super::super::operations::extra::SftpRefreshDropFolder;
use super::super::operations::{
    SftpCheckDownloadConflicts, SftpCheckDownloadConflictsRequest, SftpDownloadPaths,
};
use super::transfers::{
    DownloadBatch, fail_conflict_check, hold_download, start_download_batch, stop_conflict_check,
};
use super::{SftpDrawerController, SftpWake, Shared};

/// One download pre-flight started by a drop on a folder.
///
/// A drag-out's task cannot borrow the controller, so everything the
/// pre-flight needs is snapshotted here before the native session starts.
pub(super) struct DownloadPathsCheck {
    /// The runtime the batch runs on.
    pub(super) runtime: Handle,
    /// The state every drawer of the window shares.
    pub(super) shared: Arc<Mutex<Shared>>,
    /// Notifies the view that a change is ready to draw.
    pub(super) wake: SftpWake,
    /// Counts what the download would replace.
    pub(super) check: SftpCheckDownloadConflicts,
    /// Runs the batch once the check is clean.
    pub(super) download: SftpDownloadPaths,
    /// Lists the drop target again once the batch ends.
    pub(super) refresh: SftpRefreshDropFolder,
    /// The tab whose drawer asked for the download.
    pub(super) tab_id: String,
    /// The connection options the tab was opened with.
    pub(super) connection: PtyConnectionOptions,
    /// The remote files and folders to fetch.
    pub(super) remote_paths: Vec<String>,
    /// The local directory they land in.
    pub(super) local_parent_path: String,
    /// Whether the drop target must be refreshed when the batch ends.
    pub(super) refresh_drop_folder: bool,
}

/// Runs one download pre-flight, holding or starting its batch.
pub(super) async fn run_download_paths_check(context: DownloadPathsCheck) {
    let DownloadPathsCheck {
        runtime,
        shared,
        wake,
        check,
        download,
        refresh,
        tab_id,
        connection,
        remote_paths,
        local_parent_path,
        refresh_drop_folder,
    } = context;
    let request = SftpCheckDownloadConflictsRequest {
        tab_id: tab_id.clone(),
        connection: connection.clone(),
        remote_paths: remote_paths.clone(),
        local_parent_path: local_parent_path.clone(),
    };
    match (check)(request).await {
        Ok(report) if report.total > 0 => {
            hold_download(
                &shared,
                &tab_id,
                remote_paths,
                local_parent_path,
                report,
                refresh_drop_folder,
            );
            (wake)();
        }
        Ok(_) => {
            stop_conflict_check(&shared, &tab_id);
            start_download_batch(DownloadBatch {
                runtime,
                shared,
                wake: Arc::clone(&wake),
                download,
                tab_id,
                connection,
                remote_paths,
                local_parent_path,
                policy: None,
                refresh_drop_folder: refresh_drop_folder.then_some(refresh),
            });
            (wake)();
        }
        Err(error) => {
            fail_conflict_check(&shared, &tab_id, error);
            (wake)();
            if refresh_drop_folder {
                let _ = (refresh)(PathBuf::from(local_parent_path)).await;
            }
        }
    }
}

impl SftpDrawerController {
    /// Whether the platform can report the folder a drag-out was dropped on.
    pub fn supports_drag_out(&self) -> bool {
        self.operations_snapshot().extra.supports_drag_out()
    }

    /// Whether a drag-out is in flight or its settle window is still open.
    pub fn is_drag_out_active(&self) -> bool {
        self.shared().drag_out.is_active()
    }

    /// Lists `directory` again once a drag-out's download ends.
    pub(super) fn spawn_refresh_drop_folder(&self, directory: PathBuf) {
        let refresh = self.operations_snapshot().extra.refresh_drop_folder;
        self.runtime.spawn(async move {
            let _ = (refresh)(directory).await;
        });
    }

    /// Starts a native drag of `entries` and downloads them where dropped.
    ///
    /// The drag counts as active before this returns, so the window's own file
    /// drop ignores it from the first moment. Returns whether the drag was
    /// started.
    pub fn start_drag_out(
        &self,
        tab_id: &str,
        connection: PtyConnectionOptions,
        entries: Vec<SftpDirectoryEntry>,
        unknown_target_message: String,
    ) -> bool {
        if entries.is_empty() || !self.supports_drag_out() {
            return false;
        }
        if self.with_state(tab_id, |_| ()).is_none() {
            return false;
        }
        let operations = self.operations_snapshot();
        let start_drag = operations.extra.start_drag_out;
        let refresh = operations.extra.refresh_drop_folder;
        let check = operations.check_download_conflicts;
        let download = operations.download_paths;
        let remote_paths = entries.iter().map(|entry| entry.path.clone()).collect();
        let items = drag_out_items(&entries);
        let connection = self.connection_for(tab_id, &connection);
        let shared = Arc::clone(&self.shared);
        let wake = Arc::clone(&self.wake);
        let runtime = self.runtime.clone();
        let tab = tab_id.to_owned();
        self.shared().drag_out.begin();
        self.runtime.spawn(async move {
            let outcome = (start_drag)(items).await;
            shared
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .drag_out
                .end();
            match outcome {
                Ok(DragOutResult::Dropped { directory }) => {
                    run_download_paths_check(DownloadPathsCheck {
                        runtime,
                        shared: Arc::clone(&shared),
                        wake: Arc::clone(&wake),
                        check,
                        download,
                        refresh,
                        tab_id: tab,
                        connection,
                        remote_paths,
                        local_parent_path: directory,
                        refresh_drop_folder: true,
                    })
                    .await;
                }
                Ok(DragOutResult::UnknownTarget) => {
                    set_drag_out_error(&shared, &wake, &tab, unknown_target_message);
                }
                Ok(DragOutResult::Cancelled) => {}
                Err(error) => set_drag_out_error(&shared, &wake, &tab, error),
            }
        });
        true
    }
}

/// Shows `error` on the tab's drawer and asks the view to repaint.
fn set_drag_out_error(shared: &Mutex<Shared>, wake: &SftpWake, tab_id: &str, error: String) {
    if let Some(state) = shared
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .tabs
        .get_mut(tab_id)
    {
        state.error = Some(error);
    }
    (wake)();
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::mpsc::Receiver;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use tokio::sync::Notify;

    use tterm_core::sftp::conflict::ConflictPolicy;
    use tterm_core::sftp::internal::api::conflict::ConflictReport;
    use tterm_platform::drag::{DragOutItem, DragOutResult};

    use super::super::SftpDrawerController;
    use crate::sftp_drawer::dialog_state::{SftpConflictDirection, SftpDialogState};
    use crate::sftp_drawer::operations::extra::SftpExtraOperations;
    use crate::sftp_drawer::operations::{
        SftpCheckDownloadConflicts, SftpCheckDownloadConflictsRequest, SftpDownloadPaths,
        SftpDownloadPathsRequest, SftpOperations,
    };
    use crate::sftp_drawer::state::SftpDrawerState;
    use crate::sftp_drawer::test_support::{
        WAIT, entry, open_drawer, recording_loader, runtime, ssh_connection, wait_until,
        wake_channel,
    };
    use crate::sftp_drawer::transfers::SftpTransferStatus;

    /// The message a drag reports when no target folder is known.
    const UNKNOWN_TARGET: &str =
        "Drop the files on a folder or on the desktop to download them there.";

    /// The tab every test opens its drawer on.
    const TAB_ID: &str = "gpui-drag-out";

    /// The name and kind of each item one native drag was asked to carry.
    type DragOutItems = Vec<(String, bool)>;

    /// The requests the mock drag-out operations received.
    #[derive(Default)]
    struct DragOutLog {
        starts: Arc<Mutex<Vec<DragOutItems>>>,
        resolutions: Arc<Mutex<usize>>,
        checks: Arc<Mutex<Vec<SftpCheckDownloadConflictsRequest>>>,
        downloads: Arc<Mutex<Vec<SftpDownloadPathsRequest>>>,
        refreshes: Arc<Mutex<Vec<PathBuf>>>,
    }

    /// The answers the mock drag-out operations give.
    #[derive(Clone)]
    struct DragOutAnswers {
        drag: Result<DragOutResult, String>,
        check: Result<ConflictReport, String>,
        download: Result<(), String>,
        supports: bool,
    }

    impl Default for DragOutAnswers {
        fn default() -> Self {
            Self {
                drag: Ok(DragOutResult::Dropped {
                    directory: "/local/drop".to_owned(),
                }),
                check: Ok(ConflictReport::default()),
                download: Ok(()),
                supports: true,
            }
        }
    }

    fn conflict_report(total: usize) -> ConflictReport {
        ConflictReport {
            total,
            file_count: total,
            conflicts: Vec::new(),
        }
    }

    fn mock_operations(
        log: &DragOutLog,
        answers: &DragOutAnswers,
        gate: &Arc<Notify>,
    ) -> SftpOperations {
        let mut extra = SftpExtraOperations::unavailable();
        extra.supports_drag_out = answers.supports;

        let starts = Arc::clone(&log.starts);
        let resolutions = Arc::clone(&log.resolutions);
        let answer = answers.drag.clone();
        let start_gate = Arc::clone(gate);
        extra.start_drag_out = Arc::new(move |items: Vec<DragOutItem>| {
            starts.lock().expect("the request log").push(
                items
                    .into_iter()
                    .map(|item| (item.name, item.is_dir))
                    .collect(),
            );
            let answer = answer.clone();
            let resolutions = Arc::clone(&resolutions);
            let gate = Arc::clone(&start_gate);
            Box::pin(async move {
                gate.notified().await;
                *resolutions.lock().expect("the request log") += 1;
                answer
            })
        });

        let refreshes = Arc::clone(&log.refreshes);
        extra.refresh_drop_folder = Arc::new(move |directory: PathBuf| {
            refreshes.lock().expect("the request log").push(directory);
            Box::pin(async { Ok(()) })
        });

        let checks = Arc::clone(&log.checks);
        let answer = answers.check.clone();
        let check_download_conflicts: SftpCheckDownloadConflicts =
            Arc::new(move |request: SftpCheckDownloadConflictsRequest| {
                checks.lock().expect("the request log").push(request);
                let answer = answer.clone();
                Box::pin(async move { answer })
            });

        let downloads = Arc::clone(&log.downloads);
        let answer = answers.download.clone();
        let download_paths: SftpDownloadPaths =
            Arc::new(move |request: SftpDownloadPathsRequest| {
                downloads.lock().expect("the request log").push(request);
                let answer = answer.clone();
                Box::pin(async move { answer })
            });

        SftpOperations {
            check_download_conflicts,
            download_paths,
            extra,
            ..SftpOperations::unavailable()
        }
    }

    /// A loaded drawer on an in-memory server, with the mock's log.
    struct Fixture {
        controller: SftpDrawerController,
        notifications: Receiver<()>,
        log: DragOutLog,
        gate: Arc<Notify>,
    }

    impl Fixture {
        fn new(runtime: &tokio::runtime::Runtime, answers: DragOutAnswers) -> Self {
            let log = DragOutLog::default();
            let gate = Arc::new(Notify::new());
            let operations = mock_operations(&log, &answers, &gate);
            let (wake, notifications) = wake_channel();
            let controller = SftpDrawerController::with_loader_and_operations(
                recording_loader(Arc::new(Mutex::new(Vec::new())), "/home/user"),
                operations,
                runtime.handle().clone(),
                wake,
            );
            open_drawer(&controller, TAB_ID, &notifications);
            Self {
                controller,
                notifications,
                log,
                gate,
            }
        }

        fn start(&self) -> bool {
            self.controller.start_drag_out(
                TAB_ID,
                ssh_connection(),
                vec![entry("/home/user", "report.txt", false)],
                UNKNOWN_TARGET.to_owned(),
            )
        }

        fn release(&self) {
            self.gate.notify_one();
        }

        fn wait(&self, done: impl Fn(&SftpDrawerState) -> bool) {
            wait_until(&self.controller, TAB_ID, &self.notifications, done);
        }

        fn wait_for_resolution(&self) {
            let deadline = Instant::now() + WAIT;
            while *self.log.resolutions.lock().expect("the request log") == 0 {
                assert!(Instant::now() < deadline, "the drag did not resolve");
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        fn wait_for_refreshes(&self, count: usize) {
            let deadline = Instant::now() + WAIT;
            while self.log.refreshes.lock().expect("the request log").len() < count {
                assert!(
                    Instant::now() < deadline,
                    "the drop target was not refreshed"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        fn wait_for_settle(&self) {
            let deadline = Instant::now() + WAIT;
            while self.controller.is_drag_out_active() {
                assert!(
                    Instant::now() < deadline,
                    "the drag stayed active past its settle window"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        fn downloads(&self) -> Vec<SftpDownloadPathsRequest> {
            self.log.downloads.lock().expect("the request log").clone()
        }

        fn refreshes(&self) -> Vec<PathBuf> {
            self.log.refreshes.lock().expect("the request log").clone()
        }

        fn starts(&self) -> usize {
            self.log.starts.lock().expect("the request log").len()
        }

        fn checks(&self) -> usize {
            self.log.checks.lock().expect("the request log").len()
        }
    }

    fn is_download_prompt(state: &SftpDrawerState) -> bool {
        matches!(
            state.dialog,
            SftpDialogState::Conflict {
                direction: SftpConflictDirection::Download,
                ..
            }
        ) && state.pending_transfer.is_some()
    }

    #[test]
    fn a_dropped_drag_downloads_through_a_folder_batch_and_refreshes() {
        let runtime = runtime();
        let fixture = Fixture::new(&runtime, DragOutAnswers::default());
        assert!(fixture.start());
        assert!(fixture.controller.is_drag_out_active());

        fixture.release();
        fixture.wait(|state| {
            !state.transfers.is_empty()
                && state.transfers.iter().all(|item| !item.status.is_active())
        });
        fixture.wait_for_refreshes(1);

        let downloads = fixture.downloads();
        assert_eq!(downloads.len(), 1);
        assert_eq!(
            downloads[0].remote_paths,
            vec!["/home/user/report.txt".to_owned()]
        );
        assert_eq!(downloads[0].local_parent_path, "/local/drop");
        assert_eq!(fixture.starts(), 1);
        assert_eq!(fixture.refreshes(), vec![PathBuf::from("/local/drop")]);
    }

    #[test]
    fn a_failed_download_still_refreshes_the_drop_target() {
        let runtime = runtime();
        let answers = DragOutAnswers {
            download: Err("The disk is full.".to_owned()),
            ..DragOutAnswers::default()
        };
        let fixture = Fixture::new(&runtime, answers);
        assert!(fixture.start());

        fixture.release();
        fixture.wait(|state| {
            state
                .transfers
                .iter()
                .any(|item| item.status == SftpTransferStatus::Failed)
        });
        fixture.wait_for_refreshes(1);

        assert_eq!(fixture.downloads().len(), 1);
        assert_eq!(fixture.refreshes(), vec![PathBuf::from("/local/drop")]);
    }

    #[test]
    fn a_failed_conflict_check_still_refreshes_the_drop_target() {
        let runtime = runtime();
        let answers = DragOutAnswers {
            check: Err("The conflict check failed.".to_owned()),
            ..DragOutAnswers::default()
        };
        let fixture = Fixture::new(&runtime, answers);
        assert!(fixture.start());

        fixture.release();
        fixture.wait(|state| state.error.as_deref() == Some("The conflict check failed."));
        fixture.wait_for_refreshes(1);

        assert!(fixture.downloads().is_empty());
        assert_eq!(fixture.refreshes(), vec![PathBuf::from("/local/drop")]);
    }

    #[test]
    fn confirming_a_conflict_downloads_and_refreshes_the_drop_target() {
        let runtime = runtime();
        let answers = DragOutAnswers {
            check: Ok(conflict_report(1)),
            ..DragOutAnswers::default()
        };
        let fixture = Fixture::new(&runtime, answers);
        assert!(fixture.start());

        fixture.release();
        fixture.wait(is_download_prompt);
        assert!(
            fixture.downloads().is_empty(),
            "a collision holds the batch back"
        );

        assert!(fixture.controller.confirm_conflict_and_transfer(
            TAB_ID,
            ssh_connection(),
            Some(ConflictPolicy::Overwrite),
        ));
        fixture.wait(|state| {
            !state.transfers.is_empty()
                && state.transfers.iter().all(|item| !item.status.is_active())
                && state.dialog.is_none()
        });
        fixture.wait_for_refreshes(1);

        let downloads = fixture.downloads();
        assert_eq!(downloads.len(), 1);
        assert_eq!(
            downloads[0].conflict_policy,
            Some(ConflictPolicy::Overwrite)
        );
        assert_eq!(fixture.refreshes(), vec![PathBuf::from("/local/drop")]);
    }

    #[test]
    fn cancelling_a_conflict_refreshes_without_downloading() {
        let runtime = runtime();
        let answers = DragOutAnswers {
            check: Ok(conflict_report(1)),
            ..DragOutAnswers::default()
        };
        let fixture = Fixture::new(&runtime, answers);
        assert!(fixture.start());

        fixture.release();
        fixture.wait(is_download_prompt);
        assert!(
            !fixture
                .controller
                .confirm_conflict_and_transfer(TAB_ID, ssh_connection(), None)
        );
        fixture.wait_for_refreshes(1);

        assert!(fixture.downloads().is_empty());
        assert_eq!(fixture.refreshes(), vec![PathBuf::from("/local/drop")]);
        assert!(
            fixture
                .controller
                .with_state(TAB_ID, |state| state.pending_transfer.is_none()
                    && state.dialog.is_none())
                .expect("the tab's drawer exists")
        );
    }

    #[test]
    fn closing_the_conflict_dialog_refreshes_without_downloading() {
        let runtime = runtime();
        let answers = DragOutAnswers {
            check: Ok(conflict_report(1)),
            ..DragOutAnswers::default()
        };
        let fixture = Fixture::new(&runtime, answers);
        assert!(fixture.start());

        fixture.release();
        fixture.wait(is_download_prompt);
        fixture.controller.close_dialog(TAB_ID);
        fixture.wait_for_refreshes(1);

        assert!(fixture.downloads().is_empty());
        assert_eq!(fixture.refreshes(), vec![PathBuf::from("/local/drop")]);
    }

    #[test]
    fn removing_a_tab_with_a_held_download_refreshes_the_drop_target() {
        let runtime = runtime();
        let answers = DragOutAnswers {
            check: Ok(conflict_report(1)),
            ..DragOutAnswers::default()
        };
        let fixture = Fixture::new(&runtime, answers);
        assert!(fixture.start());

        fixture.release();
        fixture.wait(is_download_prompt);
        fixture.controller.remove_tab(TAB_ID);
        fixture.wait_for_refreshes(1);

        assert!(fixture.downloads().is_empty());
        assert_eq!(fixture.refreshes(), vec![PathBuf::from("/local/drop")]);
    }

    #[test]
    fn an_unknown_target_reports_the_message_without_downloading() {
        let runtime = runtime();
        let answers = DragOutAnswers {
            drag: Ok(DragOutResult::UnknownTarget),
            ..DragOutAnswers::default()
        };
        let fixture = Fixture::new(&runtime, answers);
        assert!(fixture.start());

        fixture.release();
        fixture.wait(|state| state.error.as_deref() == Some(UNKNOWN_TARGET));

        assert!(fixture.downloads().is_empty());
        assert!(fixture.checks() == 0);
        assert!(fixture.refreshes().is_empty());
        assert!(
            fixture.controller.is_drag_out_active(),
            "the settle window is still open right after the drag resolves"
        );
    }

    #[test]
    fn a_cancelled_drag_does_nothing() {
        let runtime = runtime();
        let answers = DragOutAnswers {
            drag: Ok(DragOutResult::Cancelled),
            ..DragOutAnswers::default()
        };
        let fixture = Fixture::new(&runtime, answers);
        assert!(fixture.start());

        fixture.release();
        fixture.wait_for_resolution();
        fixture.wait_for_settle();

        assert!(fixture.downloads().is_empty());
        assert!(fixture.checks() == 0);
        assert!(fixture.refreshes().is_empty());
        assert!(
            fixture
                .controller
                .with_state(TAB_ID, |state| state.error.is_none())
                .expect("the tab's drawer exists")
        );
    }

    #[test]
    fn a_failed_drag_reports_its_error() {
        let runtime = runtime();
        let answers = DragOutAnswers {
            drag: Err("The drag could not start.".to_owned()),
            ..DragOutAnswers::default()
        };
        let fixture = Fixture::new(&runtime, answers);
        assert!(fixture.start());

        fixture.release();
        fixture.wait(|state| state.error.as_deref() == Some("The drag could not start."));

        assert!(fixture.downloads().is_empty());
        assert!(fixture.refreshes().is_empty());
    }

    #[test]
    fn an_unsupported_platform_never_starts_a_drag() {
        let runtime = runtime();
        let answers = DragOutAnswers {
            supports: false,
            ..DragOutAnswers::default()
        };
        let fixture = Fixture::new(&runtime, answers);

        assert!(!fixture.start());
        assert_eq!(fixture.starts(), 0);
        assert!(!fixture.controller.is_drag_out_active());
    }

    #[test]
    fn a_drag_stays_active_while_it_runs_and_through_the_settle_window() {
        let runtime = runtime();
        let answers = DragOutAnswers {
            drag: Ok(DragOutResult::UnknownTarget),
            ..DragOutAnswers::default()
        };
        let fixture = Fixture::new(&runtime, answers);
        assert!(fixture.start());
        assert!(fixture.controller.is_drag_out_active());

        fixture.release();
        fixture.wait_for_resolution();
        fixture.wait(|state| state.error.is_some());
        assert!(fixture.controller.is_drag_out_active());

        fixture.wait_for_settle();
        assert!(!fixture.controller.is_drag_out_active());
    }
}
