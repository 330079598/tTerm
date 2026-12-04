//! Behaviour tests for the drawer's column widths, its search, the files it
//! keeps open in other programs, and the built-in remote file editor.
//!
//! The three wrappers that take a value straight from the core - the search's
//! finished summary, and the editor's loaded file and written version - read
//! their answer through JSON, and the core keeps those values to itself, so
//! their bodies are covered by the transitions they call.

use serde_json::json;

use tterm_core::events::sftp::external::{EditStatus, ExternalEdit};
use tterm_core::sftp::entry::SftpDirectoryEntry;
use tterm_core::sftp::internal::api::external::OpenIn;
use tterm_core::sftp::search::SearchEvent;
use tterm_core::sftp::view::sort::SftpSortColumn;

use super::column_widths::{
    SFTP_COLUMN_COUNT, SFTP_COLUMN_DEFAULT_WEIGHTS, SFTP_COLUMN_MIN_WEIGHTS, SftpColumnWidths,
    normalize_column_weight, resize_column_pair, sanitize_stored_weights,
};
use super::edit_state::{
    LoadedRemoteFile, RemoteFileEditState, RemoteFileEditStatus, SavedFileVersion,
};
use super::external_state::{
    AppChoice, ExternalEditConfirmKind, LARGE_EXTERNAL_FILE_BYTES, OpenWithChoices,
    OpenWithDialogState, SLOW_EXTERNAL_FILE_BYTES, SftpExternalEditsState,
    downloads_through_transfers, has_local_changes, large_file_confirm, needs_attention,
    remote_changed_confirm, stop_confirm,
};
use super::search_state::{
    RecursiveSearchStatus, SearchMethod, SftpSearchState, SftpSearchSummary, location_under,
};
use super::test_support::entry;

/// A file row under `/home/user`.
fn file(name: &str) -> SftpDirectoryEntry {
    entry("/home/user", name, false)
}

/// A file row under `/home/user` of `size` bytes.
fn sized(name: &str, size: u64) -> SftpDirectoryEntry {
    let mut row = file(name);
    row.size = Some(size);
    row
}

/// The names of `entries`, in order.
fn names(entries: &[SftpDirectoryEntry]) -> Vec<&str> {
    entries.iter().map(|row| row.name.as_str()).collect()
}

/// A search state holding `query`, with its error already recomputed.
fn searching(query: &str) -> SftpSearchState {
    let mut state = SftpSearchState::default();
    state.set_query(query.to_owned());
    state
}

/// A search of `/home/user` for a non-empty query, and the id it runs under.
fn started(query: &str) -> (SftpSearchState, String) {
    let mut state = searching(query);
    let search_id = state
        .begin_recursive("/home/user".to_owned())
        .expect("a search of the folders below");
    (state, search_id)
}

/// A copy of a remote file in the state the backend reported.
fn external_edit(id: &str, path: &str, status: EditStatus) -> ExternalEdit {
    ExternalEdit {
        id: id.to_owned(),
        tab_id: "tab".to_owned(),
        remote_path: path.to_owned(),
        file_name: path.rsplit('/').next().unwrap_or(path).to_owned(),
        local_path: format!("/tmp/{id}"),
        status,
        error: None,
    }
}

/// A file the backend loaded.
fn loaded(content: &str) -> LoadedRemoteFile {
    LoadedRemoteFile {
        path: "/home/user/app.log".to_owned(),
        file_name: "app.log".to_owned(),
        content: content.to_owned(),
        modified_at: Some(1_700_000_000_000),
        size: content.len() as u64,
    }
}

/// An application the Open With list offers.
fn app(name: &str, icon: Option<&str>) -> AppChoice {
    AppChoice {
        name: name.to_owned(),
        path: format!("/Applications/{name}.app"),
        is_default: name == "TextEdit",
        icon: icon.map(str::to_owned),
    }
}

