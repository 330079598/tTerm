//! Behaviour tests for the drawer's sudo mode, its search, its archives, its
//! external edits, its remote file editor and its column widths.
//!
//! The core keeps a load's file, a save's version and an archive's result to
//! itself, so those answers are read through the JSON the backend sends. The
//! requests themselves are recorded by the injected operations, and the
//! post-processing the runtime runs is called directly where a test needs an
//! answer this crate cannot build.

use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};

use tokio::sync::Notify;

use tterm_core::events::sftp::SftpEvent;
use tterm_core::events::sftp::external::{EditStatus, ExternalEdit};
use tterm_core::sftp::entry::SftpDirectoryEntry;
use tterm_core::sftp::internal::api::archive::ArchiveFormat;
use tterm_core::sftp::internal::api::external::{OpenIn, UploadOutcome};
use tterm_core::sftp::search::SearchEvent;
use tterm_core::sftp::view::paths::parent_remote_path;

use super::super::column_widths::{SFTP_COLUMN_COUNT, SFTP_COLUMN_DEFAULT_WEIGHTS};
use super::super::dialog_state::SftpDialogState;
use super::super::edit_state::{LoadedRemoteFile, RemoteFileEditState, SavedFileVersion};
use super::super::external_state::{ExternalEditConfirmKind, LARGE_EXTERNAL_FILE_BYTES};
use super::super::loader::{SftpDirectoryLoader, SftpListRequest};
use super::super::operations::SFTP_OPERATIONS_UNAVAILABLE;
use super::super::operations::SftpOperations;
use super::super::operations::extra::{
    SftpCancelRemoteOperationRequest, SftpCompressEntriesRequest, SftpExternalEditListRequest,
    SftpExternalEditOpenRequest, SftpExternalEditRevealRequest, SftpExternalEditStopRequest,
    SftpExternalEditUploadRequest, SftpExternalOpenWithChoicesRequest, SftpExtraOperations,
    SftpExtractArchiveRequest, SftpOpenFileForEditRequest, SftpSaveEditedFileRequest,
    SftpSearchEntries,
};
use super::super::search_state::RecursiveSearchStatus;
use super::super::state::SftpDrawerState;
use super::super::test_support::{
    entry, listing, open_drawer, runtime, ssh_connection, wait_until, wake_channel,
};
use super::SftpDrawerController;
use super::archive::{ARCHIVE_DIFFERENT_FOLDERS, apply_archive_outcome};
use super::edit::{apply_loaded_file, apply_save_outcome};

/// The tab every test opens its drawer on.
const TAB_ID: &str = "gpui-extra";

/// Where a drawer without an injected start folder opens.
const START: &str = "/home/user";

/// Why a search the mock runs ends: the tests only need its matches.
const SEARCH_ENDED: &str = "The search ended.";

/// One recorded directory request: the folder it asked for, if any, and
/// whether it worked as root.
type ListingRequest = (Option<String>, bool);

/// One file row under `parent` of `size` bytes.
fn sized_file(parent: &str, name: &str, size: u64) -> SftpDirectoryEntry {
    SftpDirectoryEntry {
        size: Some(size),
        ..entry(parent, name, false)
    }
}

/// One open copy on `TAB_ID` in `status`.
fn external_edit(id: &str, path: &str, status: EditStatus) -> ExternalEdit {
    let file_name = path.rsplit('/').next().unwrap_or(path).to_owned();
    ExternalEdit {
        id: id.to_owned(),
        tab_id: TAB_ID.to_owned(),
        remote_path: path.to_owned(),
        file_name: file_name.clone(),
        local_path: format!("/tmp/{id}/{file_name}"),
        status,
        error: None,
    }
}

/// A loaded file under `/home/user`.
fn loaded(content: &str) -> LoadedRemoteFile {
    LoadedRemoteFile {
        path: "/home/user/app.log".to_owned(),
        file_name: "app.log".to_owned(),
        content: content.to_owned(),
        modified_at: Some(1_700_000_000_000),
        size: content.len() as u64,
    }
}

/// The rows a search of subfolders finds.
fn search_matches() -> Vec<SftpDirectoryEntry> {
    vec![
        entry("/home/user/logs", "boot.log", false),
        entry("/home/user", "app.log", false),
    ]
}

/// The requests the mock operations received.
#[derive(Default)]
struct ExtraLog {
    searches: Arc<Mutex<Vec<String>>>,
    cancels: Arc<Mutex<Vec<String>>>,
    compresses: Arc<Mutex<Vec<SftpCompressEntriesRequest>>>,
    extracts: Arc<Mutex<Vec<SftpExtractArchiveRequest>>>,
    opens: Arc<Mutex<Vec<SftpExternalEditOpenRequest>>>,
    open_withs: Arc<Mutex<Vec<String>>>,
    uploads: Arc<Mutex<Vec<SftpExternalEditUploadRequest>>>,
    lists: Arc<Mutex<Vec<String>>>,
    stops: Arc<Mutex<Vec<String>>>,
    reveals: Arc<Mutex<Vec<String>>>,
    edit_loads: Arc<Mutex<Vec<SftpOpenFileForEditRequest>>>,
    saves: Arc<Mutex<Vec<SftpSaveEditedFileRequest>>>,
}

/// What the mock upload answers.
///
/// The core's outcome is not `Clone`, so the answer is a small value the
/// mock turns into an outcome for each request.
#[derive(Clone, Copy, PartialEq, Eq)]
enum UploadAnswer {
    /// The copy reached the server.
    Uploaded,
    /// Someone changed the remote file since it was downloaded.
    RemoteChanged,
    /// The upload failed.
    Failed,
}

