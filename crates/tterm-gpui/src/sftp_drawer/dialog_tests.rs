//! Behaviour tests for the drawer's dialogs, its context menu and the
//! deletion events it applies.

use tterm_core::events::sftp::SftpEvent;
use tterm_core::events::sftp::delete::{
    DeleteBatchCompleteEvent, DeleteBatchStartEvent, DeleteMethod, DeleteProgressEvent,
};
use tterm_core::sftp::conflict::ConflictPolicy;
use tterm_core::sftp::entry::SftpDirectoryEntry;
use tterm_core::sftp::internal::api::conflict::{ConflictReport, TransferConflict};
use tterm_core::sftp::internal::api::delete::DeletePreviewResult;

use super::dialog_state::{SftpConflictDirection, SftpDialogState, SftpNewerSide, newer_side};
use super::state::{SftpDrawerState, SftpNoticeKind};
use super::test_support::entry;

fn entry_with_mode(name: &str, mode: u32) -> SftpDirectoryEntry {
    SftpDirectoryEntry {
        mode: Some(mode),
        permissions: Some("-rwxr-xr-x".to_owned()),
        ..entry("/home/user", name, false)
    }
}

fn preview(
    command: &str,
    should_prompt_for_command: bool,
    directories: usize,
    files: usize,
) -> DeletePreviewResult {
    DeletePreviewResult {
        command: command.to_owned(),
        should_prompt_for_command,
        total_directories: directories,
        total_entries: directories + files,
        total_files: files,
        total_truncated: false,
    }
}

fn transfer_conflict(source_mtime: Option<i64>, target_mtime: Option<i64>) -> TransferConflict {
    TransferConflict {
        source_path: "/local/report.txt".to_owned(),
        target_path: "/remote/report.txt".to_owned(),
        source_size: 10,
        source_mtime,
        target_size: 20,
        target_mtime,
        target_is_dir: false,
    }
}

fn start_event(tab_id: &str, batch_id: &str) -> SftpEvent {
    SftpEvent::DeleteBatchStart {
        tab_id: tab_id.to_owned(),
        payload: DeleteBatchStartEvent {
            batch_id: batch_id.to_owned(),
            entries: vec!["sub".to_owned()],
            method: DeleteMethod::Sftp,
            total_directories: 1,
            total_entries: 2,
            total_files: 1,
            total_truncated: false,
        },
    }
}

fn progress_event(tab_id: &str, batch_id: &str, deleted_files: usize) -> SftpEvent {
    SftpEvent::DeleteProgress {
        tab_id: tab_id.to_owned(),
        payload: DeleteProgressEvent {
            batch_id: batch_id.to_owned(),
            current_path: "/home/user/sub".to_owned(),
            deleted_directories: 0,
            deleted_files,
            failed: 0,
            method: DeleteMethod::Sftp,
            total_directories: 1,
            total_entries: 2,
            total_files: 1,
            total_truncated: false,
        },
    }
}

fn complete_event(tab_id: &str, batch_id: &str, failed: usize, error: Option<&str>) -> SftpEvent {
    SftpEvent::DeleteBatchComplete {
        tab_id: tab_id.to_owned(),
        payload: DeleteBatchCompleteEvent {
            batch_id: batch_id.to_owned(),
            cancelled: false,
            deleted_directories: 1,
            deleted_files: 1,
            error: error.map(str::to_owned),
            failed,
            method: DeleteMethod::Sftp,
            total_directories: 1,
            total_entries: 2,
            total_files: 1,
            total_truncated: false,
        },
    }
}

#[test]
fn the_create_folder_prompt_edits_its_name_and_reports_its_request() {
    let mut dialog = SftpDialogState::create_folder();
    assert_eq!(dialog.folder_name(), "");
    assert!(!dialog.is_busy());

    dialog.set_folder_name("reports");
    assert_eq!(dialog.folder_name(), "reports");

    dialog.set_busy(true);
    dialog.set_error(Some("Permission denied".to_owned()));
    assert!(dialog.is_busy());
    assert_eq!(dialog.error(), Some("Permission denied"));

    dialog.set_busy(false);
    dialog.set_error(None);
    assert!(!dialog.is_busy());
    assert_eq!(dialog.error(), None);
}

#[test]
fn the_rename_prompt_starts_from_the_entry_name() {
    let target = entry("/home/user", "report.txt", false);
    let mut dialog = SftpDialogState::rename(target.clone());
    assert_eq!(dialog.rename_new_name(), "report.txt");
    assert_eq!(dialog.entries(), std::slice::from_ref(&target));

    dialog.set_rename_name("summary.txt");
    assert_eq!(dialog.rename_new_name(), "summary.txt");
}