#[test]
fn every_column_starts_at_its_default_weight() {
    let columns = SftpColumnWidths::default();

    assert_eq!(columns.weights(), SFTP_COLUMN_DEFAULT_WEIGHTS);
    assert_eq!(columns.weight(SftpSortColumn::Name), 300.0);
    assert_eq!(columns.weight(SftpSortColumn::Permissions), 126.0);
    assert_eq!(columns.weight(SftpSortColumn::Owner), 148.0);
    assert_eq!(columns.total_weight(), 944.0);
}

#[test]
fn a_weight_is_reported_to_a_tenth() {
    assert_eq!(normalize_column_weight(120.04), 120.0);
    assert_eq!(normalize_column_weight(120.06), 120.1);
    assert_eq!(normalize_column_weight(300.0), 300.0);
}

#[test]
fn a_drag_moves_weight_between_the_pair_and_keeps_their_sum() {
    let mut columns = SftpColumnWidths::default();

    columns.resize_pair(0, 20.0);

    assert_eq!(columns.weight(SftpSortColumn::Name), 320.0);
    assert_eq!(columns.weight(SftpSortColumn::Modified), 150.0);
    assert_eq!(columns.total_weight(), 944.0);
}

#[test]
fn a_column_never_shrinks_past_its_own_minimum() {
    let mut columns = SftpColumnWidths::default();

    columns.resize_pair(0, -1_000.0);

    assert_eq!(
        columns.weight(SftpSortColumn::Name),
        SFTP_COLUMN_MIN_WEIGHTS[0]
    );
    assert_eq!(columns.weight(SftpSortColumn::Modified), 290.0);
}

#[test]
fn the_right_column_keeps_its_minimum_too() {
    let mut columns = SftpColumnWidths::default();

    columns.resize_pair(4, 1_000.0);

    assert_eq!(
        columns.weight(SftpSortColumn::Owner),
        SFTP_COLUMN_MIN_WEIGHTS[5]
    );
    assert_eq!(columns.weight(SftpSortColumn::Permissions), 164.0);
}

#[test]
fn the_pair_that_cannot_hold_both_minimums_gives_the_right_column_its_own() {
    let shallow = [100.0, 100.0, 100.0, 100.0, 100.0, 100.0];

    let resized = resize_column_pair(shallow, 0, -50.0);

    assert_eq!(resized[0], 70.0);
    assert_eq!(resized[1], 130.0);
}

#[test]
fn a_divider_after_the_last_column_changes_nothing() {
    let before = SFTP_COLUMN_DEFAULT_WEIGHTS;

    assert_eq!(
        resize_column_pair(before, SFTP_COLUMN_COUNT - 1, 10.0),
        before
    );
    assert_eq!(resize_column_pair(before, SFTP_COLUMN_COUNT, 10.0), before);
    assert_eq!(resize_column_pair(before, usize::MAX, 10.0), before);
}

#[test]
fn a_saved_layout_keeps_its_weights_inside_their_bounds() {
    let restored =
        sanitize_stored_weights(&[1_000.0, 5.0, f32::NAN, f32::INFINITY, 100.04, 148.06]);

    assert_eq!(restored[0], 1_000.0);
    assert_eq!(restored[1], SFTP_COLUMN_MIN_WEIGHTS[1]);
    assert_eq!(restored[2], SFTP_COLUMN_DEFAULT_WEIGHTS[2]);
    assert_eq!(restored[3], SFTP_COLUMN_DEFAULT_WEIGHTS[3]);
    assert_eq!(restored[4], 100.0);
    assert_eq!(restored[5], 148.1);
}

#[test]
fn a_saved_layout_of_the_wrong_length_is_ignored_whole() {
    assert_eq!(
        sanitize_stored_weights(&[10.0, 20.0]),
        SFTP_COLUMN_DEFAULT_WEIGHTS
    );
    assert_eq!(sanitize_stored_weights(&[]), SFTP_COLUMN_DEFAULT_WEIGHTS);
    assert_eq!(
        SftpColumnWidths::restored(&[500.0; SFTP_COLUMN_COUNT]).weights()[0],
        500.0
    );
}

