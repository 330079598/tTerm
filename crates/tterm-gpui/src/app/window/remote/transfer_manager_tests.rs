//! The transfer manager over a live workspace window.
//!
//! Every directory and every entry operation is answered from memory, so no
//! test opens a socket and no test writes to an application data directory.
//! The window is the production window, wrapped in `base::Root` as the
//! application mounts it, so the title-bar trigger, the drawer and the panel
//! are the real ones and the events travel the real path.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{App, Entity, MouseButton, TestAppContext, VisualTestContext};
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::events::AppEvent;
use tterm_core::events::sftp::SftpEvent;
use tterm_core::events::sftp::delete::{DeleteBatchStartEvent, DeleteMethod};
use tterm_core::events::sftp::upload::{
    UploadBatchCompleteEvent, UploadBatchStartEvent, UploadItemCompleteEvent, UploadItemStartEvent,
};
use tterm_core::sftp::conflict::ConflictPolicy;
use tterm_core::sftp::entry::SftpDirectoryEntry;
use tterm_core::sftp::internal::api::archive::RemoteOperationResult;
use tterm_core::sftp::internal::api::conflict::ConflictReport;
use tterm_core::sftp::internal::types::SftpDirectoryListing;
use tterm_core::sftp::view::paths::{join_remote_path, parent_remote_path};
use tterm_core::sftp::view::transfer::{TransferDirection, TransferStatus, TransferSummary};

use crate::app::runtime::{GpuiRuntime, test_runtime};
use crate::app::window::connections::connection_header::SFTP_BUTTON_ID;
use crate::app::window::session::session_workspace;
use crate::app::window::*;
use crate::sftp_drawer::controller::SftpDrawerController;
use crate::sftp_drawer::loader::{SftpDirectoryLoader, SftpListRequest};
use crate::sftp_drawer::operations::extra::{
    SftpCancelRemoteOperation, SftpCancelRemoteOperationRequest, SftpCompressEntries,
    SftpCompressEntriesRequest, SftpExtraOperations, SftpExtractArchive, SftpExtractArchiveRequest,
};
use crate::sftp_drawer::operations::{
    SftpCancelTransfer, SftpCancelTransferRequest, SftpCheckDownloadConflicts,
    SftpCheckDownloadConflictsRequest, SftpCheckUploadConflicts, SftpCheckUploadConflictsRequest,
    SftpDownloadFile, SftpDownloadFileRequest, SftpDownloadPaths, SftpDownloadPathsRequest,
    SftpOperations, SftpUploadBatchOutcome, SftpUploadFile, SftpUploadFileRequest, SftpUploadPaths,
    SftpUploadPathsRequest,
};
use crate::sftp_drawer::panel::{DRAWER_ID, SftpDrawerView};
use crate::transfer_manager::TransferManagerView;
use crate::transfer_manager::item::{
    TRANSFER_ITEM_CANCEL_PREFIX, TRANSFER_ITEM_PAUSE_PREFIX, TRANSFER_ITEM_PREFIX,
    TRANSFER_ITEM_RESUME_PREFIX, TRANSFER_ITEM_RETRY_PREFIX,
};
use crate::transfer_manager::panel::{TRANSFER_BACKDROP_ID, TRANSFER_PANEL_ID};
use crate::transfer_manager::store::{TransferRetry, TransferTask};
use crate::transfer_manager::trigger::{TRANSFER_TRIGGER_BADGE_ID, TRANSFER_TRIGGER_ID};

const START_DIR: &str = "/home/user";