/// The answers the mock extra operations give.
///
/// The values this crate cannot build are kept as the message their request
/// fails with: the core types for a search's summary, an archive's result, a
/// loaded file and a written version have no constructor here.
#[derive(Clone)]
struct ExtraAnswers {
    open: Result<Option<ExternalEdit>, String>,
    open_with: String,
    upload: UploadAnswer,
    stop: Result<(), String>,
    edit_load: String,
    save: String,
}

impl Default for ExtraAnswers {
    fn default() -> Self {
        Self {
            open: Ok(Some(external_edit(
                "edit-1",
                "/home/user/app.log",
                EditStatus::Synced,
            ))),
            open_with: "The system listed no programs.".to_owned(),
            upload: UploadAnswer::Uploaded,
            stop: Ok(()),
            edit_load: "The remote file could not be read".to_owned(),
            save: "Remote file changed after it was opened".to_owned(),
        }
    }
}

/// Wires the mock extra operations, logging every request.
fn mock_extra(log: &ExtraLog, answers: &ExtraAnswers, gate: &Arc<Notify>) -> SftpExtraOperations {
    let mut extra = SftpExtraOperations::unavailable();

    let searches = Arc::clone(&log.searches);
    let search_gate = Arc::clone(gate);
    let search_entries: SftpSearchEntries = Arc::new(move |request| {
        searches
            .lock()
            .expect("the request log")
            .push(request.search_id.clone());
        let sink = Arc::clone(&request.on_event);
        let gate = Arc::clone(&search_gate);
        Box::pin(async move {
            let _ = sink.send(SearchEvent::Matches {
                entries: search_matches(),
            });
            let _ = sink.send(SearchEvent::Progress { scanned_folders: 3 });
            gate.notified().await;
            Err(SEARCH_ENDED.to_owned())
        })
    });
    extra.search_entries = search_entries;

    let cancels = Arc::clone(&log.cancels);
    extra.cancel_remote_operation = Arc::new(move |request: SftpCancelRemoteOperationRequest| {
        cancels
            .lock()
            .expect("the request log")
            .push(request.operation_id.clone());
        Box::pin(async { Ok(()) })
    });

    let compresses = Arc::clone(&log.compresses);
    extra.compress_entries = Arc::new(move |request: SftpCompressEntriesRequest| {
        compresses.lock().expect("the request log").push(request);
        Box::pin(async { Err(SFTP_OPERATIONS_UNAVAILABLE.to_owned()) })
    });

    let extracts = Arc::clone(&log.extracts);
    extra.extract_archive = Arc::new(move |request: SftpExtractArchiveRequest| {
        extracts.lock().expect("the request log").push(request);
        Box::pin(async { Err(SFTP_OPERATIONS_UNAVAILABLE.to_owned()) })
    });

    let opens = Arc::clone(&log.opens);
    let open_answer = answers.open.clone();
    extra.external_edit_open = Arc::new(move |request: SftpExternalEditOpenRequest| {
        opens.lock().expect("the request log").push(request);
        let answer = open_answer.clone();
        Box::pin(async move { answer })
    });

    let open_withs = Arc::clone(&log.open_withs);
    let open_with_error = answers.open_with.clone();
    extra.external_open_with_choices =
        Arc::new(move |request: SftpExternalOpenWithChoicesRequest| {
            open_withs
                .lock()
                .expect("the request log")
                .push(request.file_name.clone());
            let error = open_with_error.clone();
            Box::pin(async move { Err(error) })
        });

    let uploads = Arc::clone(&log.uploads);
    let upload_answer = answers.upload;
    extra.external_edit_upload = Arc::new(move |request: SftpExternalEditUploadRequest| {
        uploads.lock().expect("the request log").push(request);
        Box::pin(async move {
            match upload_answer {
                UploadAnswer::Uploaded => Ok(UploadOutcome::Uploaded {
                    edit: external_edit("edit-1", "/home/user/app.log", EditStatus::Synced),
                }),
                UploadAnswer::RemoteChanged => Ok(UploadOutcome::RemoteChanged),
                UploadAnswer::Failed => Err("The upload failed.".to_owned()),
            }
        })
    });

    let lists = Arc::clone(&log.lists);
    extra.external_edit_list = Arc::new(move |request: SftpExternalEditListRequest| {
        lists
            .lock()
            .expect("the request log")
            .push(request.tab_id.clone());
        Box::pin(async { Vec::new() })
    });

    let stops = Arc::clone(&log.stops);
    let stop_answer = answers.stop.clone();
    extra.external_edit_stop = Arc::new(move |request: SftpExternalEditStopRequest| {
        stops
            .lock()
            .expect("the request log")
            .push(request.id.clone());
        let answer = stop_answer.clone();
        Box::pin(async move { answer })
    });

    let reveals = Arc::clone(&log.reveals);
    extra.external_edit_reveal = Arc::new(move |request: SftpExternalEditRevealRequest| {
        reveals
            .lock()
            .expect("the request log")
            .push(request.id.clone());
        Box::pin(async { Ok(()) })
    });

    let edit_loads = Arc::clone(&log.edit_loads);
    let edit_load_error = answers.edit_load.clone();
    let edit_gate = Arc::clone(gate);
    extra.open_file_for_edit = Arc::new(move |request: SftpOpenFileForEditRequest| {
        edit_loads.lock().expect("the request log").push(request);
        let error = edit_load_error.clone();
        let pending = Arc::clone(&edit_gate);
        Box::pin(async move {
            // Let the test observe loading before a fast worker can replace it with the error.
            pending.notified().await;
            Err(error)
        })
    });

    let saves = Arc::clone(&log.saves);
    let save_error = answers.save.clone();
    extra.save_edited_file = Arc::new(move |request: SftpSaveEditedFileRequest| {
        saves.lock().expect("the request log").push(request);
        let error = save_error.clone();
        Box::pin(async move { Err(error) })
    });

    extra
}