#[test]
fn a_plain_query_filters_the_current_folder_without_regard_to_case() {
    let state = searching("LOG");
    let rows = vec![file("app.log"), file("notes.txt"), file("system.LOG")];

    assert_eq!(
        names(&state.filter_entries(&rows)),
        ["app.log", "system.LOG"]
    );
    assert!(state.error.is_none());
}

#[test]
fn an_empty_query_keeps_every_row() {
    let state = SftpSearchState::default();
    let rows = vec![file("app.log"), file("notes.txt")];

    assert_eq!(state.filter_entries(&rows).len(), 2);
}

#[test]
fn a_glob_query_matches_names_the_way_a_shell_would() {
    let state = searching("*.rs");
    let rows = vec![file("main.rs"), file("lib.rust"), file("MAIN.RS")];

    assert_eq!(names(&state.filter_entries(&rows)), ["main.rs", "MAIN.RS"]);
}

#[test]
fn a_regex_query_matches_whole_names_and_a_broken_one_says_why() {
    let mut state = searching("^app\\d+\\.log$");
    state.toggle_regex();

    assert!(state.options.regex);
    assert!(state.error.is_none());
    let rows = vec![file("app1.log"), file("app.log"), file("notes.log")];
    assert_eq!(names(&state.filter_entries(&rows)), ["app1.log"]);

    state.set_query("\\".to_owned());

    let error = state.error.as_deref().expect("the query does not compile");
    assert!(error.contains("Invalid regular expression"), "{error}");
    assert!(state.filter_entries(&[file("app.log")]).is_empty());
}

#[test]
fn reading_the_query_as_plain_text_again_clears_the_syntax_error() {
    let mut state = searching("\\");
    state.toggle_regex();
    assert!(state.error.is_some());

    state.toggle_regex();

    assert!(!state.options.regex);
    assert!(state.error.is_none());
}

#[test]
fn the_subfolder_option_lets_every_row_through_until_the_server_answers() {
    let mut state = searching("log");
    state.toggle_recursive();

    assert!(state.options.recursive);
    let rows = vec![file("app.log"), file("notes.txt")];
    assert_eq!(state.filter_entries(&rows).len(), 2);

    let search_id = state
        .begin_recursive("/home/user".to_owned())
        .expect("a search of the folders below");
    state.push_recursive_event(
        &search_id,
        SearchEvent::Matches {
            entries: vec![file("deep.log")],
        },
    );

    assert_eq!(names(&state.filter_entries(&rows)), ["deep.log"]);
    assert!(!state.matcher().has_query);
}

#[test]
fn a_search_of_subfolders_starts_from_the_trimmed_query() {
    let (state, search_id) = started("  log  ");
    let recursive = state.recursive.as_ref().expect("a running search");

    assert_eq!(search_id, "sftp-search-1");
    assert_eq!(recursive.search_id, search_id);
    assert_eq!(recursive.root_path, "/home/user");
    assert_eq!(recursive.query, "log");
    assert_eq!(recursive.status, RecursiveSearchStatus::Searching);
    assert!(recursive.is_running());
    assert!(recursive.entries.is_empty());
    assert_eq!(recursive.scanned_folders, 0);
    assert!(recursive.summary.is_none());
    assert!(recursive.error.is_none());
}

#[test]
fn a_search_of_subfolders_needs_a_query() {
    let mut state = searching("   ");

    assert!(state.begin_recursive("/home/user".to_owned()).is_none());
    assert!(state.recursive.is_none());
}

#[test]
fn each_search_of_subfolders_gets_its_own_id() {
    let (mut state, first) = started("log");

    let second = state
        .begin_recursive("/home/user".to_owned())
        .expect("a second search");

    assert_eq!(first, "sftp-search-1");
    assert_eq!(second, "sftp-search-2");
    assert_eq!(
        state
            .recursive
            .as_ref()
            .map(|search| search.search_id.as_str()),
        Some("sftp-search-2")
    );
}