fn test_shell() -> CommandSpec {
    #[cfg(windows)]
    let (program, args) = (
        "cmd.exe",
        vec![
            "/d".into(),
            "/q".into(),
            "/k".into(),
            "prompt".into(),
            "TRANSFERREADY".into(),
        ],
    );
    #[cfg(not(windows))]
    let (program, args) = (
        "/usr/bin/env",
        vec![
            "PS1=TRANSFERREADY".into(),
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

fn entry(base: &str, name: &str, is_dir: bool) -> SftpDirectoryEntry {
    SftpDirectoryEntry {
        name: name.to_string(),
        path: join_remote_path(base, name),
        is_dir,
        is_symlink: false,
        size: is_dir.then_some(0),
        modified_at: Some(1_700_000_000_000),
        permissions: Some(if is_dir { "drwxr-xr-x" } else { "-rw-r--r--" }.to_string()),
        mode: None,
        owner: Some("user".to_string()),
        group: Some("staff".to_string()),
    }
}

fn file(base: &str, name: &str, size: u64) -> SftpDirectoryEntry {
    let mut entry = entry(base, name, false);
    entry.size = Some(size);
    entry
}

/// A directory tree answered from memory.
struct MockSftp {
    inner: Arc<Mutex<HashMap<String, Vec<SftpDirectoryEntry>>>>,
}

impl MockSftp {
    fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn with_dir(&self, path: &str, entries: Vec<SftpDirectoryEntry>) -> &Self {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(path.to_string(), entries);
        self
    }

    fn loader(&self) -> SftpDirectoryLoader {
        let inner = Arc::clone(&self.inner);
        Arc::new(move |request: SftpListRequest| {
            let inner = Arc::clone(&inner);
            Box::pin(async move {
                let path = request.path.unwrap_or_else(|| START_DIR.to_string());
                let listings = inner.lock().unwrap_or_else(PoisonError::into_inner);
                match listings.get(&path) {
                    Some(entries) => Ok(SftpDirectoryListing {
                        current_path: path.clone(),
                        parent_path: (path != "/").then(|| parent_remote_path(&path)),
                        entries: entries.clone(),
                    }),
                    None => Err(format!("No such directory: {path}")),
                }
            })
        })
    }
}

/// How the mock operations answer.
#[derive(Clone, Copy, Default)]
struct MockOptions {
    /// Whether a download reports a failure, so its row offers Retry.
    fail_downloads: bool,
    /// Whether a single-file download stays running, so its row offers Cancel.
    hold_downloads: bool,
    /// Whether compress and extract stay running, so their rows offer Cancel.
    hold_archive: bool,
}

/// The requests the transfer manager's buttons sent through the mock.
#[derive(Default)]
struct OperationLog {
    upload_files: Mutex<Vec<SftpUploadFileRequest>>,
    upload_batches: Mutex<Vec<SftpUploadPathsRequest>>,
    download_files: Mutex<Vec<SftpDownloadFileRequest>>,
    download_batches: Mutex<Vec<SftpDownloadPathsRequest>>,
    cancellations: Mutex<Vec<SftpCancelTransferRequest>>,
    remote_cancellations: Mutex<Vec<SftpCancelRemoteOperationRequest>>,
    compresses: Mutex<Vec<String>>,
    extracts: Mutex<Vec<String>>,
}

impl OperationLog {
    fn upload_files(&self) -> Vec<SftpUploadFileRequest> {
        self.upload_files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn upload_batches(&self) -> Vec<SftpUploadPathsRequest> {
        self.upload_batches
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

    fn download_batches(&self) -> Vec<SftpDownloadPathsRequest> {
        self.download_batches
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

    fn remote_cancellations(&self) -> Vec<SftpCancelRemoteOperationRequest> {
        self.remote_cancellations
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
}

struct MockOps {
    log: Arc<OperationLog>,
    operations: SftpOperations,
}

impl MockOps {
    fn new(options: MockOptions) -> Self {
        let log = Arc::new(OperationLog::default());

        let upload_files = Arc::clone(&log);
        let upload_file: SftpUploadFile = Arc::new(move |request| {
            upload_files
                .upload_files
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(request);
            Box::pin(async { Ok(()) })
        });
        let upload_batches = Arc::clone(&log);
        let upload_paths: SftpUploadPaths = Arc::new(move |request| {
            upload_batches
                .upload_batches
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
        let download_files = Arc::clone(&log);
        let download_file: SftpDownloadFile = Arc::new(move |request| {
            download_files
                .download_files
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(request);
            Box::pin(async move {
                if options.hold_downloads {
                    std::future::pending::<Result<(), String>>().await
                } else if options.fail_downloads {
                    Err("the transfer failed".to_owned())
                } else {
                    Ok(())
                }
            })
        });
        let download_batches = Arc::clone(&log);
        let download_paths: SftpDownloadPaths = Arc::new(move |request| {
            download_batches
                .download_batches
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(request);
            Box::pin(async move {
                if options.fail_downloads {
                    Err("the batch failed".to_owned())
                } else {
                    Ok(())
                }
            })
        });
        let cancellations = Arc::clone(&log);
        let cancel_transfer: SftpCancelTransfer = Arc::new(move |request| {
            cancellations
                .cancellations
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(request);
            Box::pin(async { Ok(()) })
        });
        let upload_checks: SftpCheckUploadConflicts =
            Arc::new(move |_: SftpCheckUploadConflictsRequest| {
                Box::pin(async { Ok(ConflictReport::default()) })
            });
        let download_checks: SftpCheckDownloadConflicts =
            Arc::new(move |_: SftpCheckDownloadConflictsRequest| {
                Box::pin(async { Ok(ConflictReport::default()) })
            });

        let extra = SftpExtraOperations {
            compress_entries: mock_compress(&log, options),
            extract_archive: mock_extract(&log, options),
            cancel_remote_operation: mock_cancel_remote(&log),
            ..SftpExtraOperations::unavailable()
        };
        Self {
            log,
            operations: SftpOperations {
                check_upload_conflicts: upload_checks,
                upload_paths,
                upload_file,
                check_download_conflicts: download_checks,
                download_paths,
                download_file,
                cancel_transfer,
                extra,
                ..SftpOperations::unavailable()
            },
        }
    }
}

fn mock_compress(log: &Arc<OperationLog>, options: MockOptions) -> SftpCompressEntries {
    let log = Arc::clone(log);
    Arc::new(move |request: SftpCompressEntriesRequest| {
        log.compresses
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(request.operation_id);
        Box::pin(async move {
            if options.hold_archive {
                std::future::pending::<Result<RemoteOperationResult, String>>().await
            } else {
                Ok(completed_operation())
            }
        })
    })
}

fn mock_extract(log: &Arc<OperationLog>, options: MockOptions) -> SftpExtractArchive {
    let log = Arc::clone(log);
    Arc::new(move |request: SftpExtractArchiveRequest| {
        log.extracts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(request.operation_id);
        Box::pin(async move {
            if options.hold_archive {
                std::future::pending::<Result<RemoteOperationResult, String>>().await
            } else {
                Ok(completed_operation())
            }
        })
    })
}

/// A finished server command, built the way the service sends it.
fn completed_operation() -> RemoteOperationResult {
    RemoteOperationResult::new(false)
}

fn mock_cancel_remote(log: &Arc<OperationLog>) -> SftpCancelRemoteOperation {
    let log = Arc::clone(log);
    Arc::new(move |request: SftpCancelRemoteOperationRequest| {
        log.remote_cancellations
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(request);
        Box::pin(async { Ok(()) })
    })
}

fn upload_start(tab_id: &str, transfer_id: &str) -> SftpEvent {
    SftpEvent::UploadItemStart {
        tab_id: tab_id.to_owned(),
        payload: UploadItemStartEvent {
            transfer_id: transfer_id.to_owned(),
            batch_id: None,
            file_name: "report.txt".to_owned(),
            file_size: 1024,
            local_path: "/local/report.txt".to_owned(),
            remote_path: format!("{START_DIR}/report.txt"),
            queued: false,
            queued_request: None,
        },
    }
}

fn upload_failed(tab_id: &str, transfer_id: &str) -> SftpEvent {
    SftpEvent::UploadItemComplete {
        tab_id: tab_id.to_owned(),
        payload: UploadItemCompleteEvent {
            transfer_id: transfer_id.to_owned(),
            error: Some("the upload failed".to_owned()),
            local_path: "/local/report.txt".to_owned(),
            remote_path: format!("{START_DIR}/report.txt"),
            cancelled: false,
            success: false,
            skipped: false,
        },
    }
}

fn upload_batch_start(tab_id: &str, batch_id: &str) -> SftpEvent {
    SftpEvent::UploadBatchStart {
        tab_id: tab_id.to_owned(),
        payload: UploadBatchStartEvent {
            batch_id: batch_id.to_owned(),
            display_name: "photos".to_owned(),
            local_path: "/local/photos".to_owned(),
            local_paths: vec!["/local/photos".to_owned()],
            remote_base_path: START_DIR.to_owned(),
            conflict_policy: ConflictPolicy::Rename,
        },
    }
}

fn upload_batch_failed(tab_id: &str, batch_id: &str) -> SftpEvent {
    SftpEvent::UploadBatchComplete {
        tab_id: tab_id.to_owned(),
        payload: UploadBatchCompleteEvent {
            batch_id: batch_id.to_owned(),
            cancelled: false,
            error: None,
            failed: 1,
            succeeded: 0,
        },
    }
}

fn delete_start(tab_id: &str, batch_id: &str) -> SftpEvent {
    SftpEvent::DeleteBatchStart {
        tab_id: tab_id.to_owned(),
        payload: DeleteBatchStartEvent {
            batch_id: batch_id.to_owned(),
            entries: vec![format!("{START_DIR}/old.txt")],
            method: DeleteMethod::Sftp,
            total_directories: 0,
            total_entries: 1,
            total_files: 1,
            total_truncated: false,
        },
    }
}

struct Harness<'a> {
    runtime: GpuiRuntime,
    _root: Entity<gpui_kit::base::Root>,
    workspace: Entity<Prototype>,
    visual: &'a mut VisualTestContext,
    ops: MockOps,
}

impl<'a> Harness<'a> {
    fn new(cx: &'a mut TestAppContext, mock: &MockSftp, options: MockOptions) -> Self {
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
        let _isolation_guard =
            (!crate::app::window::remote::transfer_persistence::has_test_backend()).then(|| {
                let database = Arc::new(
                    tterm_core::db::Database::open_in_memory()
                        .expect("open isolated test database"),
                );
                let backend: Arc<
                    dyn crate::app::window::remote::transfer_persistence::TransferJobPersistence,
                > = Arc::new(DatabaseJobBackend::new(database));
                crate::app::window::remote::transfer_persistence::install_test_backend(backend)
            });
        let mut built = None;
        let (root, visual) = cx.add_window_view(|window, cx| {
            let workspace = cx.new(|cx| make_workspace(&runtime, events, cx));
            built = Some(workspace.clone());
            gpui_kit::base::Root::new(workspace, window, cx)
        });
        drop(_isolation_guard);
        let workspace = built.expect("the workspace entity is built with the window");
        let drawer = visual.update(|_, cx| drawer_of(&workspace, cx));
        let controller = visual.update(|_, cx| drawer.read(cx).controller());
        controller.set_loader(mock.loader());
        let ops = MockOps::new(options);
        controller.set_operations(ops.operations.clone());
        Self {
            runtime,
            _root: root,
            workspace,
            visual,
            ops,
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
                .and_then(|tab| tab.binding.as_ref())
                .expect("the tab has a live binding")
                .tab_id()
                .to_owned()
        })
    }

    /// Marks a local tab as an SSH session without opening a connection.
    fn mark_ssh(&mut self, id: usize) {
        self.update(|workspace, _, _| {
            let binding = workspace
                .tabs
                .get(id)
                .and_then(|tab| tab.binding.as_ref())
                .expect("the tab has a live binding");
            binding.set_test_sftp_connection(&ssh_options());
        });
    }

    fn add_tab(&mut self) -> usize {
        self.update(|workspace, window, cx| {
            let previous = workspace.visible_ids();
            workspace.tabs.push(|id| {
                workspace
                    .factory
                    .open(id, test_shell(), &workspace.ui.locale, cx)
            });
            let id = workspace.tabs.active_id();
            workspace.splits.open(id);
            workspace.refresh_panes(previous, window, cx);
            id
        })
    }

    fn select_tab(&mut self, id: usize) {
        self.update(|workspace, window, cx| workspace.select_tab(id, window, cx));
        self.render();
    }

    fn render(&mut self) {
        self.visual.update(|window, cx| window.render_frame(cx));
    }

    fn click(&mut self, id: &str) -> bool {
        let Some(bounds) = self.bounds(id) else {
            return false;
        };
        self.click_at(bounds.center());
        true
    }

    fn click_backdrop(&mut self) -> bool {
        let Some(bounds) = self.bounds(TRANSFER_BACKDROP_ID) else {
            return false;
        };
        let target = gpui_kit::point(
            bounds.origin.x + gpui_kit::px(8.0),
            bounds.origin.y + bounds.size.height - gpui_kit::px(8.0),
        );
        self.click_at(target);
        true
    }

    fn click_at(&mut self, point: gpui_kit::Point<gpui_kit::Pixels>) {
        self.visual
            .simulate_mouse_down(point, MouseButton::Left, Default::default());
        self.visual
            .simulate_mouse_up(point, MouseButton::Left, Default::default());
        self.render();
    }

    fn press(&mut self, chord: &str) {
        self.render();
        self.visual.simulate_keystrokes(chord);
        self.render();
    }

    fn shown(&mut self, id: &str) -> bool {
        self.bounds(id).is_some()
    }

    /// `debug_bounds` takes a `'static` selector; the tests build row ids at
    /// run time, so the selector is leaked for this one lookup.
    fn bounds(&mut self, id: &str) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
        let selector: &'static str = Box::leak(id.to_string().into_boxed_str());
        self.render();
        self.visual.debug_bounds(selector)
    }

    fn drawer(&mut self) -> Entity<SftpDrawerView> {
        let workspace = self.workspace.clone();
        self.visual.update(|_, cx| drawer_of(&workspace, cx))
    }

    fn controller(&mut self) -> Arc<SftpDrawerController> {
        let drawer = self.drawer();
        self.visual.update(|_, cx| drawer.read(cx).controller())
    }

    fn manager(&mut self) -> Entity<TransferManagerView> {
        let workspace = self.workspace.clone();
        self.visual
            .update(|_, cx| workspace.read(cx).ui.transfer_manager.clone())
    }

    fn manager_task(&mut self, id: &str) -> Option<TransferTask> {
        let manager = self.manager();
        self.visual.update(|_, cx| manager.read(cx).task(id))
    }

    fn manager_active(&mut self) -> bool {
        let manager = self.manager();
        self.visual
            .update(|_, cx| manager.read(cx).has_active_transfers())
    }

    fn manager_summary(&mut self) -> TransferSummary {
        let manager = self.manager();
        self.visual.update(|_, cx| manager.read(cx).summary())
    }

    fn drawer_open(&mut self, tab_id: &str) -> bool {
        let controller = self.controller();
        controller
            .with_state(tab_id, |state| state.open)
            .unwrap_or(false)
    }

    fn pane_focused(&mut self, id: usize) -> bool {
        let workspace = self.workspace.clone();
        self.visual.update(|window, cx| {
            let tab = workspace.read(cx).tabs.get(id).expect("the tab exists");
            tab.view.read(cx).focus_handle().is_focused(window)
        })
    }

    /// Sends one SFTP event through the runtime's sink, as a service does.
    fn emit(&mut self, event: SftpEvent) {
        self.runtime
            .services
            .shared
            .events
            .emit(AppEvent::Sftp(event))
            .expect("the window's event channel is open");
        self.visual.run_until_parked();
        self.render();
    }

    fn wait_until(&mut self, what: &str, mut condition: impl FnMut(&mut Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if condition(self) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            self.visual.run_until_parked();
            self.render();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn wait_loaded(&mut self, tab_id: &str) {
        let controller = self.controller();
        let tab_id = tab_id.to_string();
        self.wait_until("a finished directory request", |_| {
            controller
                .with_state(&tab_id, |state| !state.loading && state.history.index >= 0)
                .unwrap_or(false)
        });
        self.render();
    }

    /// Waits for one manager row to reach `status`.
    fn wait_status(&mut self, id: &str, status: TransferStatus) {
        let id = id.to_string();
        self.wait_until("a transfer row to reach its status", |harness| {
            harness
                .manager_task(&id)
                .is_some_and(|task| task.status == status)
        });
    }

    fn open_drawer(&mut self) -> String {
        let id = self.active_id();
        self.mark_ssh(id);
        self.render();
        assert!(
            self.click(SFTP_BUTTON_ID),
            "the SSH header's SFTP toggle is laid out"
        );
        let tab_id = self.tab_id(id);
        self.wait_loaded(&tab_id);
        tab_id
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

fn item_id(id: &str) -> String {
    format!("{TRANSFER_ITEM_PREFIX}{id}")
}

#[gpui_kit::test]
fn the_trigger_and_the_panel_keep_transfers_when_the_drawer_closes_or_tabs_switch(
    cx: &mut TestAppContext,
) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 2048)]);
    let mut harness = Harness::new(cx, &mock, MockOptions::default());

    // Nothing transferred yet, so the title bar shows no transfer button.
    assert!(!harness.shown(TRANSFER_TRIGGER_ID));

    let pane_id = harness.active_id();
    let tab_id = harness.open_drawer();
    harness.emit(upload_start(&tab_id, "upload-1"));
    harness.emit(delete_start(&tab_id, "delete-1"));
    harness.wait_until("the title-bar transfer button", |harness| {
        harness.shown(TRANSFER_TRIGGER_ID)
    });
    assert!(harness.shown(TRANSFER_TRIGGER_BADGE_ID));
    assert_eq!(
        harness.manager_summary().active_count,
        2,
        "the trigger counts both running transfers"
    );
    assert!(harness.manager_active(), "both transfers are running");

    // The trigger opens the panel, which lists both transfers.
    assert!(harness.click(TRANSFER_TRIGGER_ID));
    assert!(harness.shown(TRANSFER_PANEL_ID));
    assert!(harness.shown(&item_id("upload-1")));
    assert!(harness.shown(&item_id("delete-1")));

    // Closing the drawer keeps the rows and the panel.
    harness.update(|workspace, window, cx| workspace.close_active_sftp(window, cx));
    harness.render();
    assert!(!harness.shown(DRAWER_ID));
    assert!(harness.shown(TRANSFER_PANEL_ID));
    assert!(harness.shown(&item_id("upload-1")));
    assert!(harness.shown(&item_id("delete-1")));

    // Switching to another tab keeps them too.
    let second = harness.add_tab();
    harness.select_tab(second);
    assert!(harness.shown(TRANSFER_TRIGGER_ID));
    assert!(harness.shown(TRANSFER_PANEL_ID));
    assert!(harness.shown(&item_id("upload-1")));
    assert_eq!(harness.tab_id(pane_id), tab_id);
}

#[gpui_kit::test]
fn downloads_and_archives_register_and_complete_in_the_manager(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(
        START_DIR,
        vec![
            file(START_DIR, "notes.txt", 2048),
            file(START_DIR, "bundle.tar.gz", 4096),
        ],
    );
    let mut harness = Harness::new(cx, &mock, MockOptions::default());
    let tab_id = harness.open_drawer();
    let controller = harness.controller();
    let connection = ssh_options();

    // A single-file download has no start event of its own.
    let started = controller.start_download_file(
        &tab_id,
        connection.clone(),
        format!("{START_DIR}/notes.txt"),
        "/local/notes.txt".to_owned(),
    );
    assert!(started, "the single-file download starts");
    harness.wait_until("the single-file download request", |harness| {
        !harness.ops.log.download_files().is_empty()
    });
    let file_id = harness.ops.log.download_files()[0].transfer_id.clone();
    harness.wait_status(&file_id, TransferStatus::Completed);

    // A folder takes the conflict pre-flight and starts as a batch.
    assert!(controller.start_download_paths(
        &tab_id,
        connection.clone(),
        vec![format!("{START_DIR}/notes.txt")],
        "/local/downloads".to_owned(),
    ));
    harness.wait_until("the download batch request", |harness| {
        !harness.ops.log.download_batches().is_empty()
    });
    let batch_id = harness.ops.log.download_batches()[0].transfer_id.clone();
    harness.wait_status(&batch_id, TransferStatus::Completed);

    // Compress runs as a server command, which reports no start event.
    assert!(controller.open_compress_dialog(&tab_id, vec![file(START_DIR, "notes.txt", 2048)],));
    assert!(controller.submit_compress(&tab_id, connection.clone()));
    harness.wait_until("the compress request", |harness| {
        !harness.ops.log.compresses().is_empty()
    });
    let compress_id = harness.ops.log.compresses()[0].clone();
    harness.wait_status(&compress_id, TransferStatus::Completed);

    // Extract does too, and unpacks beside the archive.
    assert!(controller.open_extract_dialog(&tab_id, file(START_DIR, "bundle.tar.gz", 4096),));
    assert!(controller.submit_extract(&tab_id, connection));
    harness.wait_until("the extract request", |harness| {
        !harness.ops.log.extracts().is_empty()
    });
    let extract_id = harness.ops.log.extracts()[0].clone();
    harness.wait_status(&extract_id, TransferStatus::Completed);

    assert!(
        !harness.manager_active(),
        "every transfer reports its own outcome"
    );
    assert_eq!(
        harness
            .manager_task(&compress_id)
            .map(|task| task.direction),
        Some(TransferDirection::Compress)
    );
    assert_eq!(
        harness.manager_task(&extract_id).map(|task| task.direction),
        Some(TransferDirection::Extract)
    );
}

#[gpui_kit::test]
fn cancel_from_the_panel_uses_the_matching_cancel(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 2048)]);
    let mut harness = Harness::new(
        cx,
        &mock,
        MockOptions {
            hold_downloads: true,
            hold_archive: true,
            ..MockOptions::default()
        },
    );
    let tab_id = harness.open_drawer();
    let controller = harness.controller();

    // A running upload, a running download and a running server command, all
    // still active.
    harness.emit(upload_start(&tab_id, "upload-1"));
    harness.wait_until("the running upload", |harness| harness.manager_active());

    // The panel opens before the archive dialog, which covers the title bar.
    assert!(harness.click(TRANSFER_TRIGGER_ID));
    assert!(harness.shown(TRANSFER_PANEL_ID));

    assert!(controller.start_download_file(
        &tab_id,
        ssh_options(),
        format!("{START_DIR}/notes.txt"),
        "/local/notes.txt".to_owned(),
    ));
    harness.wait_until("the running download", |harness| {
        !harness.ops.log.download_files().is_empty()
    });
    let download_id = harness.ops.log.download_files()[0].transfer_id.clone();
    harness.wait_until("the download row", |harness| {
        harness.manager_task(&download_id).is_some()
    });

    assert!(controller.open_compress_dialog(&tab_id, vec![file(START_DIR, "notes.txt", 2048)],));
    assert!(controller.submit_compress(&tab_id, ssh_options()));
    harness.wait_until("the running compress", |harness| {
        !harness.ops.log.compresses().is_empty()
    });
    let operation_id = harness.ops.log.compresses()[0].clone();
    harness.wait_until("the compress row", |harness| {
        harness.manager_task(&operation_id).is_some()
    });

    assert!(harness.click(&format!("{TRANSFER_ITEM_CANCEL_PREFIX}upload-1")));
    harness.wait_until("the upload cancel", |harness| {
        !harness.ops.log.cancellations().is_empty()
    });
    assert_eq!(harness.ops.log.cancellations()[0].transfer_id, "upload-1");
    assert!(
        harness.ops.log.remote_cancellations().is_empty(),
        "a byte transfer cancels through the transfer map"
    );

    // A download cancels through the same map under its own transfer id.
    assert!(harness.click(&format!("{TRANSFER_ITEM_CANCEL_PREFIX}{download_id}")));
    harness.wait_until("the download cancel", |harness| {
        harness.ops.log.cancellations().len() > 1
    });
    assert_eq!(harness.ops.log.cancellations()[1].transfer_id, download_id);

    assert!(harness.click(&format!("{TRANSFER_ITEM_CANCEL_PREFIX}{operation_id}")));
    harness.wait_until("the server-command cancel", |harness| {
        !harness.ops.log.remote_cancellations().is_empty()
    });
    assert_eq!(
        harness.ops.log.remote_cancellations()[0].operation_id,
        operation_id
    );
    assert_eq!(
        harness.ops.log.cancellations().len(),
        2,
        "the server command cancels through the remote-operation map"
    );
}

#[gpui_kit::test]
fn removing_rows_releases_the_closed_tabs_connection_cache(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 2048)]);
    let mut harness = Harness::new(cx, &mock, MockOptions::default());
    let initial_pane = harness.active_id();
    let initial_tab = harness.open_drawer();

    harness.emit(upload_start(&initial_tab, "upload-1"));
    harness.emit(upload_failed(&initial_tab, "upload-1"));
    harness.wait_status("upload-1", TransferStatus::Failed);
    harness.emit(upload_start(&initial_tab, "upload-2"));
    harness.emit(upload_failed(&initial_tab, "upload-2"));
    harness.wait_status("upload-2", TransferStatus::Failed);

    // The second tab owns no transfers, so closing the first keeps its rows
    // and the connection options they still need.
    harness.add_tab();
    harness.update(|workspace, window, cx| {
        workspace.close_tab(initial_pane, window, cx);
    });
    harness.render();
    assert!(
        harness.read(|workspace, _| workspace.ui.transfer_connections.contains_key(&initial_tab)),
        "a closed tab keeps its connection while a row still needs it"
    );

    assert!(harness.click(TRANSFER_TRIGGER_ID));
    assert!(harness.shown(TRANSFER_PANEL_ID));

    // Removing one row leaves the other, so the cache survives.
    assert!(harness.click(&format!(
        "{}{}",
        crate::transfer_manager::item::TRANSFER_ITEM_REMOVE_PREFIX,
        "upload-1"
    )));
    assert!(!harness.shown(&item_id("upload-1")));
    assert!(harness.shown(&item_id("upload-2")));
    assert!(
        harness.read(|workspace, _| workspace.ui.transfer_connections.contains_key(&initial_tab)),
        "the remaining row still needs the closed tab's connection"
    );

    // The remaining row retries through the cached connection; the mock only
    // records the request and never emits a completion of its own.
    assert!(harness.click(&format!("{}{}", TRANSFER_ITEM_RETRY_PREFIX, "upload-2")));
    harness.wait_until("the retried upload request", |harness| {
        !harness.ops.log.upload_files().is_empty()
    });
    assert_eq!(harness.ops.log.upload_files()[0].transfer_id, "upload-2");

    // Failing the retried row lets Clear completed drop the last row, which
    // releases the closed tab's cache.
    harness.emit(upload_failed(&initial_tab, "upload-2"));
    harness.wait_status("upload-2", TransferStatus::Failed);
    assert!(harness.click(crate::transfer_manager::panel::TRANSFER_CLEAR_COMPLETED_ID));
    harness.wait_until("the transfer panel to close", |harness| {
        !harness.shown(TRANSFER_PANEL_ID)
    });
    assert!(
        harness.read(|workspace, _| !workspace.ui.transfer_connections.contains_key(&initial_tab)),
        "the cache is released once no row names the tab"
    );
}

