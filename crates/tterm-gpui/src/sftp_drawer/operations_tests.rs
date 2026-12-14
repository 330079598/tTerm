//! Behaviour tests for the drawer's asynchronous entry operations.

use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};

use tterm_core::events::sftp::SftpEvent;
use tterm_core::events::sftp::delete::{
    DeleteBatchCompleteEvent, DeleteBatchStartEvent, DeleteMethod,
};
use tterm_core::sftp::conflict::ConflictPolicy;
use tterm_core::sftp::internal::api::archive::{CompressRequest, ExtractRequest};
use tterm_core::sftp::internal::api::conflict::ConflictReport;
use tterm_core::sftp::internal::api::delete::{
    DeleteBatchStartResult, DeleteOptions, DeletePreviewResult,
};
use tterm_core::sftp::internal::api::edit::SftpEditBaseline;
use tterm_core::sftp::internal::api::external::OpenIn;
use tterm_core::sftp::internal::api::search::SearchRequest;
use tterm_core::sftp::search::{SearchEvent, SearchResultSink};

use super::controller::SftpDrawerController;
use super::dialog_state::{SftpConflictDirection, SftpDialogState};
use super::operations::SFTP_OPERATIONS_UNAVAILABLE;
use super::operations::extra::{
    SftpCancelRemoteOperationRequest, SftpCompressEntriesRequest, SftpExternalEditListRequest,
    SftpExternalEditOpenRequest, SftpExternalEditRevealRequest, SftpExternalEditStopRequest,
    SftpExternalEditUploadRequest, SftpExternalOpenWithChoicesRequest, SftpExtraOperations,
    SftpExtractArchiveRequest, SftpOpenFileForEditRequest, SftpSaveEditedFileRequest,
    SftpSearchEntriesRequest,
};
use super::operations::{
    SftpCreateDirectory, SftpCreateDirectoryRequest, SftpDeleteBatch, SftpDeleteBatchRequest,
    SftpDeletePreview, SftpDeletePreviewRequest, SftpOperations, SftpRename, SftpRenameRequest,
    SftpSetPermissions, SftpSetPermissionsRequest,
};
use super::test_support::{
    entry, open_drawer, recording_loader, runtime, ssh_connection, wait_until, wake_channel,
};

/// The batch id the mock deletion reports.
const BATCH_ID: &str = "batch-1";

/// The requests the mock operations received.
#[derive(Default)]
struct OperationLog {
    creates: Arc<Mutex<Vec<SftpCreateDirectoryRequest>>>,
    renames: Arc<Mutex<Vec<SftpRenameRequest>>>,
    previews: Arc<Mutex<Vec<SftpDeletePreviewRequest>>>,
    deletes: Arc<Mutex<Vec<SftpDeleteBatchRequest>>>,
    permission_sets: Arc<Mutex<Vec<SftpSetPermissionsRequest>>>,
}

/// The answers the mock operations give.
#[derive(Clone)]
struct OperationResults {
    create: Result<(), String>,
    rename: Result<(), String>,
    preview: Result<DeletePreviewResult, String>,
    delete: Result<DeleteBatchStartResult, String>,
    permissions: Result<(), String>,
}

impl Default for OperationResults {
    fn default() -> Self {
        Self {
            create: Ok(()),
            rename: Ok(()),
            preview: Ok(DeletePreviewResult {
                command: String::new(),
                should_prompt_for_command: false,
                total_directories: 1,
                total_entries: 2,
                total_files: 1,
                total_truncated: false,
            }),
            delete: Ok(DeleteBatchStartResult {
                batch_id: BATCH_ID.to_owned(),
            }),
            permissions: Ok(()),
        }
    }
}