#[test]
fn the_matches_and_the_folder_count_a_search_reports_arrive_in_order() {
    let (mut state, search_id) = started("log");

    assert!(state.push_recursive_event(
        &search_id,
        SearchEvent::Matches {
            entries: vec![file("a.log")],
        },
    ));
    assert!(state.push_recursive_event(
        &search_id,
        SearchEvent::Progress {
            scanned_folders: 12,
        },
    ));
    assert!(state.push_recursive_event(
        &search_id,
        SearchEvent::Matches {
            entries: vec![file("b.log"), file("c.log")],
        },
    ));

    let recursive = state.recursive.as_ref().expect("a running search");
    assert_eq!(names(&recursive.entries), ["a.log", "b.log", "c.log"]);
    assert_eq!(recursive.scanned_folders, 12);
}

#[test]
fn an_update_for_a_replaced_search_is_ignored() {
    let (mut state, first) = started("log");
    let second = state
        .begin_recursive("/home/user".to_owned())
        .expect("a second search");

    assert!(!state.push_recursive_event(
        &first,
        SearchEvent::Matches {
            entries: vec![file("stale.log")],
        },
    ));
    assert!(!state.apply_recursive_error(&first, "stale".to_owned()));
    assert!(state.push_recursive_event(
        &second,
        SearchEvent::Matches {
            entries: vec![file("fresh.log")],
        },
    ));

    let recursive = state.recursive.as_ref().expect("a running search");
    assert_eq!(names(&recursive.entries), ["fresh.log"]);
    assert_eq!(recursive.status, RecursiveSearchStatus::Searching);
}

#[test]
fn an_update_without_a_search_to_apply_to_is_ignored() {
    let mut state = SftpSearchState::default();

    assert!(!state.push_recursive_event(
        "sftp-search-1",
        SearchEvent::Progress { scanned_folders: 3 },
    ));
    assert!(!state.apply_recursive_summary("sftp-search-1", summary()));
    assert!(!state.apply_recursive_error("sftp-search-1", "gone".to_owned()));
}

/// The summary a search of subfolders answers with.
fn summary() -> SftpSearchSummary {
    SftpSearchSummary {
        method: SearchMethod::Sftp,
        found: 3,
        truncated: true,
        cancelled: false,
        skipped_folders: 1,
    }
}

#[test]
fn a_finished_search_keeps_its_summary_and_stops_running() {
    let (mut state, search_id) = started("log");

    assert!(state.apply_recursive_summary(&search_id, summary()));

    let recursive = state.recursive.as_ref().expect("a finished search");
    assert_eq!(recursive.status, RecursiveSearchStatus::Done);
    assert!(!recursive.is_running());
    assert_eq!(recursive.summary, Some(summary()));
    assert!(recursive.error.is_none());
}

#[test]
fn a_failed_search_keeps_why_it_failed() {
    let (mut state, search_id) = started("log");

    assert!(state.finish_recursive(&search_id, Err("the server left".to_owned())));

    let recursive = state.recursive.as_ref().expect("a failed search");
    assert_eq!(recursive.status, RecursiveSearchStatus::Failed);
    assert_eq!(recursive.error.as_deref(), Some("the server left"));
    assert!(recursive.summary.is_none());
}

#[test]
fn an_answer_for_a_dropped_search_is_ignored() {
    let (mut state, search_id) = started("log");
    state.close();

    assert!(!state.finish_recursive(&search_id, Err("late".to_owned())));
    assert!(state.recursive.is_none());
}

#[test]
fn a_new_query_drops_the_results_the_old_one_found() {
    let (mut state, search_id) = started("log");
    state.push_recursive_event(
        &search_id,
        SearchEvent::Matches {
            entries: vec![file("a.log")],
        },
    );

    state.set_query("log".to_owned());
    assert!(
        state.recursive.is_some(),
        "the same query keeps the results"
    );

    state.set_query("logs".to_owned());
    assert!(state.recursive.is_none());
    assert!(state.matcher().has_query);
}

#[test]
fn closing_the_search_field_forgets_the_query_and_its_results() {
    let (mut state, _search_id) = started("log");
    state.toggle_open();
    state.apply_recursive_error("sftp-search-1", "wrong".to_owned());

    state.close();

    assert!(!state.open);
    assert!(state.query.is_empty());
    assert!(state.error.is_none());
    assert!(state.recursive.is_none());
}