/// A loader that answers from memory, records each request's path and sudo
/// flag, and refuses the paths a test names for either identity.
fn mock_loader(
    requests: Arc<Mutex<Vec<ListingRequest>>>,
    denied_as_user: Vec<String>,
    denied_as_root: Vec<String>,
) -> SftpDirectoryLoader {
    Arc::new(move |request: SftpListRequest| {
        let as_root = request.connection.sftp_sudo;
        requests
            .lock()
            .expect("the request log")
            .push((request.path.clone(), as_root));
        let denied_as_user = denied_as_user.clone();
        let denied_as_root = denied_as_root.clone();
        Box::pin(async move {
            let path = request.path.unwrap_or_else(|| START.to_owned());
            let denied = if as_root {
                denied_as_root
            } else {
                denied_as_user
            };
            if denied.contains(&path) {
                let message = if as_root {
                    "sudo: a password is required"
                } else {
                    "Permission denied"
                };
                return Err(message.to_owned());
            }
            Ok(listing(
                &path,
                Some(&parent_remote_path(&path)),
                vec![
                    entry(&path, "app.log", false),
                    entry(&path, "logs", true),
                    entry(&path, ".env", false),
                ],
            ))
        })
    })
}

/// A loaded drawer on an in-memory server, with the mock's log.
struct Fixture {
    controller: SftpDrawerController,
    notifications: Receiver<()>,
    requests: Arc<Mutex<Vec<ListingRequest>>>,
    log: ExtraLog,
    gate: Arc<Notify>,
}

impl Fixture {
    fn new(runtime: &tokio::runtime::Runtime, answers: ExtraAnswers) -> Self {
        Self::with_denied(runtime, answers, Vec::new(), Vec::new())
    }

    fn with_denied(
        runtime: &tokio::runtime::Runtime,
        answers: ExtraAnswers,
        denied_as_user: Vec<&str>,
        denied_as_root: Vec<&str>,
    ) -> Self {
        let log = ExtraLog::default();
        let gate = Arc::new(Notify::new());
        let extra = mock_extra(&log, &answers, &gate);
        let requests = Arc::new(Mutex::new(Vec::new()));
        let loader = mock_loader(
            Arc::clone(&requests),
            denied_as_user.into_iter().map(str::to_owned).collect(),
            denied_as_root.into_iter().map(str::to_owned).collect(),
        );
        let (wake, notifications) = wake_channel();
        let controller = SftpDrawerController::with_loader_and_operations(
            loader,
            SftpOperations {
                extra,
                ..SftpOperations::unavailable()
            },
            runtime.handle().clone(),
            wake,
        );
        open_drawer(&controller, TAB_ID, &notifications);
        Self {
            controller,
            notifications,
            requests,
            log,
            gate,
        }
    }

    fn wait(&self, done: impl Fn(&SftpDrawerState) -> bool) {
        wait_until(&self.controller, TAB_ID, &self.notifications, done);
    }

    fn state<R>(&self, read: impl FnOnce(&SftpDrawerState) -> R) -> R {
        self.controller
            .with_state(TAB_ID, read)
            .expect("the drawer is open")
    }

    fn dialog(&self) -> SftpDialogState {
        self.state(|state| state.dialog.clone())
    }

    fn visible_names(&self) -> Vec<String> {
        self.state(|state| {
            state
                .visible_entries
                .iter()
                .map(|row| row.name.clone())
                .collect()
        })
    }

    fn listing_requests(&self) -> Vec<ListingRequest> {
        self.requests.lock().expect("the request log").clone()
    }
}

#[test]
fn a_switch_to_root_lists_the_folder_as_root() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, ExtraAnswers::default());
    let controller = &fixture.controller;

    assert!(!fixture.state(|state| state.sudo_mode));
    assert!(controller.toggle_sudo_mode(TAB_ID, ssh_connection()));
    fixture.wait(|state| !state.loading);

    assert!(fixture.state(|state| state.sudo_mode));
    assert!(fixture.state(|state| state.error.is_none()));
    assert_eq!(
        fixture.listing_requests().last(),
        Some(&(Some(START.to_owned()), true)),
        "the folder on screen is listed again as root"
    );
}

#[test]
fn a_refused_switch_to_root_goes_back_to_the_user_with_the_error_in_view() {
    let runtime = runtime();
    let fixture = Fixture::with_denied(&runtime, ExtraAnswers::default(), Vec::new(), vec![START]);
    let controller = &fixture.controller;

    assert!(controller.toggle_sudo_mode(TAB_ID, ssh_connection()));
    fixture.wait(|state| !state.loading && state.error.is_some());

    assert!(
        !fixture.state(|state| state.sudo_mode),
        "a host that refuses sudo does not leave the drawer as root"
    );
    assert_eq!(
        fixture.state(|state| state.error.clone()).as_deref(),
        Some("sudo: a password is required")
    );
    assert!(
        fixture.state(|state| state.history.index >= 0),
        "the listing the user had stays"
    );
    assert_eq!(fixture.state(|state| state.current_path.clone()), START);
}

