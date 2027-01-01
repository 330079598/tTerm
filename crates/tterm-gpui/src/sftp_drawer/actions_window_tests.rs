//! The drawer's row selection, header actions, context menu and dialogs over
//! a live workspace window.
//!
//! Every directory and every entry operation is answered from memory, so no
//! test opens a socket and no test writes to an application data directory.
//! The window is the production window, wrapped in `base::Root` as the
//! application mounts it, so the drawer, the title-bar toggle and the pane row
//! are the real ones.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    App, Entity, Focusable as _, InputEvent as _, Keystroke, Modifiers, MouseButton,
    MouseDownEvent, MouseUpEvent, TestAppContext, VisualTestContext,
};
use tterm_core::config::AppConfig;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::events::sftp::SftpEvent;
use tterm_core::events::sftp::delete::{DeleteBatchCompleteEvent, DeleteMethod};
use tterm_core::keymap::actions::KeymapActionId;
use tterm_core::keymap::config::{
    default_keymap_config, get_shortcut_label, resolve_effective_keymap,
};
use tterm_core::sftp::conflict::ConflictPolicy;
use tterm_core::sftp::entry::SftpDirectoryEntry;
use tterm_core::sftp::internal::api::conflict::{ConflictReport, TransferConflict};
use tterm_core::sftp::internal::api::delete::{DeleteBatchStartResult, DeletePreviewResult};
use tterm_core::sftp::internal::types::SftpDirectoryListing;
use tterm_core::sftp::view::format::{MAX_EDIT_FILE_BYTES, format_bytes};
use tterm_core::sftp::view::paths::{join_remote_path, parent_remote_path};
use tterm_core::workspace::tab::{Tab, TabType};
use tterm_ui::components::toast::{ToastEntry, ToastVariant};

use super::chrome::nudge::editor_flash_id;
use super::connections::connection_header::SFTP_BUTTON_ID;
use super::remote::remote_editor_tabs::FrontTab;
use super::session::session_workspace;
use super::*;
use crate::app::binding::TabBinding;
use crate::app::runtime::{GpuiRuntime, test_runtime};
use crate::sftp_drawer::controller::SftpDrawerController;
use crate::sftp_drawer::controller::edit::{RemoteFileEditorLoad, RemoteFileEditorSave};
use crate::sftp_drawer::dialog_state::{SftpConflictDirection, SftpDialogState};
use crate::sftp_drawer::dialogs::{
    COMMAND_DELETE_DIALOG_ID, COMMAND_DELETE_INPUT_ID, CONFLICT_DIALOG_ID, CREATE_FOLDER_DIALOG_ID,
    DELETE_DIALOG_ID, PERMISSIONS_DIALOG_ID, RENAME_DIALOG_ID,
};
use crate::sftp_drawer::edit_state::{LoadedRemoteFile, RemoteFileEditState, SavedFileVersion};
use crate::sftp_drawer::header::{
    CLEAR_SELECTION_ID, DELETE_SELECTED_ID, DELETING_ID, NEW_FOLDER_ID, SELECTION_BAR_ID,
    SELECTION_MODE_ID,
};
use crate::sftp_drawer::loader::{SftpDirectoryLoader, SftpListRequest};
use crate::sftp_drawer::operations::extra::{
    SftpExtraOperations, SftpOpenFileForEditRequest, SftpSaveEditedFileRequest,
};
use crate::sftp_drawer::operations::{
    SftpCancelTransfer, SftpCancelTransferRequest, SftpCheckDownloadConflicts,
    SftpCheckDownloadConflictsRequest, SftpCheckUploadConflicts, SftpCheckUploadConflictsRequest,
    SftpCreateDirectory, SftpCreateDirectoryRequest, SftpDeleteBatch, SftpDeleteBatchRequest,
    SftpDeletePreview, SftpDeletePreviewRequest, SftpDownloadFile, SftpDownloadFileRequest,
    SftpDownloadPaths, SftpDownloadPathsRequest, SftpOperations, SftpRename, SftpRenameRequest,
    SftpSetPermissions, SftpSetPermissionsRequest, SftpUploadBatchOutcome, SftpUploadPaths,
    SftpUploadPathsRequest,
};
use crate::sftp_drawer::panel::SftpDrawerView;
use crate::sftp_drawer::state::SftpDrawerState;
use crate::sftp_drawer::table::{LIST_ID, SUMMARY_ID};

const START_DIR: &str = "/home/user";
const WAIT: Duration = Duration::from_secs(20);
const BATCH_ID: &str = "batch-1";

fn test_shell() -> CommandSpec {
    #[cfg(windows)]
    let (program, args) = (
        "cmd.exe",
        vec![
            "/d".into(),
            "/q".into(),
            "/k".into(),
            "prompt".into(),
            "SFTPACT".into(),
        ],
    );
    #[cfg(not(windows))]
    let (program, args) = (
        "/usr/bin/env",
        vec![
            "PS1=SFTPACT".into(),
            "ENV=".into(),
            "/bin/sh".into(),
            "-i".into(),
        ],
    );
    CommandSpec::Program {
        program: program.into(),
        args,
    }
}

fn ssh_options() -> PtyConnectionOptions {
    PtyConnectionOptions {
        connection_type: Some("ssh".to_string()),
        host: Some("sftp.example.invalid".to_string()),
        username: Some("user".to_string()),
        ..PtyConnectionOptions::default()
    }
}

/// The platform's selection modifier: Cmd on macOS, Ctrl elsewhere.
fn select_modifier() -> Modifiers {
    Modifiers {
        platform: cfg!(target_os = "macos"),
        control: !cfg!(target_os = "macos"),
        ..Default::default()
    }
}

fn shift() -> Modifiers {
    Modifiers {
        shift: true,
        ..Default::default()
    }
}

fn select_all_chord() -> String {
    format!(
        "{}-a",
        if cfg!(target_os = "macos") {
            "cmd"
        } else {
            "ctrl"
        }
    )
}

/// The chord the shared keymap binds to a 1-based strip position, named the
/// way GPUI parses keystrokes.
fn nth_tab_chord(position: usize) -> String {
    let bindings = resolve_effective_keymap(&default_keymap_config(), cfg!(target_os = "macos"));
    let chord = bindings[&KeymapActionId::TabsSwitchToNth]
        .as_ref()
        .expect("the shared keymap binds the tab shortcut by default")[position - 1]
        .clone();
    chord
        .replace(
            "mod+",
            if cfg!(target_os = "macos") {
                "cmd-"
            } else {
                "ctrl-"
            },
        )
        .replace('+', "-")
}

fn make_workspace(
    config: AppConfig,
    runtime: &GpuiRuntime,
    events: UnboundedReceiver<AppEvent>,
    cx: &mut Context<Prototype>,
) -> Prototype {
    let keymap = Rc::new(KeymapRouter::new(&config.keymap, cfg!(target_os = "macos")));
    let locale = cx.new(|_| Locale::new(Language::En));
    LocaleGlobal::set(cx, locale.clone());
    let handle = runtime._runtime.handle();
    let queue = state::SaveQueue::start(handle, Arc::new(|_| Ok(())));
    let geometry = cx.new(|_| WindowGeometry::new(None, Default::default(), queue));
    let config = cx.new(|_| ConfigState::new(config, handle));
    Prototype::new(
        cx,
        PrototypeStartup {
            command: test_shell(),
            workspace: session_workspace::test_startup(handle),
            sessions: Rc::new(SessionManager::new(
                runtime.services.clone(),
                Default::default(),
            )),
            events,
            keyboard: encoder_config(cfg!(target_os = "macos"), false),
            keymap,
            locale,
            config,
            theme: theme::default_theme(),
        },
        geometry,
    )
}

/// A directory tree answered from memory, with the requests it received.
struct MockSftp {
    inner: Arc<Mutex<MockState>>,
}

struct MockState {
    start: String,
    listings: HashMap<String, Vec<SftpDirectoryEntry>>,
    requests: Vec<Option<String>>,
}

impl MockSftp {
    fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(MockState {
                start: START_DIR.to_string(),
                listings: HashMap::new(),
                requests: Vec::new(),
            })),
        }
    }

    fn with_dir(&self, path: &str, entries: Vec<SftpDirectoryEntry>) -> &Self {
        self.state().listings.insert(path.to_string(), entries);
        self
    }

    fn fetch_count(&self) -> usize {
        self.state().requests.len()
    }

    fn loader(&self) -> SftpDirectoryLoader {
        let mock = Arc::clone(&self.inner);
        Arc::new(move |request: SftpListRequest| {
            let mock = Arc::clone(&mock);
            Box::pin(async move { answer(&mock, request.path) })
        })
    }

    fn state(&self) -> std::sync::MutexGuard<'_, MockState> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn answer(
    mock: &Mutex<MockState>,
    requested: Option<String>,
) -> Result<SftpDirectoryListing, String> {
    let mut state = mock.lock().unwrap_or_else(PoisonError::into_inner);
    state.requests.push(requested.clone());
    let path = requested.unwrap_or_else(|| state.start.clone());
    match state.listings.get(&path) {
        Some(entries) => Ok(SftpDirectoryListing {
            current_path: path.clone(),
            parent_path: (path != "/").then(|| parent_remote_path(&path)),
            entries: entries.clone(),
        }),
        None => Err(format!("No such directory: {path}")),
    }
}

fn folder(base: &str, name: &str) -> SftpDirectoryEntry {
    entry(base, name, true)
}

fn file(base: &str, name: &str, size: u64) -> SftpDirectoryEntry {
    let mut entry = entry(base, name, false);
    entry.size = Some(size);
    entry
}

fn entry(base: &str, name: &str, is_dir: bool) -> SftpDirectoryEntry {
    SftpDirectoryEntry {
        name: name.to_string(),
        path: join_remote_path(base, name),
        is_dir,
        is_symlink: false,
        size: is_dir.then_some(0),
        modified_at: Some(1_700_000_000_000),
        permissions: Some(if is_dir { "drwxr-xr-x" } else { "-rw-r--r--" }.to_string()),
        mode: Some(if is_dir { 0o755 } else { 0o644 }),
        owner: Some("user".to_string()),
        group: Some("staff".to_string()),
    }
}

/// The requests the mock operations received.
#[derive(Default)]
struct OperationLog {
    creates: Mutex<Vec<SftpCreateDirectoryRequest>>,
    renames: Mutex<Vec<SftpRenameRequest>>,
    previews: Mutex<Vec<SftpDeletePreviewRequest>>,
    deletes: Mutex<Vec<SftpDeleteBatchRequest>>,
    permission_sets: Mutex<Vec<SftpSetPermissionsRequest>>,
    upload_checks: Mutex<Vec<SftpCheckUploadConflictsRequest>>,
    uploads: Mutex<Vec<SftpUploadPathsRequest>>,
    download_checks: Mutex<Vec<SftpCheckDownloadConflictsRequest>>,
    download_batches: Mutex<Vec<SftpDownloadPathsRequest>>,
    download_files: Mutex<Vec<SftpDownloadFileRequest>>,
    cancellations: Mutex<Vec<SftpCancelTransferRequest>>,
    /// The collisions an upload pre-flight reports.
    upload_report: Mutex<ConflictReport>,
    /// The collisions a download pre-flight reports.
    download_report: Mutex<ConflictReport>,
    /// The error every download batch answers with, while one is set.
    download_failure: Mutex<Option<String>>,
}