#[test]
fn the_same_query_keeps_the_error_the_field_shows() {
    let mut state = searching("\\");
    state.toggle_regex();
    let error = state.error.clone();

    state.set_query("\\".to_owned());

    assert_eq!(state.error, error);
    assert_eq!(state.query, "\\");
}

#[test]
fn a_search_result_says_which_folder_under_the_root_it_is_in() {
    assert_eq!(
        location_under("/home/user", "/home/user/sub/deep/app.log"),
        "sub/deep"
    );
    assert_eq!(location_under("/home/user", "/home/user/app.log"), "");
    assert_eq!(location_under("/", "/etc/hosts"), "etc");
    assert_eq!(
        location_under("/home/user", "/elsewhere/app.log"),
        "/elsewhere"
    );
}

#[test]
fn a_summary_is_read_from_the_json_the_backend_sends() {
    let reported: SftpSearchSummary = serde_json::from_value(json!({
        "method": "sftp",
        "found": 7,
        "truncated": true,
        "cancelled": false,
        "skippedFolders": 2,
    }))
    .expect("a summary the backend sent");

    assert_eq!(reported.method, SearchMethod::Sftp);
    assert_eq!(reported.found, 7);
    assert!(reported.truncated);
    assert!(!reported.cancelled);
    assert_eq!(reported.skipped_folders, 2);

    let found: SftpSearchSummary = serde_json::from_value(json!({
        "method": "find",
        "found": 1,
        "truncated": false,
        "cancelled": true,
        "skippedFolders": 0,
    }))
    .expect("a summary from find");
    assert_eq!(found.method, SearchMethod::Find);
}

#[test]
fn only_an_unsent_change_needs_attention() {
    let synced = external_edit("1", "/home/user/app.log", EditStatus::Synced);
    let modified = external_edit("2", "/home/user/b.log", EditStatus::Modified);
    let uploading = external_edit("3", "/home/user/c.log", EditStatus::Uploading);
    let failed = external_edit("4", "/home/user/d.log", EditStatus::Failed);

    assert!(!needs_attention(&[]));
    assert!(!needs_attention(&[synced.clone(), uploading.clone()]));
    assert!(needs_attention(&[synced.clone(), modified.clone()]));
    assert!(needs_attention(std::slice::from_ref(&failed)));

    assert!(!has_local_changes(&synced));
    assert!(has_local_changes(&modified));
    assert!(has_local_changes(&uploading));
    assert!(has_local_changes(&failed));
}

#[test]
fn the_list_of_open_files_keeps_one_row_per_file_in_path_order() {
    let mut state = SftpExternalEditsState::default();

    state.upsert(external_edit("b", "/home/user/b.log", EditStatus::Synced));
    state.upsert(external_edit("a", "/home/user/a.log", EditStatus::Synced));
    state.upsert(external_edit("b", "/home/user/b.log", EditStatus::Modified));

    let paths: Vec<&str> = state
        .edits
        .iter()
        .map(|edit| edit.remote_path.as_str())
        .collect();
    assert_eq!(paths, ["/home/user/a.log", "/home/user/b.log"]);
    assert_eq!(
        state.find("b").map(|edit| edit.status),
        Some(EditStatus::Modified)
    );
    assert!(state.needs_attention());
}

#[test]
fn dropping_an_open_file_says_whether_the_list_held_it() {
    let mut state = SftpExternalEditsState::default();
    state.replace_all(vec![external_edit(
        "a",
        "/home/user/a.log",
        EditStatus::Synced,
    )]);

    assert!(state.remove("a"));
    assert!(!state.remove("a"));
    assert!(state.edits.is_empty());
    assert!(state.find("a").is_none());
}