#[gpui_kit::test]
fn retry_runs_the_matching_operation(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 2048)]);
    let mut harness = Harness::new(
        cx,
        &mock,
        MockOptions {
            fail_downloads: true,
            ..MockOptions::default()
        },
    );
    let tab_id = harness.open_drawer();
    let controller = harness.controller();
    let connection = ssh_options();

    // One failed transfer of each kind, so each row offers Retry.
    harness.emit(upload_start(&tab_id, "upload-1"));
    harness.emit(upload_failed(&tab_id, "upload-1"));
    harness.wait_status("upload-1", TransferStatus::Failed);

    harness.emit(upload_batch_start(&tab_id, "upload-batch-1"));
    harness.emit(upload_batch_failed(&tab_id, "upload-batch-1"));
    harness.wait_status("upload-batch-1", TransferStatus::Failed);

    assert!(controller.start_download_file(
        &tab_id,
        connection.clone(),
        format!("{START_DIR}/notes.txt"),
        "/local/notes.txt".to_owned(),
    ));
    harness.wait_until("the single-file download request", |harness| {
        !harness.ops.log.download_files().is_empty()
    });
    let file_id = harness.ops.log.download_files()[0].transfer_id.clone();
    harness.wait_status(&file_id, TransferStatus::Failed);

    assert!(controller.start_download_paths(
        &tab_id,
        connection,
        vec![format!("{START_DIR}/notes.txt")],
        "/local/downloads".to_owned(),
    ));
    harness.wait_until("the download batch request", |harness| {
        !harness.ops.log.download_batches().is_empty()
    });
    let batch_id = harness.ops.log.download_batches()[0].transfer_id.clone();
    harness.wait_status(&batch_id, TransferStatus::Failed);

    assert!(harness.click(TRANSFER_TRIGGER_ID));

    // A single file upload runs again under its own id.
    assert!(harness.click(&format!("{TRANSFER_ITEM_RETRY_PREFIX}upload-1")));
    harness.wait_until("the upload retry", |harness| {
        !harness.ops.log.upload_files().is_empty()
    });
    let retried = harness.ops.log.upload_files();
    assert_eq!(retried[0].transfer_id, "upload-1");
    assert_eq!(retried[0].local_path, "/local/report.txt");
    assert_eq!(retried[0].remote_path, format!("{START_DIR}/report.txt"));

    // A batch retry skips what an earlier attempt finished.
    assert!(harness.click(&format!("{TRANSFER_ITEM_RETRY_PREFIX}upload-batch-1")));
    harness.wait_until("the upload batch retry", |harness| {
        !harness.ops.log.upload_batches().is_empty()
    });
    let retried = harness.ops.log.upload_batches();
    assert_eq!(retried[0].local_paths, ["/local/photos"]);
    assert_eq!(retried[0].remote_base_path, START_DIR);
    assert_eq!(retried[0].transfer_id.as_deref(), Some("upload-batch-1"));
    assert_eq!(retried[0].conflict_policy, Some(ConflictPolicy::Rename));
    assert_eq!(retried[0].skip_existing, Some(true));

    // A single-file download reports its outcome under the same id. Waiting
    // for that outcome keeps the panel's rows still before the next click.
    assert!(harness.click(&format!("{TRANSFER_ITEM_RETRY_PREFIX}{file_id}")));
    harness.wait_until("the download retry", |harness| {
        harness.ops.log.download_files().len() > 1
    });
    assert_eq!(harness.ops.log.download_files()[1].transfer_id, file_id);
    harness.wait_status(&file_id, TransferStatus::Failed);

    // A batch download retries under its own id and skips existing files.
    assert!(harness.click(&format!("{TRANSFER_ITEM_RETRY_PREFIX}{batch_id}")));
    harness.wait_until("the download batch retry", |harness| {
        harness.ops.log.download_batches().len() > 1
    });
    let retried = harness.ops.log.download_batches();
    assert_eq!(retried[1].transfer_id, batch_id);
    assert_eq!(retried[1].local_parent_path, "/local/downloads");
    assert_eq!(retried[1].skip_existing, Some(true));
}

