//! The startup error window and the workspace warning toast.
//!
//! The error window is built without a database or services, so its tests
//! only need a GPUI window and a fake platform opener. The toast test builds
//! the production window, because that is where the warnings are shown.

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{Context, Entity, MouseButton, TestAppContext, VisualTestContext};
use tterm_core::config::AppConfig;
use tterm_core::db::Database;
use tterm_core::db::client_lock::{ClientKind, acquire_client_lock};
use tterm_core::db::meta;
use tterm_core::events::AppEvent;
use tterm_core::i18n::catalogue::CatalogueError;
use tterm_core::i18n::keys;
use tterm_core::i18n::language::Language;
use tterm_core::paths::AppPaths;
use tterm_platform::PlatformFuture;
use tterm_platform::open::{ApplicationChoice, OpenTargets};
use tterm_ui::components::toast::ToastEntry;
use tterm_ui::tokens::palette::DARK;

use super::*;
use crate::app_window::state::WindowGeometry;
use crate::app_window::{state, theme};
use crate::config_state::ConfigState;
use crate::locale::{Locale, LocaleGlobal};
use crate::terminal_demo::binding::SessionManager;
use crate::terminal_demo::command::CommandSpec;
use crate::terminal_demo::keymap::{KeymapRouter, encoder_config};
use crate::terminal_demo::runtime::startup_checks::{
    TRANSITION_NOTICE_DISMISSED_KEY, acquire_gpui_client_lock, check_transition_migration_warning,
};
use crate::terminal_demo::runtime::{GpuiRuntime, test_runtime};
use crate::terminal_demo::window::Prototype;
use crate::terminal_demo::window::launch::PrototypeStartup;
use crate::terminal_demo::window::session_workspace;

/// Every step a failed launch can report, so the loop below cannot miss one.
const KINDS: [StartupFailureKind; 5] = [
    StartupFailureKind::ConfigDir,
    StartupFailureKind::Database,
    StartupFailureKind::Runtime,
    StartupFailureKind::SingleInstance,
    StartupFailureKind::OtherClientRunning,
];

fn failure(kind: StartupFailureKind) -> StartupFailure {
    StartupFailure {
        kind,
        message: format!("the {kind:?} step failed"),
        data_dir: Some(PathBuf::from("/tmp/tterm-gpui/data")),
        log_dir: Some(PathBuf::from("/tmp/tterm-gpui/logs")),
    }
}

#[test]
fn every_failure_kind_has_its_own_guidance() {
    let text = StartupErrorText::english();

    for (index, kind) in KINDS.iter().enumerate() {
        let guidance = text.guidance(*kind);
        assert!(!guidance.is_empty(), "{kind:?} needs actionable guidance");
        for other in &KINDS[index + 1..] {
            assert_ne!(
                guidance,
                text.guidance(*other),
                "{kind:?} and {other:?} must tell the user different things"
            );
        }
    }
}

#[test]
fn the_database_guidance_says_the_file_may_be_damaged() {
    let text = StartupErrorText::resolve(Language::En);

    assert!(
        text.guidance(StartupFailureKind::Database)
            .contains("damaged"),
        "a damaged database is the case the user has to recognise: {}",
        text.guidance(StartupFailureKind::Database)
    );
}

#[test]
fn a_missing_catalogue_falls_back_to_english() {
    let broken = CatalogueError::InvalidJson {
        language: Language::En,
        message: "the locale file is broken".to_string(),
    };

    let text = StartupErrorText::from_catalogue(Err(broken), Language::Zh);

    assert_eq!(text, StartupErrorText::english());
    assert_eq!(text.title, "tTerm could not start");
}

#[test]
fn the_catalogue_translates_the_report() {
    let english = StartupErrorText::resolve(Language::En);
    let chinese = StartupErrorText::resolve(Language::Zh);

    assert_ne!(english.title, chinese.title);
    assert_ne!(english.quit, chinese.quit);
    assert_eq!(
        english.guidance(StartupFailureKind::ConfigDir),
        StartupErrorText::english().config_dir
    );
}