fn mock_operations(log: &OperationLog, results: &OperationResults) -> SftpOperations {
    let creates = Arc::clone(&log.creates);
    let result = results.create.clone();
    let create_directory: SftpCreateDirectory = Arc::new(move |request| {
        creates.lock().expect("the request log").push(request);
        let result = result.clone();
        Box::pin(async move { result })
    });

    let renames = Arc::clone(&log.renames);
    let result = results.rename.clone();
    let rename: SftpRename = Arc::new(move |request| {
        renames.lock().expect("the request log").push(request);
        let result = result.clone();
        Box::pin(async move { result })
    });

    let previews = Arc::clone(&log.previews);
    let result = results.preview.clone();
    let preview_delete: SftpDeletePreview = Arc::new(move |request| {
        previews.lock().expect("the request log").push(request);
        let result = result.clone();
        Box::pin(async move { result })
    });

    let deletes = Arc::clone(&log.deletes);
    let result = results.delete.clone();
    let delete_entries: SftpDeleteBatch = Arc::new(move |request| {
        deletes.lock().expect("the request log").push(request);
        let result = result.clone();
        Box::pin(async move { result })
    });

    let permission_sets = Arc::clone(&log.permission_sets);
    let result = results.permissions.clone();
    let set_permissions: SftpSetPermissions = Arc::new(move |request| {
        permission_sets
            .lock()
            .expect("the request log")
            .push(request);
        let result = result.clone();
        Box::pin(async move { result })
    });

    SftpOperations {
        create_directory,
        rename,
        preview_delete,
        delete_entries,
        set_permissions,
        ..SftpOperations::unavailable()
    }
}

/// A loaded drawer on an in-memory server, with the mock's log.
struct Fixture {
    controller: SftpDrawerController,
    notifications: Receiver<()>,
    requests: Arc<Mutex<Vec<Option<String>>>>,
    log: OperationLog,
    tab_id: String,
}

impl Fixture {
    fn new(runtime: &tokio::runtime::Runtime, results: &OperationResults) -> Self {
        let log = OperationLog::default();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let (wake, notifications) = wake_channel();
        let controller = SftpDrawerController::with_loader_and_operations(
            recording_loader(Arc::clone(&requests), "/home/user"),
            mock_operations(&log, results),
            runtime.handle().clone(),
            wake,
        );
        let tab_id = "gpui-ops".to_owned();
        open_drawer(&controller, &tab_id, &notifications);
        Self {
            controller,
            notifications,
            requests,
            log,
            tab_id,
        }
    }

    fn wait(&self, done: impl Fn(&super::state::SftpDrawerState) -> bool) {
        wait_until(&self.controller, &self.tab_id, &self.notifications, done);
    }

    fn listing_requests(&self) -> usize {
        self.requests.lock().expect("the request log").len()
    }
}

fn complete_event(tab_id: &str, failed: usize) -> SftpEvent {
    SftpEvent::DeleteBatchComplete {
        tab_id: tab_id.to_owned(),
        payload: DeleteBatchCompleteEvent {
            batch_id: BATCH_ID.to_owned(),
            cancelled: false,
            deleted_directories: 1,
            deleted_files: 1,
            error: None,
            failed,
            method: DeleteMethod::Sftp,
            total_directories: 1,
            total_entries: 2,
            total_files: 1,
            total_truncated: false,
        },
    }
}

/// A sink for a search that never runs, so the request has somewhere to
/// report if it ever does.
struct NoSearchResults;

impl SearchResultSink for NoSearchResults {
    fn send(&self, _event: SearchEvent) -> Result<(), String> {
        Ok(())
    }
}

/// The search a request carries. The core reads it through serde, so the test
/// builds it the way the frontend sends it.
fn search_request() -> SearchRequest {
    serde_json::from_str(
        r#"{"root":"/home/user","query":"log","regex":false,"includeHidden":false}"#,
    )
    .expect("a search request")
}

/// The compress a request carries, built the way the frontend sends it.
fn compress_request() -> CompressRequest {
    serde_json::from_str(
        r#"{"directory":"/home/user","names":["app.log"],"archiveName":"logs.zip","format":"zip"}"#,
    )
    .expect("a compress request")
}

/// The extract a request carries, built the way the frontend sends it.
fn extract_request() -> ExtractRequest {
    serde_json::from_str(
        r#"{"archivePath":"/home/user/logs.zip","destination":"/home/user","format":"zip","overwrite":false}"#,
    )
    .expect("an extract request")
}

