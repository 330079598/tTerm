//! The SFTP parity features over a live workspace window.
//!
//! These cover the sudo switch and its recovery, the header's search, the
//! Terminal hand-off, the archive prompts, the external editors and the built-in
//! remote editor. Every directory, search, archive and file answer comes from
//! memory, so no test opens a socket and no test writes to a real folder. The
//! window and the drawer are the production ones; only the requests behind
//! them are replaced.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use gpui_kit::TestAppContext;
use tterm_core::events::sftp::SftpEvent;
use tterm_core::events::sftp::external::{EditStatus, ExternalEdit};
use tterm_core::sftp::entry::SftpDirectoryEntry;
use tterm_core::sftp::internal::api::archive::ArchiveFormat;
use tterm_core::sftp::internal::api::search::SearchSummary;
use tterm_core::sftp::internal::types::SftpDirectoryListing;
use tterm_core::sftp::search::SearchEvent;
use tterm_core::sftp::view::paths::parent_remote_path;

use super::{Harness, MockSftp, START_DIR, entry, file, folder, small_preview};
use crate::sftp_drawer::dialog_state::SftpDialogState;
use crate::sftp_drawer::dialogs::{
    COMPRESS_DIALOG_ID, EXTERNAL_CONFIRM_DIALOG_ID, EXTRACT_DIALOG_ID, OPEN_WITH_DIALOG_ID,
    REMOTE_EDIT_DIALOG_ID, REMOTE_EDIT_EDITOR_ID,
};
use crate::sftp_drawer::edit_state::LoadedRemoteFile;
use crate::sftp_drawer::external_edits_menu::{EXTERNAL_EDITS_MENU_ID, EXTERNAL_EDITS_TOGGLE_ID};
use crate::sftp_drawer::external_state::ExternalEditConfirmKind;
use crate::sftp_drawer::header::{FOLLOW_ID, OPEN_IN_TERMINAL_ID, SUDO_TOGGLE_ID};
use crate::sftp_drawer::loader::{SftpDirectoryLoader, SftpListRequest};
use crate::sftp_drawer::operations::SftpOperations;
use crate::sftp_drawer::operations::extra::{
    SftpCompressEntriesRequest, SftpExternalEditListRequest, SftpExternalEditOpenRequest,
    SftpExternalOpenWithChoicesRequest, SftpExtraOperations, SftpExtractArchiveRequest,
    SftpOpenFileForEditRequest, SftpSearchEntriesRequest,
};
use crate::sftp_drawer::panel::DRAWER_ID;
use crate::sftp_drawer::search_bar::{
    SEARCH_CLEAR_ID, SEARCH_INPUT_ID, SEARCH_RECURSIVE_ID, SEARCH_REGEX_ID, SEARCH_TOGGLE_ID,
};
use crate::sftp_drawer::search_status::{ERROR_ALERT_ID, OPEN_AS_ROOT_ID, SEARCH_STATUS_ID};

/// The archive name the compress prompt offers for one `report.txt`.
const DEFAULT_ARCHIVE_NAME: &str = "report.txt.tar.gz";
/// The zip pill of the compress prompt; the formats are listed in order.
const ZIP_PILL_ID: &str = "sftp-archive-format-1";
/// Why the mock refuses a compress or extract request.
const ARCHIVE_REFUSED: &str = "The host refused the archive.";
/// Why the mock lists no programs for Open With.
const NO_PROGRAMS: &str = "The system listed no programs.";
/// Why the mock refuses to read a file into the built-in editor.
const READ_FAILED: &str = "The file could not be read.";
/// The text the loaded file holds, once the test reports it.
const REMOTE_CONTENT: &str = "let answer = 42;\n";

/// One directory request: the folder it asked for, if any, and whether it
/// worked as root.
type ListingRequest = (Option<String>, bool);

/// A directory tree answered from memory, with every request's sudo flag.
struct ParitySftp {
    inner: Arc<Mutex<ParityState>>,
}

struct ParityState {
    start: String,
    listings: HashMap<String, Vec<SftpDirectoryEntry>>,
    /// The paths a listing as the user refuses, as a host without permission
    /// would.
    denied_as_user: Vec<String>,
    requests: Vec<ListingRequest>,
}