#[test]
fn the_whole_list_arrives_in_path_order_and_the_menu_opens() {
    let mut state = SftpExternalEditsState::default();

    state.replace_all(vec![
        external_edit("b", "/home/user/b.log", EditStatus::Synced),
        external_edit("a", "/home/user/a.log", EditStatus::Failed),
    ]);

    let paths: Vec<&str> = state
        .edits
        .iter()
        .map(|edit| edit.remote_path.as_str())
        .collect();
    assert_eq!(paths, ["/home/user/a.log", "/home/user/b.log"]);
    assert!(!state.menu_open);

    state.toggle_menu();
    assert!(state.menu_open);
    state.toggle_menu();
    assert!(!state.menu_open);
}

#[test]
fn only_a_large_file_downloads_through_the_transfer_list() {
    assert!(!downloads_through_transfers(None));
    assert!(!downloads_through_transfers(Some(SLOW_EXTERNAL_FILE_BYTES)));
    assert!(downloads_through_transfers(Some(
        SLOW_EXTERNAL_FILE_BYTES + 1
    )));
}

#[test]
fn a_very_large_file_is_opened_only_after_the_question() {
    let program = OpenIn::Program {
        program: "/usr/bin/code".to_owned(),
    };

    assert!(large_file_confirm(&file("app.log"), program.clone()).is_none());
    assert!(
        large_file_confirm(
            &sized("big.iso", LARGE_EXTERNAL_FILE_BYTES),
            program.clone()
        )
        .is_none()
    );

    match large_file_confirm(&sized("big.iso", LARGE_EXTERNAL_FILE_BYTES + 1), program) {
        Some(ExternalEditConfirmKind::LargeFile { entry, open_in }) => {
            assert_eq!(entry.name, "big.iso");
            assert!(matches!(open_in, OpenIn::Program { program } if program == "/usr/bin/code"));
        }
        other => panic!("expected the large-file question, got {other:?}"),
    }
}

#[test]
fn stopping_a_file_asks_only_when_changes_would_be_lost() {
    let synced = external_edit("a", "/home/user/a.log", EditStatus::Synced);
    let modified = external_edit("b", "/home/user/b.log", EditStatus::Modified);

    assert!(stop_confirm(&synced).is_none());

    match stop_confirm(&modified) {
        Some(ExternalEditConfirmKind::StopUnsaved { edit }) => assert_eq!(edit.id, "b"),
        other => panic!("expected the unsaved-change question, got {other:?}"),
    }
}

#[test]
fn an_upload_over_a_changed_remote_file_asks_about_that_copy() {
    let failed = external_edit("c", "/home/user/c.log", EditStatus::Failed);

    match remote_changed_confirm(&failed) {
        ExternalEditConfirmKind::RemoteChanged { edit } => assert_eq!(edit.id, "c"),
        other => panic!("expected the remote-change question, got {other:?}"),
    }
}

#[test]
fn the_open_with_list_loads_its_applications_and_theirs_icons() {
    let mut dialog = OpenWithDialogState::new(file("app.log"));

    assert!(dialog.loading);
    assert!(dialog.apps.is_empty());
    assert!(!dialog.use_as_editor);
    assert!(dialog.error.is_none());
    assert!(dialog.missing_icon_paths().is_empty());

    dialog.apply_apps(vec![
        app("TextEdit", Some("data:image/png;base64,aa")),
        app("Xcode", None),
    ]);

    assert!(!dialog.loading);
    assert_eq!(dialog.apps.len(), 2);
    assert_eq!(dialog.missing_icon_paths(), ["/Applications/Xcode.app"]);

    dialog.fill_icons(&[
        (
            "/Applications/TextEdit.app".to_owned(),
            Some("data:image/png;base64,bb".to_owned()),
        ),
        (
            "/Applications/Xcode.app".to_owned(),
            Some("data:image/png;base64,cc".to_owned()),
        ),
    ]);

    assert_eq!(
        dialog.apps[0].icon.as_deref(),
        Some("data:image/png;base64,aa"),
        "an icon already drawn is kept"
    );
    assert_eq!(
        dialog.apps[1].icon.as_deref(),
        Some("data:image/png;base64,cc")
    );
    assert!(dialog.missing_icon_paths().is_empty());
}