/// The version the built-in editor loaded, built the way the frontend sends
/// it.
fn edit_baseline() -> SftpEditBaseline {
    serde_json::from_str(r#"{"modifiedAt":null,"size":0}"#).expect("an edit baseline")
}

#[test]
fn creating_a_folder_closes_the_dialog_and_lists_the_directory_again() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, &OperationResults::default());
    let controller = &fixture.controller;
    let tab_id = fixture.tab_id.as_str();

    controller.open_dialog(tab_id, SftpDialogState::create_folder());
    controller.update_dialog(tab_id, |dialog| dialog.set_folder_name("reports"));
    assert!(controller.create_directory(tab_id, ssh_connection(), "  reports  "));
    fixture.wait(|state| state.dialog.is_none() && !state.loading);

    let creates = fixture.log.creates.lock().expect("the request log");
    assert_eq!(creates.len(), 1);
    assert_eq!(creates[0].path, "/home/user/reports");
    assert_eq!(creates[0].tab_id, tab_id);
    drop(creates);
    assert_eq!(
        fixture.listing_requests(),
        2,
        "the folder's directory is listed again"
    );
}

#[test]
fn an_empty_folder_name_starts_nothing() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, &OperationResults::default());
    let controller = &fixture.controller;
    let tab_id = fixture.tab_id.as_str();

    assert!(!controller.create_directory(tab_id, ssh_connection(), "   "));
    assert!(
        fixture
            .log
            .creates
            .lock()
            .expect("the request log")
            .is_empty(),
        "no request leaves the drawer"
    );
    assert_eq!(fixture.listing_requests(), 1);
}

#[test]
fn a_failed_folder_creation_stays_in_the_dialog_with_the_servers_message() {
    let runtime = runtime();
    let results = OperationResults {
        create: Err("Permission denied".to_owned()),
        ..OperationResults::default()
    };
    let fixture = Fixture::new(&runtime, &results);
    let controller = &fixture.controller;
    let tab_id = fixture.tab_id.as_str();

    controller.open_dialog(tab_id, SftpDialogState::create_folder());
    assert!(controller.create_directory(tab_id, ssh_connection(), "reports"));
    fixture.wait(|state| state.dialog.error() == Some("Permission denied"));

    assert!(
        !controller
            .with_state(tab_id, |state| state.dialog.is_busy())
            .expect("the tab's drawer exists")
    );
    assert_eq!(
        fixture.listing_requests(),
        1,
        "a failure does not fetch the directory again"
    );
}

#[test]
fn renaming_an_entry_uses_its_own_parent_folder() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, &OperationResults::default());
    let controller = &fixture.controller;
    let tab_id = fixture.tab_id.as_str();
    let target = entry("/home/user/docs", "report.md", false);

    controller.open_dialog(tab_id, SftpDialogState::rename(target.clone()));
    controller.update_dialog(tab_id, |dialog| dialog.set_rename_name(" summary.md "));
    assert!(controller.rename_entry(tab_id, ssh_connection(), target, " summary.md "));
    fixture.wait(|state| state.dialog.is_none() && !state.loading);

    let renames = fixture.log.renames.lock().expect("the request log");
    assert_eq!(renames.len(), 1);
    assert_eq!(renames[0].old_path, "/home/user/docs/report.md");
    assert_eq!(
        renames[0].new_path, "/home/user/docs/summary.md",
        "the new path follows the entry's folder, not the drawer's"
    );
    assert_eq!(renames[0].tab_id, tab_id);
}

#[test]
fn an_unchanged_or_empty_name_closes_the_rename_prompt_without_a_request() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, &OperationResults::default());
    let controller = &fixture.controller;
    let tab_id = fixture.tab_id.as_str();
    let target = entry("/home/user", "keep.txt", false);

    controller.open_dialog(tab_id, SftpDialogState::rename(target.clone()));
    assert!(!controller.rename_entry(tab_id, ssh_connection(), target.clone(), " keep.txt "));
    assert!(
        controller
            .with_state(tab_id, |state| state.dialog.is_none())
            .expect("the tab's drawer exists")
    );

    assert!(!controller.rename_entry(tab_id, ssh_connection(), target, "   "));
    assert!(
        fixture
            .log
            .renames
            .lock()
            .expect("the request log")
            .is_empty(),
        "no request leaves the drawer"
    );
}