impl OperationLog {
    fn creates(&self) -> Vec<SftpCreateDirectoryRequest> {
        self.creates
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn renames(&self) -> Vec<SftpRenameRequest> {
        self.renames
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn deletes(&self) -> Vec<SftpDeleteBatchRequest> {
        self.deletes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn previews(&self) -> Vec<SftpDeletePreviewRequest> {
        self.previews
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn permission_sets(&self) -> Vec<SftpSetPermissionsRequest> {
        self.permission_sets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn upload_checks(&self) -> Vec<SftpCheckUploadConflictsRequest> {
        self.upload_checks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn uploads(&self) -> Vec<SftpUploadPathsRequest> {
        self.uploads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn download_checks(&self) -> Vec<SftpCheckDownloadConflictsRequest> {
        self.download_checks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn download_batches(&self) -> Vec<SftpDownloadPathsRequest> {
        self.download_batches
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn download_files(&self) -> Vec<SftpDownloadFileRequest> {
        self.download_files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn cancellations(&self) -> Vec<SftpCancelTransferRequest> {
        self.cancellations
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Replaces the collisions the pre-flights report.
    fn set_reports(&self, upload: ConflictReport, download: ConflictReport) {
        *self
            .upload_report
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = upload;
        *self
            .download_report
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = download;
    }

    /// Makes every download batch answer `error` instead of succeeding.
    fn fail_downloads(&self, error: &str) {
        *self
            .download_failure
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(error.to_owned());
    }
}

/// The entries the pre-scan would report for a large folder.
fn large_preview() -> DeletePreviewResult {
    DeletePreviewResult {
        command: "rm -rf -- '/home/user/big'".to_owned(),
        should_prompt_for_command: true,
        total_directories: 40,
        total_entries: 340,
        total_files: 300,
        total_truncated: false,
    }
}

/// The pre-scan answer a small folder would get.
fn small_preview() -> DeletePreviewResult {
    DeletePreviewResult {
        command: String::new(),
        should_prompt_for_command: false,
        total_directories: 1,
        total_entries: 2,
        total_files: 1,
        total_truncated: false,
    }
}

/// Whether a configured failure answers one request or every request.
#[derive(Clone, Copy)]
enum EditorFailureScope {
    /// Only the next request fails; the one after it succeeds again.
    Next,
    /// Every request fails until the mock is given another answer.
    Every,
}

/// Why the mock refuses a load or a save.
struct EditorFailure {
    message: String,
    scope: EditorFailureScope,
}

/// Takes the failure configured for a load or a save, consuming one that was
/// meant for the next request only.
fn take_failure(failure: &Mutex<Option<EditorFailure>>) -> Option<String> {
    let mut failure = failure.lock().unwrap_or_else(PoisonError::into_inner);
    let scope = failure.as_ref()?.scope;
    match scope {
        EditorFailureScope::Next => failure.take().map(|failure| failure.message),
        EditorFailureScope::Every => failure.as_ref().map(|failure| failure.message.clone()),
    }
}

/// The remote editor tabs' read and write, answered from memory so a test
/// never opens a socket and can see exactly what a save sent.
#[derive(Default)]
struct MockEditor {
    content: Mutex<String>,
    loads: Mutex<Vec<String>>,
    saves: Mutex<Vec<SftpSaveEditedFileRequest>>,
    load_failure: Mutex<Option<EditorFailure>>,
    save_failure: Mutex<Option<EditorFailure>>,
    /// A save waits for a permit from this gate, which lets a test hold one
    /// in flight while it inspects the tab.
    save_gate: Mutex<Option<Arc<tokio::sync::Semaphore>>>,
}

impl MockEditor {
    fn new(content: &str) -> Arc<Self> {
        Self {
            content: Mutex::new(content.to_owned()),
            loads: Mutex::new(Vec::new()),
            saves: Mutex::new(Vec::new()),
            load_failure: Mutex::new(None),
            save_failure: Mutex::new(None),
            save_gate: Mutex::new(None),
        }
        .into()
    }

    /// Makes every save wait until [`Self::release_saves`] allows one.
    fn gate_saves(&self) {
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        *self
            .save_gate
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(gate);
    }

    /// Lets the save waiting at the gate answer.
    fn release_saves(&self) {
        let gate = self
            .save_gate
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(gate) = gate {
            gate.add_permits(1);
        }
    }

    /// The text every load answers with.
    fn set_content(&self, content: &str) {
        *self.content.lock().unwrap_or_else(PoisonError::into_inner) = content.to_owned();
    }

    /// Makes loads answer `message` as their error, once or every time.
    fn fail_loads(&self, message: &str, scope: EditorFailureScope) {
        *self
            .load_failure
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(EditorFailure {
            message: message.to_owned(),
            scope,
        });
    }

    /// Makes saves answer `message` as their error, once or every time.
    fn fail_saves(&self, message: &str, scope: EditorFailureScope) {
        *self
            .save_failure
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(EditorFailure {
            message: message.to_owned(),
            scope,
        });
    }

    fn loads(&self) -> Vec<String> {
        self.loads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn saves(&self) -> Vec<SftpSaveEditedFileRequest> {
        self.saves
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn operations(self: &Arc<Self>) -> (RemoteFileEditorLoad, RemoteFileEditorSave) {
        let loaded = Arc::clone(self);
        let load: RemoteFileEditorLoad = Arc::new(move |request: SftpOpenFileForEditRequest| {
            loaded
                .loads
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(request.path.clone());
            let failure = take_failure(&loaded.load_failure);
            let content = loaded
                .content
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            let size = content.len() as u64;
            let path = request.path;
            Box::pin(async move {
                if let Some(error) = failure {
                    return Err(error);
                }
                let file_name = path.rsplit('/').next().unwrap_or_default().to_owned();
                Ok(LoadedRemoteFile {
                    path,
                    file_name,
                    content,
                    modified_at: Some(1_700_000_000_000),
                    size,
                })
            })
        });
        let saved = Arc::clone(self);
        let save: RemoteFileEditorSave = Arc::new(move |request: SftpSaveEditedFileRequest| {
            let failure = take_failure(&saved.save_failure);
            let gate = saved
                .save_gate
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            let version = SavedFileVersion {
                modified_at: Some(1_700_000_000_001),
                size: request.content.len() as u64,
            };
            saved
                .saves
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(request);
            Box::pin(async move {
                if let Some(gate) = gate {
                    let _ = gate.acquire().await;
                }
                if let Some(error) = failure {
                    return Err(error);
                }
                Ok(version)
            })
        });
        (load, save)
    }
}

struct MockOps {
    log: Arc<OperationLog>,
    operations: SftpOperations,
}

impl MockOps {
    fn new(preview: DeletePreviewResult) -> Self {
        let log = Arc::new(OperationLog::default());
        let operations = Self::build(&log, preview);
        Self { log, operations }
    }

    /// Replaces the extra operations, which carry the drag-out answers, and
    /// returns the set to install on the controller again.
    fn set_extra(&mut self, extra: SftpExtraOperations) -> SftpOperations {
        self.operations.extra = extra;
        self.operations.clone()
    }

    fn build(log: &Arc<OperationLog>, preview: DeletePreviewResult) -> SftpOperations {
        let creates = Arc::clone(log);
        let create_directory: SftpCreateDirectory = Arc::new(move |request| {
            creates
                .creates
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(request);
            Box::pin(async { Ok(()) })
        });
        let renames = Arc::clone(log);
        let rename: SftpRename = Arc::new(move |request| {
            renames
                .renames
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(request);
            Box::pin(async { Ok(()) })
        });
        let previews = Arc::clone(log);
        let preview_delete: SftpDeletePreview = Arc::new(move |request| {
            previews
                .previews
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(request);
            let preview = preview.clone();
            Box::pin(async move { Ok(preview) })
        });
        let deletes = Arc::clone(log);
        let delete_entries: SftpDeleteBatch = Arc::new(move |request| {
            deletes
                .deletes
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(request);
            Box::pin(async {
                Ok(DeleteBatchStartResult {
                    batch_id: BATCH_ID.to_owned(),
                })
            })
        });
        let permission_sets = Arc::clone(log);
        let set_permissions: SftpSetPermissions = Arc::new(move |request| {
            permission_sets
                .permission_sets
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(request);
            Box::pin(async { Ok(()) })
        });
        let upload_checks = Arc::clone(log);
        let check_upload_conflicts: SftpCheckUploadConflicts = Arc::new(move |request| {
            upload_checks
                .upload_checks
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(request);
            let report = upload_checks
                .upload_report
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            Box::pin(async move { Ok(report) })
        });
        let uploads = Arc::clone(log);
        let upload_paths: SftpUploadPaths = Arc::new(move |request| {
            uploads
                .uploads
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(request);
            Box::pin(async {
                Ok(SftpUploadBatchOutcome {
                    cancelled: false,
                    failed: 0,
                    succeeded: 1,
                })
            })
        });
        let download_checks = Arc::clone(log);
        let check_download_conflicts: SftpCheckDownloadConflicts = Arc::new(move |request| {
            download_checks
                .download_checks
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(request);
            let report = download_checks
                .download_report
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            Box::pin(async move { Ok(report) })
        });
        let batches = Arc::clone(log);
        let download_paths: SftpDownloadPaths = Arc::new(move |request| {
            batches
                .download_batches
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(request);
            let failure = batches
                .download_failure
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            Box::pin(async move {
                match failure {
                    Some(error) => Err(error),
                    None => Ok(()),
                }
            })
        });
        let downloads = Arc::clone(log);
        let download_file: SftpDownloadFile = Arc::new(move |request| {
            downloads
                .download_files
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(request);
            Box::pin(async { Ok(()) })
        });
        let cancellations = Arc::clone(log);
        let cancel_transfer: SftpCancelTransfer = Arc::new(move |request| {
            cancellations
                .cancellations
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(request);
            Box::pin(async { Ok(()) })
        });
        SftpOperations {
            create_directory,
            rename,
            preview_delete,
            delete_entries,
            set_permissions,
            check_upload_conflicts,
            upload_paths,
            check_download_conflicts,
            download_paths,
            download_file,
            cancel_transfer,
            ..SftpOperations::unavailable()
        }
    }
}

fn complete_event(tab_id: &str) -> SftpEvent {
    SftpEvent::DeleteBatchComplete {
        tab_id: tab_id.to_owned(),
        payload: DeleteBatchCompleteEvent {
            batch_id: BATCH_ID.to_owned(),
            cancelled: false,
            deleted_directories: 1,
            deleted_files: 1,
            error: None,
            failed: 0,
            method: DeleteMethod::Sftp,
            total_directories: 1,
            total_entries: 2,
            total_files: 1,
            total_truncated: false,
        },
    }
}

struct Harness<'a> {
    _runtime: GpuiRuntime,
    _root: Entity<gpui_kit::base::Root>,
    workspace: Entity<Prototype>,
    visual: &'a mut VisualTestContext,
    ops: MockOps,
    mock: Arc<Mutex<MockState>>,
    editor: Arc<MockEditor>,
}

impl Drop for Harness<'_> {
    fn drop(&mut self) {
        let visual = &mut *self.visual;
        let handle = gpui_kit::VisualContext::window_handle(visual);
        let _ = gpui_kit::AppContext::update_window(visual, handle, |_, window, _| {
            window.remove_window();
        });
    }
}

impl<'a> Harness<'a> {
    fn new(cx: &'a mut TestAppContext, mock: &MockSftp, preview: DeletePreviewResult) -> Self {
        Self::configured(cx, mock, preview, AppConfig::default())
    }

    fn configured(
        cx: &'a mut TestAppContext,
        mock: &MockSftp,
        preview: DeletePreviewResult,
        config: AppConfig,
    ) -> Self {
        let mut runtime = test_runtime();
        let events = std::mem::replace(
            &mut runtime.events,
            tokio::sync::mpsc::unbounded_channel().1,
        );
        cx.executor().allow_parking();
        cx.update(|cx| {
            gpui_kit::init(cx);
            tterm_ui::init(cx);
            tterm_terminal_view::view::bind_keys(cx);
        });
        let mut built = None;
        let (root, visual) = cx.add_window_view(|window, cx| {
            let workspace = cx.new(|cx| make_workspace(config, &runtime, events, cx));
            built = Some(workspace.clone());
            gpui_kit::base::Root::new(workspace, window, cx)
        });
        let workspace = built.expect("the workspace entity is built with the window");
        let drawer = visual.update(|_, cx| drawer_of(&workspace, cx));
        let controller = visual.update(|_, cx| drawer.read(cx).controller());
        controller.set_loader(mock.loader());
        let ops = MockOps::new(preview);
        controller.set_operations(ops.operations.clone());
        let editor = MockEditor::new("");
        let (load, save) = editor.operations();
        controller.set_editor_operations(load, save);
        Self {
            _runtime: runtime,
            _root: root,
            workspace,
            visual,
            ops,
            mock: Arc::clone(&mock.inner),
            editor,
        }
    }

    fn update<R>(
        &mut self,
        f: impl FnOnce(&mut Prototype, &mut Window, &mut Context<Prototype>) -> R,
    ) -> R {
        let workspace = self.workspace.clone();
        self.visual
            .update(|window, cx| workspace.update(cx, |workspace, cx| f(workspace, window, cx)))
    }

    fn read<R>(&mut self, f: impl FnOnce(&Prototype, &App) -> R) -> R {
        let workspace = self.workspace.clone();
        self.visual.update(|_, cx| f(workspace.read(cx), cx))
    }

    fn active_id(&mut self) -> usize {
        self.read(|workspace, _| workspace.tabs.active_id())
    }

    fn tab_id(&mut self, id: usize) -> String {
        self.read(|workspace, _| {
            workspace
                .tabs
                .get(id)
                .expect("the tab exists")
                .binding
                .as_ref()
                .expect("the tab has a live binding")
                .tab_id()
                .to_owned()
        })
    }

    fn mark_ssh(&mut self, id: usize) {
        self.update(|workspace, _, _| {
            let binding = workspace
                .tabs
                .get(id)
                .expect("the tab exists")
                .binding
                .as_ref()
                .expect("the tab has a live binding");
            binding.set_test_sftp_connection(&ssh_options());
        });
    }

    fn render(&mut self) {
        self.visual.update(|window, cx| window.render_frame(cx));
    }

    fn click(&mut self, id: &str) -> bool {
        let Some(center) = self.bounds(id).map(|bounds| bounds.center()) else {
            return false;
        };
        self.visual
            .simulate_mouse_down(center, MouseButton::Left, Default::default());
        self.visual
            .simulate_mouse_up(center, MouseButton::Left, Default::default());
        self.render();
        true
    }

    /// Dispatches both halves of a primary click in one update and reads the
    /// workspace before the end-of-update draw can retire a wall-clock flash.
    fn click_and_read<R>(&mut self, id: &str, read: impl FnOnce(&Prototype) -> R) -> Option<R> {
        let center = self.bounds(id)?.center();
        let workspace = self.workspace.clone();
        let observed = self.visual.update(|window, cx| {
            window.dispatch_event(
                MouseDownEvent {
                    position: center,
                    modifiers: Default::default(),
                    button: MouseButton::Left,
                    click_count: 1,
                    first_mouse: false,
                }
                .to_platform_input(),
                cx,
            );
            window.dispatch_event(
                MouseUpEvent {
                    position: center,
                    modifiers: Default::default(),
                    button: MouseButton::Left,
                    click_count: 1,
                }
                .to_platform_input(),
                cx,
            );
            read(workspace.read(cx))
        });
        self.render();
        Some(observed)
    }

    fn click_row(&mut self, tab_id: &str, name: &str) -> bool {
        self.click_row_with(tab_id, name, Default::default())
    }

    fn click_row_with(&mut self, tab_id: &str, name: &str, modifiers: Modifiers) -> bool {
        let Some(index) = self.row_index(tab_id, name) else {
            return false;
        };
        let Some(bounds) = self.bounds(&format!("sftp-row-{index}")) else {
            return false;
        };
        let center = bounds.center();
        self.visual
            .simulate_mouse_down(center, MouseButton::Left, modifiers);
        self.visual
            .simulate_mouse_up(center, MouseButton::Left, modifiers);
        self.render();
        true
    }

    fn right_click_row(&mut self, tab_id: &str, name: &str) -> bool {
        let Some(index) = self.row_index(tab_id, name) else {
            return false;
        };
        let Some(bounds) = self.bounds(&format!("sftp-row-{index}")) else {
            return false;
        };
        let center = bounds.center();
        self.visual
            .simulate_mouse_down(center, MouseButton::Right, Default::default());
        self.visual
            .simulate_mouse_up(center, MouseButton::Right, Default::default());
        self.render();
        true
    }

    fn row_index(&mut self, tab_id: &str, name: &str) -> Option<usize> {
        self.state(tab_id, |state| {
            state
                .visible_entries
                .iter()
                .position(|entry| entry.name == name)
        })
        .flatten()
    }

    /// The center of the row named `name`, in window coordinates.
    fn row_center(
        &mut self,
        tab_id: &str,
        name: &str,
    ) -> Option<gpui_kit::Point<gpui_kit::Pixels>> {
        let index = self.row_index(tab_id, name)?;
        self.bounds(&format!("sftp-row-{index}"))
            .map(|bounds| bounds.center())
    }

    /// Drags the pointer between two window positions, as a held button does.
    fn drag_between(
        &mut self,
        from: gpui_kit::Point<gpui_kit::Pixels>,
        to: gpui_kit::Point<gpui_kit::Pixels>,
    ) {
        self.visual.update(|window, cx| window.drag(from, to, cx));
        self.render();
    }

    fn press(&mut self, chord: &str) {
        self.render();
        self.visual.simulate_keystrokes(chord);
        self.render();
    }

    /// Presses a chord and reads the workspace in the same update, before the
    /// test window's end-of-update draw can retire a wall-clock flash.
    fn press_and_read<R>(&mut self, chord: &str, read: impl FnOnce(&Prototype) -> R) -> R {
        self.render();
        let os = self.visual.read(|cx| cx.platform_info().os);
        let keystroke = Keystroke::parse_with_os(chord, os).expect("the test chord parses");
        let workspace = self.workspace.clone();
        self.visual.update(|window, cx| {
            window.dispatch_keystroke(keystroke, cx);
            read(workspace.read(cx))
        })
    }

    fn type_text(&mut self, text: &str) {
        self.visual.simulate_input(text);
        self.render();
    }

    fn shown(&mut self, id: &str) -> bool {
        self.bounds(id).is_some()
    }

    /// `debug_bounds` takes a `'static` selector; the tests build ids at run
    /// time, so the selector is leaked for this one lookup.
    fn bounds(&mut self, id: &str) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
        let selector: &'static str = Box::leak(id.to_string().into_boxed_str());
        self.render();
        self.visual.debug_bounds(selector)
    }

    fn drawer(&mut self) -> Entity<SftpDrawerView> {
        let workspace = self.workspace.clone();
        self.visual.update(|_, cx| drawer_of(&workspace, cx))
    }

    fn drawer_focused(&mut self) -> bool {
        let drawer = self.drawer();
        self.visual
            .update(|window, cx| drawer.read(cx).has_focus(window))
    }

    fn pane_focused(&mut self, id: usize) -> bool {
        let workspace = self.workspace.clone();
        self.visual.update(|window, cx| {
            let tab = workspace.read(cx).tabs.get(id).expect("the tab exists");
            tab.view.read(cx).focus_handle().is_focused(window)
        })
    }

    fn binding(&mut self, id: usize) -> Rc<TabBinding> {
        self.read(|workspace, _| {
            Rc::clone(
                workspace
                    .tabs
                    .get(id)
                    .expect("the tab exists")
                    .binding
                    .as_ref()
                    .expect("the tab has a live binding"),
            )
        })
    }

    fn controller(&mut self) -> Arc<SftpDrawerController> {
        let drawer = self.drawer();
        self.visual.update(|_, cx| drawer.read(cx).controller())
    }

    /// Installs an operation set whose extra half answers drag-out requests.
    fn set_extra_operations(&mut self, extra: SftpExtraOperations) {
        let operations = self.ops.set_extra(extra);
        self.controller().set_operations(operations);
    }

    fn state<T>(&mut self, tab_id: &str, f: impl FnOnce(&SftpDrawerState) -> T) -> Option<T> {
        let controller = self.controller();
        controller.with_state(tab_id, f)
    }

    fn names(&mut self, tab_id: &str) -> Vec<String> {
        self.state(tab_id, |state| {
            state
                .visible_entries
                .iter()
                .map(|entry| entry.name.clone())
                .collect()
        })
        .unwrap_or_default()
    }

    fn selection(&mut self, tab_id: &str) -> Vec<String> {
        self.state(tab_id, |state| state.selection.selected_paths.clone())
            .unwrap_or_default()
    }

    fn active_path(&mut self, tab_id: &str) -> Option<String> {
        self.state(tab_id, |state| state.selection.active_path.clone())
            .unwrap_or_default()
    }

    fn dialog(&mut self, tab_id: &str) -> SftpDialogState {
        self.state(tab_id, |state| state.dialog.clone())
            .unwrap_or_default()
    }

    fn wait_until(&mut self, what: &str, mut condition: impl FnMut(&mut Self) -> bool) {
        let deadline = Instant::now() + WAIT;
        loop {
            if condition(self) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            self.visual.run_until_parked();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Waits for the tab's newest directory request to finish.
    fn wait_loaded(&mut self, tab_id: &str) {
        let tab_id = tab_id.to_string();
        self.wait_until("a finished directory request", |harness| {
            harness
                .state(&tab_id, |state| !state.loading && !state.dialog.is_busy())
                .unwrap_or(false)
        });
        self.render();
    }

    fn open_drawer(&mut self) -> String {
        let id = self.active_id();
        self.mark_ssh(id);
        // The SSH connection header owns the drawer's entry, so it has to be
        // laid out before the click can find it.
        self.render();
        assert!(
            self.click(SFTP_BUTTON_ID),
            "the SSH header's SFTP toggle is laid out"
        );
        let tab_id = self.tab_id(id);
        self.wait_loaded(&tab_id);
        tab_id
    }

    /// Runs the drawer's shared open action, which a double click, Enter and
    /// the Edit row all call.
    fn open_remote_editor(&mut self) {
        let drawer = self.drawer();
        self.visual.update(|window, cx| {
            drawer.update(cx, |drawer, cx| {
                drawer.open_remote_file_edit(window, cx);
            });
        });
    }

    /// The state of the remote editor tab in front, if one is open.
    fn editor_state(&mut self) -> Option<RemoteFileEditState> {
        self.read(|workspace, cx| {
            workspace
                .remote_editors
                .active()
                .map(|entry| entry.view.read(cx).state().clone())
        })
    }

    /// The canonical tab metadata the workspace keeps for the remote editor
    /// with the workspace key `id`.
    fn saved_editor(&mut self, id: usize) -> Tab {
        self.read(|workspace, _| {
            workspace
                .remote_editors
                .get(id)
                .expect("the editor tab is open")
                .saved
                .clone()
        })
    }

    /// The text the remote editor tab in front shows, as its code editor
    /// holds it.
    fn editor_value(&mut self) -> Option<String> {
        self.read(|workspace, cx| {
            workspace
                .remote_editors
                .active()
                .map(|entry| entry.view.read(cx).editor().read(cx).value().to_string())
        })
    }

    /// Waits for the remote editor tab in front to take its file.
    fn wait_editor_loaded(&mut self) {
        self.wait_until("the remote editor to load its file", |harness| {
            harness.read(|workspace, cx| {
                workspace.remote_editors.active().is_some_and(|entry| {
                    let view = entry.view.read(cx);
                    !view.is_loading() && view.state().error.is_none()
                })
            })
        });
        self.render();
    }

    /// The effective chord for an action, in the form the simulated keyboard
    /// takes.
    fn chord(&mut self, action: KeymapActionId) -> String {
        let serialized = self.read(|workspace, _| {
            workspace
                .factory
                .keymap
                .chord_for(action)
                .unwrap_or_else(|| panic!("{action:?} has no binding"))
        });
        let platform = if cfg!(target_os = "macos") {
            "cmd"
        } else {
            "ctrl"
        };
        serialized.replace('+', "-").replacen("mod", platform, 1)
    }

    /// Opens the row menu and activates the row `steps` entries down.
    fn activate_menu_row(&mut self, steps: usize) {
        for _ in 0..steps {
            self.press("down");
        }
        self.press("enter");
    }

    /// Opens the conflict prompt through the controller, as a transfer would.
    fn open_conflict(&mut self, tab_id: &str, report: ConflictReport) {
        let controller = self.controller();
        assert!(controller.open_conflict(tab_id, SftpConflictDirection::Upload, report));
        self.render();
    }

    fn fetch_count(&self) -> usize {
        self.mock
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .requests
            .len()
    }
}

fn drawer_of(workspace: &Entity<Prototype>, cx: &App) -> Entity<SftpDrawerView> {
    workspace
        .read(cx)
        .ui
        .sftp_drawer
        .clone()
        .expect("the window always installs its drawer")
}

#[gpui_kit::test]
fn modifier_and_shift_click_build_a_multi_row_selection(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(
        START_DIR,
        vec![
            file(START_DIR, "a.txt", 1),
            file(START_DIR, "b.txt", 2),
            file(START_DIR, "c.txt", 3),
            file(START_DIR, "d.txt", 4),
        ],
    );
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    assert_eq!(harness.names(&tab_id), ["a.txt", "b.txt", "c.txt", "d.txt"]);

    assert!(harness.click_row(&tab_id, "a.txt"));
    assert!(
        harness.selection(&tab_id).is_empty(),
        "a plain click only moves the focus; the header shows no count"
    );
    assert_eq!(
        harness.active_path(&tab_id).as_deref(),
        Some("/home/user/a.txt")
    );
    assert!(
        !harness.shown(SELECTION_BAR_ID),
        "one focused row is not a selection"
    );

    assert!(harness.click_row_with(&tab_id, "c.txt", select_modifier()));
    assert_eq!(
        harness.selection(&tab_id),
        ["/home/user/a.txt", "/home/user/c.txt"],
        "the modifier click adds the row instead of replacing the selection"
    );

    assert!(harness.click_row_with(&tab_id, "d.txt", shift()));
    assert_eq!(
        harness.selection(&tab_id),
        ["/home/user/c.txt", "/home/user/d.txt"],
        "the range starts at the row the last modifier click anchored"
    );
    assert_eq!(
        harness.active_path(&tab_id).as_deref(),
        Some("/home/user/d.txt")
    );
    assert!(harness.shown(SELECTION_BAR_ID));

    // The header's delete button confirms the whole selection.
    assert!(harness.click(DELETE_SELECTED_ID));
    match harness.dialog(&tab_id) {
        SftpDialogState::Delete { entries, .. } => {
            assert_eq!(entries.len(), 2);
            assert_eq!(entries[0].name, "c.txt");
            assert_eq!(entries[1].name, "d.txt");
        }
        other => panic!("expected the delete confirmation, got {other:?}"),
    }
    harness.press("escape");
    assert!(harness.dialog(&tab_id).is_none());

    assert!(harness.click(CLEAR_SELECTION_ID));
    assert!(harness.selection(&tab_id).is_empty());
    assert!(!harness.shown(SELECTION_BAR_ID));

    // Cmd/Ctrl+A selects every visible row, and a plain click starts over.
    harness.press(&select_all_chord());
    assert_eq!(harness.selection(&tab_id).len(), 4);
    // The chord enters selection mode, so Escape leaves it before the plain
    // click replaces the selection again.
    harness.press("escape");
    assert!(harness.click_row(&tab_id, "b.txt"));
    assert!(
        harness.selection(&tab_id).is_empty(),
        "a plain click after Escape focuses the row without selecting it"
    );
    assert_eq!(
        harness.active_path(&tab_id).as_deref(),
        Some("/home/user/b.txt")
    );
}

#[gpui_kit::test]
fn dragging_across_rows_selects_the_range_from_the_pressed_row(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(
        START_DIR,
        vec![
            file(START_DIR, "a.txt", 1),
            file(START_DIR, "b.txt", 2),
            file(START_DIR, "c.txt", 3),
            file(START_DIR, "d.txt", 4),
        ],
    );
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();

    let start = harness.row_center(&tab_id, "a.txt").expect("the first row");
    let end = harness.row_center(&tab_id, "c.txt").expect("the third row");
    harness.drag_between(start, end);

    assert_eq!(
        harness.selection(&tab_id),
        ["/home/user/a.txt", "/home/user/b.txt", "/home/user/c.txt"],
        "the sweep selects the rows between its anchor and the pointer"
    );
    assert_eq!(
        harness.active_path(&tab_id).as_deref(),
        Some("/home/user/c.txt")
    );
    assert_eq!(
        harness.state(&tab_id, |state| state.selection_mode),
        Some(true),
        "sweeping enters selection mode without a toolbar click"
    );
    assert!(harness.shown(SELECTION_BAR_ID));
}

#[gpui_kit::test]
fn dragging_up_from_below_the_rows_anchors_on_the_first_row_it_meets(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(
        START_DIR,
        vec![
            file(START_DIR, "a.txt", 1),
            file(START_DIR, "b.txt", 2),
            file(START_DIR, "c.txt", 3),
        ],
    );
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();

    let list = harness.bounds(LIST_ID).expect("the entry list is laid out");
    let last_row = harness.bounds("sftp-row-2").expect("the third row");
    assert!(
        list.bottom() > last_row.bottom(),
        "the list keeps empty space below its rows"
    );
    let start = gpui_kit::point(
        list.left() + gpui_kit::px(40.0),
        last_row.bottom() + gpui_kit::px(4.0),
    );
    let end = harness.row_center(&tab_id, "a.txt").expect("the first row");
    harness.drag_between(start, end);

    assert_eq!(
        harness.selection(&tab_id),
        ["/home/user/a.txt", "/home/user/b.txt", "/home/user/c.txt"],
        "a blank press anchors on the last row it crosses first and sweeps up"
    );
    assert!(harness.shown(SELECTION_BAR_ID));
}

#[gpui_kit::test]
fn a_press_below_the_rows_without_a_drag_clears_the_selection(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(
        START_DIR,
        vec![file(START_DIR, "a.txt", 1), file(START_DIR, "b.txt", 2)],
    );
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();

    harness.controller().select_all(&tab_id);
    harness.render();
    assert_eq!(harness.selection(&tab_id).len(), 2);

    let list = harness.bounds(LIST_ID).expect("the entry list is laid out");
    let last_row = harness.bounds("sftp-row-1").expect("the second row");
    let blank = gpui_kit::point(
        list.left() + gpui_kit::px(40.0),
        last_row.bottom() + gpui_kit::px(4.0),
    );
    harness
        .visual
        .simulate_mouse_down(blank, MouseButton::Left, Default::default());
    harness
        .visual
        .simulate_mouse_up(blank, MouseButton::Left, Default::default());
    harness.render();

    assert!(
        harness.selection(&tab_id).is_empty(),
        "a blank press that swept no row clears the selection"
    );
    assert_eq!(
        harness.state(&tab_id, |state| state.selection_mode),
        Some(false)
    );
}

#[gpui_kit::test]
fn clicking_a_checkbox_checks_its_row(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(
        START_DIR,
        vec![file(START_DIR, "a.txt", 1), file(START_DIR, "b.txt", 2)],
    );
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();

    assert!(harness.click(SELECTION_MODE_ID));
    assert!(harness.click("sftp-row-check-0"));

    assert_eq!(harness.selection(&tab_id), ["/home/user/a.txt"]);
    assert_eq!(
        harness.active_path(&tab_id).as_deref(),
        Some("/home/user/a.txt")
    );
    assert!(harness.shown(SELECTION_BAR_ID));
}

#[gpui_kit::test]
fn a_press_on_the_checkbox_starts_no_sweep(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(
        START_DIR,
        vec![file(START_DIR, "a.txt", 1), file(START_DIR, "b.txt", 2)],
    );
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();

    assert!(harness.click(SELECTION_MODE_ID));
    harness.render();
    let checkbox = harness
        .bounds("sftp-row-check-1")
        .expect("the second row's checkbox")
        .center();
    let first = harness.row_center(&tab_id, "a.txt").expect("the first row");
    harness.drag_between(checkbox, first);

    assert!(
        harness.selection(&tab_id).is_empty(),
        "dragging from a checkbox must not sweep the rows below it"
    );
    assert_eq!(
        harness.state(&tab_id, |state| state.selection_mode),
        Some(true),
        "the box's own press leaves selection mode alone"
    );
}

#[gpui_kit::test]
fn enter_toggles_the_active_row_in_selection_mode_and_space_does_too(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(
        START_DIR,
        vec![file(START_DIR, "a.txt", 1), file(START_DIR, "b.txt", 2)],
    );
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();

    assert!(harness.click(SELECTION_MODE_ID));
    assert!(harness.click_row(&tab_id, "a.txt"));
    assert!(harness.click_row(&tab_id, "b.txt"));
    assert_eq!(
        harness.selection(&tab_id),
        ["/home/user/a.txt", "/home/user/b.txt"]
    );

    // Enter toggles the focused row instead of opening it while selection
    // mode is on; Space does the same.
    harness.press("enter");
    assert_eq!(
        harness.selection(&tab_id),
        ["/home/user/a.txt"],
        "Enter unchecked the focused b.txt"
    );
    harness.press("space");
    assert_eq!(
        harness.selection(&tab_id),
        ["/home/user/a.txt", "/home/user/b.txt"],
        "Space checked it again"
    );
    assert!(
        harness.dialog(&tab_id).is_none(),
        "no folder or file opened"
    );
}

#[gpui_kit::test]
fn enter_outside_selection_mode_opens_the_focused_file(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 7)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();

    assert!(harness.click_row(&tab_id, "notes.txt"));
    harness.press("enter");

    let editor = harness.read(|workspace, _| {
        workspace
            .remote_editors
            .active()
            .expect("the focused file opened in an editor tab")
            .saved
            .clone()
    });
    assert_eq!(editor.tab_type, TabType::RemoteFileEditor);
    assert_eq!(
        editor
            .remote_file
            .as_ref()
            .and_then(|file| file.get("path"))
            .and_then(|value| value.as_str()),
        Some("/home/user/notes.txt")
    );
    assert!(harness.dialog(&tab_id).is_none());
}

#[gpui_kit::test]
fn a_zero_match_filter_keeps_the_header_and_its_summary(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(
        START_DIR,
        vec![file(START_DIR, "a.txt", 1), file(START_DIR, "b.txt", 2)],
    );
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();

    let controller = harness.controller();
    controller.set_search_query(&tab_id, "*.nomatch".to_owned());
    harness.render();

    assert_eq!(
        harness.names(&tab_id).len(),
        0,
        "the filter matches nothing"
    );
    assert!(
        harness.shown("sftp-sort-name"),
        "the column titles stay so the table never jumps"
    );
    assert!(
        harness.shown(SUMMARY_ID),
        "the last column still says 0 of 2 items"
    );

    // The option only changes what Enter searches; until the server search
    // starts, the local filter summary is not the answer to show.
    controller.toggle_search_recursive(&tab_id);
    harness.render();
    assert_eq!(
        harness.state(&tab_id, |state| state.search.recursive.is_none()),
        Some(true)
    );
    assert!(
        harness.shown("sftp-sort-owner"),
        "the local summary waits for the search of subfolders"
    );
}

#[gpui_kit::test]
fn the_new_folder_button_creates_the_typed_folder_and_refreshes(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "a.txt", 1)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let fetches = mock.fetch_count();

    assert!(harness.click(NEW_FOLDER_ID));
    assert!(matches!(
        harness.dialog(&tab_id),
        SftpDialogState::CreateFolder { .. }
    ));
    assert!(harness.shown(CREATE_FOLDER_DIALOG_ID));

    harness.type_text("reports");
    assert_eq!(harness.dialog(&tab_id).folder_name(), "reports");
    harness.press("enter");

    harness.wait_until("the create request", |harness| {
        !harness.ops.log.creates().is_empty()
    });
    let creates = harness.ops.log.creates();
    assert_eq!(creates[0].path, "/home/user/reports");
    assert_eq!(creates[0].tab_id, tab_id);

    harness.wait_until("the prompt to close", |harness| {
        harness.dialog(&tab_id).is_none()
    });
    harness.wait_until("the directory to be listed again", |harness| {
        harness.fetch_count() > fetches
            && harness
                .state(&tab_id, |state| !state.loading)
                .unwrap_or(false)
    });
}

#[gpui_kit::test]
fn the_context_menu_renames_one_entry_and_disables_rename_for_two(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(
        START_DIR,
        vec![file(START_DIR, "a.txt", 1), file(START_DIR, "b.txt", 2)],
    );
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let fetches = mock.fetch_count();

    assert!(harness.right_click_row(&tab_id, "b.txt"));
    // The menu opens on Copy Full Path; Download, Compress and the four rows
    // that hand the file to a program come next, so Rename is seven steps
    // down.
    harness.activate_menu_row(7);
    match harness.dialog(&tab_id) {
        SftpDialogState::Rename {
            entry, new_name, ..
        } => {
            assert_eq!(entry.path, "/home/user/b.txt");
            assert_eq!(new_name, "b.txt", "the prompt is prefilled");
        }
        other => panic!("expected the rename prompt, got {other:?}"),
    }
    assert!(harness.shown(RENAME_DIALOG_ID));

    // The field opened with its text selected, so typing replaces the name.
    harness.type_text("renamed.txt");
    assert_eq!(harness.dialog(&tab_id).rename_new_name(), "renamed.txt");
    harness.press("enter");

    harness.wait_until("the rename request", |harness| {
        !harness.ops.log.renames().is_empty()
    });
    let renames = harness.ops.log.renames();
    assert_eq!(renames[0].old_path, "/home/user/b.txt");
    assert_eq!(renames[0].new_path, "/home/user/renamed.txt");
    harness.wait_until("the prompt to close", |harness| {
        harness.dialog(&tab_id).is_none()
    });
    harness.wait_until("the directory to be listed again", |harness| {
        harness.fetch_count() > fetches
            && harness
                .state(&tab_id, |state| !state.loading)
                .unwrap_or(false)
    });
    assert_eq!(harness.ops.log.renames().len(), 1);

    // Two selected rows disable Rename and the rows that open a file, so the
    // menu skips them for Permissions.
    assert!(harness.click_row(&tab_id, "a.txt"));
    assert!(harness.click_row_with(&tab_id, "b.txt", shift()));
    assert_eq!(harness.selection(&tab_id).len(), 2);
    assert!(harness.right_click_row(&tab_id, "b.txt"));
    harness.activate_menu_row(3);
    assert!(
        matches!(harness.dialog(&tab_id), SftpDialogState::Permissions { .. }),
        "Rename is disabled while more than one row is the target"
    );
}

#[gpui_kit::test]
fn copying_a_full_path_writes_it_to_the_clipboard(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 7)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();

    assert!(harness.right_click_row(&tab_id, "notes.txt"));
    harness.press("enter");
    assert_eq!(
        harness.state(&tab_id, |state| state.context_menu.is_none()),
        Some(true),
        "activating the row closes the menu"
    );
    let clipboard = harness
        .visual
        .update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(clipboard.as_deref(), Some("/home/user/notes.txt"));
    assert!(
        !harness.shown("sftp-status-notice"),
        "the drawer no longer renders a strip under the table"
    );
    let toasts = harness.toasts();
    let toast = toasts
        .first()
        .expect("copying a path reports itself in the window's toast stack");
    assert_eq!(toast.item.variant, ToastVariant::Default);
    assert_eq!(toast.item.title, "Full path copied.");
    assert_eq!(toast.item.description, None);
    assert!(harness.click(&format!("toast-dismiss-{}", toast.item.id)));
    assert!(
        harness.toasts().is_empty(),
        "the toast closes from its own button"
    );
}

#[gpui_kit::test]
fn f2_opens_the_rename_prompt_for_a_row_that_is_only_focused(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "a.txt", 1)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();

    assert!(harness.click_row(&tab_id, "a.txt"));
    assert!(harness.selection(&tab_id).is_empty());
    harness.press("f2");

    match harness.dialog(&tab_id) {
        SftpDialogState::Rename { entry, .. } => {
            assert_eq!(entry.path, "/home/user/a.txt");
        }
        other => panic!("expected the rename prompt, got {other:?}"),
    }
}

#[gpui_kit::test]
fn deleting_a_small_folder_waits_for_the_confirmation_and_finishes_cleanly(
    cx: &mut TestAppContext,
) {
    let mock = MockSftp::new();
    mock.with_dir(
        START_DIR,
        vec![folder(START_DIR, "docs"), file(START_DIR, "a.txt", 1)],
    );
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();

    assert!(harness.click_row(&tab_id, "docs"));
    harness.press("delete");
    assert!(matches!(
        harness.dialog(&tab_id),
        SftpDialogState::Delete { .. }
    ));
    assert!(harness.shown(DELETE_DIALOG_ID));
    assert!(
        !harness.dialog(&tab_id).is_busy(),
        "the confirmation opens ready to be confirmed"
    );
    assert!(
        harness.ops.log.previews().is_empty(),
        "opening the confirmation scans nothing"
    );
    assert!(
        harness.ops.log.deletes().is_empty(),
        "opening the confirmation starts nothing"
    );

    assert!(harness.click("sftp-delete-confirm"));
    harness.wait_until("the pre-scan to finish", |harness| {
        !harness.ops.log.previews().is_empty()
    });
    harness.wait_until("the batch to start", |harness| {
        harness
            .state(&tab_id, |state| {
                state.is_deleting && state.active_delete_batch_id.is_some()
            })
            .unwrap_or(false)
    });
    let deletes = harness.ops.log.deletes();
    assert_eq!(deletes.len(), 1);
    assert!(!deletes[0].options.use_command_delete);
    assert_eq!(deletes[0].options.command, None);
    assert_eq!(deletes[0].entries.len(), 1);
    assert_eq!(deletes[0].entries[0].path, "/home/user/docs");
    harness.wait_until("the deleted row to disappear", |harness| {
        !harness.names(&tab_id).contains(&"docs".to_string())
    });
    assert!(harness.shown(DELETING_ID));

    let fetches = harness.fetch_count();
    let complete = complete_event(&tab_id);
    harness.update(|workspace, _, cx| workspace.handle_sftp_event(&complete, cx));
    harness.wait_until("the deletion to finish", |harness| {
        harness
            .state(&tab_id, |state| !state.is_deleting)
            .unwrap_or(false)
    });
    harness.wait_until("the directory to be listed again", |harness| {
        harness.fetch_count() > fetches
            && harness
                .state(&tab_id, |state| !state.loading)
                .unwrap_or(false)
    });
    assert!(!harness.shown(DELETING_ID));
    assert_eq!(
        harness.state(&tab_id, |state| state.error.clone()),
        Some(None)
    );
}

#[gpui_kit::test]
fn a_large_folder_offers_both_deletion_methods(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(
        START_DIR,
        vec![folder(START_DIR, "big"), folder(START_DIR, "huge")],
    );
    let mut harness = Harness::new(cx, &mock, large_preview());
    let tab_id = harness.open_drawer();

    assert!(harness.click_row(&tab_id, "big"));
    harness.press("delete");
    assert!(
        matches!(harness.dialog(&tab_id), SftpDialogState::Delete { .. }),
        "the confirmation opens before any scan"
    );
    assert!(
        harness.ops.log.previews().is_empty(),
        "the scan waits for the confirmation"
    );
    assert!(harness.click("sftp-delete-confirm"));
    harness.wait_until("the command prompt", |harness| {
        matches!(
            harness.dialog(&tab_id),
            SftpDialogState::CommandDelete { .. }
        )
    });
    assert!(harness.shown(COMMAND_DELETE_DIALOG_ID));
    match harness.dialog(&tab_id) {
        SftpDialogState::CommandDelete {
            total_entries,
            total_files,
            total_directories,
            total_truncated,
            command,
            ..
        } => {
            assert_eq!(total_entries, 340);
            assert_eq!(total_files, 300);
            assert_eq!(total_directories, 40);
            assert!(!total_truncated);
            assert_eq!(command, "rm -rf -- '/home/user/big'");
        }
        other => panic!("expected the command prompt, got {other:?}"),
    }

    // The command is editable, and the field opens focused.
    harness.press(&select_all_chord());
    harness.type_text("rm -rf -- '/home/user/big' '/home/user/old'");
    assert_eq!(
        harness.dialog(&tab_id).command(),
        "rm -rf -- '/home/user/big' '/home/user/old'"
    );
    assert!(harness.click("sftp-delete-use-command"));
    harness.wait_until("the command batch to start", |harness| {
        !harness.ops.log.deletes().is_empty()
    });
    let deletes = harness.ops.log.deletes();
    assert!(deletes[0].options.use_command_delete);
    assert_eq!(
        deletes[0].options.command.as_deref(),
        Some("rm -rf -- '/home/user/big' '/home/user/old'")
    );

    let complete = complete_event(&tab_id);
    harness.update(|workspace, _, cx| workspace.handle_sftp_event(&complete, cx));
    harness.wait_until("the batch to finish", |harness| {
        harness
            .state(&tab_id, |state| !state.is_deleting && !state.loading)
            .unwrap_or(false)
    });

    // The same prompt's other button deletes over SFTP instead.
    assert!(harness.click_row(&tab_id, "huge"));
    harness.press("delete");
    assert!(matches!(
        harness.dialog(&tab_id),
        SftpDialogState::Delete { .. }
    ));
    assert!(harness.click("sftp-delete-confirm"));
    harness.wait_until("the second command prompt", |harness| {
        matches!(
            harness.dialog(&tab_id),
            SftpDialogState::CommandDelete { .. }
        )
    });
    assert!(harness.click("sftp-delete-use-sftp"));
    harness.wait_until("the SFTP batch to start", |harness| {
        harness.ops.log.deletes().len() > 1
    });
    let deletes = harness.ops.log.deletes();
    assert!(!deletes[1].options.use_command_delete);
    assert_eq!(deletes[1].options.command, None);
    assert_eq!(deletes[1].entries[0].path, "/home/user/huge");
}

#[gpui_kit::test]
fn the_command_delete_textarea_edits_and_submits_a_multiline_command(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![folder(START_DIR, "big")]);
    let mut harness = Harness::new(cx, &mock, large_preview());
    let tab_id = harness.open_drawer();

    assert!(harness.click_row(&tab_id, "big"));
    harness.press("delete");
    assert!(harness.click("sftp-delete-confirm"));
    harness.wait_until("the command prompt", |harness| {
        matches!(
            harness.dialog(&tab_id),
            SftpDialogState::CommandDelete { .. }
        )
    });
    assert!(
        harness.shown(COMMAND_DELETE_INPUT_ID),
        "the command dialog shows its multiline textarea"
    );

    harness.press(&select_all_chord());
    harness.type_text("rm -rf -- '/home/user/big'");
    harness.press("shift-enter");
    harness.type_text("echo done");
    assert_eq!(
        harness.dialog(&tab_id).command(),
        "rm -rf -- '/home/user/big'\necho done",
        "the textarea syncs its edited command into the dialog state"
    );

    let submit = format!(
        "{}-enter",
        if cfg!(target_os = "macos") {
            "cmd"
        } else {
            "ctrl"
        }
    );
    harness.press(&submit);
    harness.wait_until("the command batch to start", |harness| {
        !harness.ops.log.deletes().is_empty()
    });
    let deletes = harness.ops.log.deletes();
    assert!(deletes[0].options.use_command_delete);
    assert_eq!(
        deletes[0].options.command.as_deref(),
        Some("rm -rf -- '/home/user/big'\necho done")
    );
}

#[gpui_kit::test]
fn permission_checkboxes_and_the_octal_field_edit_one_mode(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    let mut script = file(START_DIR, "run.sh", 10);
    script.mode = Some(0o755);
    mock.with_dir(START_DIR, vec![script]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let fetches = mock.fetch_count();

    assert!(harness.right_click_row(&tab_id, "run.sh"));
    // Copy, Download and Compress come first, then the four rows that open a
    // file; Rename is disabled for a lone file only when it is a folder.
    harness.activate_menu_row(8);
    assert!(matches!(
        harness.dialog(&tab_id),
        SftpDialogState::Permissions { .. }
    ));
    assert!(harness.shown(PERMISSIONS_DIALOG_ID));
    assert_eq!(harness.dialog(&tab_id).octal(), "755");

    assert!(harness.click("sftp-permissions-owner-execute"));
    assert_eq!(harness.dialog(&tab_id).octal(), "655");
    assert!(harness.click("sftp-permissions-others-write"));
    assert_eq!(harness.dialog(&tab_id).octal(), "657");
    assert!(!harness.dialog(&tab_id).has_special_bits());

    // Editing the octal field updates the boxes, special bits included.
    harness.press(&select_all_chord());
    harness.type_text("4755");
    assert_eq!(harness.dialog(&tab_id).octal(), "4755");
    assert!(harness.dialog(&tab_id).has_special_bits());
    assert!(harness.click("sftp-permissions-owner-read"));
    assert_eq!(
        harness.dialog(&tab_id).octal(),
        "4355",
        "the setuid bit survives a checkbox click"
    );

    assert!(harness.click("sftp-permissions-apply"));
    harness.wait_until("the chmod request", |harness| {
        !harness.ops.log.permission_sets().is_empty()
    });
    let permission_sets = harness.ops.log.permission_sets();
    assert_eq!(permission_sets[0].mode, 0o4355);
    assert_eq!(
        permission_sets[0].paths,
        vec!["/home/user/run.sh".to_owned()]
    );
    harness.wait_until("the prompt to close", |harness| {
        harness.dialog(&tab_id).is_none()
    });
    harness.wait_until("the directory to be listed again", |harness| {
        harness.fetch_count() > fetches
            && harness
                .state(&tab_id, |state| !state.loading)
                .unwrap_or(false)
    });
}

#[gpui_kit::test]
fn the_conflict_prompt_remembers_the_chosen_policy_and_cancel_keeps_it(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "a.txt", 1)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let report = ConflictReport {
        total: 2,
        file_count: 5,
        conflicts: vec![
            TransferConflict {
                source_path: "/local/report.txt".to_owned(),
                target_path: "/remote/report.txt".to_owned(),
                source_size: 10,
                source_mtime: Some(200),
                target_size: 20,
                target_mtime: Some(100),
                target_is_dir: false,
            },
            TransferConflict {
                source_path: "/local/notes.txt".to_owned(),
                target_path: "/remote/notes.txt".to_owned(),
                source_size: 30,
                source_mtime: Some(50),
                target_size: 40,
                target_mtime: Some(60),
                target_is_dir: false,
            },
        ],
    };

    harness.open_conflict(&tab_id, report.clone());
    assert!(matches!(
        harness.dialog(&tab_id),
        SftpDialogState::Conflict { .. }
    ));
    assert!(harness.shown(CONFLICT_DIALOG_ID));
    assert!(harness.shown("sftp-conflict-row-0"));
    assert!(harness.shown("sftp-conflict-row-1"));
    assert!(
        harness.shown("sftp-conflict-newer-0-source"),
        "the newer source carries its badge"
    );
    assert!(!harness.shown("sftp-conflict-newer-0-target"));
    assert!(
        harness.shown("sftp-conflict-newer-1-target"),
        "the second conflict's newer target carries its badge"
    );

    assert!(harness.click("sftp-conflict-policy-rename"));
    assert_eq!(
        harness.dialog(&tab_id).policy(),
        Some(ConflictPolicy::Rename)
    );
    assert!(harness.click("sftp-conflict-continue"));
    assert!(harness.dialog(&tab_id).is_none());
    assert_eq!(
        harness.state(&tab_id, |state| state.last_conflict_policy),
        Some(ConflictPolicy::Rename),
        "confirming remembers the chosen policy"
    );

    // Reopening preselects the remembered policy, and cancelling keeps it.
    harness.open_conflict(&tab_id, report);
    assert_eq!(
        harness.dialog(&tab_id).policy(),
        Some(ConflictPolicy::Rename)
    );
    harness.press("escape");
    assert!(harness.dialog(&tab_id).is_none());
    assert_eq!(
        harness.state(&tab_id, |state| state.last_conflict_policy),
        Some(ConflictPolicy::Rename),
        "cancelling never changes the remembered policy"
    );
}

#[cfg(test)]
#[path = "transfers_window_tests.rs"]
mod transfers;

#[cfg(test)]
#[path = "parity_window_tests.rs"]
mod parity;

#[cfg(test)]
#[path = "pointer_selection_window_tests.rs"]
mod pointer_selection_window;

#[cfg(test)]
#[path = "drag_out_tests.rs"]
mod drag_out_window;

#[cfg(test)]
#[path = "side_buttons_window_tests.rs"]
mod side_buttons_window;

#[gpui_kit::test]
fn dragging_a_column_divider_moves_weight_between_its_pair(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(
        START_DIR,
        vec![file(START_DIR, "a.txt", 1), file(START_DIR, "b.txt", 2)],
    );
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let before = harness
        .state(&tab_id, |state| state.column_widths.weights())
        .expect("the drawer state");
    let handle = harness
        .bounds("sftp-col-resizer-0")
        .expect("the first column ends in a divider");
    let start = handle.center();
    let end = gpui_kit::point(start.x - gpui_kit::px(40.0), start.y);

    harness
        .visual
        .update(|window, cx| window.drag(start, end, cx));
    harness.render();

    let after = harness
        .state(&tab_id, |state| state.column_widths.weights())
        .expect("the drawer state");
    assert!(
        after[0] < before[0],
        "the column left of the divider follows the drag: {before:?} -> {after:?}"
    );
    assert_eq!(
        &after[2..],
        &before[2..],
        "only the pair the divider separates moves"
    );
    let pair_moved = (after[0] + after[1]) - (before[0] + before[1]);
    assert!(
        pair_moved.abs() < 0.5,
        "the pair keeps the width they shared: {pair_moved}"
    );
    // The divider under the pointer follows it rather than lagging behind it.
    let dragged = harness
        .bounds("sftp-col-resizer-0")
        .expect("the divider is still laid out")
        .center();
    let travelled = f32::from(dragged.x) - f32::from(start.x);
    assert!(
        (travelled + 40.0).abs() < 8.0,
        "the divider moved {travelled} px for a 40 px drag"
    );

    // The release ended the drag, so a later move leaves the columns alone.
    harness.visual.simulate_mouse_move(
        gpui_kit::point(end.x + gpui_kit::px(120.0), end.y),
        None,
        Default::default(),
    );
    harness.render();
    assert_eq!(
        harness.state(&tab_id, |state| state.column_widths.weights()),
        Some(after)
    );
}

#[gpui_kit::test]
fn a_filter_or_the_selection_turns_the_last_column_into_the_summary(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(
        START_DIR,
        vec![
            file(START_DIR, "a.txt", 1),
            file(START_DIR, "b.txt", 2),
            file(START_DIR, "c.log", 3),
        ],
    );
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let summary = crate::sftp_drawer::table::SUMMARY_ID;
    assert!(harness.shown("sftp-sort-owner"));
    assert!(!harness.shown(summary));

    let controller = harness.controller();
    controller.set_search_query(&tab_id, "*.txt".to_owned());
    harness.render();
    assert_eq!(harness.names(&tab_id), ["a.txt", "b.txt"]);
    assert!(
        harness.shown(summary),
        "a filter shows how many rows it left"
    );
    assert!(
        !harness.shown("sftp-sort-owner"),
        "the summary takes the last column's place, so its title cannot sort"
    );

    // Selection mode counts every row the drawer holds.
    controller.set_search_query(&tab_id, String::new());
    controller.enter_selection_mode(&tab_id);
    harness.render();
    assert!(harness.shown(summary));
    assert!(!harness.shown("sftp-sort-owner"));
    assert_eq!(harness.names(&tab_id).len(), 3);
}

#[gpui_kit::test]
fn double_clicking_a_file_opens_the_remote_editor(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(
        START_DIR,
        vec![file(START_DIR, "notes.txt", 7), folder(START_DIR, "docs")],
    );
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let index = harness
        .row_index(&tab_id, "notes.txt")
        .expect("the file has a row");
    let center = harness
        .bounds(&format!("sftp-row-{index}"))
        .expect("the file's row is laid out")
        .center();

    // The click counter is what separates one click from two, and the
    // simulated click helpers always send one, so both presses are dispatched
    // by hand, the second one counted as the double click.
    harness.visual.update(|window, cx| {
        for click_count in 1..=2 {
            window.dispatch_event(
                gpui_kit::MouseDownEvent {
                    button: MouseButton::Left,
                    position: center,
                    modifiers: Default::default(),
                    click_count,
                    first_mouse: false,
                }
                .to_platform_input(),
                cx,
            );
            window.dispatch_event(
                gpui_kit::MouseUpEvent {
                    button: MouseButton::Left,
                    position: center,
                    modifiers: Default::default(),
                    click_count,
                }
                .to_platform_input(),
                cx,
            );
        }
        window.render_frame(cx);
    });
    harness.render();

    let editor = harness.read(|workspace, _| {
        workspace
            .remote_editors
            .active()
            .expect("the double-clicked file opened in an editor tab")
            .saved
            .clone()
    });
    assert_eq!(editor.tab_type, TabType::RemoteFileEditor);
    assert_eq!(
        editor
            .remote_file
            .as_ref()
            .and_then(|file| file.get("path"))
            .and_then(|value| value.as_str()),
        Some("/home/user/notes.txt")
    );
    assert!(harness.dialog(&tab_id).is_none());
}

#[gpui_kit::test]
fn the_shared_open_action_opens_or_focuses_one_editor_tab_per_identity_and_path(
    cx: &mut TestAppContext,
) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "app.log", 10)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let source_tab = harness.active_id();
    let session_tabs = harness.read(|workspace, _| workspace.tabs.len());
    assert_eq!(
        harness.read(|workspace, _| workspace.remote_editors.len()),
        0
    );

    assert!(harness.click_row(&tab_id, "app.log"));
    harness.open_remote_editor();
    let (first_id, first_saved_id, first) = harness.read(|workspace, _| {
        let editor = workspace
            .remote_editors
            .active()
            .expect("the file opened in an editor tab");
        (
            workspace.remote_editors.active_id(),
            editor.saved.id.clone(),
            editor.saved.clone(),
        )
    });
    assert_eq!(first.tab_type, TabType::RemoteFileEditor);
    assert_eq!(first.title, "app.log");
    let remote_file = first.remote_file.as_ref().expect("the file's metadata");
    assert_eq!(
        remote_file
            .get("sourceTabId")
            .and_then(|value| value.as_str()),
        Some(tab_id.as_str())
    );
    assert_eq!(
        remote_file.get("path").and_then(|value| value.as_str()),
        Some("/home/user/app.log")
    );
    assert_eq!(
        remote_file
            .get("connectionKey")
            .and_then(|value| value.as_str()),
        Some("target:user@sftp.example.invalid:22")
    );
    assert_eq!(
        harness.read(|workspace, _| workspace.tabs.len()),
        session_tabs,
        "an editor tab starts no PTY"
    );
    assert_eq!(
        harness.read(|workspace, _| workspace.tabs.active_id()),
        source_tab,
        "the source session stays the active session"
    );

    // The editor is a card of its own, and the content area shows it without
    // the source terminal behind it.
    let editor_id = first_id.expect("the editor has a workspace key");
    assert!(
        harness.shown(&format!("remote-editor-tab-{editor_id}")),
        "the editor has a card in the tab strip"
    );
    assert!(
        harness.shown("remote-editor-pane"),
        "the workspace shows the editor"
    );
    assert!(harness.shown("remote-editor-title"));
    assert!(harness.shown("remote-editor-path"));
    assert!(
        !harness.shown(&format!("workspace-pane-{source_tab}")),
        "the source terminal is not the content behind the editor"
    );

    // Opening the same file through the same identity focuses its tab.
    harness.open_remote_editor();
    assert_eq!(
        harness.read(|workspace, _| workspace.remote_editors.len()),
        1
    );
    let (again_id, again_saved_id) = harness.read(|workspace, _| {
        let editor = workspace
            .remote_editors
            .active()
            .expect("the same editor stays in front");
        (
            workspace.remote_editors.active_id(),
            editor.saved.id.clone(),
        )
    });
    assert_eq!(again_id, Some(editor_id));
    assert_eq!(again_saved_id, first_saved_id);
    assert_eq!(
        harness.read(|workspace, _| workspace.tabs.len()),
        session_tabs
    );

    // Selecting the source card gives the content area back to its terminal;
    // the editor card stays in the strip.
    assert!(harness.click(&format!("session-tab-{source_tab}")));
    assert_eq!(
        harness.read(|workspace, _| workspace.remote_editors.active_id()),
        None,
        "a session in front clears the editor's active state"
    );
    assert!(harness.shown(&format!("workspace-pane-{source_tab}")));
    assert!(!harness.shown("remote-editor-pane"));
    assert!(
        harness.shown(&format!("remote-editor-tab-{editor_id}")),
        "switching away leaves the editor card in the strip"
    );

    // Selecting the editor card takes the content area back.
    assert!(harness.click(&format!("remote-editor-tab-{editor_id}")));
    assert_eq!(
        harness.read(|workspace, _| workspace.remote_editors.active_id()),
        Some(editor_id)
    );
    assert!(harness.shown(&format!("workspace-remote-editor-{editor_id}")));
    assert!(harness.shown("remote-editor-pane"));
    assert!(!harness.shown(&format!("workspace-pane-{source_tab}")));
    assert_eq!(
        harness.read(|workspace, _| workspace.tabs.len()),
        session_tabs,
        "switching never starts or drops a session"
    );

    // The same path opened as root is another file, so it gets another tab.
    let controller = harness.controller();
    assert!(controller.toggle_sudo_mode(&tab_id, ssh_options()));
    harness.wait_until("the drawer to work as root", |harness| {
        harness
            .state(&tab_id, |state| state.sudo_mode && !state.loading)
            .unwrap_or(false)
    });
    harness.open_remote_editor();
    assert_eq!(
        harness.read(|workspace, _| workspace.remote_editors.len()),
        2
    );
    let root = harness.read(|workspace, _| {
        workspace
            .remote_editors
            .active()
            .expect("the root editor is in front")
            .saved
            .clone()
    });
    assert!(
        harness.active_editor_as_root(),
        "the same path opened through sudo is edited as root"
    );
    assert_eq!(root.tab_type, TabType::RemoteFileEditor);
    assert_eq!(
        root.remote_file
            .as_ref()
            .and_then(|file| file.get("connectionKey"))
            .and_then(|value| value.as_str()),
        Some("target:user@sftp.example.invalid:22:sudo")
    );
    assert_ne!(root.id, first_saved_id);
}

impl Harness<'_> {
    /// The caret offset the editor `id` holds.
    fn editor_cursor(&mut self, id: usize) -> usize {
        self.read(|workspace, cx| {
            workspace
                .remote_editors
                .get(id)
                .expect("the editor exists")
                .view
                .read(cx)
                .editor()
                .read(cx)
                .cursor()
        })
    }

    /// The selection range the editor `id` holds, as UTF-8 byte offsets.
    fn editor_selected_range(&mut self, id: usize) -> std::ops::Range<usize> {
        self.read(|workspace, cx| {
            workspace
                .remote_editors
                .get(id)
                .expect("the editor exists")
                .view
                .read(cx)
                .editor()
                .read(cx)
                .selected_range()
        })
    }

    /// Whether the editor `id` holds the keyboard.
    fn editor_focused(&mut self, id: usize) -> bool {
        let workspace = self.workspace.clone();
        self.visual.update(|window, cx| {
            let editor = workspace
                .read(cx)
                .remote_editors
                .get(id)
                .expect("the editor exists")
                .view
                .read(cx)
                .editor()
                .clone();
            editor.read(cx).focus_handle(cx).is_focused(window)
        })
    }

    /// Whether the remote editor in front reads and saves its file as root.
    fn active_editor_as_root(&mut self) -> bool {
        self.read(|workspace, cx| {
            workspace
                .remote_editors
                .active()
                .expect("the editor is in front")
                .view
                .read(cx)
                .as_root()
        })
    }

    /// The second header line of the remote editor in front.
    fn editor_subtitle(&mut self) -> Option<String> {
        self.read(|workspace, cx| {
            workspace
                .remote_editors
                .active()
                .map(|entry| entry.view.read(cx).subtitle())
        })
    }

    /// The header's file name of the remote editor in front.
    fn editor_header_title(&mut self) -> Option<String> {
        self.read(|workspace, cx| {
            workspace
                .remote_editors
                .active()
                .map(|entry| entry.view.read(cx).header_title())
        })
    }

    /// The Save button's tooltip of the remote editor in front.
    fn editor_save_tooltip(&mut self) -> Option<String> {
        self.read(|workspace, cx| {
            workspace
                .remote_editors
                .active()
                .map(|entry| entry.view.read(cx).save_tooltip(cx))
        })
    }

    /// The root badge's label and tooltip of the remote editor in front.
    fn editor_root_badge(&mut self) -> Option<(String, String)> {
        self.read(|workspace, cx| {
            workspace
                .remote_editors
                .active()
                .and_then(|entry| entry.view.read(cx).root_badge_labels(cx))
        })
    }

    /// Whether the remote editor in front has its own search panel open.
    fn editor_search_open(&mut self) -> Option<bool> {
        self.read(|workspace, cx| {
            workspace
                .remote_editors
                .active()
                .map(|entry| entry.view.read(cx).editor().read(cx).search_session().open)
        })
    }

    /// Whether the session card `tab` still has its own search bar open.
    fn session_search_open(&mut self, tab: usize) -> bool {
        self.read(|workspace, cx| {
            workspace
                .tabs
                .get(tab)
                .and_then(|entry| entry.search_bar.as_ref())
                .is_some_and(|bar| bar.read(cx).is_open())
        })
    }

    /// The window's toast stack, newest first.
    fn toasts(&mut self) -> Vec<ToastEntry> {
        self.read(|workspace, cx| workspace.ui.toast_center.read(cx).entries().to_vec())
    }
}

/// Opens `name` through the drawer's shared action and waits until its text
/// has loaded into the editor tab in front.
fn open_editor(
    harness: &mut Harness<'_>,
    tab_id: &str,
    source: usize,
    name: &str,
    content: &str,
) -> usize {
    harness.editor.set_content(content);
    // The drawer paints inside the session's pane, so the file's row can only
    // be clicked after the session is back in front.
    if harness.read(|workspace, _| workspace.remote_editor_in_front()) {
        assert!(harness.click(&format!("session-tab-{source}")));
    }
    assert!(harness.click_row(tab_id, name));
    harness.open_remote_editor();
    harness.wait_editor_loaded();
    harness.read(|workspace, _| {
        workspace
            .remote_editors
            .active_id()
            .expect("the file opened in an editor tab")
    })
}

#[gpui_kit::test]
fn a_remote_editor_tab_shows_the_file_it_loaded_and_typing_marks_it_dirty(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 7)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let source = harness.active_id();
    let content = "first line\nsecond line\n";
    let id = open_editor(&mut harness, &tab_id, source, "notes.txt", content);

    assert_eq!(harness.editor.loads(), ["/home/user/notes.txt"]);
    assert_eq!(
        harness.editor_state().map(|state| state.content),
        Some(content.to_owned()),
        "the file's text is what the tab keeps"
    );
    assert_eq!(
        harness.editor_value().as_deref(),
        Some(content),
        "the code editor shows the text the tab loaded"
    );
    assert!(harness.shown("remote-editor-pane"));
    assert!(harness.shown("remote-editor-editor"));
    assert!(harness.shown(&format!("remote-editor-tab-{id}")));
    assert!(
        harness.shown(&format!("close-remote-editor-tab-{id}")),
        "the editor card carries its own close button"
    );
    assert!(!harness.editor_state().is_some_and(|state| state.is_dirty()));

    assert!(harness.click("remote-editor-editor"));
    harness.type_text("x");
    assert!(
        harness.editor_state().is_some_and(|state| state.is_dirty()),
        "typing raises the unsaved marker without a save"
    );
    assert!(
        harness
            .editor_value()
            .is_some_and(|value| value.contains('x'))
    );
    assert!(harness.shown(&format!("remote-editor-dirty-{id}")));
}

#[gpui_kit::test]
fn a_remote_editor_keeps_its_canonical_tab_metadata_in_step_with_its_text(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 7)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let source = harness.active_id();
    let content = "original\n";
    let id = open_editor(&mut harness, &tab_id, source, "notes.txt", content);

    // A load names the file and its version in the canonical tab, and keeps
    // the source session and connection the tab was opened with.
    let loaded = harness.saved_editor(id);
    assert_eq!(loaded.title, "notes.txt");
    assert_eq!(loaded.is_modified, Some(false));
    let remote_file = loaded
        .remote_file
        .clone()
        .expect("the tab carries the file's metadata");
    assert_eq!(
        remote_file.get("path").and_then(|value| value.as_str()),
        Some("/home/user/notes.txt")
    );
    assert_eq!(
        remote_file.get("fileName").and_then(|value| value.as_str()),
        Some("notes.txt")
    );
    assert_eq!(
        remote_file
            .get("modifiedAt")
            .and_then(|value| value.as_i64()),
        Some(1_700_000_000_000)
    );
    assert_eq!(
        remote_file.get("size").and_then(|value| value.as_u64()),
        Some(content.len() as u64)
    );
    assert_eq!(
        remote_file
            .get("sourceTabId")
            .and_then(|value| value.as_str()),
        Some(tab_id.as_str())
    );
    assert_eq!(
        remote_file
            .get("connectionKey")
            .and_then(|value| value.as_str()),
        Some("target:user@sftp.example.invalid:22")
    );

    // Typing marks the canonical tab modified, and leaves the size the
    // server reported alone.
    assert!(harness.click("remote-editor-editor"));
    harness.type_text("x");
    let edited = harness.saved_editor(id);
    assert_eq!(edited.is_modified, Some(true));
    assert_eq!(
        edited
            .remote_file
            .as_ref()
            .and_then(|file| file.get("size"))
            .and_then(|value| value.as_u64()),
        Some(content.len() as u64),
        "typing does not invent a size for the remote file"
    );
    let typed = harness
        .editor_state()
        .expect("the editor tab is open")
        .content;
    assert_ne!(typed, content);

    // The save moves the version to the one the server wrote and clears the
    // marker, because what the tab holds is now what the server holds.
    let save = harness.chord(KeymapActionId::EditorSave);
    harness.press(&save);
    harness.wait_until("the save's answer", |harness| {
        harness.read(|workspace, cx| {
            workspace
                .remote_editors
                .get(id)
                .is_some_and(|entry| !entry.view.read(cx).state().saving)
        })
    });
    assert_eq!(harness.editor.saves().len(), 1);
    let saved = harness.saved_editor(id);
    assert_eq!(saved.title, "notes.txt");
    assert_eq!(saved.is_modified, Some(false));
    let remote_file = saved
        .remote_file
        .clone()
        .expect("the tab keeps the file's metadata");
    assert_eq!(
        remote_file
            .get("modifiedAt")
            .and_then(|value| value.as_i64()),
        Some(1_700_000_000_001),
        "the save's answer is the file's new time"
    );
    assert_eq!(
        remote_file.get("size").and_then(|value| value.as_u64()),
        Some(typed.len() as u64),
        "the save's answer is the written text's length"
    );
    assert_eq!(
        remote_file
            .get("sourceTabId")
            .and_then(|value| value.as_str()),
        Some(tab_id.as_str()),
        "a save leaves the source session alone"
    );
    assert_eq!(
        remote_file
            .get("connectionKey")
            .and_then(|value| value.as_str()),
        Some("target:user@sftp.example.invalid:22"),
        "a save leaves the connection identity alone"
    );
}

#[gpui_kit::test]
fn switching_between_a_session_and_a_remote_editor_keeps_its_text(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 7)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let source = harness.active_id();
    let id = open_editor(&mut harness, &tab_id, source, "notes.txt", "original\n");

    assert!(harness.click("remote-editor-editor"));
    harness.type_text("typed");
    let typed = harness
        .editor_state()
        .expect("the editor tab is open")
        .content;
    assert_ne!(typed, "original\n");

    assert!(harness.click(&format!("session-tab-{source}")));
    assert_eq!(
        harness.read(|workspace, _| workspace.remote_editors.active_id()),
        None,
        "a session in front clears the editor's active state"
    );
    assert!(harness.shown(&format!("workspace-pane-{source}")));
    assert_eq!(
        harness.read(|workspace, cx| {
            workspace
                .remote_editors
                .get(id)
                .expect("the editor card stays in the strip")
                .view
                .read(cx)
                .state()
                .content
                .clone()
        }),
        typed,
        "the tab keeps its text while another tab is in front"
    );

    assert!(harness.click(&format!("remote-editor-tab-{id}")));
    assert!(harness.shown("remote-editor-pane"));
    assert_eq!(harness.editor_value(), Some(typed));
}

#[gpui_kit::test]
fn switching_to_the_source_session_and_back_keeps_the_remote_editor_caret(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 7)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let source = harness.active_id();
    let content = "first line\nsecond line\n";
    let id = open_editor(&mut harness, &tab_id, source, "notes.txt", content);
    assert_eq!(harness.editor_value().as_deref(), Some(content));