#[gpui_kit::test]
fn retrying_a_transfer_without_its_connection_keeps_it_retryable(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    let mut harness = Harness::new(cx, &mock, MockOptions::default());

    harness.emit(upload_start("gone", "upload-1"));
    harness.emit(upload_failed("gone", "upload-1"));
    harness.wait_status("upload-1", TransferStatus::Failed);

    harness.wait_until("the title-bar transfer button", |harness| {
        harness.shown(TRANSFER_TRIGGER_ID)
    });
    assert!(harness.click(TRANSFER_TRIGGER_ID));
    assert!(harness.shown(TRANSFER_PANEL_ID));
    assert!(harness.click(&format!("{TRANSFER_ITEM_RETRY_PREFIX}upload-1")));
    harness.wait_until("the retry to fail locally", |harness| {
        harness
            .manager_task("upload-1")
            .and_then(|task| task.error)
            .is_some_and(|error| error != "the upload failed")
    });

    let task = harness.manager_task("upload-1").expect("the row stays");
    assert_eq!(task.status, TransferStatus::Failed);
    assert!(
        harness.shown(&format!("{TRANSFER_ITEM_RETRY_PREFIX}upload-1")),
        "the row still offers Retry"
    );
    assert!(!harness.manager_active());
    assert!(harness.ops.log.upload_files().is_empty());
}