#[test]
fn a_failed_rename_stays_in_the_prompt_with_the_servers_message() {
    let runtime = runtime();
    let results = OperationResults {
        rename: Err("The name is already taken".to_owned()),
        ..OperationResults::default()
    };
    let fixture = Fixture::new(&runtime, &results);
    let controller = &fixture.controller;
    let tab_id = fixture.tab_id.as_str();
    let target = entry("/home/user", "keep.txt", false);

    controller.open_dialog(tab_id, SftpDialogState::rename(target.clone()));
    assert!(controller.rename_entry(tab_id, ssh_connection(), target, "taken.txt"));
    fixture.wait(|state| state.dialog.error() == Some("The name is already taken"));
    assert!(
        !controller
            .with_state(tab_id, |state| state.dialog.is_busy())
            .expect("the tab's drawer exists")
    );
}

#[test]
fn opening_the_delete_confirmation_does_not_scan_the_tree() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, &OperationResults::default());
    let controller = &fixture.controller;
    let tab_id = fixture.tab_id.as_str();
    let folder = entry("/home/user", "sub", true);

    assert!(controller.open_delete_dialog(tab_id, vec![folder]));
    assert!(
        matches!(
            controller
                .with_state(tab_id, |state| state.dialog.clone())
                .expect("the tab's drawer exists"),
            SftpDialogState::Delete {
                previewing: false,
                ..
            }
        ),
        "the confirmation opens ready to be confirmed"
    );
    assert!(
        fixture
            .log
            .previews
            .lock()
            .expect("the request log")
            .is_empty(),
        "asking to delete never walks the tree by itself"
    );
    assert!(
        fixture
            .log
            .deletes
            .lock()
            .expect("the request log")
            .is_empty()
    );
}

#[test]
fn confirming_the_delete_confirmation_scans_then_drops_the_rows() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, &OperationResults::default());
    let controller = &fixture.controller;
    let tab_id = fixture.tab_id.as_str();
    let folder = entry("/home/user", "sub", true);

    assert!(controller.open_delete_dialog(tab_id, vec![folder]));
    assert!(controller.confirm_delete(tab_id, ssh_connection()));
    fixture.wait(|state| state.is_deleting && state.active_delete_batch_id.is_some());

    let previews = fixture.log.previews.lock().expect("the request log");
    assert_eq!(previews.len(), 1, "confirming runs the pre-scan once");
    assert_eq!(previews[0].entries.len(), 1);
    assert_eq!(previews[0].entries[0].path, "/home/user/sub");
    drop(previews);

    assert!(
        controller
            .with_state(tab_id, |state| state.dialog.is_none())
            .expect("the tab's drawer exists")
    );
    assert!(
        controller
            .with_state(tab_id, |state| !state
                .raw_entries
                .iter()
                .any(|row| row.path == "/home/user/sub"))
            .expect("the tab's drawer exists")
    );

    let deletes = fixture.log.deletes.lock().expect("the request log");
    assert_eq!(deletes.len(), 1);
    assert!(!deletes[0].options.use_command_delete);
    assert_eq!(deletes[0].options.command, None);
    assert_eq!(deletes[0].entries.len(), 1);
    assert_eq!(deletes[0].entries[0].path, "/home/user/sub");
    drop(deletes);

    let effect = controller.handle_sftp_event(&complete_event(tab_id, 0));
    assert!(effect.handled);
    assert!(
        effect.needs_refresh,
        "a finished deletion lists the folder again"
    );
    fixture.wait(|state| !state.is_deleting);
    assert!(
        controller
            .with_state(tab_id, |state| state.delete_progress.is_none()
                && state.error.is_none())
            .expect("the tab's drawer exists")
    );
}