    // Give the editor the keyboard and move the caret off the file's start,
    // so leaving and returning would show a reset caret.
    assert!(harness.click("remote-editor-editor"));
    assert!(harness.editor_focused(id));
    harness.press("end");
    let caret = harness.editor_selected_range(id);
    assert_eq!(caret.start, caret.end, "the caret is collapsed");
    assert!(caret.start > 0, "the caret moved off the file's start");

    // The source session in front takes the keyboard away; its own tab is the
    // one the editor was opened from.
    assert!(harness.click(&format!("session-tab-{source}")));
    assert_eq!(
        harness.read(|workspace, _| workspace.remote_editors.active_id()),
        None
    );
    assert!(harness.shown(&format!("workspace-pane-{source}")));

    // Coming back gives the editor the keyboard with the same caret and the
    // same text, and reads nothing from the server again.
    assert!(harness.click(&format!("remote-editor-tab-{id}")));
    assert!(harness.editor_focused(id));
    assert!(harness.shown("remote-editor-pane"));
    assert_eq!(harness.editor_selected_range(id), caret);
    assert_eq!(harness.editor_value().as_deref(), Some(content));
    assert_eq!(
        harness.editor.loads(),
        ["/home/user/notes.txt"],
        "switching never reads the file again"
    );
}

#[gpui_kit::test]
fn opening_a_new_session_from_a_remote_editor_switches_back_with_its_draft(
    cx: &mut TestAppContext,
) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 7)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let source = harness.active_id();
    let sessions = harness.read(|workspace, _| workspace.tabs.len());
    let source_session = harness.binding(source).session();
    let id = open_editor(&mut harness, &tab_id, source, "notes.txt", "original\n");

    assert!(harness.click("remote-editor-editor"));
    harness.type_text("draft");
    let draft = harness
        .editor_state()
        .expect("the editor tab is open")
        .content;
    let cursor = harness.editor_cursor(id);

    // Opening a normal local session takes the content area and the keyboard
    // away from the editor, without closing the session it came from.
    let new_session = harness.chord(KeymapActionId::WorkspaceNewTab);
    harness.press(&new_session);
    let opened = harness.active_id();
    assert_ne!(opened, source, "the new local session is in front");
    assert_eq!(
        harness.read(|workspace, _| workspace.remote_editors.active_id()),
        None,
        "the new session deactivates the editor"
    );
    assert!(!harness.read(|workspace, _| workspace.remote_editor_in_front()));
    assert!(harness.shown(&format!("workspace-pane-{opened}")));
    assert!(!harness.shown("remote-editor-pane"));
    assert!(harness.pane_focused(opened));
    assert_eq!(
        harness.read(|workspace, _| workspace.tabs.len()),
        sessions + 1
    );
    let still_source = harness.binding(source).session();
    assert_eq!(
        source_session.as_ref().map(Arc::as_ptr),
        still_source.as_ref().map(Arc::as_ptr),
        "the source session stays the same live one"
    );
    assert!(
        still_source.is_some_and(|session| !session.is_visible()),
        "the source session is suspended, not closed"
    );
    assert_eq!(
        harness.read(|workspace, cx| {
            workspace
                .remote_editors
                .get(id)
                .expect("the editor card stays in the strip")
                .view
                .read(cx)
                .state()
                .content
                .clone()
        }),
        draft,
        "the editor keeps its draft while the new session is in front"
    );

    // Coming back gives the editor the keyboard again with the same draft and
    // caret, and leaves the session that was opened behind it alone.
    assert!(harness.click(&format!("remote-editor-tab-{id}")));
    assert_eq!(
        harness.read(|workspace, _| workspace.remote_editors.active_id()),
        Some(id)
    );
    assert!(harness.shown("remote-editor-pane"));
    assert!(!harness.shown(&format!("workspace-pane-{opened}")));
    assert!(harness.editor_focused(id));
    assert_eq!(harness.editor_value().as_deref(), Some(draft.as_str()));
    assert_eq!(harness.editor_cursor(id), cursor);
    assert_eq!(
        harness.read(|workspace, _| workspace.tabs.len()),
        sessions + 1
    );
    let after_source = harness.binding(source).session();
    assert_eq!(
        source_session.as_ref().map(Arc::as_ptr),
        after_source.as_ref().map(Arc::as_ptr),
        "switching back never restarts the source PTY"
    );
}