#[gpui_kit::test]
fn clicking_the_drag_region_keeps_the_panel_open_and_the_backdrop_closes_it(
    cx: &mut TestAppContext,
) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 2048)]);
    let mut harness = Harness::new(cx, &mock, MockOptions::default());
    let tab_id = harness.open_drawer();

    harness.emit(upload_start(&tab_id, "upload-1"));
    harness.wait_until("the title-bar transfer button", |harness| {
        harness.shown(TRANSFER_TRIGGER_ID)
    });
    assert!(harness.click(TRANSFER_TRIGGER_ID));
    assert!(harness.shown(TRANSFER_PANEL_ID));

    let platform = crate::app_window::Platform::current();
    let app_handles_drag = harness.visual.update(|window, _| {
        let server_decorations = matches!(platform, crate::app_window::Platform::Linux)
            && matches!(window.window_decorations(), gpui_kit::Decorations::Server);
        crate::app_window::chrome::titlebar::layout(
            platform,
            server_decorations,
            window.is_fullscreen(),
        )
        .drag
    });
    let _ = crate::app_window::chrome::titlebar::take_window_move_hits();

    assert!(
        harness.click("window-drag-region"),
        "the title-bar drag region is laid out"
    );
    let move_hits = crate::app_window::chrome::titlebar::take_window_move_hits();
    if app_handles_drag {
        assert!(
            harness.shown(TRANSFER_PANEL_ID),
            "clicking the drag region keeps the panel open"
        );
    } else {
        // The Linux test window advertises server decorations, so the app
        // does not own the title-bar drag and the click reaches the backdrop.
        assert!(
            !harness.shown(TRANSFER_PANEL_ID),
            "without an app drag region the backdrop receives the click"
        );
        assert!(harness.click(TRANSFER_TRIGGER_ID));
        assert!(harness.shown(TRANSFER_PANEL_ID));
    }
    let drags_through_mouse_handler = app_handles_drag
        && matches!(
            platform,
            crate::app_window::Platform::MacOs | crate::app_window::Platform::Linux
        );
    assert_eq!(
        move_hits,
        usize::from(drags_through_mouse_handler),
        "the drag region uses the platform's real drag path"
    );

    assert!(harness.click_backdrop(), "the backdrop is laid out");
    assert!(
        !harness.shown(TRANSFER_PANEL_ID),
        "clicking another part of the backdrop closes the panel"
    );
}