#[test]
fn a_large_folder_opens_the_command_prompt_with_the_scans_totals() {
    let runtime = runtime();
    let command = "rm -rf -- '/home/user/big'";
    let results = OperationResults {
        preview: Ok(DeletePreviewResult {
            command: command.to_owned(),
            should_prompt_for_command: true,
            total_directories: 10,
            total_entries: 310,
            total_files: 300,
            total_truncated: false,
        }),
        ..OperationResults::default()
    };
    let fixture = Fixture::new(&runtime, &results);
    let controller = &fixture.controller;
    let tab_id = fixture.tab_id.as_str();
    let folder = entry("/home/user", "big", true);

    assert!(controller.open_delete_dialog(tab_id, vec![folder.clone()]));
    assert!(
        matches!(
            controller
                .with_state(tab_id, |state| state.dialog.clone())
                .expect("the tab's drawer exists"),
            SftpDialogState::Delete { .. }
        ),
        "the confirmation is plain until it is confirmed"
    );
    assert!(controller.confirm_delete(tab_id, ssh_connection()));
    fixture.wait(|state| matches!(state.dialog, SftpDialogState::CommandDelete { .. }));

    controller
        .with_state(tab_id, |state| match &state.dialog {
            SftpDialogState::CommandDelete {
                command: held,
                total_entries,
                total_files,
                total_directories,
                total_truncated,
                ..
            } => {
                assert_eq!(held, command);
                assert_eq!(*total_entries, 310);
                assert_eq!(*total_files, 300);
                assert_eq!(*total_directories, 10);
                assert!(!total_truncated);
            }
            other => panic!("expected the command delete prompt, got {other:?}"),
        })
        .expect("the tab's drawer exists");

    assert!(controller.start_delete_batch(
        tab_id,
        ssh_connection(),
        vec![folder],
        DeleteOptions {
            command: Some(command.to_owned()),
            use_command_delete: true,
        },
    ));
    fixture.wait(|state| state.is_deleting && state.active_delete_batch_id.is_some());

    let deletes = fixture.log.deletes.lock().expect("the request log");
    assert_eq!(deletes.len(), 1);
    assert!(deletes[0].options.use_command_delete);
    assert_eq!(deletes[0].options.command.as_deref(), Some(command));
}

#[test]
fn a_large_folder_can_still_be_deleted_over_sftp() {
    let runtime = runtime();
    let results = OperationResults {
        preview: Ok(DeletePreviewResult {
            command: "rm -rf -- '/home/user/big'".to_owned(),
            should_prompt_for_command: true,
            total_directories: 10,
            total_entries: 310,
            total_files: 300,
            total_truncated: false,
        }),
        ..OperationResults::default()
    };
    let fixture = Fixture::new(&runtime, &results);
    let controller = &fixture.controller;
    let tab_id = fixture.tab_id.as_str();
    let folder = entry("/home/user", "big", true);

    assert!(controller.open_delete_dialog(tab_id, vec![folder.clone()]));
    assert!(controller.confirm_delete(tab_id, ssh_connection()));
    fixture.wait(|state| matches!(state.dialog, SftpDialogState::CommandDelete { .. }));

    assert!(controller.start_delete_batch(
        tab_id,
        ssh_connection(),
        vec![folder],
        DeleteOptions {
            command: None,
            use_command_delete: false,
        },
    ));
    fixture.wait(|state| state.is_deleting && state.active_delete_batch_id.is_some());

    let deletes = fixture.log.deletes.lock().expect("the request log");
    assert_eq!(deletes.len(), 1);
    assert!(!deletes[0].options.use_command_delete);
    assert_eq!(deletes[0].options.command, None);
}

#[test]
fn a_failed_pre_scans_message_stays_in_the_confirmation() {
    let runtime = runtime();
    let results = OperationResults {
        preview: Err("No entries selected for deletion".to_owned()),
        ..OperationResults::default()
    };
    let fixture = Fixture::new(&runtime, &results);
    let controller = &fixture.controller;
    let tab_id = fixture.tab_id.as_str();

    assert!(controller.open_delete_dialog(tab_id, vec![entry("/home/user", "sub", true)]));
    assert!(controller.confirm_delete(tab_id, ssh_connection()));
    fixture.wait(|state| state.dialog.error() == Some("No entries selected for deletion"));
    assert!(
        !controller
            .with_state(tab_id, |state| state.dialog.is_busy())
            .expect("the tab's drawer exists")
    );
    assert!(
        !controller
            .with_state(tab_id, |state| state.is_deleting)
            .expect("the tab's drawer exists"),
        "a failed scan leaves nothing deleting"
    );
    assert!(
        fixture
            .log
            .deletes
            .lock()
            .expect("the request log")
            .is_empty()
    );
}