#[gpui_kit::test]
fn the_tab_chords_walk_between_a_remote_editor_and_its_source(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 7)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let source = harness.active_id();
    let sessions = harness.read(|workspace, _| workspace.tabs.len());
    let id = open_editor(&mut harness, &tab_id, source, "notes.txt", "original\n");
    assert!(harness.click("remote-editor-editor"));
    let next = harness.chord(KeymapActionId::TabsNext);
    let prev = harness.chord(KeymapActionId::TabsPrev);

    // Forward leaves the editor for the session it was opened from.
    harness.press(&next);
    assert_eq!(
        harness.read(|workspace, _| workspace.remote_editors.active_id()),
        None
    );
    assert_eq!(
        harness.read(|workspace, _| workspace.tabs.active_id()),
        source,
        "the editor's source session is the next tab"
    );
    assert!(harness.shown(&format!("workspace-pane-{source}")));

    // Forward again comes back to the same editor card.
    harness.press(&next);
    assert_eq!(
        harness.read(|workspace, _| workspace.remote_editors.active_id()),
        Some(id)
    );
    assert!(harness.shown("remote-editor-editor"));

    // Backward takes the same step in the other direction.
    harness.press(&prev);
    assert_eq!(
        harness.read(|workspace, _| workspace.remote_editors.active_id()),
        None
    );
    assert!(harness.shown(&format!("workspace-pane-{source}")));
    harness.press(&prev);
    assert_eq!(
        harness.read(|workspace, _| workspace.remote_editors.active_id()),
        Some(id)
    );
    assert!(harness.shown("remote-editor-editor"));

    // Walking the strip opens, closes and replaces no tab, and the editor
    // keeps the text it loaded.
    assert_eq!(harness.read(|workspace, _| workspace.tabs.len()), sessions);
    assert_eq!(
        harness.read(|workspace, _| workspace.remote_editors.len()),
        1
    );
    assert_eq!(harness.editor_value().as_deref(), Some("original\n"));
}