#[test]
fn the_open_with_list_says_why_it_holds_no_applications_and_remembers_the_editor_choice() {
    let mut dialog = OpenWithDialogState::new(file("app.log"));

    dialog.apply_error("no applications".to_owned());
    assert!(!dialog.loading);
    assert_eq!(dialog.error.as_deref(), Some("no applications"));

    dialog.toggle_use_as_editor();
    assert!(dialog.use_as_editor);
    dialog.toggle_use_as_editor();
    assert!(!dialog.use_as_editor);
}

#[test]
fn the_open_with_choices_are_read_from_the_json_the_backend_sends() {
    let chosen: OpenWithChoices = serde_json::from_value(json!({
        "apps": [
            {
                "name": "TextEdit",
                "path": "/Applications/TextEdit.app",
                "isDefault": true,
                "icon": "data:image/png;base64,aa",
            },
            {
                "name": "Xcode",
                "path": "/Applications/Xcode.app",
                "isDefault": false,
                "icon": null,
            },
        ],
        "systemChooser": true,
    }))
    .expect("choices the backend sent");

    assert!(chosen.system_chooser);
    assert_eq!(chosen.apps.len(), 2);
    assert!(chosen.apps[0].is_default);
    assert_eq!(
        chosen.apps[0].icon.as_deref(),
        Some("data:image/png;base64,aa")
    );
    assert!(chosen.apps[1].icon.is_none());

    let chooser: OpenWithChoices =
        serde_json::from_value(json!({ "systemChooser": false })).expect("choices without a list");
    assert!(chooser.apps.is_empty());
}

#[test]
fn the_editor_starts_loading_an_empty_file_that_is_clean() {
    let mut state =
        RemoteFileEditState::loading("/home/user/app.log".to_owned(), "app.log".to_owned(), true);

    assert!(state.loading);
    assert!(state.as_root);
    assert!(state.content.is_empty());
    assert!(state.saved_content.is_empty());
    assert!(state.baseline.is_none());
    assert!(!state.saving);
    assert!(!state.is_dirty());
    assert_eq!(state.status(), RemoteFileEditStatus::Loading);
    assert!(state.request_close(), "an empty editor has nothing to lose");
}

#[test]
fn a_loaded_file_becomes_what_the_server_holds() {
    let mut state =
        RemoteFileEditState::loading("/home/user/app.log".to_owned(), "app.log".to_owned(), false);

    state.apply_loaded_file(loaded("first line\n"));

    assert!(!state.loading);
    assert!(state.baseline.is_some());
    assert_eq!(state.path, "/home/user/app.log");
    assert_eq!(state.file_name, "app.log");
    assert_eq!(state.content, "first line\n");
    assert_eq!(state.saved_content, "first line\n");
    assert!(!state.is_dirty());
    assert_eq!(state.status(), RemoteFileEditStatus::Saved);
    assert!(state.error.is_none());
}

#[test]
fn typing_a_change_makes_the_file_dirty() {
    let mut state =
        RemoteFileEditState::loading("/home/user/app.log".to_owned(), "app.log".to_owned(), false);
    state.apply_loaded_file(loaded("first line\n"));

    state.set_content("first line\nsecond line\n".to_owned());

    assert!(state.is_dirty());
    assert_eq!(state.status(), RemoteFileEditStatus::Dirty);
    assert_eq!(state.saved_content, "first line\n");
}

#[test]
fn a_save_needs_a_loaded_version_and_runs_one_at_a_time() {
    let mut state =
        RemoteFileEditState::loading("/home/user/app.log".to_owned(), "app.log".to_owned(), false);

    assert!(state.begin_save().is_none(), "nothing has loaded yet");

    state.apply_loaded_file(loaded("first line\n"));
    state.set_content("changed\n".to_owned());

    assert!(state.begin_save().is_some());
    assert!(state.saving);
    assert_eq!(state.status(), RemoteFileEditStatus::Saving);
    assert!(state.begin_save().is_none(), "a save is already under way");
}