#[gpui_kit::test]
fn escape_closes_the_panel_and_returns_the_keyboard_to_the_pane(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 2048)]);
    let mut harness = Harness::new(cx, &mock, MockOptions::default());
    let pane_id = harness.active_id();
    let tab_id = harness.open_drawer();

    harness.emit(upload_start(&tab_id, "upload-1"));
    harness.wait_until("the title-bar transfer button", |harness| {
        harness.shown(TRANSFER_TRIGGER_ID)
    });
    assert!(harness.click(TRANSFER_TRIGGER_ID));
    assert!(harness.shown(TRANSFER_PANEL_ID));

    harness.press("escape");
    assert!(!harness.shown(TRANSFER_PANEL_ID), "Escape closes the panel");
    assert!(
        harness.shown(DRAWER_ID),
        "the drawer behind the panel stays open"
    );
    assert!(
        harness.pane_focused(pane_id),
        "closing the panel returns the keyboard to the terminal"
    );

    // With the panel closed the key belongs to the workspace again: the pane
    // owns the keyboard, so the drawer on screen is not the one Escape acts
    // on any more.
    assert!(harness.drawer_open(&tab_id));
    harness.press("escape");
    assert!(harness.shown(DRAWER_ID));
    assert!(harness.pane_focused(pane_id));
}

fn upload_cancelled(tab_id: &str, transfer_id: &str) -> SftpEvent {
    SftpEvent::UploadItemComplete {
        tab_id: tab_id.to_owned(),
        payload: UploadItemCompleteEvent {
            transfer_id: transfer_id.to_owned(),
            error: None,
            local_path: "/local/report.txt".to_owned(),
            remote_path: format!("{START_DIR}/report.txt"),
            cancelled: true,
            success: false,
            skipped: false,
        },
    }
}