#[gpui_kit::test]
fn re_naming_the_dirty_editor_flashes_only_its_card_and_keeps_the_text(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 7)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let source = harness.active_id();
    let id = open_editor(&mut harness, &tab_id, source, "notes.txt", "original\n");
    assert!(harness.click("remote-editor-editor"));
    harness.type_text("dirty");
    let typed = harness
        .editor_state()
        .expect("the editor tab is open")
        .content;
    assert_ne!(typed, "original\n");
    assert!(harness.editor_state().is_some_and(|state| state.is_dirty()));

    // One session card precedes the editor, so the editor's own number key is
    // position two. Only repeating it while it is in front flashes it.
    let session_chord = nth_tab_chord(1);
    let editor_chord = nth_tab_chord(2);

    harness.press(&session_chord);
    assert_eq!(
        harness.read(|workspace, _| workspace.remote_editors.active_id()),
        None,
        "the source session takes the content area"
    );
    assert_eq!(
        harness.press_and_read(&editor_chord, |workspace| workspace.nudge),
        None,
        "the first switch to the editor is not a re-selection"
    );
    assert_eq!(
        harness.read(|workspace, _| workspace.remote_editors.active_id()),
        Some(id)
    );
    assert_eq!(harness.editor_value(), Some(typed.clone()));
    assert!(harness.editor_state().is_some_and(|state| state.is_dirty()));
    assert!(
        !harness.shown(&editor_flash_id(id)),
        "a switch paints no flash"
    );

    // Naming the editor that is already in front is the repeat the user
    // asked for, and it flashes that editor card alone.
    assert_eq!(
        harness.press_and_read(&editor_chord, |workspace| {
            workspace.nudge.map(|(tab, _)| tab)
        }),
        Some(FrontTab::RemoteEditor(id)),
        "a repeated chord flashes the editor in front"
    );
    let flash = harness
        .bounds(&editor_flash_id(id))
        .expect("the editor card paints the nudge flash");
    let card = harness
        .bounds(&format!("remote-editor-tab-{id}"))
        .expect("the editor card stays in the strip");
    assert!(
        card.contains(&flash.center()),
        "the nudge flash is painted on the editor card"
    );
    assert!(
        !harness.shown("tab-nudge-flash"),
        "no page tab paints the editor's flash"
    );
    assert_eq!(harness.editor_value(), Some(typed.clone()));
    assert!(harness.editor_state().is_some_and(|state| state.is_dirty()));

    // Leaving the editor clears the flash at the transition, so coming back
    // before it would have expired does not replay the old feedback.
    assert_eq!(
        harness.press_and_read(&session_chord, |workspace| {
            workspace.nudge.map(|(tab, _)| tab)
        }),
        None,
        "switching away clears the editor's feedback"
    );
    assert_eq!(
        harness.press_and_read(&editor_chord, |workspace| {
            workspace.nudge.map(|(tab, _)| tab)
        }),
        None,
        "returning to the editor does not replay the old feedback"
    );
    assert_eq!(
        harness.read(|workspace, _| workspace.remote_editors.active_id()),
        Some(id)
    );
    assert_eq!(harness.editor_value(), Some(typed.clone()));
    assert!(harness.editor_state().is_some_and(|state| state.is_dirty()));
    assert!(!harness.shown(&editor_flash_id(id)));

    // Closing the flashing tab drops the feedback with it instead of leaving
    // it to paint on the session that comes back.
    harness.press(&editor_chord);
    let close = harness.chord(KeymapActionId::TabsCloseActive);
    harness.press(&close);
    assert!(harness.shown("remote-editor-close-guard"));
    assert!(harness.click("remote-editor-close-discard"));
    assert_eq!(
        harness.read(|workspace, _| workspace.remote_editors.len()),
        0
    );
    assert_eq!(
        harness.read(|workspace, _| workspace.nudge),
        None,
        "closing the flashing tab clears its feedback"
    );
}