#[test]
fn opening_as_root_opens_the_folder_that_failed() {
    let runtime = runtime();
    let fixture = Fixture::with_denied(
        &runtime,
        ExtraAnswers::default(),
        vec!["/etc/root-only"],
        Vec::new(),
    );
    let controller = &fixture.controller;

    controller.navigate(TAB_ID, ssh_connection(), Some("/etc/root-only".to_owned()));
    fixture.wait(|state| !state.loading && state.error.is_some());
    assert_eq!(
        fixture.state(|state| state.failed_path.clone()).as_deref(),
        Some("/etc/root-only")
    );
    assert_eq!(
        fixture.state(|state| state.current_path.clone()),
        START,
        "a folder that cannot be opened leaves the drawer where it was"
    );

    assert!(controller.open_as_root(TAB_ID, ssh_connection()));
    fixture.wait(|state| !state.loading && state.current_path == "/etc/root-only");

    assert!(fixture.state(|state| state.sudo_mode));
    assert_eq!(
        fixture.listing_requests().last(),
        Some(&(Some("/etc/root-only".to_owned()), true))
    );
}

#[test]
fn opening_as_root_gives_up_when_root_is_refused_too() {
    let runtime = runtime();
    let fixture = Fixture::with_denied(
        &runtime,
        ExtraAnswers::default(),
        vec!["/etc/root-only"],
        vec!["/etc/root-only"],
    );
    let controller = &fixture.controller;

    controller.navigate(TAB_ID, ssh_connection(), Some("/etc/root-only".to_owned()));
    fixture.wait(|state| !state.loading && state.error.is_some());

    assert!(controller.open_as_root(TAB_ID, ssh_connection()));
    fixture.wait(|state| !state.loading && !state.sudo_mode);

    assert_eq!(fixture.state(|state| state.current_path.clone()), START);
    assert!(fixture.state(|state| state.error.is_some()));
}

#[test]
fn every_request_of_a_root_drawer_carries_sudo() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, ExtraAnswers::default());
    let controller = &fixture.controller;

    assert!(controller.toggle_sudo_mode(TAB_ID, ssh_connection()));
    fixture.wait(|state| !state.loading && state.sudo_mode);

    let mut direct = SftpDrawerState::default();
    assert!(!direct.effective_connection(&ssh_connection()).sftp_sudo);
    direct.sudo_mode = true;
    assert!(direct.effective_connection(&ssh_connection()).sftp_sudo);

    controller.handle_sftp_event(&SftpEvent::ExternalEditChanged(external_edit(
        "edit-1",
        "/home/user/app.log",
        EditStatus::Modified,
    )));
    assert!(controller.upload_external_edit(TAB_ID, ssh_connection(), "edit-1".to_owned(), true));
    fixture.wait(|_| {
        !fixture
            .log
            .uploads
            .lock()
            .expect("the request log")
            .is_empty()
    });
    assert!(
        fixture.log.uploads.lock().expect("the request log")[0]
            .connection
            .sftp_sudo,
        "an upload of a root drawer works as root too"
    );
}

#[test]
fn a_query_filters_the_folder_on_screen_at_once() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, ExtraAnswers::default());
    let controller = &fixture.controller;

    controller.toggle_search_open(TAB_ID);
    assert!(fixture.state(|state| state.search.open));

    controller.set_search_query(TAB_ID, "app".to_owned());
    assert_eq!(fixture.visible_names(), ["app.log"]);

    controller.set_search_query(TAB_ID, String::new());
    assert_eq!(fixture.visible_names().len(), 3);

    controller.toggle_search_regex(TAB_ID);
    assert!(fixture.state(|state| state.search.options.regex));
    controller.set_search_query(TAB_ID, "(".to_owned());
    assert!(
        fixture.state(|state| state.search.error.is_some()),
        "a query that does not compile says why"
    );
    assert_eq!(
        fixture.visible_names().len(),
        0,
        "a query that does not compile matches nothing"
    );
}

#[test]
fn a_search_of_subfolders_streams_its_matches_and_stops() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, ExtraAnswers::default());
    let controller = &fixture.controller;

    controller.toggle_search_open(TAB_ID);
    controller.set_search_query(TAB_ID, "log".to_owned());
    controller.toggle_search_recursive(TAB_ID);
    assert!(fixture.state(|state| state.search.options.recursive));

    assert!(controller.start_recursive_search(TAB_ID, ssh_connection()));
    fixture.wait(|state| {
        state
            .search
            .recursive
            .as_ref()
            .is_some_and(|search| search.entries.len() == 2)
    });
    assert_eq!(
        fixture.visible_names(),
        ["app.log", "boot.log"],
        "the matches stand in for the listing, sorted"
    );
    assert_eq!(
        *fixture.log.searches.lock().expect("the request log"),
        ["sftp-search-1".to_owned()]
    );

    assert!(controller.stop_recursive_search(TAB_ID));
    fixture.wait(|_| {
        !fixture
            .log
            .cancels
            .lock()
            .expect("the request log")
            .is_empty()
    });
    assert_eq!(
        *fixture.log.cancels.lock().expect("the request log"),
        ["sftp-search-1".to_owned()],
        "the running search is cancelled under its own id"
    );

    fixture.gate.notify_one();
    fixture.wait(|state| {
        state
            .search
            .recursive
            .as_ref()
            .is_some_and(|search| search.status == RecursiveSearchStatus::Failed)
    });
    assert_eq!(
        fixture
            .state(|state| state
                .search
                .recursive
                .as_ref()
                .and_then(|search| search.error.clone()))
            .as_deref(),
        Some(SEARCH_ENDED)
    );
}

#[test]
fn an_empty_query_starts_no_search_of_subfolders() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, ExtraAnswers::default());
    let controller = &fixture.controller;

    controller.toggle_search_open(TAB_ID);
    assert!(!controller.start_recursive_search(TAB_ID, ssh_connection()));
    assert!(fixture.state(|state| state.search.recursive.is_none()));
    assert!(
        fixture
            .log
            .searches
            .lock()
            .expect("the request log")
            .is_empty()
    );
}