#[test]
fn a_written_version_becomes_the_baseline_and_clears_the_change() {
    let mut state =
        RemoteFileEditState::loading("/home/user/app.log".to_owned(), "app.log".to_owned(), false);
    state.apply_loaded_file(loaded("first line\n"));
    state.set_content("changed\n".to_owned());
    assert!(state.begin_save().is_some());

    state.apply_saved_version(SavedFileVersion {
        modified_at: Some(1_700_000_001_000),
        size: 8,
    });

    assert!(!state.saving);
    assert!(!state.is_dirty());
    assert_eq!(state.saved_content, "changed\n");
    assert_eq!(state.status(), RemoteFileEditStatus::Saved);
    assert!(state.baseline.is_some());
    assert!(state.begin_save().is_some(), "the next change saves again");
}

#[test]
fn a_change_typed_while_saving_stays_unsaved() {
    let mut state =
        RemoteFileEditState::loading("/home/user/app.log".to_owned(), "app.log".to_owned(), false);
    state.apply_loaded_file(loaded("first line\n"));
    state.set_content("sent\n".to_owned());
    assert!(state.begin_save().is_some());

    state.set_content("typed while saving\n".to_owned());
    state.apply_saved_version(SavedFileVersion::default());

    assert_eq!(state.saved_content, "sent\n");
    assert_eq!(state.content, "typed while saving\n");
    assert!(state.is_dirty());
}

#[test]
fn a_failed_save_keeps_the_changes_and_says_why() {
    let mut state =
        RemoteFileEditState::loading("/home/user/app.log".to_owned(), "app.log".to_owned(), false);
    state.apply_loaded_file(loaded("first line\n"));
    state.set_content("changed\n".to_owned());
    assert!(state.begin_save().is_some());

    state.apply_save_error("Remote file changed after it was opened".to_owned());

    assert!(!state.saving);
    assert_eq!(
        state.error.as_deref(),
        Some("Remote file changed after it was opened")
    );
    assert!(state.is_dirty());
    assert!(state.begin_save().is_some());
}

#[test]
fn a_failed_load_keeps_what_the_editor_shows() {
    let mut state =
        RemoteFileEditState::loading("/home/user/app.log".to_owned(), "app.log".to_owned(), false);
    state.apply_loaded_file(loaded("first line\n"));
    state.set_content("edited\n".to_owned());

    state.apply_load_error("Permission denied".to_owned());

    assert!(!state.loading);
    assert_eq!(state.error.as_deref(), Some("Permission denied"));
    assert_eq!(state.content, "edited\n");
    assert!(state.is_dirty());
}

#[test]
fn closing_a_dirty_file_asks_first_and_the_question_can_be_dropped() {
    let mut state =
        RemoteFileEditState::loading("/home/user/app.log".to_owned(), "app.log".to_owned(), false);
    state.apply_loaded_file(loaded("first line\n"));
    state.set_content("edited\n".to_owned());

    assert!(!state.request_close());
    assert!(state.confirm_close);

    state.cancel_close();
    assert!(!state.confirm_close);

    state.apply_saved_version(SavedFileVersion::default());
    assert!(state.request_close(), "a saved file closes at once");
    assert!(!state.confirm_close);
}

#[test]
fn a_reload_makes_the_server_version_what_the_editor_holds() {
    let mut state =
        RemoteFileEditState::loading("/home/user/app.log".to_owned(), "app.log".to_owned(), false);
    state.apply_loaded_file(loaded("first line\n"));
    state.set_content("edited\n".to_owned());
    assert!(!state.request_close());

    state.apply_loaded_file(LoadedRemoteFile {
        content: "second line\n".to_owned(),
        file_name: "renamed.log".to_owned(),
        path: "/home/user/renamed.log".to_owned(),
        modified_at: None,
        size: 12,
    });

    assert_eq!(state.content, "second line\n");
    assert_eq!(state.saved_content, "second line\n");
    assert_eq!(state.file_name, "renamed.log");
    assert!(!state.is_dirty());
    assert!(
        !state.confirm_close,
        "the question a close raised is dropped"
    );
}