#[gpui_kit::test]
fn clicking_the_active_dirty_editor_flashes_without_reloading_or_losing_the_caret(
    cx: &mut TestAppContext,
) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 7)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let source = harness.active_id();
    let content = "original text";
    let id = open_editor(&mut harness, &tab_id, source, "notes.txt", content);
    assert_eq!(harness.editor.loads(), ["/home/user/notes.txt"]);

    // Put the caret at the end and type, so the click has both a caret and an
    // unsaved draft to preserve.
    assert!(harness.click("remote-editor-editor"));
    assert!(harness.editor_focused(id));
    harness.press("end");
    harness.type_text(" kept");
    let typed = harness.editor_value().expect("the editor tab is in front");
    let caret = harness.editor_selected_range(id);
    assert_eq!(caret.start, caret.end);
    assert_eq!(caret.start, typed.len());
    assert!(harness.editor_state().is_some_and(|state| state.is_dirty()));
    assert_eq!(harness.editor.loads(), ["/home/user/notes.txt"]);

    // A primary click on the card already in front flashes it and changes
    // nothing else.
    let observed = harness.click_and_read(&format!("remote-editor-tab-{id}"), |workspace| {
        workspace.nudge.map(|(tab, _)| tab)
    });
    assert_eq!(observed, Some(Some(FrontTab::RemoteEditor(id))));
    assert!(harness.editor_focused(id), "the editor keeps the keyboard");
    assert_eq!(harness.editor_selected_range(id), caret);
    assert_eq!(harness.editor_value(), Some(typed.clone()));
    assert!(harness.editor_state().is_some_and(|state| state.is_dirty()));
    assert!(!harness.shown("remote-editor-close-guard"));
    assert_eq!(
        harness.editor.loads(),
        ["/home/user/notes.txt"],
        "clicking the active editor never reads the file again"
    );

    // Typing after the repeat click still goes into the editor at the caret.
    harness.type_text("!");
    let extended = format!("{typed}!");
    assert_eq!(harness.editor_value(), Some(extended.clone()));
    let extended_caret = harness.editor_selected_range(id);
    assert_eq!(extended_caret.start, caret.start + 1);
    assert!(harness.editor_state().is_some_and(|state| state.is_dirty()));
    assert_eq!(harness.editor.loads(), ["/home/user/notes.txt"]);

    // The first click on another card still follows the ordinary selection
    // route, and returning to the editor keeps the draft and caret.
    assert!(harness.click(&format!("session-tab-{source}")));
    assert_eq!(
        harness.read(|workspace, _| workspace.remote_editors.active_id()),
        None
    );
    assert!(harness.shown(&format!("workspace-pane-{source}")));
    assert!(harness.click(&format!("remote-editor-tab-{id}")));
    assert_eq!(
        harness.read(|workspace, _| workspace.remote_editors.active_id()),
        Some(id)
    );
    assert_eq!(harness.editor_value(), Some(extended.clone()));
    assert_eq!(harness.editor_selected_range(id), extended_caret);
    assert_eq!(harness.editor.loads(), ["/home/user/notes.txt"]);

    // The dirty close guard is still the only way this tab leaves.
    let close = harness.chord(KeymapActionId::TabsCloseActive);
    harness.press(&close);
    assert!(harness.shown("remote-editor-close-guard"));
    assert_eq!(
        harness.read(|workspace, _| workspace.remote_editors.len()),
        1
    );
    assert!(harness.editor_state().is_some_and(|state| state.is_dirty()));
}

