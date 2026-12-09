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
    App, Entity, InputEvent as _, Modifiers, MouseButton, TestAppContext, VisualTestContext,
};
use tterm_core::config::AppConfig;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::events::sftp::SftpEvent;
use tterm_core::events::sftp::delete::{DeleteBatchCompleteEvent, DeleteMethod};
use tterm_core::sftp::conflict::ConflictPolicy;
use tterm_core::sftp::entry::SftpDirectoryEntry;
use tterm_core::sftp::internal::api::conflict::{ConflictReport, TransferConflict};
use tterm_core::sftp::internal::api::delete::{DeleteBatchStartResult, DeletePreviewResult};
use tterm_core::sftp::internal::types::SftpDirectoryListing;
use tterm_core::sftp::view::paths::{join_remote_path, parent_remote_path};

use super::connection_header::SFTP_BUTTON_ID;
use super::*;
use crate::sftp_drawer::controller::SftpDrawerController;
use crate::sftp_drawer::dialog_state::{SftpConflictDirection, SftpDialogState};
use crate::sftp_drawer::dialogs::{
    COMMAND_DELETE_DIALOG_ID, CONFLICT_DIALOG_ID, CREATE_FOLDER_DIALOG_ID, DELETE_DIALOG_ID,
    PERMISSIONS_DIALOG_ID, RENAME_DIALOG_ID,
};
use crate::sftp_drawer::header::{
    CLEAR_SELECTION_ID, DELETE_SELECTED_ID, DELETING_ID, NEW_FOLDER_ID, SELECTION_BAR_ID,
    SELECTION_MODE_ID,
};
use crate::sftp_drawer::loader::{SftpDirectoryLoader, SftpListRequest};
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
use crate::terminal_demo::binding::TabBinding;
use crate::terminal_demo::runtime::{GpuiRuntime, test_runtime};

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

fn make_workspace(
    runtime: &GpuiRuntime,
    events: UnboundedReceiver<AppEvent>,
    cx: &mut Context<Prototype>,
) -> Prototype {
    let config = AppConfig::default();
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
            Box::pin(async { Ok(()) })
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
}

impl<'a> Harness<'a> {
    fn new(cx: &'a mut TestAppContext, mock: &MockSftp, preview: DeletePreviewResult) -> Self {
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
            let workspace = cx.new(|cx| make_workspace(&runtime, events, cx));
            built = Some(workspace.clone());
            gpui_kit::base::Root::new(workspace, window, cx)
        });
        let workspace = built.expect("the workspace entity is built with the window");
        let drawer = visual.update(|_, cx| drawer_of(&workspace, cx));
        let controller = visual.update(|_, cx| drawer.read(cx).controller());
        controller.set_loader(mock.loader());
        let ops = MockOps::new(preview);
        controller.set_operations(ops.operations.clone());
        Self {
            _runtime: runtime,
            _root: root,
            workspace,
            visual,
            ops,
            mock: Arc::clone(&mock.inner),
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
        let Some(bounds) = self.bounds(id) else {
            return false;
        };
        let center = bounds.center();
        self.visual
            .simulate_mouse_down(center, MouseButton::Left, Default::default());
        self.visual
            .simulate_mouse_up(center, MouseButton::Left, Default::default());
        self.render();
        true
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

    match harness.dialog(&tab_id) {
        SftpDialogState::RemoteFileEdit(edit) => {
            assert_eq!(edit.path, "/home/user/notes.txt");
        }
        other => panic!("expected the built-in editor, got {other:?}"),
    }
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
        harness.shown(crate::sftp_drawer::status_notice::STATUS_NOTICE_ID),
        "copying a path reports itself above the table"
    );
    assert!(harness.click(crate::sftp_drawer::status_notice::STATUS_NOTICE_DISMISS_ID));
    assert!(!harness.shown(crate::sftp_drawer::status_notice::STATUS_NOTICE_ID));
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

    match harness.dialog(&tab_id) {
        SftpDialogState::RemoteFileEdit(edit) => {
            assert_eq!(edit.path, "/home/user/notes.txt");
        }
        other => panic!("expected the built-in editor, got {other:?}"),
    }
}