#[test]
fn applying_permissions_closes_the_editor_and_lists_the_directory_again() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, &OperationResults::default());
    let controller = &fixture.controller;
    let tab_id = fixture.tab_id.as_str();
    let first = entry("/home/user", "keep.txt", false);
    let second = entry("/home/user", ".env", false);

    controller.open_dialog(
        tab_id,
        SftpDialogState::permissions(vec![first.clone(), second.clone()]),
    );
    assert!(controller.apply_permissions(tab_id, ssh_connection(), vec![first, second], 0o640));
    fixture.wait(|state| state.dialog.is_none() && !state.loading);

    let permission_sets = fixture.log.permission_sets.lock().expect("the request log");
    assert_eq!(permission_sets.len(), 1);
    assert_eq!(permission_sets[0].mode, 0o640);
    assert_eq!(
        permission_sets[0].paths,
        vec![
            "/home/user/keep.txt".to_owned(),
            "/home/user/.env".to_owned()
        ]
    );
    drop(permission_sets);
    assert_eq!(fixture.listing_requests(), 2);
}

#[test]
fn a_failed_permission_change_stays_in_the_editor_with_the_servers_message() {
    let runtime = runtime();
    let results = OperationResults {
        permissions: Err("Operation not permitted".to_owned()),
        ..OperationResults::default()
    };
    let fixture = Fixture::new(&runtime, &results);
    let controller = &fixture.controller;
    let tab_id = fixture.tab_id.as_str();
    let target = entry("/home/user", "keep.txt", false);

    controller.open_dialog(tab_id, SftpDialogState::permissions(vec![target.clone()]));
    assert!(controller.apply_permissions(tab_id, ssh_connection(), vec![target], 0o600));
    fixture.wait(|state| state.dialog.error() == Some("Operation not permitted"));
    assert!(
        !controller
            .with_state(tab_id, |state| state.dialog.is_busy())
            .expect("the tab's drawer exists")
    );
}

#[test]
fn a_chosen_conflict_policy_becomes_the_next_prompts_default() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, &OperationResults::default());
    let controller = &fixture.controller;
    let tab_id = fixture.tab_id.as_str();
    let report = ConflictReport {
        total: 0,
        file_count: 0,
        conflicts: Vec::new(),
    };

    assert!(controller.open_conflict(tab_id, SftpConflictDirection::Upload, report.clone()));
    assert_eq!(
        controller
            .with_state(tab_id, |state| state.dialog.policy())
            .expect("the tab's drawer exists"),
        Some(ConflictPolicy::OverwriteIfNewer)
    );
    assert_eq!(
        controller.resolve_conflict(tab_id, Some(ConflictPolicy::Rename)),
        Some(ConflictPolicy::Rename)
    );
    assert_eq!(
        controller
            .with_state(tab_id, |state| (
                state.dialog.is_none(),
                state.last_conflict_policy
            ))
            .expect("the tab's drawer exists"),
        (true, ConflictPolicy::Rename)
    );

    assert!(controller.open_conflict(tab_id, SftpConflictDirection::Download, report));
    assert_eq!(
        controller
            .with_state(tab_id, |state| state.dialog.policy())
            .expect("the tab's drawer exists"),
        Some(ConflictPolicy::Rename)
    );
    assert_eq!(controller.resolve_conflict(tab_id, None), None);
    assert_eq!(
        controller
            .with_state(tab_id, |state| state.last_conflict_policy)
            .expect("the tab's drawer exists"),
        ConflictPolicy::Rename,
        "a cancelled prompt keeps the previous choice"
    );
}

#[test]
fn a_deletion_event_for_another_tab_is_not_routed() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, &OperationResults::default());
    let controller = &fixture.controller;

    let event = SftpEvent::DeleteBatchStart {
        tab_id: "another-tab".to_owned(),
        payload: DeleteBatchStartEvent {
            batch_id: BATCH_ID.to_owned(),
            entries: Vec::new(),
            method: DeleteMethod::Sftp,
            total_directories: 0,
            total_entries: 0,
            total_files: 0,
            total_truncated: false,
        },
    };
    let effect = controller.handle_sftp_event(&event);
    assert!(!effect.handled);
    assert!(!effect.needs_refresh);
    assert!(
        !controller
            .with_state(&fixture.tab_id, |state| state.is_deleting)
            .expect("the tab's drawer exists")
    );
}

#[test]
fn a_finished_deletion_always_asks_for_a_refresh() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, &OperationResults::default());
    let controller = &fixture.controller;
    let tab_id = fixture.tab_id.as_str();

    let effect = controller.handle_sftp_event(&complete_event(tab_id, 0));
    assert!(
        effect.needs_refresh,
        "a completion for a batch this drawer did not start still refreshes"
    );

    let effect = controller.handle_sftp_event(&complete_event("another-tab", 0));
    assert!(!effect.handled);
    assert!(
        !effect.needs_refresh,
        "a tab the controller does not hold has no directory to list"
    );
}