#[gpui_kit::test]
fn the_save_chord_writes_the_remote_editor_in_front_and_leaves_it_editable(
    cx: &mut TestAppContext,
) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 7)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let source = harness.active_id();
    let id = open_editor(&mut harness, &tab_id, source, "notes.txt", "original\n");

    assert!(harness.click("remote-editor-editor"));
    harness.type_text("edited");
    let content = harness
        .editor_state()
        .expect("the editor tab is open")
        .content;
    let save = harness.chord(KeymapActionId::EditorSave);
    harness.press(&save);
    harness.wait_until("the save's answer", |harness| {
        harness.read(|workspace, cx| {
            workspace
                .remote_editors
                .get(id)
                .is_some_and(|entry| !entry.view.read(cx).state().saving)
        })
    });

    let saves = harness.editor.saves();
    assert_eq!(saves.len(), 1, "the chord ran exactly one save");
    assert_eq!(saves[0].tab_id, tab_id);
    assert_eq!(saves[0].path, "/home/user/notes.txt");
    assert_eq!(saves[0].content, content);
    assert!(
        !harness.editor_state().is_some_and(|state| state.is_dirty()),
        "the written text is what the server now holds"
    );

    // The tab stays open and editable after the answer.
    assert!(harness.shown("remote-editor-editor"));
    harness.type_text("!");
    assert!(harness.editor_state().is_some_and(|state| state.is_dirty()));
    let close = harness.chord(KeymapActionId::TabsCloseActive);
    harness.press(&close);
    assert!(
        harness.shown("remote-editor-close-guard"),
        "the new change asks before it is dropped"
    );
}

#[gpui_kit::test]
fn a_failed_remote_editor_reload_keeps_the_typed_text_and_its_dirty_marker(
    cx: &mut TestAppContext,
) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 7)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let source = harness.active_id();
    let id = open_editor(&mut harness, &tab_id, source, "notes.txt", "original\n");
    assert_eq!(
        harness.editor.loads(),
        ["/home/user/notes.txt"],
        "the first load succeeded"
    );

    // The loaded text is what a failed reload must keep, together with the
    // unsaved marker the typing raised.
    assert!(harness.click("remote-editor-editor"));
    harness.type_text("unsaved");
    let typed = harness
        .editor_state()
        .expect("the editor tab is open")
        .content;
    assert_ne!(typed, "original\n");
    assert!(harness.editor_state().is_some_and(|state| state.is_dirty()));

    let message = "Permission denied";
    harness
        .editor
        .fail_loads(message, EditorFailureScope::Every);
    assert!(harness.click("remote-editor-reload"));
    harness.wait_until("the failed reload's answer", |harness| {
        harness.read(|workspace, cx| {
            workspace.remote_editors.active().is_some_and(|entry| {
                let view = entry.view.read(cx);
                !view.is_loading() && view.state().error.is_some()
            })
        })
    });

    assert_eq!(
        harness.editor.loads(),
        ["/home/user/notes.txt", "/home/user/notes.txt"],
        "the reload read the file again"
    );
    let state = harness.editor_state().expect("the editor tab stays open");
    assert_eq!(state.content, typed, "the failed reload keeps the draft");
    assert!(state.is_dirty(), "the draft is still unsaved");
    assert_eq!(state.error.as_deref(), Some(message));
    assert_eq!(harness.editor_value().as_deref(), Some(typed.as_str()));
    assert!(harness.shown("remote-editor-error"));
    assert!(harness.shown("remote-editor-pane"));
    assert!(harness.shown(&format!("remote-editor-tab-{id}")));
    assert_eq!(
        harness.read(|workspace, _| workspace.remote_editors.len()),
        1,
        "the editor tab stays open"
    );
    assert_eq!(harness.saved_editor(id).is_modified, Some(true));
}

#[gpui_kit::test]
fn a_failed_remote_editor_save_keeps_the_text_and_a_later_save_writes_it(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 7)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let source = harness.active_id();
    let id = open_editor(&mut harness, &tab_id, source, "notes.txt", "original\n");

    assert!(harness.click("remote-editor-editor"));
    harness.type_text("edited");
    let typed = harness
        .editor_state()
        .expect("the editor tab is open")
        .content;
    assert_ne!(typed, "original\n");
    assert_eq!(harness.saved_editor(id).is_modified, Some(true));

    // One save fails; the retry must write the same unsaved text.
    let message = "The remote disk is full";
    harness.editor.fail_saves(message, EditorFailureScope::Next);
    let save = harness.chord(KeymapActionId::EditorSave);
    harness.press(&save);
    harness.wait_until("the failed save's answer", |harness| {
        harness.read(|workspace, cx| {
            workspace.remote_editors.get(id).is_some_and(|entry| {
                let view = entry.view.read(cx);
                !view.state().saving && view.state().error.is_some()
            })
        })
    });

    let state = harness.editor_state().expect("the editor tab stays open");
    assert_eq!(state.content, typed, "a failed save keeps the draft");
    assert!(state.is_dirty(), "the failed save leaves the text unsaved");
    assert_eq!(state.error.as_deref(), Some(message));
    assert_eq!(harness.editor_value().as_deref(), Some(typed.as_str()));
    assert!(harness.shown("remote-editor-error"));
    let saves = harness.editor.saves();
    assert_eq!(saves.len(), 1, "the first chord ran one save");
    assert_eq!(saves[0].content, typed);
    assert_eq!(harness.saved_editor(id).is_modified, Some(true));

    // The failure answered one save only, so the next one writes the same
    // text and clears both the error and the unsaved marker.
    harness.press(&save);
    harness.wait_until("the retried save's answer", |harness| {
        harness.read(|workspace, cx| {
            workspace.remote_editors.get(id).is_some_and(|entry| {
                let state = entry.view.read(cx).state();
                !state.saving && !state.is_dirty()
            })
        })
    });

    let state = harness.editor_state().expect("the editor tab stays open");
    assert_eq!(state.content, typed, "the retry wrote the same text");
    assert!(!state.is_dirty());
    assert_eq!(state.error, None, "a successful save clears the error");
    assert!(!harness.shown("remote-editor-error"));
    let saves = harness.editor.saves();
    assert_eq!(saves.len(), 2, "the retry ran a second save");
    assert_eq!(saves[1].content, typed);
    assert_eq!(harness.saved_editor(id).is_modified, Some(false));
}

#[gpui_kit::test]
fn closing_a_clean_remote_editor_switches_to_its_neighbour_or_its_source(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(
        START_DIR,
        vec![file(START_DIR, "a.txt", 1), file(START_DIR, "b.txt", 2)],
    );
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let source = harness.active_id();
    let sessions = harness.read(|workspace, _| workspace.tabs.len());
    let session = harness.binding(source).session();
    let first = open_editor(&mut harness, &tab_id, source, "a.txt", "a\n");
    let second = open_editor(&mut harness, &tab_id, source, "b.txt", "b\n");
    assert_eq!(
        harness.read(|workspace, _| workspace.remote_editors.active_id()),
        Some(second)
    );

    // The active card's own close button removes a clean tab and puts its
    // neighbour in front.
    assert!(harness.click(&format!("close-remote-editor-tab-{second}")));
    assert_eq!(
        harness.read(|workspace, _| workspace.remote_editors.active_id()),
        Some(first)
    );
    assert!(harness.shown("remote-editor-pane"));
    assert_eq!(
        harness.editor_state().map(|state| state.file_name),
        Some("a.txt".to_owned())
    );

    // Closing the last editor returns the content area to its source session.
    let close = harness.chord(KeymapActionId::TabsCloseActive);
    harness.press(&close);
    assert_eq!(
        harness.read(|workspace, _| workspace.remote_editors.len()),
        0
    );
    assert!(!harness.read(|workspace, _| workspace.remote_editor_in_front()));
    assert!(harness.shown(&format!("workspace-pane-{source}")));
    assert!(!harness.shown("remote-editor-pane"));
    assert!(
        !harness.shown("remote-editor-close-guard"),
        "a clean tab never asks"
    );

    // No PTY was started, dropped or replaced by either close.
    assert_eq!(harness.read(|workspace, _| workspace.tabs.len()), sessions);
    let after = harness.binding(source).session();
    assert_eq!(
        session.as_ref().map(Arc::as_ptr),
        after.as_ref().map(Arc::as_ptr),
        "the source session is the same live one"
    );
}

#[gpui_kit::test]
fn closing_a_dirty_remote_editor_asks_before_it_drops_the_text(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 7)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let source = harness.active_id();
    let sessions = harness.read(|workspace, _| workspace.tabs.len());
    let session = harness.binding(source).session();
    let id = open_editor(&mut harness, &tab_id, source, "notes.txt", "original\n");
    assert!(harness.click("remote-editor-editor"));
    harness.type_text("unsaved");
    let close = harness.chord(KeymapActionId::TabsCloseActive);

    // The close chord asks instead of closing the session behind the editor.
    harness.press(&close);
    assert_eq!(
        harness.read(|workspace, _| workspace.remote_editors.len()),
        1,
        "the dirty editor stays open"
    );
    assert!(harness.shown("remote-editor-close-guard"));
    assert!(
        harness.read(|workspace, cx| {
            workspace
                .remote_editors
                .get(id)
                .expect("the editor stays open")
                .view
                .read(cx)
                .state()
                .confirm_close
        }),
        "the tab records that it is waiting for an answer"
    );

    // Keep drops the question and leaves the text untouched.
    assert!(harness.click("remote-editor-close-keep"));
    assert!(!harness.shown("remote-editor-close-guard"));
    assert_eq!(
        harness.read(|workspace, _| workspace.remote_editors.len()),
        1
    );
    assert!(harness.editor_state().is_some_and(|state| state.is_dirty()));

    // Discard removes the tab and returns to the source session.
    harness.press(&close);
    assert!(harness.shown("remote-editor-close-guard"));
    assert!(harness.click("remote-editor-close-discard"));
    assert_eq!(
        harness.read(|workspace, _| workspace.remote_editors.len()),
        0
    );
    assert!(!harness.read(|workspace, _| workspace.remote_editor_in_front()));
    assert!(harness.shown(&format!("workspace-pane-{source}")));
    assert_eq!(harness.read(|workspace, _| workspace.tabs.len()), sessions);
    let after = harness.binding(source).session();
    assert_eq!(
        session.as_ref().map(Arc::as_ptr),
        after.as_ref().map(Arc::as_ptr),
        "closing an editor never touches the source PTY"
    );
}