#[test]
fn a_delete_confirmation_becomes_the_command_prompt_the_scan_asks_for() {
    let folder = entry("/home/user", "big", true);
    let dialog = SftpDialogState::delete(vec![folder.clone()]);
    assert!(
        !dialog.is_busy(),
        "the confirmation opens before the pre-scan starts"
    );
    assert_eq!(dialog.entries(), std::slice::from_ref(&folder));

    let answer = preview("rm -rf -- '/home/user/big'", true, 40, 300);
    let mut dialog = SftpDialogState::command_delete(vec![folder.clone()], &answer);
    assert_eq!(dialog.command(), "rm -rf -- '/home/user/big'");
    assert!(!dialog.is_busy());
    match &dialog {
        SftpDialogState::CommandDelete {
            total_entries,
            total_files,
            total_directories,
            total_truncated,
            ..
        } => {
            assert_eq!(*total_entries, 340);
            assert_eq!(*total_files, 300);
            assert_eq!(*total_directories, 40);
            assert!(!total_truncated);
        }
        other => panic!("expected the command delete prompt, got {other:?}"),
    }

    dialog.set_command("rm -rf -- '/home/user/big' '/home/user/old'");
    assert_eq!(
        dialog.command(),
        "rm -rf -- '/home/user/big' '/home/user/old'"
    );
}

#[test]
fn the_permission_editor_starts_from_the_first_entrys_mode() {
    let dialog = SftpDialogState::permissions(vec![entry_with_mode("run.sh", 0o755)]);
    assert_eq!(dialog.octal(), "755");
    assert_eq!(dialog.parsed_mode(), Some(0o755));
    assert!(!dialog.has_special_bits());

    let default = SftpDialogState::permissions(vec![entry("/home/user", "plain.txt", false)]);
    assert_eq!(default.octal(), "644");
}

#[test]
fn the_octal_field_keeps_only_four_octal_digits() {
    let mut dialog = SftpDialogState::permissions(vec![entry_with_mode("run.sh", 0o755)]);

    dialog.set_octal("9x8a5-5");
    assert_eq!(dialog.octal(), "55", "only the octal digits survive");
    assert_eq!(dialog.parsed_mode(), None, "two digits are not a mode");

    dialog.set_octal("0777");
    assert_eq!(dialog.parsed_mode(), Some(0o777));

    dialog.set_octal("77777");
    assert_eq!(dialog.octal(), "7777", "a fifth digit is dropped");

    dialog.set_octal("");
    assert_eq!(dialog.parsed_mode(), None);
}

#[test]
fn toggling_a_checkbox_keeps_the_setuid_setgid_and_sticky_bits() {
    let mut dialog = SftpDialogState::permissions(vec![entry_with_mode("run.sh", 0o4755)]);
    assert!(dialog.has_special_bits());

    dialog.toggle_bit(0o400, false);
    assert_eq!(dialog.octal(), "4355", "the setuid bit stays");
    assert!(dialog.has_special_bits());

    dialog.toggle_bit(0o400, true);
    assert_eq!(dialog.octal(), "4755");

    dialog.toggle_bit(0o4000, false);
    assert_eq!(dialog.octal(), "755");
    assert!(!dialog.has_special_bits());

    dialog.toggle_bit(0o2000, true);
    dialog.toggle_bit(0o1000, true);
    assert_eq!(dialog.octal(), "3755");
}

#[test]
fn a_toggle_on_an_invalid_mode_builds_the_mode_from_the_bit() {
    let mut dialog = SftpDialogState::permissions(vec![entry_with_mode("run.sh", 0o644)]);
    dialog.set_octal("64");
    dialog.toggle_bit(0o100, true);
    assert_eq!(dialog.octal(), "100");
}

#[test]
fn the_conflict_prompt_remembers_the_policy_only_after_a_choice() {
    let mut state = SftpDrawerState::default();
    assert_eq!(state.last_conflict_policy, ConflictPolicy::OverwriteIfNewer);

    let report = ConflictReport {
        total: 1,
        file_count: 2,
        conflicts: vec![transfer_conflict(Some(20), Some(10))],
    };
    state.open_conflict(SftpConflictDirection::Upload, report.clone());
    assert_eq!(
        state.dialog.policy(),
        Some(ConflictPolicy::OverwriteIfNewer),
        "the next prompt starts from the last choice"
    );

    state.set_conflict_policy(ConflictPolicy::Skip);
    assert_eq!(state.dialog.policy(), Some(ConflictPolicy::Skip));
    assert_eq!(
        state.last_conflict_policy,
        ConflictPolicy::OverwriteIfNewer,
        "highlighting a policy does not remember it"
    );

    state.last_conflict_policy = ConflictPolicy::Skip;
    state.open_conflict(SftpConflictDirection::Download, report);
    assert_eq!(state.dialog.policy(), Some(ConflictPolicy::Skip));
}