#[test]
fn revealing_a_match_opens_its_folder_and_highlights_it() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, ExtraAnswers::default());
    let controller = &fixture.controller;

    controller.toggle_search_open(TAB_ID);
    controller.set_search_query(TAB_ID, "app".to_owned());
    assert_eq!(fixture.visible_names(), ["app.log"]);

    assert!(controller.reveal_entry(TAB_ID, ssh_connection(), "/home/user/app.log"));
    fixture.wait(|state| !state.loading && state.selected_path() == Some("/home/user/app.log"));

    assert!(!fixture.state(|state| state.search.open));
    assert!(fixture.state(|state| state.search.query.is_empty()));
    assert_eq!(fixture.state(|state| state.current_path.clone()), START);
}

#[test]
fn the_compress_prompt_names_the_archive_after_its_folder() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, ExtraAnswers::default());
    let controller = &fixture.controller;

    let entries = vec![entry(START, "app.log", false), entry(START, "logs", true)];
    assert!(controller.open_compress_dialog(TAB_ID, entries));

    let dialog = fixture.dialog();
    assert_eq!(dialog.archive_name(), "user.tar.gz");
    assert_eq!(dialog.archive_format(), Some(ArchiveFormat::TarGz));

    controller.update_dialog(TAB_ID, |dialog| {
        dialog.set_archive_name("logs.tar.gz");
        dialog.set_archive_format(ArchiveFormat::Zip);
    });
    assert_eq!(
        fixture.dialog().archive_name(),
        "logs.zip",
        "the suffix follows the chosen format"
    );
    assert_eq!(fixture.dialog().archive_format(), Some(ArchiveFormat::Zip));
}

#[test]
fn entries_in_several_folders_raise_the_notice_instead_of_a_prompt() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, ExtraAnswers::default());
    let controller = &fixture.controller;

    let entries = vec![
        entry(START, "app.log", false),
        entry("/tmp", "elsewhere.log", false),
    ];
    assert!(!controller.open_compress_dialog(TAB_ID, entries));

    assert!(fixture.dialog().is_none());
    assert_eq!(
        fixture.state(|state| state
            .status_notice
            .as_ref()
            .map(|notice| (notice.message.clone(), notice.is_error))),
        Some((ARCHIVE_DIFFERENT_FOLDERS.to_owned(), true))
    );
}

#[test]
fn the_extract_prompt_unpacks_beside_the_archive() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, ExtraAnswers::default());
    let controller = &fixture.controller;

    assert!(!controller.open_extract_dialog(TAB_ID, entry(START, "app.log", false)));
    assert!(fixture.dialog().is_none());

    assert!(controller.open_extract_dialog(TAB_ID, entry(START, "logs.zip", false)));
    let dialog = fixture.dialog();
    assert_eq!(dialog.extract_destination(), "/home/user/logs");
    assert!(!dialog.extract_overwrite());

    controller.update_dialog(TAB_ID, |dialog| {
        dialog.set_extract_destination("/tmp/out");
        dialog.set_extract_overwrite(true);
    });
    assert_eq!(fixture.dialog().extract_destination(), "/tmp/out");
    assert!(fixture.dialog().extract_overwrite());
}

#[test]
fn a_failed_compress_stays_in_the_prompt_with_the_servers_message() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, ExtraAnswers::default());
    let controller = &fixture.controller;

    assert!(controller.open_compress_dialog(TAB_ID, vec![entry(START, "app.log", false)]));
    assert!(controller.submit_compress(TAB_ID, ssh_connection()));
    fixture.wait(|state| !state.dialog.is_busy() && state.dialog.error().is_some());

    assert!(matches!(
        fixture.dialog(),
        SftpDialogState::ArchiveCompress { .. }
    ));
    assert_eq!(fixture.dialog().error(), Some(SFTP_OPERATIONS_UNAVAILABLE));
    assert_eq!(
        fixture
            .log
            .compresses
            .lock()
            .expect("the request log")
            .len(),
        1
    );
    assert_eq!(
        fixture.log.compresses.lock().expect("the request log")[0].tab_id,
        TAB_ID
    );
}

#[test]
fn a_finished_compress_closes_the_prompt_and_lists_the_folder_again() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, ExtraAnswers::default());
    let controller = &fixture.controller;

    assert!(controller.open_compress_dialog(TAB_ID, vec![entry(START, "app.log", false)]));
    controller.update_dialog(TAB_ID, |dialog| dialog.set_busy(true));
    let shared = Arc::clone(&controller.shared);
    let refresh = apply_archive_outcome(
        &shared,
        TAB_ID,
        Ok(false),
        "Created logs.tar.gz.".to_owned(),
    );

    assert!(
        refresh.is_some(),
        "the folder that holds the new archive is listed again"
    );
    assert!(fixture.dialog().is_none());
    assert_eq!(
        fixture
            .state(|state| state
                .status_notice
                .as_ref()
                .map(|notice| notice.message.clone()))
            .as_deref(),
        Some("Created logs.tar.gz.")
    );

    assert!(controller.open_extract_dialog(TAB_ID, entry(START, "logs.zip", false)));
    let refresh =
        apply_archive_outcome(&shared, TAB_ID, Ok(true), "Extracted logs.zip.".to_owned());
    assert!(refresh.is_none(), "a cancelled operation changes nothing");
    assert!(fixture.dialog().is_none());
}