#[test]
fn the_banner_summary_counts_the_warnings() {
    let english = Locale::new(Language::En);
    assert_eq!(banner_summary(&english, 1), "1 startup warning");
    assert_eq!(banner_summary(&english, 3), "3 startup warnings");

    let chinese = Locale::new(Language::Zh);
    assert_eq!(banner_summary(&chinese, 2), "2 条启动警告");
}

#[test]
fn the_other_client_guidance_says_which_folder_is_busy_in_both_languages() {
    let english = StartupErrorText::resolve(Language::En);
    let chinese = StartupErrorText::resolve(Language::Zh);

    let english_guidance = english.guidance(StartupFailureKind::OtherClientRunning);
    let chinese_guidance = chinese.guidance(StartupFailureKind::OtherClientRunning);
    assert!(
        english_guidance.contains("data folder"),
        "the guidance says which folder is busy: {english_guidance}"
    );
    assert!(
        english_guidance.contains("Tauri"),
        "the guidance names the client to close: {english_guidance}"
    );
    assert!(
        chinese_guidance.contains("数据文件夹"),
        "the Chinese guidance says which folder is busy: {chinese_guidance}"
    );
    assert_ne!(
        english_guidance, chinese_guidance,
        "the guidance follows the interface language"
    );
}

/// The folders one test owns, without the process-wide configuration.
fn temp_paths(root: &std::path::Path) -> AppPaths {
    AppPaths {
        config_dir: root.join("config"),
        data_dir: root.join("data"),
        local_data_dir: root.join("local"),
        cache_dir: root.join("cache"),
        log_dir: root.join("logs"),
        download_dir: None,
        temp_dir: root.join("temp"),
    }
}

#[test]
fn a_held_config_lock_is_the_other_client_failure() {
    let root = tempfile::tempdir().expect("create a temporary directory");
    let paths = temp_paths(root.path());
    let mut warnings = Vec::new();
    let tauri_lock = acquire_client_lock(&paths.config_dir, ClientKind::Tauri, "0.8.2")
        .expect("locking a writable directory is not an I/O error")
        .expect("the Tauri client takes the free lock");

    let failure = acquire_gpui_client_lock(&paths, true, &mut warnings)
        .expect_err("a held lock must stop the GPUI client");

    assert_eq!(failure.kind, StartupFailureKind::OtherClientRunning);
    assert_eq!(failure.data_dir.as_deref(), Some(paths.data_dir.as_path()));
    assert!(
        failure.message.contains("tauri"),
        "the message names the running client: {}",
        failure.message
    );
    assert!(
        warnings.is_empty(),
        "a conflict is the window's message, not a warning"
    );

    drop(tauri_lock);
    let gpui_lock = acquire_gpui_client_lock(&paths, true, &mut warnings)
        .expect("a free lock is not a failure")
        .expect("the GPUI client takes the lock once it is free");
    assert!(
        gpui_lock
            .path()
            .ends_with(tterm_core::db::client_lock::CLIENT_LOCK_FILE),
        "the guard holds the shared lock file: {:?}",
        gpui_lock.path()
    );
}

#[test]
fn a_disposable_run_takes_no_client_lock() {
    let root = tempfile::tempdir().expect("create a temporary directory");
    let paths = temp_paths(root.path());
    let mut warnings = Vec::new();

    let lock = acquire_gpui_client_lock(&paths, false, &mut warnings)
        .expect("a disposable run never fails on the lock");

    assert!(lock.is_none());
    assert!(
        !paths.config_dir.exists(),
        "the lock must not create the config directory"
    );
    assert!(warnings.is_empty());
}

/// A database that holds one saved profile, the user data an older Tauri
/// version left behind.
fn database_with_profile() -> Database {
    let database = Database::open_in_memory().expect("open the in-memory database");
    database
        .write(|connection| {
            connection
                .execute(
                    "INSERT INTO profiles (id, position, data) VALUES ('p1', 0, '{}')",
                    [],
                )
                .map(|_| ())
                .map_err(|error| format!("insert the profile: {error}"))
        })
        .expect("the fixture profile is stored");
    database
}