#[gpui_kit::test]
fn the_transfer_shortcut_opens_and_closes_an_empty_panel(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 2048)]);
    let mut harness = Harness::new(cx, &mock, MockOptions::default());

    assert!(
        !harness.manager_active(),
        "the window starts with no transfers"
    );
    let pane_id = harness.active_id();
    harness.update(|prototype, window, cx| prototype.focus_active_view(window, cx));
    harness.render();
    assert!(harness.pane_focused(pane_id));
    let chord = if cfg!(target_os = "macos") {
        "cmd-shift-j"
    } else {
        "ctrl-shift-j"
    };

    harness.press(chord);
    assert!(
        harness.shown(TRANSFER_PANEL_ID),
        "the shortcut opens the panel"
    );
    assert!(!harness.manager_active(), "the opened panel is empty");

    harness.press(chord);
    assert!(
        !harness.shown(TRANSFER_PANEL_ID),
        "the same shortcut closes the panel"
    );
    assert!(
        !harness.manager_active(),
        "closing the panel changes no transfer"
    );
}

#[gpui_kit::test]
fn pausing_and_resuming_after_closing_the_tab_reuses_the_upload(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 2048)]);
    let mut harness = Harness::new(cx, &mock, MockOptions::default());
    let initial_pane = harness.active_id();
    let tab_id = harness.open_drawer();

    harness.emit(upload_start(&tab_id, "upload-1"));
    harness.wait_until("the running upload", |harness| harness.manager_active());
    assert!(harness.click(TRANSFER_TRIGGER_ID));
    assert!(harness.shown(TRANSFER_PANEL_ID));

    assert!(harness.click(&format!("{TRANSFER_ITEM_PAUSE_PREFIX}upload-1")));
    harness.wait_until("the upload pause", |harness| {
        !harness.ops.log.cancellations().is_empty()
    });
    assert_eq!(harness.ops.log.cancellations()[0].transfer_id, "upload-1");
    assert!(
        harness.ops.log.remote_cancellations().is_empty(),
        "a byte transfer pauses through the transfer map"
    );

    // Close the tab that owns the upload while its row still needs it.
    harness.add_tab();
    harness.update(|workspace, window, cx| {
        workspace.close_tab(initial_pane, window, cx);
    });
    harness.render();
    if !harness.shown(TRANSFER_PANEL_ID) {
        assert!(harness.click(TRANSFER_TRIGGER_ID));
    }

    // Resume while the cancellation is still in flight records the intent and
    // waits for the acknowledgement before running anything.
    assert!(harness.click(&format!("{TRANSFER_ITEM_RESUME_PREFIX}upload-1")));
    harness.render();
    assert!(
        harness.ops.log.upload_files().is_empty(),
        "resume waits for the cancellation acknowledgement"
    );

    harness.emit(upload_cancelled(&tab_id, "upload-1"));
    harness.wait_until("the resumed upload", |harness| {
        !harness.ops.log.upload_files().is_empty()
    });
    let resumed = harness.ops.log.upload_files();
    assert_eq!(resumed.len(), 1, "the resume uploads exactly once");
    assert_eq!(resumed[0].transfer_id, "upload-1");
    assert_eq!(resumed[0].local_path, "/local/report.txt");
    assert_eq!(resumed[0].remote_path, format!("{START_DIR}/report.txt"));
}

#[gpui_kit::test]
fn a_workspace_shortcut_runs_its_handler_once(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 2048)]);
    let mut harness = Harness::new(cx, &mock, MockOptions::default());
    let pane_id = harness.active_id();
    harness.update(|prototype, window, cx| prototype.focus_active_view(window, cx));
    harness.render();
    assert!(harness.pane_focused(pane_id));

    let calls = Rc::new(Cell::new(0usize));
    let counter = Rc::clone(&calls);
    harness.update(|workspace, _, _| {
        workspace.factory.keymap.register(
            tterm_core::keymap::actions::KeymapActionId::TerminalClear,
            Box::new(move |_, _| {
                counter.set(counter.get() + 1);
                true
            }),
        );
    });

    let chord = if cfg!(target_os = "macos") {
        "cmd-shift-k"
    } else {
        "ctrl-shift-k"
    };
    harness.press(chord);
    assert_eq!(
        calls.get(),
        1,
        "the workspace shortcut runs its handler exactly once"
    );
}

/// A transfer-job backend over one isolated in-memory database.
struct DatabaseJobBackend {
    database: Arc<tterm_core::db::Database>,
    fail: bool,
    attempts: std::sync::atomic::AtomicUsize,
}