#[test]
fn a_failed_extract_stays_in_the_prompt_with_the_servers_message() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, ExtraAnswers::default());
    let controller = &fixture.controller;

    assert!(controller.open_extract_dialog(TAB_ID, entry(START, "logs.zip", false)));
    assert!(controller.submit_extract(TAB_ID, ssh_connection()));
    fixture.wait(|state| !state.dialog.is_busy() && state.dialog.error().is_some());

    assert!(matches!(
        fixture.dialog(),
        SftpDialogState::ArchiveExtract { .. }
    ));
    assert_eq!(
        fixture.log.extracts.lock().expect("the request log").len(),
        1
    );
}

#[test]
fn a_very_large_file_asks_before_it_is_downloaded() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, ExtraAnswers::default());
    let controller = &fixture.controller;

    let big = sized_file(START, "big.iso", LARGE_EXTERNAL_FILE_BYTES + 1);
    assert!(controller.open_external(
        TAB_ID,
        ssh_connection(),
        big.clone(),
        OpenIn::Default,
        false
    ));
    assert!(matches!(
        fixture.dialog().external_confirm_kind(),
        Some(ExternalEditConfirmKind::LargeFile { .. })
    ));
    assert!(
        fixture
            .log
            .opens
            .lock()
            .expect("the request log")
            .is_empty()
    );

    assert!(controller.open_external(TAB_ID, ssh_connection(), big, OpenIn::Default, true));
    fixture.wait(|state| state.external.edits.len() == 1);
    assert_eq!(
        fixture.log.opens.lock().expect("the request log")[0].path,
        "/home/user/big.iso"
    );
    assert_eq!(
        fixture
            .state(|state| state
                .external
                .find("edit-1")
                .map(|edit| edit.local_path.clone()))
            .as_deref(),
        Some("/tmp/edit-1/app.log")
    );
}

#[test]
fn an_upload_over_a_changed_remote_file_asks_first() {
    let runtime = runtime();
    let answers = ExtraAnswers {
        upload: UploadAnswer::RemoteChanged,
        ..ExtraAnswers::default()
    };
    let fixture = Fixture::new(&runtime, answers);
    let controller = &fixture.controller;

    controller.handle_sftp_event(&SftpEvent::ExternalEditChanged(external_edit(
        "edit-1",
        "/home/user/app.log",
        EditStatus::Modified,
    )));
    assert!(controller.upload_external_edit(TAB_ID, ssh_connection(), "edit-1".to_owned(), false));
    fixture.wait(|state| {
        matches!(
            state.dialog.external_confirm_kind(),
            Some(ExternalEditConfirmKind::RemoteChanged { .. })
        )
    });

    assert!(!fixture.state(|state| state.status_notice.is_some()));
    assert_eq!(
        fixture.state(|state| state.external.find("edit-1").map(|edit| edit.status)),
        Some(EditStatus::Modified),
        "a refused upload leaves the copy as it was"
    );
}

#[test]
fn a_finished_upload_reports_the_file_and_lists_its_folder() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, ExtraAnswers::default());
    let controller = &fixture.controller;

    controller.handle_sftp_event(&SftpEvent::ExternalEditChanged(external_edit(
        "edit-1",
        "/home/user/app.log",
        EditStatus::Modified,
    )));
    assert!(controller.upload_external_edit(TAB_ID, ssh_connection(), "edit-1".to_owned(), true));
    fixture.wait(|state| {
        state
            .status_notice
            .as_ref()
            .is_some_and(|notice| !notice.is_error)
    });

    assert_eq!(
        fixture
            .state(|state| state
                .status_notice
                .as_ref()
                .map(|notice| notice.message.clone()))
            .as_deref(),
        Some("Saved app.log to the server.")
    );
    assert_eq!(
        fixture.state(|state| state.external.find("edit-1").map(|edit| edit.status)),
        Some(EditStatus::Synced)
    );
}

#[test]
fn a_failed_upload_keeps_the_copy_and_says_why() {
    let runtime = runtime();
    let answers = ExtraAnswers {
        upload: UploadAnswer::Failed,
        ..ExtraAnswers::default()
    };
    let fixture = Fixture::new(&runtime, answers);
    let controller = &fixture.controller;

    controller.handle_sftp_event(&SftpEvent::ExternalEditChanged(external_edit(
        "edit-1",
        "/home/user/app.log",
        EditStatus::Modified,
    )));
    assert!(controller.upload_external_edit(TAB_ID, ssh_connection(), "edit-1".to_owned(), true));
    fixture.wait(|state| state.error.is_some());

    assert_eq!(
        fixture.state(|state| state.error.clone()).as_deref(),
        Some("The upload failed.")
    );
    assert_eq!(
        fixture.state(|state| state.external.find("edit-1").map(|edit| edit.status)),
        Some(EditStatus::Failed),
        "the changes are still only in the local copy"
    );
    assert_eq!(
        fixture.state(|state| state.status_notice.as_ref().map(|notice| notice.is_error)),
        Some(true)
    );
}

#[test]
fn stopping_a_changed_copy_asks_before_it_is_dropped() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, ExtraAnswers::default());
    let controller = &fixture.controller;

    controller.handle_sftp_event(&SftpEvent::ExternalEditChanged(external_edit(
        "edit-1",
        "/home/user/app.log",
        EditStatus::Modified,
    )));
    controller.handle_sftp_event(&SftpEvent::ExternalEditChanged(external_edit(
        "edit-2",
        "/home/user/other.log",
        EditStatus::Synced,
    )));

    assert!(controller.request_stop_external_edit(TAB_ID, "edit-1"));
    assert!(matches!(
        fixture.dialog().external_confirm_kind(),
        Some(ExternalEditConfirmKind::StopUnsaved { .. })
    ));
    assert!(
        fixture
            .log
            .stops
            .lock()
            .expect("the request log")
            .is_empty()
    );

    assert!(controller.request_stop_external_edit(TAB_ID, "edit-2"));
    fixture.wait(|state| state.external.find("edit-2").is_none());
    assert_eq!(
        *fixture.log.stops.lock().expect("the request log"),
        ["edit-2".to_owned()],
        "a copy the server already has stops without asking"
    );
    assert!(fixture.state(|state| state.external.find("edit-1").is_some()));
}