#[test]
fn a_fresh_database_has_no_transition_warning() {
    let database = Database::open_in_memory().expect("open the in-memory database");

    let warning = database
        .read(|connection| check_transition_migration_warning(connection, Language::En))
        .expect("the check reads a fresh database");

    assert_eq!(warning, None, "a fresh install has nothing to migrate");
}

#[test]
fn user_data_without_the_migration_marker_warns_in_both_languages() {
    let database = database_with_profile();

    let english = database
        .read(|connection| check_transition_migration_warning(connection, Language::En))
        .expect("the check reads the database")
        .expect("user data without the marker needs the transition release");
    let chinese = database
        .read(|connection| check_transition_migration_warning(connection, Language::Zh))
        .expect("the check reads the database")
        .expect("user data without the marker needs the transition release");

    assert!(english.contains("localStorage"), "{english}");
    assert!(chinese.contains("localStorage"), "{chinese}");
    assert_ne!(
        english, chinese,
        "the warning follows the interface language"
    );
}

#[test]
fn a_migrated_database_has_no_transition_warning() {
    let database = database_with_profile();
    database
        .write(|connection| {
            meta::set(
                connection,
                "frontend.migrated",
                &serde_json::json!({ "version": 1 }),
            )
        })
        .expect("mark the frontend state migrated");

    let warning = database
        .read(|connection| check_transition_migration_warning(connection, Language::En))
        .expect("the check reads the database");

    assert_eq!(warning, None, "the transition release already ran");
}

#[test]
fn a_dismissed_transition_notice_has_no_warning() {
    let database = database_with_profile();
    database
        .write(|connection| meta::set(connection, TRANSITION_NOTICE_DISMISSED_KEY, &true))
        .expect("record the dismissed notice");

    let warning = database
        .read(|connection| check_transition_migration_warning(connection, Language::En))
        .expect("the check reads the database");

    assert_eq!(warning, None, "the user acknowledged the notice");
}

/// The platform opener a test controls: it records paths, or fails on purpose.
struct RecordingOpen {
    opened: Arc<Mutex<Vec<PathBuf>>>,
    failure: Option<&'static str>,
}

impl RecordingOpen {
    fn recording() -> Self {
        Self {
            opened: Arc::new(Mutex::new(Vec::new())),
            failure: None,
        }
    }

    fn failing(reason: &'static str) -> Self {
        Self {
            opened: Arc::new(Mutex::new(Vec::new())),
            failure: Some(reason),
        }
    }

    fn opened(&self) -> Arc<Mutex<Vec<PathBuf>>> {
        Arc::clone(&self.opened)
    }
}

impl OpenTargets for RecordingOpen {
    fn open_url(&self, _url: String) -> PlatformFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn open_file(&self, path: PathBuf) -> PlatformFuture<'_, ()> {
        let opened = Arc::clone(&self.opened);
        let failure = self.failure;
        Box::pin(async move {
            if let Some(reason) = failure {
                return Err(reason.to_string());
            }
            opened
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(path);
            Ok(())
        })
    }

    fn reveal(&self, _path: PathBuf) -> PlatformFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn open_with(&self, _program: String, _path: PathBuf) -> PlatformFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn choose_application(&self, _path: PathBuf) -> PlatformFuture<'_, bool> {
        Box::pin(async { Ok(true) })
    }

    fn applications_for(&self, _file_name: String) -> PlatformFuture<'_, Vec<ApplicationChoice>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn application_icons(
        &self,
        _programs: Vec<String>,
    ) -> PlatformFuture<'_, HashMap<String, Option<Vec<u8>>>> {
        Box::pin(async { Ok(HashMap::new()) })
    }
}

fn show(
    cx: &mut TestAppContext,
    failure: StartupFailure,
    open: Arc<dyn OpenTargets>,
    relaunch: Arc<dyn Fn() -> Result<(), String>>,
) -> (Entity<StartupErrorView>, &mut VisualTestContext) {
    cx.add_window_view(|_, _| {
        StartupErrorView::with_relaunch(failure, StartupErrorText::english(), DARK, open, relaunch)
    })
}