impl ParitySftp {
    fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(ParityState {
                start: START_DIR.to_string(),
                listings: HashMap::new(),
                denied_as_user: Vec::new(),
                requests: Vec::new(),
            })),
        }
    }

    fn with_dir(&self, path: &str, entries: Vec<SftpDirectoryEntry>) -> &Self {
        self.state().listings.insert(path.to_string(), entries);
        self
    }

    fn deny_as_user(&self, path: &str) -> &Self {
        self.state().denied_as_user.push(path.to_string());
        self
    }

    fn loader(&self) -> SftpDirectoryLoader {
        let inner = Arc::clone(&self.inner);
        Arc::new(move |request: SftpListRequest| {
            let inner = Arc::clone(&inner);
            Box::pin(async move { answer(&inner, request.path, request.connection.sftp_sudo) })
        })
    }

    fn requests(&self) -> Vec<ListingRequest> {
        self.state().requests.clone()
    }

    fn state(&self) -> std::sync::MutexGuard<'_, ParityState> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn answer(
    inner: &Mutex<ParityState>,
    requested: Option<String>,
    as_root: bool,
) -> Result<SftpDirectoryListing, String> {
    let mut state = inner.lock().unwrap_or_else(PoisonError::into_inner);
    state.requests.push((requested.clone(), as_root));
    let path = requested.unwrap_or_else(|| state.start.clone());
    if !as_root && state.denied_as_user.contains(&path) {
        return Err("Permission denied".to_owned());
    }
    match state.listings.get(&path) {
        Some(entries) => Ok(SftpDirectoryListing {
            current_path: path.clone(),
            parent_path: (path != "/").then(|| parent_remote_path(&path)),
            entries: entries.clone(),
        }),
        None => Err(format!("No such directory: {path}")),
    }
}

/// The requests the mock parity operations received.
#[derive(Default)]
struct ParityLog {
    searches: Mutex<Vec<String>>,
    compresses: Mutex<Vec<String>>,
    extracts: Mutex<Vec<String>>,
    opens: Mutex<Vec<String>>,
    open_withs: Mutex<Vec<String>>,
    edit_loads: Mutex<Vec<String>>,
}