#[test]
fn every_unavailable_extra_operation_reports_the_same_message() {
    let runtime = runtime();
    let extra = SftpExtraOperations::unavailable();
    let connection = ssh_connection();
    let tab_id = || "gpui-extra".to_owned();
    let path = || "/home/user/app.log".to_owned();
    assert!(
        !extra.supports_drag_out(),
        "an operation set without a native backend cannot start a drag-out"
    );

    let mut failures: Vec<Option<String>> = Vec::new();
    runtime.block_on(async {
        let failure = (extra.search_entries)(SftpSearchEntriesRequest {
            tab_id: tab_id(),
            connection: connection.clone(),
            search_id: "search-1".to_owned(),
            request: search_request(),
            on_event: Arc::new(NoSearchResults),
        })
        .await
        .err();
        failures.push(failure);

        let failure = (extra.compress_entries)(SftpCompressEntriesRequest {
            tab_id: tab_id(),
            connection: connection.clone(),
            operation_id: "operation-1".to_owned(),
            request: compress_request(),
        })
        .await
        .err();
        failures.push(failure);

        let failure = (extra.extract_archive)(SftpExtractArchiveRequest {
            tab_id: tab_id(),
            connection: connection.clone(),
            operation_id: "operation-1".to_owned(),
            request: extract_request(),
        })
        .await
        .err();
        failures.push(failure);

        let failure = (extra.cancel_remote_operation)(SftpCancelRemoteOperationRequest {
            operation_id: "operation-1".to_owned(),
        })
        .await
        .err();
        failures.push(failure);

        let failure = (extra.external_edit_open)(SftpExternalEditOpenRequest {
            tab_id: tab_id(),
            connection: connection.clone(),
            path: path(),
            open_in: OpenIn::Default,
            transfer_id: None,
        })
        .await
        .err();
        failures.push(failure);

        let failure = (extra.external_open_with_choices)(SftpExternalOpenWithChoicesRequest {
            file_name: "app.log".to_owned(),
        })
        .await
        .err();
        failures.push(failure);

        let failure = (extra.external_edit_upload)(SftpExternalEditUploadRequest {
            tab_id: tab_id(),
            connection: connection.clone(),
            id: "edit-1".to_owned(),
            overwrite: false,
        })
        .await
        .err();
        failures.push(failure);

        let failure = (extra.external_edit_stop)(SftpExternalEditStopRequest {
            id: "edit-1".to_owned(),
        })
        .await
        .err();
        failures.push(failure);

        let failure = (extra.external_edit_reveal)(SftpExternalEditRevealRequest {
            id: "edit-1".to_owned(),
        })
        .await
        .err();
        failures.push(failure);

        let failure = (extra.open_file_for_edit)(SftpOpenFileForEditRequest {
            tab_id: tab_id(),
            connection: connection.clone(),
            path: path(),
        })
        .await
        .err();
        failures.push(failure);

        let failure = (extra.save_edited_file)(SftpSaveEditedFileRequest {
            tab_id: tab_id(),
            connection: connection.clone(),
            path: path(),
            content: "changed".to_owned(),
            baseline: edit_baseline(),
        })
        .await
        .err();
        failures.push(failure);

        let failure = (extra.start_drag_out)(Vec::new()).await.err();
        failures.push(failure);

        let failure = (extra.refresh_drop_folder)(PathBuf::from("/local/drop"))
            .await
            .err();
        failures.push(failure);
    });

    assert_eq!(
        failures.len(),
        13,
        "every extra operation that answers with a result was asked"
    );
    for failure in &failures {
        assert_eq!(failure.as_deref(), Some(SFTP_OPERATIONS_UNAVAILABLE));
    }
}

#[test]
fn the_unavailable_extra_operations_list_no_open_files() {
    let runtime = runtime();
    let extra = SftpExtraOperations::unavailable();

    let edits = runtime.block_on((extra.external_edit_list)(SftpExternalEditListRequest {
        tab_id: "gpui-extra".to_owned(),
    }));
    assert!(
        edits.is_empty(),
        "a drawer that never reaches a server has no files open elsewhere"
    );
}