#[test]
fn an_external_edit_event_lands_in_the_drawer_that_owns_it() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, ExtraAnswers::default());
    let controller = &fixture.controller;

    let effect = controller.handle_sftp_event(&SftpEvent::ExternalEditChanged(external_edit(
        "edit-1",
        "/home/user/app.log",
        EditStatus::Uploading,
    )));
    assert!(effect.handled);
    assert!(!effect.needs_refresh);
    assert_eq!(
        fixture.state(|state| state.external.find("edit-1").map(|edit| edit.status)),
        Some(EditStatus::Uploading)
    );

    let elsewhere = external_edit("edit-9", "/home/user/app.log", EditStatus::Uploading);
    let elsewhere = ExternalEdit {
        tab_id: "another-tab".to_owned(),
        ..elsewhere
    };
    let effect = controller.handle_sftp_event(&SftpEvent::ExternalEditChanged(elsewhere));
    assert!(!effect.handled, "another tab's copy is not this drawer's");
}

#[test]
fn the_files_menu_opens_and_closes_without_dropping_the_copies() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, ExtraAnswers::default());
    let controller = &fixture.controller;

    controller.handle_sftp_event(&SftpEvent::ExternalEditChanged(external_edit(
        "edit-1",
        "/home/user/app.log",
        EditStatus::Synced,
    )));
    controller.toggle_external_edits_menu(TAB_ID);
    assert!(fixture.state(|state| state.external.menu_open));
    assert!(controller.reveal_external_edit(TAB_ID, "edit-1"));
    fixture.wait(|_| {
        !fixture
            .log
            .reveals
            .lock()
            .expect("the request log")
            .is_empty()
    });

    controller.close_external_edits_menu(TAB_ID);
    assert!(!fixture.state(|state| state.external.menu_open));
    assert!(fixture.state(|state| state.external.find("edit-1").is_some()));
    assert!(controller.refresh_external_edits(TAB_ID));
    fixture.wait(|_| {
        !fixture
            .log
            .lists
            .lock()
            .expect("the request log")
            .is_empty()
    });
}

#[test]
fn opening_a_files_programs_shows_why_the_list_is_empty() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, ExtraAnswers::default());
    let controller = &fixture.controller;

    assert!(controller.open_with_dialog(TAB_ID, entry(START, "app.log", false)));
    fixture.wait(|state| {
        state
            .dialog
            .open_with_state()
            .is_some_and(|dialog| !dialog.loading && dialog.error.is_some())
    });

    assert_eq!(
        fixture
            .state(|state| state
                .dialog
                .open_with_state()
                .and_then(|dialog| dialog.error.clone()))
            .as_deref(),
        Some("The system listed no programs.")
    );
    assert_eq!(
        *fixture.log.open_withs.lock().expect("the request log"),
        ["app.log".to_owned()]
    );
}

#[test]
fn a_failed_open_shows_in_the_editor_and_records_the_path() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, ExtraAnswers::default());
    let controller = &fixture.controller;

    assert!(controller.open_remote_file_edit(
        TAB_ID,
        ssh_connection(),
        entry(START, "app.log", false)
    ));
    assert!(fixture.state(|state| state.dialog.remote_edit().is_some_and(|edit| edit.loading)));
    fixture.gate.notify_one();
    fixture.wait(|state| {
        state
            .dialog
            .remote_edit()
            .is_some_and(|edit| !edit.loading && edit.error.is_some())
    });

    assert_eq!(
        fixture
            .state(|state| state
                .dialog
                .remote_edit()
                .and_then(|edit| edit.error.clone()))
            .as_deref(),
        Some("The remote file could not be read")
    );
    assert_eq!(
        fixture.log.edit_loads.lock().expect("the request log")[0].path,
        "/home/user/app.log"
    );
}

#[test]
fn a_loaded_file_turns_dirty_and_a_save_lists_the_folder_again() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, ExtraAnswers::default());
    let controller = &fixture.controller;
    let shared = Arc::clone(&controller.shared);
    let path = "/home/user/app.log";

    controller.open_dialog(
        TAB_ID,
        SftpDialogState::remote_file_edit(RemoteFileEditState::loading(
            path.to_owned(),
            "app.log".to_owned(),
            false,
        )),
    );
    assert!(apply_loaded_file(
        &shared,
        TAB_ID,
        path,
        Ok(loaded("first line\n"))
    ));
    assert!(fixture.state(|state| {
        state
            .dialog
            .remote_edit()
            .is_some_and(|edit| !edit.loading && !edit.is_dirty())
    }));

    controller.update_dialog(TAB_ID, |dialog| {
        dialog.set_remote_edit_content("first line\nsecond line\n".to_owned());
    });
    assert!(fixture.state(|state| {
        state
            .dialog
            .remote_edit()
            .is_some_and(|edit| edit.is_dirty())
    }));

    assert!(controller.save_remote_file_edit(TAB_ID, ssh_connection()));
    fixture.wait(|state| {
        state
            .dialog
            .remote_edit()
            .is_some_and(|edit| !edit.saving && edit.error.is_some())
    });
    assert!(fixture.state(|state| {
        state
            .dialog
            .remote_edit()
            .is_some_and(|edit| edit.is_dirty())
    }));
    assert_eq!(
        fixture.log.saves.lock().expect("the request log")[0].content,
        "first line\nsecond line\n"
    );

    let refresh = apply_save_outcome(
        &shared,
        TAB_ID,
        path,
        Ok(SavedFileVersion {
            modified_at: Some(1_700_000_001_000),
            size: 24,
        }),
        "app.log",
    );
    assert!(
        refresh,
        "the file is in the folder on screen, so it is listed again"
    );
    assert!(fixture.state(|state| {
        state
            .dialog
            .remote_edit()
            .is_some_and(|edit| !edit.is_dirty())
    }));
    assert_eq!(
        fixture
            .state(|state| state
                .status_notice
                .as_ref()
                .map(|notice| notice.message.clone()))
            .as_deref(),
        Some("Saved app.log.")
    );
}