#[gpui_kit::test]
fn a_dirty_remote_editor_is_named_in_the_quit_blockers(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(
        START_DIR,
        vec![file(START_DIR, "a.txt", 1), file(START_DIR, "b.txt", 2)],
    );
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let source = harness.active_id();
    open_editor(&mut harness, &tab_id, source, "a.txt", "a\n");
    assert!(harness.click("remote-editor-editor"));
    harness.type_text("unsaved");
    open_editor(&mut harness, &tab_id, source, "b.txt", "b\n");

    let blockers = harness.read(|workspace, cx| workspace.background_context(cx).unuploaded_files);
    assert!(
        blockers.contains(&"a.txt".to_owned()),
        "a dirty editor tab is a quit blocker, got {blockers:?}"
    );
    assert!(
        !blockers.contains(&"b.txt".to_owned()),
        "a clean editor tab is not a quit blocker, got {blockers:?}"
    );
}

// --- Header, toast, size and search parity --------------------------------

/// The chord the code editor's own search panel listens for.
fn editor_find_chord() -> &'static str {
    if cfg!(target_os = "macos") {
        "cmd-f"
    } else {
        "ctrl-f"
    }
}

/// The chord the Save button's tooltip appends, as the default keymap spells
/// it.
fn editor_save_chord_label() -> String {
    let effective = resolve_effective_keymap(&default_keymap_config(), cfg!(target_os = "macos"));
    get_shortcut_label(
        &effective,
        KeymapActionId::EditorSave,
        cfg!(target_os = "macos"),
    )
    .expect("the default keymap binds saving the editor")
}

/// Opens `name` in an editor tab whose connection carries no label, through
/// the same entry point the drawer's open hook uses.
fn open_unlabelled_editor(harness: &mut Harness<'_>, tab_id: &str, name: &str) {
    let entry = file(START_DIR, name, 7);
    // An empty host and account are what a connection without a label
    // carries, so the header falls back to the file's path alone.
    let connection = PtyConnectionOptions {
        connection_type: Some("ssh".to_string()),
        host: Some(String::new()),
        username: Some(String::new()),
        ..PtyConnectionOptions::default()
    };
    let operations = harness.controller().editor_operations();
    let opened = harness.update(|workspace, window, cx| {
        workspace.open_remote_editor_tab(tab_id, &connection, &entry, operations, window, cx)
    });
    assert!(opened, "the editor tab opens");
    harness.wait_editor_loaded();
}

/// The toast whose title is `title`, if the window shows one.
fn toast_titled<'a>(toasts: &'a [ToastEntry], title: &str) -> Option<&'a ToastEntry> {
    toasts.iter().find(|entry| entry.item.title == title)
}

#[gpui_kit::test]
fn a_remote_editor_refuses_a_file_over_five_mib_without_opening_a_tab(cx: &mut TestAppContext) {
    let oversized = MAX_EDIT_FILE_BYTES + 1;
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "huge.bin", oversized)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    assert!(harness.click_row(&tab_id, "huge.bin"));
    harness.open_remote_editor();

    assert_eq!(
        harness.read(|workspace, _| workspace.remote_editors.len()),
        0,
        "an oversized file never becomes a tab"
    );
    assert!(
        harness.dialog(&tab_id).is_none(),
        "the window handled the request, so the drawer opens no fallback dialog"
    );
    assert!(
        harness.editor.loads().is_empty(),
        "an oversized file is never read"
    );

    let toasts = harness.toasts();
    let toast = toast_titled(&toasts, "Failed to open remote file")
        .expect("the refusal is announced with the open-failed title");
    assert_eq!(toast.item.variant, ToastVariant::Destructive);
    assert_eq!(
        toast.item.description.as_deref(),
        Some(
            format!(
                "Remote file is too large to edit in tTerm ({oversized} bytes, limit {MAX_EDIT_FILE_BYTES} bytes) ({}, limit {})",
                format_bytes(Some(oversized)),
                format_bytes(Some(MAX_EDIT_FILE_BYTES)),
            )
            .as_str()
        ),
        "the toast names the file's size and the editor's limit"
    );
}

#[gpui_kit::test]
fn a_remote_editor_opens_a_file_exactly_at_the_size_limit(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(
        START_DIR,
        vec![file(START_DIR, "limit.txt", MAX_EDIT_FILE_BYTES)],
    );
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    assert!(harness.click_row(&tab_id, "limit.txt"));
    harness.open_remote_editor();

    assert_eq!(
        harness.read(|workspace, _| workspace.remote_editors.len()),
        1,
        "a file at the limit is still editable"
    );
    assert!(harness.read(|workspace, _| workspace.remote_editor_in_front()));
}

#[gpui_kit::test]
fn a_remote_editor_round_trips_a_bom_and_crlf_file_through_a_save(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 7)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let source = harness.active_id();
    let raw = "\u{feff}first\r\nsecond\r\n";
    let id = open_editor(&mut harness, &tab_id, source, "notes.txt", raw);

    // The mark is hidden and the endings normalized, so the file as it
    // arrived is clean and the editor never shows either.
    let state = harness.editor_state().expect("the editor tab is open");
    assert!(!state.is_dirty(), "the untouched file is clean");
    assert_eq!(state.content, "first\nsecond\n");
    assert_eq!(harness.editor_value().as_deref(), Some("first\nsecond\n"));

    // An edit goes out in the file's own format: the mark first and CRLF
    // between every line.
    assert!(harness.click("remote-editor-editor"));
    harness.type_text("more ");
    let save = harness.chord(KeymapActionId::EditorSave);
    harness.press(&save);
    harness.wait_until("the save's answer", |harness| {
        harness.read(|workspace, cx| {
            workspace.remote_editors.get(id).is_some_and(|entry| {
                let state = entry.view.read(cx).state();
                !state.saving && state.error.is_none() && !state.is_dirty()
            })
        })
    });

    let saves = harness.editor.saves();
    assert_eq!(saves.len(), 1, "the chord ran exactly one save");
    let written = &saves[0].content;
    assert!(
        written.starts_with('\u{feff}'),
        "the byte-order mark comes back: {written:?}"
    );
    assert!(
        written.contains("first\r\nsecond\r\n"),
        "the loaded lines keep their CRLF: {written:?}"
    );
    assert!(
        written.ends_with("more "),
        "the text typed after the last line is written as it is: {written:?}"
    );
    assert_eq!(
        written.matches('\n').count(),
        written.matches("\r\n").count(),
        "every line break is the file's own CRLF: {written:?}"
    );
    assert!(
        harness
            .editor_value()
            .is_some_and(|value| value.contains("more ")),
        "the typed text reached the editor"
    );
}

#[gpui_kit::test]
fn a_remote_editor_header_shows_its_connection_path_and_dirty_name(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 7)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let source = harness.active_id();
    open_editor(&mut harness, &tab_id, source, "notes.txt", "original\n");

    assert!(harness.shown("remote-editor-title"));
    assert!(harness.shown("remote-editor-path"));
    assert_eq!(harness.editor_header_title().as_deref(), Some("notes.txt"));
    assert_eq!(
        harness.editor_subtitle().as_deref(),
        Some("user@sftp.example.invalid · /home/user/notes.txt")
    );
    assert!(harness.editor_root_badge().is_none());
    assert!(
        !harness.shown("remote-editor-root-badge"),
        "a file opened as the user carries no root badge"
    );
    let expected_tooltip = format!("Save ({})", editor_save_chord_label());
    assert_eq!(
        harness.editor_save_tooltip().as_deref(),
        Some(expected_tooltip.as_str()),
        "the Save tooltip names the chord the window binds"
    );

    // Typing marks the name the way the WebView does, and the subtitle keeps
    // naming the connection and the path.
    assert!(harness.click("remote-editor-editor"));
    harness.type_text("x");
    assert_eq!(
        harness.editor_header_title().as_deref(),
        Some("*notes.txt"),
        "an unsaved file is marked with a leading star"
    );
    assert_eq!(
        harness.editor_subtitle().as_deref(),
        Some("user@sftp.example.invalid · /home/user/notes.txt")
    );

    // A connection without a label leaves the path alone on the second line.
    open_unlabelled_editor(&mut harness, &tab_id, "plain.txt");
    assert_eq!(
        harness.editor_subtitle().as_deref(),
        Some("/home/user/plain.txt")
    );
}

#[gpui_kit::test]
fn a_remote_editor_opened_as_root_shows_the_root_badge_and_its_tooltip(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 7)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let source = harness.active_id();
    let controller = harness.controller();
    assert!(controller.toggle_sudo_mode(&tab_id, ssh_options()));
    harness.wait_until("the drawer to work as root", |harness| {
        harness
            .state(&tab_id, |state| state.sudo_mode && !state.loading)
            .unwrap_or(false)
    });
    open_editor(&mut harness, &tab_id, source, "notes.txt", "original\n");
    assert!(harness.active_editor_as_root());

    let (label, tooltip) = harness
        .editor_root_badge()
        .expect("the root badge is shown in sudo mode");
    assert_eq!(
        label, "root",
        "the badge uses the shared `sftp.sudo.root` label"
    );
    assert_eq!(
        tooltip,
        "Opened as root through sudo: it is read and saved as root."
    );
    assert!(
        harness.shown("remote-editor-root-badge"),
        "the badge is drawn beside the file's name"
    );
}

#[gpui_kit::test]
fn a_remote_editor_reload_waits_for_the_save_in_flight(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 7)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let source = harness.active_id();
    let id = open_editor(&mut harness, &tab_id, source, "notes.txt", "original\n");
    assert!(harness.click("remote-editor-editor"));
    harness.type_text("x");
    let loads_before = harness.editor.loads().len();

    // The save waits at the gate, so the tab stays in its saving state while
    // the reload button is pressed.
    harness.editor.gate_saves();
    let save = harness.chord(KeymapActionId::EditorSave);
    harness.press(&save);
    assert!(
        harness.read(|workspace, cx| {
            workspace
                .remote_editors
                .get(id)
                .is_some_and(|entry| entry.view.read(cx).state().saving)
        }),
        "the save started and waits for the gate"
    );

    assert!(harness.click("remote-editor-reload"));
    assert_eq!(
        harness.editor.loads().len(),
        loads_before,
        "a reload never starts while the save is in flight"
    );
    assert!(
        harness.read(|workspace, cx| {
            workspace
                .remote_editors
                .get(id)
                .is_some_and(|entry| entry.view.read(cx).state().saving)
        }),
        "the save is still the only request under way"
    );

    harness.editor.release_saves();
    harness.wait_until("the save's answer", |harness| {
        harness.read(|workspace, cx| {
            workspace.remote_editors.get(id).is_some_and(|entry| {
                let state = entry.view.read(cx).state();
                !state.saving && !state.is_dirty()
            })
        })
    });
}

#[gpui_kit::test]
fn a_remote_editor_save_announces_itself_and_refreshes_the_source_drawer(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 7)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let source = harness.active_id();
    let loads_before = harness.fetch_count();
    let id = open_editor(&mut harness, &tab_id, source, "notes.txt", "original\n");

    assert!(harness.click("remote-editor-editor"));
    harness.type_text("x");
    let save = harness.chord(KeymapActionId::EditorSave);
    harness.press(&save);
    harness.wait_until("the save's answer", |harness| {
        harness.read(|workspace, cx| {
            workspace.remote_editors.get(id).is_some_and(|entry| {
                let state = entry.view.read(cx).state();
                !state.saving && !state.is_dirty()
            })
        })
    });

    let toasts = harness.toasts();
    let toast = toast_titled(&toasts, "Remote file saved")
        .expect("the save is announced with the save-success title");
    assert_eq!(toast.item.variant, ToastVariant::Default);
    assert_eq!(
        toast.item.description.as_deref(),
        Some("/home/user/notes.txt"),
        "the toast names the file that was written"
    );

    // The drawer still shows the file's folder, so it lists it again to pick
    // up the new size and time.
    harness.wait_until("the drawer to list the saved file's folder", |harness| {
        harness.fetch_count() > loads_before
    });
    assert_eq!(
        harness.state(&tab_id, |state| state.current_path.clone()),
        Some(START_DIR.to_string()),
        "the refresh lists the folder the file is in"
    );
}

#[gpui_kit::test]
fn a_remote_editor_reports_an_open_failure_as_a_destructive_toast(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 7)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let message = "Permission denied";
    harness
        .editor
        .fail_loads(message, EditorFailureScope::Every);
    assert!(harness.click_row(&tab_id, "notes.txt"));
    harness.open_remote_editor();
    harness.wait_until("the failed load's answer", |harness| {
        harness.read(|workspace, cx| {
            workspace.remote_editors.active().is_some_and(|entry| {
                let view = entry.view.read(cx);
                !view.is_loading() && view.state().error.is_some()
            })
        })
    });

    let toasts = harness.toasts();
    let toast = toast_titled(&toasts, "Failed to open remote file")
        .expect("the failure is announced with the open-failed title");
    assert_eq!(toast.item.variant, ToastVariant::Destructive);
    assert_eq!(toast.item.description.as_deref(), Some(message));
}

#[gpui_kit::test]
fn a_remote_editor_reports_a_save_failure_as_a_destructive_toast(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 7)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let source = harness.active_id();
    let id = open_editor(&mut harness, &tab_id, source, "notes.txt", "original\n");

    assert!(harness.click("remote-editor-editor"));
    harness.type_text("x");
    let message = "The remote disk is full";
    harness
        .editor
        .fail_saves(message, EditorFailureScope::Every);
    let save = harness.chord(KeymapActionId::EditorSave);
    harness.press(&save);
    harness.wait_until("the failed save's answer", |harness| {
        harness.read(|workspace, cx| {
            workspace.remote_editors.get(id).is_some_and(|entry| {
                let view = entry.view.read(cx);
                !view.state().saving && view.state().error.is_some()
            })
        })
    });

    let toasts = harness.toasts();
    let toast = toast_titled(&toasts, "Failed to save remote file")
        .expect("the failure is announced with the save-failed title");
    assert_eq!(toast.item.variant, ToastVariant::Destructive);
    assert_eq!(toast.item.description.as_deref(), Some(message));
    assert!(
        harness.editor_state().is_some_and(|state| state.is_dirty()),
        "a failed save keeps the text unsaved"
    );
}

#[gpui_kit::test]
fn find_and_escape_reach_a_remote_editor_instead_of_the_hidden_session(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 7)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let source = harness.active_id();
    let id = open_editor(&mut harness, &tab_id, source, "notes.txt", "original\n");

    // The session behind the editor keeps its own search open the whole time.
    assert!(harness.click(&format!("session-tab-{source}")));
    let session_find = harness.chord(KeymapActionId::TerminalFind);
    harness.press(&session_find);
    assert!(
        harness.session_search_open(source),
        "the source session's search is open before the editor takes the keyboard"
    );

    // Find in the editor opens the code editor's own panel, and the hidden
    // session's search is neither reopened nor closed.
    assert!(harness.click(&format!("remote-editor-tab-{id}")));
    harness.press(editor_find_chord());
    assert_eq!(
        harness.editor_search_open(),
        Some(true),
        "the editor's own search panel opened"
    );
    assert!(
        harness.session_search_open(source),
        "the hidden session's search is left as it was"
    );

    // Escape closes the editor's panel first, and still leaves the session's
    // search alone.
    harness.press("escape");
    assert_eq!(
        harness.editor_search_open(),
        Some(false),
        "Escape closes the editor's search panel"
    );
    assert!(
        harness.session_search_open(source),
        "the hidden session's search is still open"
    );
}