impl ParityLog {
    fn searches(&self) -> Vec<String> {
        self.searches
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn compresses(&self) -> Vec<String> {
        self.compresses
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn extracts(&self) -> Vec<String> {
        self.extracts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn opens(&self) -> Vec<String> {
        self.opens
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn open_withs(&self) -> Vec<String> {
        self.open_withs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn edit_loads(&self) -> Vec<String> {
        self.edit_loads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// The search, archive, external-editor and remote-editor requests the parity
/// tests run, answered from memory.
struct ParityOps {
    log: Arc<ParityLog>,
    external_edits: Arc<Mutex<Vec<ExternalEdit>>>,
}

impl ParityOps {
    fn new() -> Self {
        Self {
            log: Arc::new(ParityLog::default()),
            external_edits: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// The copies the list request answers with, so opening the files menu
    /// does not drop the event the test reported.
    fn set_external_edits(&self, edits: Vec<ExternalEdit>) {
        *self
            .external_edits
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = edits;
    }

    fn operations(&self) -> SftpOperations {
        SftpOperations {
            extra: self.extra(),
            ..SftpOperations::unavailable()
        }
    }

    fn extra(&self) -> SftpExtraOperations {
        let mut extra = SftpExtraOperations::unavailable();
        let log = Arc::clone(&self.log);
        extra.search_entries = Arc::new(move |request: SftpSearchEntriesRequest| {
            log.searches
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(request.search_id.clone());
            let sink = Arc::clone(&request.on_event);
            Box::pin(async move {
                let _ = sink.send(SearchEvent::Matches {
                    entries: search_matches(),
                });
                // The search stays in progress, as a slow host's would, so
                // the strip keeps reporting what it found so far.
                std::future::pending::<Result<SearchSummary, String>>().await
            })
        });
        let log = Arc::clone(&self.log);
        extra.compress_entries = Arc::new(move |request: SftpCompressEntriesRequest| {
            log.compresses
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(request.tab_id.clone());
            Box::pin(async { Err(ARCHIVE_REFUSED.to_owned()) })
        });
        let log = Arc::clone(&self.log);
        extra.extract_archive = Arc::new(move |request: SftpExtractArchiveRequest| {
            log.extracts
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(request.tab_id.clone());
            Box::pin(async { Err(ARCHIVE_REFUSED.to_owned()) })
        });
        let log = Arc::clone(&self.log);
        extra.external_edit_open = Arc::new(move |request: SftpExternalEditOpenRequest| {
            log.opens
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(request.path.clone());
            Box::pin(async { Ok(None) })
        });
        let log = Arc::clone(&self.log);
        extra.external_open_with_choices =
            Arc::new(move |request: SftpExternalOpenWithChoicesRequest| {
                log.open_withs
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(request.file_name.clone());
                Box::pin(async { Err(NO_PROGRAMS.to_owned()) })
            });
        let edits = Arc::clone(&self.external_edits);
        extra.external_edit_list = Arc::new(move |_request: SftpExternalEditListRequest| {
            let edits = edits.lock().unwrap_or_else(PoisonError::into_inner).clone();
            Box::pin(async move { edits })
        });
        let log = Arc::clone(&self.log);
        extra.open_file_for_edit = Arc::new(move |request: SftpOpenFileForEditRequest| {
            log.edit_loads
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(request.path.clone());
            Box::pin(async { Err(READ_FAILED.to_owned()) })
        });
        extra
    }
}

/// Reports the text of the file the open editor is reading.
///
/// The core's loaded file can only be serialized, so a test feeds the answer
/// through the same method the controller applies a successful read with.
fn load_editor_content(harness: &mut Harness<'_>, tab_id: &str, content: &str) {
    let controller = harness.controller();
    controller.update_dialog(tab_id, |dialog| {
        let Some(edit) = dialog.remote_edit_mut() else {
            return;
        };
        edit.apply_loaded_file(LoadedRemoteFile {
            path: edit.path.clone(),
            file_name: edit.file_name.clone(),
            content: content.to_owned(),
            modified_at: Some(1_700_000_000_000),
            size: content.len() as u64,
        });
    });
    harness.render();
}

/// The rows the mock search streams back for a query of `log`.
fn search_matches() -> Vec<SftpDirectoryEntry> {
    vec![
        entry("/home/user/logs", "boot.log", false),
        entry("/home/user", "app.log", false),
    ]
}

/// One open copy the backend would report for `tab_id`.
fn external_edit(tab_id: &str) -> ExternalEdit {
    ExternalEdit {
        id: "edit-1".to_owned(),
        tab_id: tab_id.to_owned(),
        remote_path: "/home/user/app.log".to_owned(),
        file_name: "app.log".to_owned(),
        local_path: "/tmp/edit-1/app.log".to_owned(),
        status: EditStatus::Modified,
        error: None,
    }
}

/// Builds a window with the mock directory and parity operations installed.
fn setup<'a>(cx: &'a mut TestAppContext) -> (Harness<'a>, ParitySftp, ParityOps) {
    // The parent mock only builds the window; the parity tree answers every
    // directory request from here on.
    let bootstrap = MockSftp::new();
    let mut harness = Harness::new(cx, &bootstrap, small_preview());
    let sftp = ParitySftp::new();
    harness.controller().set_loader(sftp.loader());
    let ops = ParityOps::new();
    harness.controller().set_operations(ops.operations());
    (harness, sftp, ops)
}

/// Reports a shell directory and its prompt, as shell integration does.
///
/// The window reads the report from the tab's session on every render and
/// forwards it to the drawer, so the rest of the path is the production one.
fn report_cwd(harness: &mut Harness<'_>, id: usize, cwd: &str) {
    let binding = harness.binding(id);
    let session = binding.session().expect("the test shell is running");
    // The directory report says where the shell is; the prompt mark says a
    // composed line may be written to it rather than to a running program.
    session
        .reports()
        .observe(format!("\x1b]7;file://{cwd}\x07\x1b]133;A\x07").as_bytes());
    harness.render();
}

/// Routes one SFTP event through the window, as the runtime does.
fn emit(harness: &mut Harness<'_>, event: &SftpEvent) {
    harness.update(|workspace, _, cx| {
        workspace.handle_sftp_event(event, cx);
    });
    harness.render();
}

#[gpui_kit::test]
fn the_sudo_switch_lists_the_folder_as_root_and_back(cx: &mut TestAppContext) {
    let (mut harness, sftp, _ops) = setup(cx);
    sftp.with_dir(START_DIR, vec![file(START_DIR, "a.txt", 1)]);
    let tab_id = harness.open_drawer();

    assert!(harness.click(SUDO_TOGGLE_ID));
    harness.wait_until("the folder listed as root", |harness| {
        harness
            .state(&tab_id, |state| !state.loading && state.sudo_mode)
            .unwrap_or(false)
    });
    assert_eq!(
        sftp.requests().last(),
        Some(&(Some(START_DIR.to_string()), true)),
        "the switch lists the folder on screen as root"
    );
    assert_eq!(
        harness.state(&tab_id, |state| state.sudo_mode),
        Some(true),
        "sudo stays on after the listing succeeds"
    );

    assert!(harness.click(SUDO_TOGGLE_ID));
    harness.wait_until("the folder listed as the user", |harness| {
        harness
            .state(&tab_id, |state| !state.loading && !state.sudo_mode)
            .unwrap_or(false)
    });
    assert_eq!(
        sftp.requests().last(),
        Some(&(Some(START_DIR.to_string()), false)),
        "the second switch lists the same folder as the user again"
    );
}

#[gpui_kit::test]
fn a_refused_folder_offers_root_and_reopens_it_with_sudo(cx: &mut TestAppContext) {
    let (mut harness, sftp, _ops) = setup(cx);
    sftp.with_dir(START_DIR, vec![folder(START_DIR, "root-only")])
        .with_dir(
            "/home/user/root-only",
            vec![file("/home/user/root-only", "shadow", 1)],
        )
        .deny_as_user("/home/user/root-only");
    let tab_id = harness.open_drawer();

    assert!(harness.click_row(&tab_id, "root-only"));
    harness.press("enter");
    harness.wait_until("the refusal", |harness| {
        harness
            .state(&tab_id, |state| {
                !state.loading && state.error.as_deref() == Some("Permission denied")
            })
            .unwrap_or(false)
    });
    assert!(harness.shown(ERROR_ALERT_ID));
    assert!(harness.shown(OPEN_AS_ROOT_ID));
    assert_eq!(
        harness.state(&tab_id, |state| state.failed_path.clone()),
        Some(Some("/home/user/root-only".to_owned())),
        "the refusal remembers the folder it could not open"
    );

    assert!(harness.click(OPEN_AS_ROOT_ID));
    harness.wait_until("the folder opened as root", |harness| {
        harness
            .state(&tab_id, |state| {
                !state.loading && state.sudo_mode && state.current_path == "/home/user/root-only"
            })
            .unwrap_or(false)
    });
    assert_eq!(
        sftp.requests().last(),
        Some(&(Some("/home/user/root-only".to_owned()), true)),
        "the retry opens the folder that failed, as root"
    );
    assert_eq!(harness.names(&tab_id), ["shadow"]);
    assert!(!harness.shown(OPEN_AS_ROOT_ID), "the refusal is gone");
    assert!(!harness.shown(ERROR_ALERT_ID));
}

#[gpui_kit::test]
fn the_search_box_filters_rows_and_escape_restores_them(cx: &mut TestAppContext) {
    let (mut harness, sftp, _ops) = setup(cx);
    sftp.with_dir(
        START_DIR,
        vec![
            folder(START_DIR, "reports"),
            file(START_DIR, "app.log", 1),
            file(START_DIR, "notes.txt", 2),
        ],
    );
    let tab_id = harness.open_drawer();
    assert_eq!(harness.names(&tab_id), ["reports", "app.log", "notes.txt"]);

    assert!(harness.click(SEARCH_TOGGLE_ID));
    assert!(harness.shown(SEARCH_INPUT_ID));
    harness.type_text("app");
    assert_eq!(
        harness.names(&tab_id),
        ["app.log"],
        "the query filters the folder as it changes"
    );

    // A regular expression refilters the same rows without another request.
    assert!(harness.click(SEARCH_CLEAR_ID));
    assert!(harness.click(SEARCH_REGEX_ID));
    harness.type_text(r"^app\.log$");
    assert_eq!(harness.names(&tab_id), ["app.log"]);

    harness.press("escape");
    assert!(!harness.shown(SEARCH_INPUT_ID), "Escape closes the box");
    assert_eq!(
        harness.state(&tab_id, |state| state.search.open),
        Some(false)
    );
    assert_eq!(
        harness.names(&tab_id),
        ["reports", "app.log", "notes.txt"],
        "closing the search restores every row"
    );
}

#[gpui_kit::test]
fn a_recursive_search_streams_matches_and_show_in_folder_reveals_one(cx: &mut TestAppContext) {
    let (mut harness, sftp, ops) = setup(cx);
    sftp.with_dir(
        START_DIR,
        vec![folder(START_DIR, "logs"), file(START_DIR, "app.log", 1)],
    )
    .with_dir(
        "/home/user/logs",
        vec![file("/home/user/logs", "boot.log", 2)],
    );
    let tab_id = harness.open_drawer();

    assert!(harness.click(SEARCH_TOGGLE_ID));
    assert!(harness.click(SEARCH_RECURSIVE_ID));
    assert_eq!(
        harness.state(&tab_id, |state| state.search.options.recursive),
        Some(true)
    );
    harness.type_text("log");
    harness.press("enter");

    harness.wait_until("the streamed matches", |harness| {
        harness
            .state(&tab_id, |state| {
                state
                    .search
                    .recursive
                    .as_ref()
                    .is_some_and(|search| search.entries.len() == 2)
            })
            .unwrap_or(false)
    });
    assert_eq!(
        ops.log.searches(),
        ["sftp-search-1"],
        "Enter sends the query to the server once"
    );
    assert_eq!(
        harness.names(&tab_id),
        ["app.log", "boot.log"],
        "the matches stand in for the listing"
    );
    assert!(harness.shown(SEARCH_STATUS_ID));
    assert!(
        harness.shown("sftp-entry-location"),
        "a match names the folder it sits in"
    );

    // Showing the match in its folder closes the search and opens the folder
    // that holds it, with the match highlighted.
    assert!(harness.right_click_row(&tab_id, "boot.log"));
    harness.activate_menu_row(1);
    harness.wait_until("the match's folder", |harness| {
        harness
            .state(&tab_id, |state| {
                !state.loading
                    && state.current_path == "/home/user/logs"
                    && state.selection.active_path.as_deref() == Some("/home/user/logs/boot.log")
                    && state.selection.selected_paths.is_empty()
            })
            .unwrap_or(false)
    });
    assert_eq!(harness.names(&tab_id), ["boot.log"]);
    assert!(!harness.shown(SEARCH_STATUS_ID));
    assert_eq!(
        harness.state(&tab_id, |state| state.search.recursive.is_none()),
        Some(true)
    );
}

#[gpui_kit::test]
fn following_the_terminal_navigates_and_open_in_terminal_closes_the_drawer(
    cx: &mut TestAppContext,
) {
    let (mut harness, sftp, _ops) = setup(cx);
    sftp.with_dir(START_DIR, vec![file(START_DIR, "a.txt", 1)])
        .with_dir("/home/shared", vec![file("/home/shared", "team.txt", 2)]);
    let pane_id = harness.active_id();
    let tab_id = harness.open_drawer();

    assert!(harness.click(FOLLOW_ID));
    assert_eq!(
        harness.state(&tab_id, |state| state.follows_terminal),
        Some(true),
        "the follow button turns following on"
    );

    report_cwd(&mut harness, pane_id, "/home/shared");
    harness.wait_until("the reported folder", |harness| {
        harness
            .state(&tab_id, |state| {
                !state.loading && state.current_path == "/home/shared"
            })
            .unwrap_or(false)
    });
    assert_eq!(harness.names(&tab_id), ["team.txt"]);

    assert!(harness.click(OPEN_IN_TERMINAL_ID));
    assert!(!harness.shown(DRAWER_ID), "the drawer closes itself");
    assert_eq!(
        harness.state(&tab_id, |state| state.open),
        Some(false),
        "the drawer state follows the window"
    );
    assert!(
        harness.pane_focused(pane_id),
        "the keyboard returns to the terminal the cd line went to"
    );
}

#[gpui_kit::test]
fn the_compress_prompt_renames_its_archive_and_runs_the_request(cx: &mut TestAppContext) {
    let (mut harness, sftp, ops) = setup(cx);
    sftp.with_dir(START_DIR, vec![file(START_DIR, "report.txt", 10)]);
    let tab_id = harness.open_drawer();

    assert!(harness.right_click_row(&tab_id, "report.txt"));
    // Copy Full Path, Download and Compress are the first three rows.
    harness.activate_menu_row(2);
    assert!(harness.shown(COMPRESS_DIALOG_ID));
    let dialog = harness.dialog(&tab_id);
    assert_eq!(dialog.archive_name(), DEFAULT_ARCHIVE_NAME);
    assert_eq!(dialog.archive_format(), Some(ArchiveFormat::TarGz));

    assert!(harness.click(ZIP_PILL_ID));
    let dialog = harness.dialog(&tab_id);
    assert_eq!(
        dialog.archive_name(),
        "report.txt.zip",
        "the chosen format renames the archive in the field"
    );
    assert_eq!(dialog.archive_format(), Some(ArchiveFormat::Zip));

    assert!(harness.click("sftp-compress-confirm"));
    harness.wait_until("the compress request", |_harness| {
        !ops.log.compresses().is_empty()
    });
    assert_eq!(ops.log.compresses(), [tab_id.as_str()]);
    harness.wait_until("the refusal to show", |harness| {
        harness
            .dialog(&tab_id)
            .error()
            .is_some_and(|error| error == ARCHIVE_REFUSED)
    });
}

#[gpui_kit::test]
fn the_extract_prompt_remembers_overwrite_and_runs_the_request(cx: &mut TestAppContext) {
    let (mut harness, sftp, ops) = setup(cx);
    sftp.with_dir(START_DIR, vec![file(START_DIR, "photos.tar.gz", 10)]);
    let tab_id = harness.open_drawer();

    assert!(harness.right_click_row(&tab_id, "photos.tar.gz"));
    // An archive adds the Extract row after Compress.
    harness.activate_menu_row(3);
    assert!(harness.shown(EXTRACT_DIALOG_ID));
    let dialog = harness.dialog(&tab_id);
    assert_eq!(dialog.extract_destination(), "/home/user/photos");
    assert!(!dialog.extract_overwrite());

    assert!(harness.click("sftp-extract-overwrite"));
    assert!(harness.dialog(&tab_id).extract_overwrite());

    assert!(harness.click("sftp-extract-confirm"));
    harness.wait_until("the extract request", |_harness| {
        !ops.log.extracts().is_empty()
    });
    assert_eq!(ops.log.extracts(), [tab_id.as_str()]);
    harness.wait_until("the refusal to show", |harness| {
        harness
            .dialog(&tab_id)
            .error()
            .is_some_and(|error| error == ARCHIVE_REFUSED)
    });
}

#[gpui_kit::test]
fn open_with_lists_programs_and_the_editor_choice_toggles(cx: &mut TestAppContext) {
    let (mut harness, sftp, ops) = setup(cx);
    sftp.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 10)]);
    let tab_id = harness.open_drawer();

    assert!(harness.right_click_row(&tab_id, "notes.txt"));
    // Copy, Download, Compress, Edit, the editor and the default program come
    // before Open With.
    harness.activate_menu_row(6);
    assert!(harness.shown(OPEN_WITH_DIALOG_ID));
    assert!(harness.dialog(&tab_id).open_with_state().is_some());
    assert!(!harness.dialog(&tab_id).open_with_use_as_editor());

    assert!(harness.click("sftp-open-with-as-editor"));
    assert!(
        harness.dialog(&tab_id).open_with_use_as_editor(),
        "the checkbox remembers the chosen program as the editor"
    );
    harness.wait_until("the program list request", |_harness| {
        !ops.log.open_withs().is_empty()
    });
    assert_eq!(ops.log.open_withs(), ["notes.txt"]);
}

#[gpui_kit::test]
fn a_large_file_asks_before_it_is_downloaded(cx: &mut TestAppContext) {
    let (mut harness, sftp, ops) = setup(cx);
    let big = file(
        START_DIR,
        "big.iso",
        crate::sftp_drawer::external_state::LARGE_EXTERNAL_FILE_BYTES + 1,
    );
    sftp.with_dir(START_DIR, vec![big]);
    let tab_id = harness.open_drawer();

    assert!(harness.right_click_row(&tab_id, "big.iso"));
    // Copy, Download, Compress, Edit and the editor come before the default
    // program.
    harness.activate_menu_row(5);
    assert!(harness.shown(EXTERNAL_CONFIRM_DIALOG_ID));
    assert!(matches!(
        harness.dialog(&tab_id).external_confirm_kind(),
        Some(ExternalEditConfirmKind::LargeFile { entry, .. })
            if entry.path == "/home/user/big.iso"
    ));
    assert!(
        ops.log.opens().is_empty(),
        "the file is not downloaded before the question is answered"
    );

    assert!(harness.click("sftp-external-confirm-ok"));
    harness.wait_until("the confirmed download", |_harness| {
        !ops.log.opens().is_empty()
    });
    assert_eq!(ops.log.opens(), ["/home/user/big.iso"]);
    harness.wait_until("the question to close", |harness| {
        harness.dialog(&tab_id).is_none()
    });
}

#[gpui_kit::test]
fn an_external_edit_event_shows_the_menu_and_escape_dismisses_it(cx: &mut TestAppContext) {
    let (mut harness, sftp, ops) = setup(cx);
    sftp.with_dir(START_DIR, vec![file(START_DIR, "app.log", 1)]);
    let tab_id = harness.open_drawer();
    let edit = external_edit(&tab_id);
    ops.set_external_edits(vec![edit.clone()]);

    emit(&mut harness, &SftpEvent::ExternalEditChanged(edit));
    harness.wait_until("the reported copy", |harness| {
        harness
            .state(&tab_id, |state| state.external.find("edit-1").is_some())
            .unwrap_or(false)
    });
    assert!(matches!(
        harness.dialog(&tab_id).external_confirm_kind(),
        Some(ExternalEditConfirmKind::UploadModified { .. })
    ));
    harness.press("escape");
    assert!(harness.shown(EXTERNAL_EDITS_TOGGLE_ID));
    assert!(!harness.shown(EXTERNAL_EDITS_MENU_ID));

    assert!(harness.click(EXTERNAL_EDITS_TOGGLE_ID));
    harness.wait_until("the files menu", |harness| {
        harness
            .state(&tab_id, |state| state.external.menu_open)
            .unwrap_or(false)
    });
    assert!(harness.shown(EXTERNAL_EDITS_MENU_ID));

    harness.press("escape");
    assert!(!harness.shown(EXTERNAL_EDITS_MENU_ID));
    assert_eq!(
        harness.state(&tab_id, |state| state.external.menu_open),
        Some(false)
    );
    assert!(
        harness.shown(EXTERNAL_EDITS_TOGGLE_ID),
        "dismissing the menu keeps the copies it listed"
    );
}

#[gpui_kit::test]
fn the_remote_editor_guards_unsaved_changes_before_it_closes(cx: &mut TestAppContext) {
    let (mut harness, sftp, ops) = setup(cx);
    sftp.with_dir(START_DIR, vec![file(START_DIR, "app.log", 10)]);
    let tab_id = harness.open_drawer();
    // A live window hands the open request to a workspace editor tab. This
    // test covers the drawer's own dialog, which a preview without a window
    // behind it still uses, so it declines the hand-off first.
    let drawer = harness.drawer();
    harness.visual.update(|_, cx| {
        drawer.update(cx, |drawer, _| {
            drawer.set_open_remote_file_hook(Rc::new(|_, _, _| false));
        });
    });

    assert!(harness.right_click_row(&tab_id, "app.log"));
    // Copy Full Path, Download and Compress come before the built-in editor.
    harness.activate_menu_row(3);
    harness.wait_until("the load to finish", |harness| {
        harness
            .dialog(&tab_id)
            .remote_edit()
            .is_some_and(|edit| !edit.loading)
    });
    load_editor_content(&mut harness, &tab_id, REMOTE_CONTENT);
    assert!(harness.shown(REMOTE_EDIT_DIALOG_ID));
    assert!(harness.shown(REMOTE_EDIT_EDITOR_ID));
    assert_eq!(ops.log.edit_loads(), ["/home/user/app.log"]);
    assert_eq!(
        harness
            .dialog(&tab_id)
            .remote_edit()
            .map(|edit| edit.content.clone()),
        Some(REMOTE_CONTENT.to_owned()),
        "the file's text is what the editor shows"
    );

    assert!(harness.click(REMOTE_EDIT_EDITOR_ID));
    harness.type_text("x");
    harness.wait_until("the unsaved change", |harness| {
        harness
            .dialog(&tab_id)
            .remote_edit()
            .is_some_and(|edit| edit.is_dirty())
    });

    // Escape asks before the changes are dropped, and the editor stays.
    harness.press("escape");
    assert!(harness.shown(REMOTE_EDIT_DIALOG_ID));
    match harness.dialog(&tab_id) {
        SftpDialogState::RemoteFileEdit(edit) => assert!(edit.confirm_close),
        other => panic!("expected the built-in editor, got {other:?}"),
    }
    assert!(harness.shown("sftp-remote-edit-close-guard"));

    assert!(harness.click("sftp-remote-edit-keep"));
    assert!(matches!(
        harness.dialog(&tab_id),
        SftpDialogState::RemoteFileEdit(edit) if !edit.confirm_close && edit.is_dirty()
    ));

    // The close button raises the same question, and discarding answers it.
    assert!(harness.click("sftp-remote-edit-close"));
    assert!(harness.shown("sftp-remote-edit-close-guard"));
    assert!(harness.click("sftp-remote-edit-discard"));
    assert!(harness.dialog(&tab_id).is_none());
    assert!(!harness.shown(REMOTE_EDIT_DIALOG_ID));
}

#[gpui_kit::test]
fn auto_uploads_the_changed_copy_without_overriding_conflicts(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![]);
    let config = tterm_core::config::AppConfig {
        sftp_external_upload: "auto".into(),
        ..Default::default()
    };
    let mut harness = Harness::configured(cx, &mock, small_preview(), config);
    let mut operations = ParityOps::new().operations();
    let (tx, rx) = std::sync::mpsc::channel();
    operations.extra.external_edit_upload = Arc::new(move |request| {
        tx.send((request.tab_id, request.id, request.overwrite))
            .unwrap();
        Box::pin(async { Err("Test upload stopped".into()) })
    });
    harness.controller().set_operations(operations);
    let tab_id = harness.open_drawer();
    emit(
        &mut harness,
        &SftpEvent::ExternalEditChanged(external_edit(&tab_id)),
    );
    assert_eq!(
        rx.recv_timeout(std::time::Duration::from_secs(3)).unwrap(),
        (tab_id.clone(), "edit-1".to_owned(), false)
    );
    let mut uploading = external_edit(&tab_id);
    uploading.status = EditStatus::Uploading;
    emit(&mut harness, &SftpEvent::ExternalEditChanged(uploading));
    emit(
        &mut harness,
        &SftpEvent::ExternalEditChanged(external_edit(&tab_id)),
    );
    assert!(
        rx.recv_timeout(std::time::Duration::from_millis(150))
            .is_err(),
        "a conflict must wait for confirmation"
    );
    emit(
        &mut harness,
        &SftpEvent::ExternalEditChanged(external_edit(&tab_id)),
    );
    assert_eq!(
        rx.recv_timeout(std::time::Duration::from_secs(3)).unwrap(),
        (tab_id, "edit-1".to_owned(), false)
    );
}