impl DatabaseJobBackend {
    fn new(database: Arc<tterm_core::db::Database>) -> Self {
        Self {
            database,
            fail: false,
            attempts: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    fn failing() -> Self {
        Self {
            database: Arc::new(
                tterm_core::db::Database::open_in_memory().expect("open in-memory database"),
            ),
            fail: true,
            attempts: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    fn load(&self) -> Result<Vec<tterm_core::transfer_jobs::TransferJob>, String> {
        self.attempts
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if self.fail {
            return Err("the test database is unavailable".to_owned());
        }
        crate::app::window::remote::transfer_persistence::load_unfinished_in(&self.database)
    }

    fn apply(
        &self,
        change: &crate::transfer_manager::store::TransferJobChange,
    ) -> Result<(), String> {
        self.attempts
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if self.fail {
            return Err("the test database is unavailable".to_owned());
        }
        crate::app::window::remote::transfer_persistence::apply_change_in(&self.database, change)
    }
}

impl crate::app::window::remote::transfer_persistence::TransferJobPersistence
    for DatabaseJobBackend
{
    fn load_unfinished(&self) -> Result<Vec<tterm_core::transfer_jobs::TransferJob>, String> {
        self.load()
    }

    fn apply_change(
        &self,
        change: &crate::transfer_manager::store::TransferJobChange,
    ) -> Result<(), String> {
        self.apply(change)
    }
}

fn saved_upload_job(id: &str, tab_id: &str, state: &str) -> tterm_core::transfer_jobs::TransferJob {
    use tterm_core::transfer_jobs::TransferJob;

    let retry = TransferRetry::UploadFile {
        tab_id: tab_id.to_owned(),
        local_path: format!("/local/{id}.bin"),
        remote_path: format!("/remote/{id}.bin"),
    };
    let mut job: TransferJob = retry
        .to_transfer_job(id, 1_000)
        .expect("build saved transfer job");
    job.host_label = "prod.example.com".to_owned();
    job.state = state.to_owned();
    job
}

fn seed_job(database: &tterm_core::db::Database, job: &tterm_core::transfer_jobs::TransferJob) {
    crate::app::window::remote::transfer_persistence::apply_change_in(
        database,
        &crate::transfer_manager::store::TransferJobChange::Upsert(job.clone()),
    )
    .expect("seed the saved transfer job");
}

fn stored_jobs(database: &tterm_core::db::Database) -> Vec<tterm_core::transfer_jobs::TransferJob> {
    database
        .read(tterm_core::transfer_jobs::load)
        .expect("read stored transfer jobs")
}

#[gpui_kit::test]
fn startup_restores_running_jobs_as_paused_and_resume_reuses_the_retry_hook(
    cx: &mut TestAppContext,
) {
    use tterm_core::transfer_jobs::{STATE_PENDING, STATE_RUNNING};

    let database =
        Arc::new(tterm_core::db::Database::open_in_memory().expect("open in-memory database"));
    let saved = saved_upload_job("restored-1", "gpui-1", STATE_RUNNING);
    seed_job(&database, &saved);
    let backend = Arc::new(DatabaseJobBackend::new(Arc::clone(&database)));
    let persistence: Arc<
        dyn crate::app::window::remote::transfer_persistence::TransferJobPersistence,
    > = backend.clone();
    let guard = crate::app::window::remote::transfer_persistence::install_test_backend(persistence);
    let mock = MockSftp::new();
    let mut harness = Harness::new(cx, &mock, MockOptions::default());
    drop(guard);

    harness.wait_until("the restored transfer row", |harness| {
        harness.manager_task("restored-1").is_some()
    });
    let restored = harness.manager_task("restored-1").expect("restored row");
    assert_eq!(restored.status, TransferStatus::Paused);
    assert_eq!(restored.direction, TransferDirection::Upload);
    assert_eq!(restored.tab_id, "gpui-1");
    assert_eq!(restored.file_size, 0);
    assert_eq!(
        restored.retry,
        Some(TransferRetry::UploadFile {
            tab_id: "gpui-1".to_owned(),
            local_path: "/local/restored-1.bin".to_owned(),
            remote_path: "/remote/restored-1.bin".to_owned(),
        })
    );
    assert!(!harness.manager_active(), "a restored row is not active");
    assert!(
        harness.ops.log.upload_files().is_empty(),
        "restoring must not start network work"
    );
    assert_eq!(harness.manager_summary().paused_count, 1);
    harness.wait_until("the paused title-bar trigger", |harness| {
        harness.shown(TRANSFER_TRIGGER_ID)
    });
    assert!(harness.shown(TRANSFER_TRIGGER_BADGE_ID));

    let active = harness.active_id();
    harness.mark_ssh(active);
    assert!(harness.click(TRANSFER_TRIGGER_ID));
    assert!(harness.shown(TRANSFER_PANEL_ID));
    assert!(harness.shown(&item_id("restored-1")));
    assert!(harness.click(&format!("{TRANSFER_ITEM_RESUME_PREFIX}restored-1")));
    harness.wait_until("the resumed upload request", |harness| {
        !harness.ops.log.upload_files().is_empty()
    });
    let request = harness.ops.log.upload_files()[0].clone();
    assert_eq!(request.transfer_id, "restored-1");
    assert_eq!(request.local_path, "/local/restored-1.bin");
    assert_eq!(request.remote_path, "/remote/restored-1.bin");
    harness.wait_until("the resumed job row to keep its routing metadata", |_| {
        stored_jobs(&database).first().is_some_and(|job| {
            job.state == STATE_PENDING
                && job.connection_ref == "gpui-1"
                && job.host_label == "prod.example.com"
                && job.local_path == "/local/restored-1.bin"
                && job.remote_path == "/remote/restored-1.bin"
        })
    });

    harness.emit(SftpEvent::UploadItemComplete {
        tab_id: "gpui-1".to_owned(),
        payload: UploadItemCompleteEvent {
            transfer_id: "restored-1".to_owned(),
            error: None,
            local_path: "/local/restored-1.bin".to_owned(),
            remote_path: "/remote/restored-1.bin".to_owned(),
            cancelled: false,
            success: true,
            skipped: false,
        },
    });
    harness.wait_status("restored-1", TransferStatus::Completed);
    harness.wait_until("the completed job row to leave the database", |_| {
        stored_jobs(&database).is_empty()
    });
    assert!(backend.attempts.load(std::sync::atomic::Ordering::SeqCst) >= 3);
}

#[gpui_kit::test]
fn cancelling_a_restored_job_deletes_its_database_row(cx: &mut TestAppContext) {
    use tterm_core::transfer_jobs::STATE_PENDING;

    let database =
        Arc::new(tterm_core::db::Database::open_in_memory().expect("open in-memory database"));
    let saved = saved_upload_job("restored-cancel", "gpui-1", STATE_PENDING);
    seed_job(&database, &saved);
    let backend = Arc::new(DatabaseJobBackend::new(Arc::clone(&database)));
    let persistence: Arc<
        dyn crate::app::window::remote::transfer_persistence::TransferJobPersistence,
    > = backend;
    let guard = crate::app::window::remote::transfer_persistence::install_test_backend(persistence);
    let mock = MockSftp::new();
    let mut harness = Harness::new(cx, &mock, MockOptions::default());
    drop(guard);

    harness.wait_until("the restored transfer row", |harness| {
        harness.manager_task("restored-cancel").is_some()
    });
    assert_eq!(
        harness
            .manager_task("restored-cancel")
            .map(|task| task.status),
        Some(TransferStatus::Paused)
    );
    assert!(harness.click(TRANSFER_TRIGGER_ID));
    assert!(harness.shown(TRANSFER_PANEL_ID));
    assert!(harness.click(&format!("{TRANSFER_ITEM_CANCEL_PREFIX}restored-cancel")));
    harness.wait_status("restored-cancel", TransferStatus::Cancelled);
    harness.wait_until("the cancelled job row to leave the database", |_| {
        stored_jobs(&database).is_empty()
    });
    assert!(
        harness.ops.log.cancellations().is_empty(),
        "cancelling a restored paused row needs no backend stop"
    );
}

#[gpui_kit::test]
fn database_errors_leave_the_transfer_panel_operable(cx: &mut TestAppContext) {
    let backend = Arc::new(DatabaseJobBackend::failing());
    let persistence: Arc<
        dyn crate::app::window::remote::transfer_persistence::TransferJobPersistence,
    > = backend.clone();
    let guard = crate::app::window::remote::transfer_persistence::install_test_backend(persistence);
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 2048)]);
    let mut harness = Harness::new(cx, &mock, MockOptions::default());
    drop(guard);
    harness.render();

    let tab_id = harness.open_drawer();
    harness.emit(upload_start(&tab_id, "upload-error"));
    harness.wait_until("the new transfer despite the database error", |harness| {
        harness.manager_task("upload-error").is_some()
    });
    assert_eq!(
        harness.manager_task("upload-error").map(|task| task.status),
        Some(TransferStatus::Transferring)
    );
    harness.wait_until("the transfer panel trigger", |harness| {
        harness.shown(TRANSFER_TRIGGER_ID)
    });
    assert!(harness.click(TRANSFER_TRIGGER_ID));
    assert!(harness.shown(TRANSFER_PANEL_ID));
    assert!(harness.click(&format!("{TRANSFER_ITEM_PAUSE_PREFIX}upload-error")));
    harness.wait_status("upload-error", TransferStatus::Paused);
    assert!(harness.shown(&item_id("upload-error")));
    assert!(harness.click(&format!("{TRANSFER_ITEM_RESUME_PREFIX}upload-error")));
    assert!(
        backend.attempts.load(std::sync::atomic::Ordering::SeqCst) >= 2,
        "both the startup read and later writes reached the failing database"
    );
}