#[test]
fn closing_a_dirty_editor_asks_first_and_the_question_can_be_dropped() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, ExtraAnswers::default());
    let controller = &fixture.controller;
    let shared = Arc::clone(&controller.shared);
    let path = "/home/user/app.log";

    controller.open_dialog(
        TAB_ID,
        SftpDialogState::remote_file_edit(RemoteFileEditState::loading(
            path.to_owned(),
            "app.log".to_owned(),
            true,
        )),
    );
    assert!(apply_loaded_file(
        &shared,
        TAB_ID,
        path,
        Ok(loaded("first line\n"))
    ));
    controller.update_dialog(TAB_ID, |dialog| {
        dialog.set_remote_edit_content("changed\n".to_owned());
    });

    assert!(!controller.request_close_remote_file_edit(TAB_ID));
    assert!(fixture.state(|state| {
        state
            .dialog
            .remote_edit()
            .is_some_and(|edit| edit.confirm_close)
    }));

    assert!(controller.cancel_close_remote_file_edit(TAB_ID));
    assert!(fixture.state(|state| {
        state
            .dialog
            .remote_edit()
            .is_some_and(|edit| !edit.confirm_close && edit.is_dirty())
    }));

    assert!(controller.force_close_remote_file_edit(TAB_ID));
    assert!(fixture.dialog().is_none());
}

#[test]
fn a_clean_editor_closes_at_once() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, ExtraAnswers::default());
    let controller = &fixture.controller;
    let path = "/home/user/app.log";

    controller.open_dialog(
        TAB_ID,
        SftpDialogState::remote_file_edit(RemoteFileEditState::loading(
            path.to_owned(),
            "app.log".to_owned(),
            false,
        )),
    );
    assert!(apply_loaded_file(
        &Arc::clone(&controller.shared),
        TAB_ID,
        path,
        Ok(loaded("first line\n"))
    ));
    assert!(controller.request_close_remote_file_edit(TAB_ID));
    assert!(fixture.dialog().is_none());
}

#[test]
fn following_the_terminal_moves_the_drawer_to_each_reported_folder() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, ExtraAnswers::default());
    let controller = &fixture.controller;

    controller.toggle_follow_terminal(TAB_ID, ssh_connection(), Some("/home/logs".to_owned()));
    fixture.wait(|state| !state.loading && state.current_path == "/home/logs");
    assert!(fixture.state(|state| state.follows_terminal));

    let listed = fixture.listing_requests().len();
    assert!(
        !controller.sync_terminal_cwd(TAB_ID, ssh_connection(), Some("/home/logs")),
        "the folder the shell still reports is not listed again"
    );
    assert_eq!(fixture.listing_requests().len(), listed);

    assert!(controller.sync_terminal_cwd(TAB_ID, ssh_connection(), Some("/home")));
    fixture.wait(|state| !state.loading && state.current_path == "/home");
    assert!(!controller.sync_terminal_cwd(TAB_ID, ssh_connection(), None));

    controller.toggle_follow_terminal(TAB_ID, ssh_connection(), None);
    assert!(!fixture.state(|state| state.follows_terminal));
    assert!(!controller.sync_terminal_cwd(TAB_ID, ssh_connection(), Some("/etc")));
}

#[test]
fn dragging_a_divider_moves_weight_between_two_columns() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, ExtraAnswers::default());
    let controller = &fixture.controller;

    let before = fixture.state(|state| state.column_widths.weights());
    assert_eq!(before, SFTP_COLUMN_DEFAULT_WEIGHTS);

    controller.resize_column_pair(TAB_ID, 0, -40.0);
    let after = fixture.state(|state| state.column_widths.weights());
    assert!(after[0] < before[0], "the left column follows the drag");
    assert!(after[1] > before[1], "the right column takes the rest");
    assert!((after[0] + after[1] - (before[0] + before[1])).abs() < 0.001);
    assert_eq!(&after[2..], &before[2..]);

    controller.resize_column_pair(TAB_ID, SFTP_COLUMN_COUNT - 1, 40.0);
    assert_eq!(
        fixture.state(|state| state.column_widths.weights()),
        after,
        "a divider without a right neighbour changes nothing"
    );
}

#[test]
fn a_resized_layout_reaches_a_drawer_opened_later() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, ExtraAnswers::default());
    let controller = &fixture.controller;

    controller.resize_column_pair(TAB_ID, 0, -40.0);
    let resized = fixture.state(|state| state.column_widths);
    assert_ne!(resized.weights(), SFTP_COLUMN_DEFAULT_WEIGHTS);

    let later_tab = "gpui-extra-later";
    open_drawer(controller, later_tab, &fixture.notifications);
    let opened = controller
        .with_state(later_tab, |state| state.column_widths)
        .expect("the later drawer is open");
    assert_eq!(
        opened, resized,
        "a drawer opened after a drag starts with the layout just sized"
    );
}