#[test]
fn the_newer_side_is_only_named_when_both_times_differ() {
    assert_eq!(
        newer_side(&transfer_conflict(Some(20), Some(10))),
        Some(SftpNewerSide::Source)
    );
    assert_eq!(
        newer_side(&transfer_conflict(Some(10), Some(20))),
        Some(SftpNewerSide::Target)
    );
    assert_eq!(newer_side(&transfer_conflict(Some(10), Some(10))), None);
    assert_eq!(newer_side(&transfer_conflict(None, Some(10))), None);
    assert_eq!(newer_side(&transfer_conflict(Some(10), None)), None);
}

#[test]
fn a_deletion_batch_tracks_its_progress_and_clears_it_when_it_finishes() {
    let mut state = SftpDrawerState::default();
    assert!(state.apply_delete_event(&start_event("tab", "batch-1")));
    assert!(state.is_deleting);
    assert_eq!(state.active_delete_batch_id.as_deref(), Some("batch-1"));
    assert!(state.delete_progress.is_none());

    assert!(state.apply_delete_event(&progress_event("tab", "batch-1", 25)));
    assert_eq!(
        state
            .delete_progress
            .as_ref()
            .map(|sample| sample.deleted_files),
        Some(25)
    );

    assert!(
        !state.apply_delete_event(&progress_event("tab", "other", 30)),
        "another batch's progress is ignored"
    );
    assert_eq!(
        state
            .delete_progress
            .as_ref()
            .map(|sample| sample.deleted_files),
        Some(25)
    );

    assert!(state.apply_delete_event(&complete_event("tab", "batch-1", 0, None)));
    assert!(!state.is_deleting);
    assert!(state.active_delete_batch_id.is_none());
    assert!(state.delete_progress.is_none());
    assert_eq!(state.error, None);
}

#[test]
fn a_failed_deletion_batch_surfaces_the_servers_message() {
    let mut state = SftpDrawerState::default();
    assert!(state.apply_delete_event(&start_event("tab", "batch-1")));
    assert!(state.apply_delete_event(&complete_event(
        "tab",
        "batch-1",
        2,
        Some("Permission denied")
    )));
    assert_eq!(state.error.as_deref(), Some("Permission denied"));
}

#[test]
fn a_batch_that_reports_only_failures_surfaces_their_count() {
    let mut state = SftpDrawerState::default();
    assert!(state.apply_delete_event(&start_event("tab", "batch-1")));
    assert!(state.apply_delete_event(&complete_event("tab", "batch-1", 3, None)));
    assert_eq!(
        state.error.as_deref(),
        Some("Failed to delete 3 item(s)."),
        "a batch without a message still explains what it left behind"
    );
    assert_eq!(
        state
            .status_notice
            .as_ref()
            .and_then(|notice| notice.kind.clone()),
        Some(SftpNoticeKind::DeleteFailure {
            detail: None,
            failed_count: Some(3),
        })
    );
}

#[test]
fn a_finished_deletion_carries_its_structured_notice_kind() {
    let mut state = SftpDrawerState::default();
    assert!(state.apply_delete_event(&start_event("tab", "batch-1")));
    assert!(state.apply_delete_event(&complete_event("tab", "batch-1", 0, None)));
    assert_eq!(
        state
            .status_notice
            .as_ref()
            .and_then(|notice| notice.kind.clone()),
        Some(SftpNoticeKind::DeleteSuccess {
            count: 2,
            used_command: false,
        })
    );

    assert!(state.apply_delete_event(&start_event("tab", "batch-2")));
    assert!(state.apply_delete_event(&complete_event(
        "tab",
        "batch-2",
        2,
        Some("Permission denied")
    )));
    assert_eq!(
        state
            .status_notice
            .as_ref()
            .and_then(|notice| notice.kind.clone()),
        Some(SftpNoticeKind::DeleteFailure {
            detail: Some("Permission denied".to_owned()),
            failed_count: Some(2),
        })
    );
}

#[test]
fn a_completion_for_another_batch_leaves_the_drawer_deleting() {
    let mut state = SftpDrawerState::default();
    assert!(state.apply_delete_event(&start_event("tab", "batch-1")));
    assert!(!state.apply_delete_event(&complete_event("tab", "batch-2", 0, None)));
    assert!(state.is_deleting);
    assert_eq!(state.active_delete_batch_id.as_deref(), Some("batch-1"));
}

#[test]
fn an_unrelated_event_is_not_a_deletion_event() {
    let mut state = SftpDrawerState::default();
    let event = SftpEvent::DeleteBatchStart {
        tab_id: "tab".to_owned(),
        payload: DeleteBatchStartEvent {
            batch_id: "batch-1".to_owned(),
            entries: Vec::new(),
            method: DeleteMethod::Command,
            total_directories: 0,
            total_entries: 0,
            total_files: 0,
            total_truncated: true,
        },
    };
    assert!(state.apply_delete_event(&event));
    assert!(state.is_deleting);

    let progress = progress_event("tab", "batch-1", 1);
    assert!(state.apply_delete_event(&progress));
    assert_eq!(
        state.delete_progress.as_ref().map(|sample| sample.failed),
        Some(0)
    );
}