fn render(visual: &mut VisualTestContext) {
    visual.update(|window, cx| window.render_frame(cx));
}

fn shows(visual: &mut VisualTestContext, id: &'static str) -> bool {
    visual.update(|window, _| window.try_find(id).is_some())
}

fn shows_label(visual: &mut VisualTestContext, label: &str) -> bool {
    visual.update(|window, _| window.try_find_by_label(label).is_some())
}

fn pump_until(
    visual: &mut VisualTestContext,
    what: &str,
    mut condition: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        visual.run_until_parked();
        if condition(visual) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Clicks a toast button whose number is only known at run time.
///
/// `debug_bounds` needs a `'static` selector, so one string is leaked per
/// click; the tests are short-lived processes.
fn click_toast(visual: &mut VisualTestContext, id: u64) {
    let selector: &'static str = Box::leak(format!("toast-dismiss-{id}").into_boxed_str());
    visual.update(|window, cx| window.render_frame(cx));
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} should be laid out"));
    let center = bounds.center();
    visual.simulate_mouse_down(center, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(center, MouseButton::Left, Default::default());
    visual.update(|window, cx| window.render_frame(cx));
}

#[gpui_kit::test]
fn every_failure_kind_renders_its_guidance_and_message(cx: &mut TestAppContext) {
    for kind in KINDS {
        let failure = failure(kind);
        let text = StartupErrorText::english();
        let (_, visual) = show(
            cx,
            failure.clone(),
            Arc::new(RecordingOpen::recording()),
            Arc::new(|| Ok(())),
        );
        render(visual);

        for id in [
            ERROR_ID,
            TITLE_ID,
            GUIDANCE_ID,
            MESSAGE_ID,
            DATA_DIR_ID,
            LOG_DIR_ID,
        ] {
            assert!(shows(visual, id), "{kind:?} must render the {id} element");
        }
        assert!(
            shows_label(visual, text.guidance(kind)),
            "{kind:?} must render its own guidance"
        );
        assert!(
            shows_label(visual, &failure.message),
            "{kind:?} must render the raw error message"
        );
        for id in [OPEN_DATA_ID, RETRY_ID, QUIT_ID] {
            assert!(shows(visual, id), "{kind:?} must offer the {id} button");
        }
    }
}

#[gpui_kit::test]
fn a_failure_without_folders_hides_the_open_button(cx: &mut TestAppContext) {
    let mut failure = failure(StartupFailureKind::ConfigDir);
    failure.data_dir = None;
    failure.log_dir = None;
    let (_, visual) = show(
        cx,
        failure,
        Arc::new(RecordingOpen::recording()),
        Arc::new(|| Ok(())),
    );
    render(visual);

    assert!(!shows(visual, OPEN_DATA_ID));
    assert!(!shows(visual, DATA_DIR_ID));
    assert!(!shows(visual, LOG_DIR_ID));
    assert!(shows(visual, RETRY_ID) && shows(visual, QUIT_ID));
}

#[gpui_kit::test]
fn opening_the_data_folder_uses_the_platform_opener(cx: &mut TestAppContext) {
    let failure = failure(StartupFailureKind::Database);
    let expected = failure
        .data_dir
        .clone()
        .expect("the failure has a data folder");
    let open = Arc::new(RecordingOpen::recording());
    let opened = open.opened();
    let (_, visual) = show(cx, failure, open, Arc::new(|| Ok(())));
    render(visual);

    visual.update(|window, cx| window.click(OPEN_DATA_ID, cx));

    pump_until(visual, "the folder opener", |_| {
        !opened
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty()
    });
    assert_eq!(
        opened
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_slice(),
        [expected]
    );
}

#[gpui_kit::test]
fn a_failed_open_is_reported_in_the_window(cx: &mut TestAppContext) {
    let open = Arc::new(RecordingOpen::failing("no file manager is available"));
    let (view, visual) = show(
        cx,
        failure(StartupFailureKind::Database),
        open,
        Arc::new(|| Ok(())),
    );
    render(visual);

    visual.update(|window, cx| window.click(OPEN_DATA_ID, cx));

    pump_until(visual, "the open failure", |visual| {
        // The update arrives on the window's timer, which a test only fires
        // when it advances the clock itself.
        visual
            .executor()
            .advance_clock(OPEN_POLL_INTERVAL + Duration::from_millis(1));
        visual.update(|_, cx| view.read(cx).action_error.is_some())
    });
    let error = visual.update(|_, cx| view.read(cx).action_error.clone());
    assert_eq!(error.as_deref(), Some("no file manager is available"));
    render(visual);
    assert!(shows(visual, ACTION_ERROR_ID));
}

#[gpui_kit::test]
fn a_failed_retry_keeps_the_window_and_reports_why(cx: &mut TestAppContext) {
    let (view, visual) = show(
        cx,
        failure(StartupFailureKind::Runtime),
        Arc::new(RecordingOpen::recording()),
        Arc::new(|| Err("the executable could not be started".to_string())),
    );
    render(visual);

    visual.update(|window, cx| window.click(RETRY_ID, cx));
    render(visual);

    let error = visual.update(|_, cx| view.read(cx).action_error.clone());
    assert_eq!(
        error.as_deref(),
        Some("the executable could not be started")
    );
    assert!(shows(visual, ACTION_ERROR_ID));
    assert!(shows(visual, RETRY_ID), "the retry button stays reachable");
}

#[gpui_kit::test]
fn a_successful_retry_quits_without_reporting_an_error(cx: &mut TestAppContext) {
    let (view, visual) = show(
        cx,
        failure(StartupFailureKind::Database),
        Arc::new(RecordingOpen::recording()),
        Arc::new(|| Ok(())),
    );
    render(visual);

    visual.update(|window, cx| window.click(RETRY_ID, cx));
    render(visual);

    assert!(visual.update(|_, cx| view.read(cx).action_error.is_none()));
    assert!(!shows(visual, ACTION_ERROR_ID));
}

#[gpui_kit::test]
fn quit_ends_the_application_cleanly(cx: &mut TestAppContext) {
    let (view, visual) = show(
        cx,
        failure(StartupFailureKind::SingleInstance),
        Arc::new(RecordingOpen::recording()),
        Arc::new(|| Ok(())),
    );
    render(visual);

    visual.update(|window, cx| window.click(QUIT_ID, cx));

    assert!(visual.update(|_, cx| view.read(cx).action_error.is_none()));
}

#[gpui_kit::test]
fn closing_the_error_window_is_clean(cx: &mut TestAppContext) {
    let (_, visual) = show(
        cx,
        failure(StartupFailureKind::ConfigDir),
        Arc::new(RecordingOpen::recording()),
        Arc::new(|| Ok(())),
    );
    render(visual);

    // The window is the whole application here, so closing it must not leave
    // anything behind that panics on the way out.
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn the_startup_warning_toast_lists_and_dismisses_warnings(cx: &mut TestAppContext) {
    let mut harness = WorkspaceHarness::new(cx);
    let warnings = vec![
        "Failed to clear WebDAV downloads: disk full".to_string(),
        "The saved workspace could not be read: damaged file".to_string(),
    ];
    harness.set_warnings(warnings.clone());

    render(harness.visual);
    assert!(
        !shows(harness.visual, "startup-warning-banner"),
        "the warnings no longer draw a banner above the workspace"
    );
    let toast = harness
        .startup_toast()
        .expect("the warnings are listed in the toast stack");
    assert_eq!(toast.item.variant, ToastVariant::Destructive);
    assert_eq!(toast.item.title, "Startup warnings");
    let description = toast
        .item
        .description
        .as_deref()
        .expect("the toast describes the warnings");
    assert!(
        description.contains("2 startup warnings"),
        "the toast counts the warnings: {description}"
    );
    for warning in &warnings {
        assert!(
            description.contains(warning),
            "the toast lists {warning}: {description}"
        );
    }

    click_toast(harness.visual, toast.item.id);

    render(harness.visual);
    assert!(
        harness.startup_toast().is_none(),
        "the dismiss removes the toast"
    );
    assert!(!harness.has_startup_toast());

    // Setting the list again shows the toast, and an empty list takes it down
    // even though nobody pressed the button.
    harness.set_warnings(warnings);
    render(harness.visual);
    assert!(harness.has_startup_toast());
    harness.set_warnings(Vec::new());
    render(harness.visual);
    assert!(harness.startup_toast().is_none());
    assert!(!harness.has_startup_toast());
}

/// The production window over a test runtime, for the warning toast test.
struct WorkspaceHarness<'a> {
    _runtime: GpuiRuntime,
    _root: Entity<gpui_kit::base::Root>,
    workspace: Entity<Prototype>,
    visual: &'a mut VisualTestContext,
}

impl<'a> WorkspaceHarness<'a> {
    fn new(cx: &'a mut TestAppContext) -> Self {
        let mut runtime = test_runtime();
        let events = std::mem::replace(
            &mut runtime.events,
            tokio::sync::mpsc::unbounded_channel().1,
        );
        cx.executor().allow_parking();
        cx.update(|cx| {
            gpui_kit::init(cx);
            tterm_terminal_view::view::bind_keys(cx);
        });
        let mut built = None;
        let (root, visual) = cx.add_window_view(|window, cx| {
            let workspace = cx.new(|cx| workspace(&runtime, events, cx));
            built = Some(workspace.clone());
            gpui_kit::base::Root::new(workspace, window, cx)
        });
        let workspace = built.expect("the workspace entity is built with the window");
        Self {
            _runtime: runtime,
            _root: root,
            workspace,
            visual,
        }
    }

    fn set_warnings(&mut self, warnings: Vec<String>) {
        let workspace = self.workspace.clone();
        self.visual.update(|_, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.set_startup_warnings(warnings, cx);
            });
        });
    }

    /// The startup-warnings toast, if the stack still shows it.
    fn startup_toast(&mut self) -> Option<ToastEntry> {
        let workspace = self.workspace.clone();
        self.visual.update(|_, cx| {
            workspace
                .read(cx)
                .ui
                .toast_center
                .read(cx)
                .entries()
                .iter()
                .find(|entry| entry.tab_id.as_deref() == Some(STARTUP_WARNINGS_TOAST_KEY))
                .cloned()
        })
    }

    /// Whether the persistent startup-warnings toast is still up.
    fn has_startup_toast(&mut self) -> bool {
        let workspace = self.workspace.clone();
        self.visual.update(|_, cx| {
            workspace
                .read(cx)
                .ui
                .toast_center
                .read(cx)
                .has_persistent(STARTUP_WARNINGS_TOAST_KEY)
        })
    }
}

fn workspace(
    runtime: &GpuiRuntime,
    events: tokio::sync::mpsc::UnboundedReceiver<AppEvent>,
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

fn test_shell() -> CommandSpec {
    #[cfg(windows)]
    {
        CommandSpec::Program {
            program: "cmd.exe".to_string(),
            args: vec!["/d".to_string(), "/q".to_string()],
        }
    }
    #[cfg(not(windows))]
    {
        CommandSpec::Program {
            program: "/bin/sh".to_string(),
            args: Vec::new(),
        }
    }
}

/// The warning toast uses the same keys the report does, so a rename cannot
/// drift.
#[test]
fn the_banner_uses_the_registered_startup_keys() {
    assert_eq!(
        keys::startup::WARNING_TITLE.as_str(),
        "startupError.warningTitle"
    );
    assert_eq!(
        keys::startup::WARNINGS_SUMMARY.as_str(),
        "startupError.warningsSummary"
    );
    assert_eq!(
        keys::startup::WARNING_DISMISS.as_str(),
        "startupError.warningDismiss"
    );
}
