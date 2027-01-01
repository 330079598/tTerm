//! Window tests for the updater: the settings route, the persistent toasts,
//! the modal and the background schedule.
//!
//! The platform's `Updates` capability is scripted here, so no test reaches
//! GitHub: a check answers with the queued result, a download reports a fixed
//! progress and waits on a gate, and an install records that it ran.

use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Context, Entity, TestAppContext, VisualTestContext};
use tokio::sync::Notify;
use tokio::sync::mpsc::UnboundedReceiver;
use tterm_core::config::AppConfig;
use tterm_core::events::AppEvent;
use tterm_core::events::background::BackgroundEvent;
use tterm_core::i18n::language::Language;
use tterm_core::updater::state::{UpdateChannel, UpdateStatus};
use tterm_platform::PlatformFuture;
use tterm_platform::updates::{
    AvailableUpdate, DownloadEvent, DownloadedUpdate, UpdateMetadata, UpdateProgress, Updates,
};
use tterm_ui::components::toast::{ToastEntry, ToastVariant};

use crate::app::binding::SessionManager;
use crate::app::command::CommandSpec;
use crate::app::keymap::{KeymapRouter, encoder_config};
use crate::app::runtime::exit;
use crate::app::runtime::{GpuiRuntime, test_runtime_with_updates};
use crate::app::window::settings::settings_page::tabs::SettingsTab;
use crate::app::window::{Prototype, PrototypeStartup};
use crate::app_window::state::{SaveQueue, WindowGeometry};
use crate::app_window::theme;
use crate::config_state::ConfigState;
use crate::locale::{Locale, LocaleGlobal};
use crate::settings::updates;

use super::TOAST_KEY;
use super::modal;

/// How long one window test waits for a state the updater reports.
const DEADLINE: Duration = Duration::from_secs(10);

/// One scripted answer for a check.
pub(super) type CheckResult = Result<Option<String>, String>;

/// The scripted platform updater one window test installs.
struct MockUpdates {
    state: Arc<Mutex<MockState>>,
}

/// What the scripted updater has seen and must answer next.
struct MockState {
    /// The release every check answers with unless a result is queued.
    release: Option<String>,
    /// Answers consumed before the default release.
    results: VecDeque<CheckResult>,
    /// Every endpoint a check asked for, oldest first.
    endpoints: Vec<String>,
    /// How many installs the platform adapter ran.
    installs: usize,
    /// When set, a download waits here after its first progress report.
    gate: Option<Arc<Notify>>,
}

impl MockUpdates {
    fn new(release: Option<&str>) -> Self {
        Self {
            state: Arc::new(Mutex::new(MockState {
                release: release.map(str::to_string),
                results: VecDeque::new(),
                endpoints: Vec::new(),
                installs: 0,
                gate: None,
            })),
        }
    }

    fn queue(&self, result: CheckResult) {
        self.lock().results.push_back(result);
    }

    /// Makes the next download wait for [`Self::release_download`].
    fn gate_download(&self) {
        self.lock().gate = Some(Arc::new(Notify::new()));
    }

    /// Lets the gated download report its final progress and finish.
    fn release_download(&self) {
        if let Some(gate) = self.lock().gate.clone() {
            gate.notify_one();
        }
    }

    fn endpoints(&self) -> Vec<String> {
        self.lock().endpoints.clone()
    }

    fn installs(&self) -> usize {
        self.lock().installs
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, MockState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Updates for MockUpdates {
    fn check(&self, endpoint: String) -> PlatformFuture<'_, Option<Box<dyn AvailableUpdate>>> {
        let mut state = self.lock();
        state.endpoints.push(endpoint);
        let result = state.results.pop_front();
        let version = match result {
            Some(result) => result,
            None => Ok(state.release.clone()),
        };
        let shared = Arc::clone(&self.state);
        let gate = state.gate.clone();
        Box::pin(async move {
            version.map(|version| {
                version.map(|version| {
                    Box::new(MockRelease {
                        version,
                        state: shared,
                        gate,
                    }) as Box<dyn AvailableUpdate>
                })
            })
        })
    }
}

/// The release a check found.
struct MockRelease {
    version: String,
    state: Arc<Mutex<MockState>>,
    gate: Option<Arc<Notify>>,
}

impl AvailableUpdate for MockRelease {
    fn metadata(&self) -> UpdateMetadata {
        UpdateMetadata {
            version: self.version.clone(),
            current_version: "0.0.0".to_string(),
            body: Some("### Fixes\n\n- Faster checks".to_string()),
            date: None,
        }
    }

    fn download(
        self: Box<Self>,
        progress: Arc<dyn UpdateProgress>,
    ) -> PlatformFuture<'static, Box<dyn DownloadedUpdate>> {
        let state = Arc::clone(&self.state);
        Box::pin(async move {
            progress.report(DownloadEvent::Started {
                content_length: Some(100),
            });
            progress.report(DownloadEvent::Progress { chunk_length: 50 });
            // A gated download parks here, so the window test can inspect the
            // progress toast before the release finishes.
            if let Some(gate) = self.gate {
                gate.notified().await;
            }
            progress.report(DownloadEvent::Finished);
            Ok(Box::new(MockDownload {
                bytes: vec![0, 1, 2, 3],
                state,
            }) as Box<dyn DownloadedUpdate>)
        })
    }
}

/// The verified download the installer receives.
struct MockDownload {
    bytes: Vec<u8>,
    state: Arc<Mutex<MockState>>,
}

impl DownloadedUpdate for MockDownload {
    fn take_bytes(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.bytes)
    }

    fn install(self: Arc<Self>, _bytes: Vec<u8>) -> PlatformFuture<'static, ()> {
        let state = Arc::clone(&self.state);
        Box::pin(async move {
            let mut state = state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state.installs += 1;
            Ok(())
        })
    }
}

/// The saved settings the update tests start from: the release is downloaded
/// only after the user answers the modal, as `AppConfig`'s own default does.
fn manual_config() -> AppConfig {
    AppConfig {
        auto_download_updates: false,
        ..AppConfig::default()
    }
}

fn test_shell() -> CommandSpec {
    #[cfg(windows)]
    let (program, args) = (
        "cmd.exe",
        vec![
            "/d".into(),
            "/q".into(),
            "/k".into(),
            "prompt".into(),
            "UPDATES".into(),
        ],
    );
    #[cfg(not(windows))]
    let (program, args) = (
        "/usr/bin/env",
        vec![
            "PS1=UPDATES".into(),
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

fn make_workspace(
    runtime: &GpuiRuntime,
    events: UnboundedReceiver<AppEvent>,
    config: AppConfig,
    cx: &mut Context<Prototype>,
) -> Prototype {
    let keymap = Rc::new(KeymapRouter::new(&config.keymap, cfg!(target_os = "macos")));
    let locale = cx.new(|_| Locale::new(Language::En));
    LocaleGlobal::set(cx, locale.clone());
    let handle = runtime._runtime.handle();
    let queue = SaveQueue::start(handle, Arc::new(|_| Ok(())));
    let geometry = cx.new(|_| WindowGeometry::new(None, Default::default(), queue));
    let config = cx.new(|_| ConfigState::new(config, handle));
    Prototype::new(
        cx,
        PrototypeStartup {
            command: test_shell(),
            workspace: crate::app::window::session::session_workspace::test_startup(handle),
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

/// Closes a test window when the owning value drops, even on a panic.
struct WindowGuard {
    cx: TestAppContext,
    handle: gpui_kit::AnyWindowHandle,
}

impl WindowGuard {
    fn new(visual: &VisualTestContext) -> Self {
        let handle = gpui_kit::VisualContext::window_handle(visual);
        Self {
            cx: visual.cx.clone(),
            handle,
        }
    }
}

impl Drop for WindowGuard {
    fn drop(&mut self) {
        let _ = gpui_kit::AppContext::update_window(&mut self.cx, self.handle, |_, window, _| {
            window.remove_window();
        });
    }
}

struct WindowRoot<T: 'static> {
    root: Entity<T>,
    _guard: WindowGuard,
}

impl<T: 'static> WindowRoot<T> {
    fn new(root: Entity<T>, visual: &VisualTestContext) -> Self {
        Self {
            root,
            _guard: WindowGuard::new(visual),
        }
    }
}

impl<T: 'static> std::ops::Deref for WindowRoot<T> {
    type Target = Entity<T>;

    fn deref(&self) -> &Self::Target {
        &self.root
    }
}

fn open_window<'a>(
    cx: &'a mut TestAppContext,
    runtime: &mut GpuiRuntime,
    config: AppConfig,
) -> (WindowRoot<Prototype>, &'a mut VisualTestContext) {
    let core_events = std::mem::replace(
        &mut runtime.events,
        tokio::sync::mpsc::unbounded_channel().1,
    );
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        tterm_terminal_view::view::bind_keys(cx);
    });
    let (root, visual) =
        cx.add_window_view(|_, cx| make_workspace(runtime, core_events, config, cx));
    (WindowRoot::new(root, &*visual), visual)
}

fn pump(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    visual.update(|window, cx| window.render_frame(cx));
}

/// Pumps the window until `condition` holds, failing with `what` after the
/// deadline.
fn pump_until(
    visual: &mut VisualTestContext,
    what: &str,
    mut condition: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let deadline = Instant::now() + DEADLINE;
    loop {
        pump(visual);
        if condition(visual) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn click(visual: &mut VisualTestContext, id: &'static str) {
    pump(visual);
    let bounds = visual
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} should be laid out"));
    visual.simulate_click(bounds.center(), Default::default());
    pump(visual);
}

fn status(visual: &mut VisualTestContext, root: &Entity<Prototype>) -> UpdateStatus {
    visual.update(|_, cx| {
        let prototype = root.read(cx);
        prototype.ui.update_manager.read(cx).state().status
    })
}

fn wait_for_status(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    wanted: UpdateStatus,
    what: &str,
) {
    pump_until(visual, what, |visual| status(visual, root) == wanted);
}

fn open_updates_page(visual: &mut VisualTestContext, root: &Entity<Prototype>) {
    visual.update(|window, cx| {
        root.update(cx, |prototype, cx| {
            prototype.open_settings(window, cx);
            prototype.ui.settings_page.update(cx, |page, cx| {
                page.open_tab(SettingsTab::Updates, window, cx)
            });
        });
    });
    pump(visual);
}

/// The updater's persistent toast, if it is still on screen.
fn update_toast(visual: &mut VisualTestContext, root: &Entity<Prototype>) -> Option<ToastEntry> {
    visual.update(|_, cx| {
        let prototype = root.read(cx);
        prototype
            .ui
            .toast_center
            .read(cx)
            .entries()
            .iter()
            .find(|entry| entry.tab_id.as_deref() == Some(TOAST_KEY))
            .cloned()
    })
}

/// Clicks the action button of one toast.
fn click_toast_action(visual: &mut VisualTestContext, entry: &ToastEntry) {
    let selector: &'static str =
        Box::leak(format!("toast-action-{}", entry.item.id).into_boxed_str());
    click(visual, selector);
}

#[gpui_kit::test]
fn a_manual_check_downloads_installs_and_restarts_from_the_toast(cx: &mut TestAppContext) {
    let updates = Arc::new(MockUpdates::new(Some("1.4.0")));
    let mut runtime = test_runtime_with_updates(updates.clone());
    let (root, visual) = open_window(cx, &mut runtime, manual_config());

    open_updates_page(visual, &root);
    click(visual, updates::CHECK_NOW_ID);
    wait_for_status(
        visual,
        &root,
        UpdateStatus::Available,
        "the available update",
    );

    // The manual check found a release, so Settings > Updates and the modal
    // both show it.
    assert!(
        run_ui(visual, &root, |prototype, cx| prototype
            .ui
            .update_manager
            .read(cx)
            .modal_visible()),
        "the available release must ask for an answer"
    );
    assert!(
        visual.debug_bounds(modal::DIALOG_ID).is_some(),
        "the available modal must be laid out"
    );
    assert!(
        visual.debug_bounds(modal::RELEASE_NOTES_ID).is_some(),
        "the release notes must be rendered inside the modal"
    );
    let page_state = {
        let page = run_ui(visual, &root, |prototype, cx| {
            prototype
                .ui
                .settings_page
                .read(cx)
                .updates_setting()
                .clone()
        });
        visual.update(|_, cx| page.read(cx).update_state().cloned())
    };
    assert_eq!(
        page_state.map(|state| state.status),
        Some(UpdateStatus::Available),
        "the settings page must follow the same state as the modal"
    );

    click(visual, modal::DOWNLOAD_ID);
    wait_for_status(visual, &root, UpdateStatus::Ready, "the installed release");
    assert_eq!(updates.installs(), 1, "the installer must run once");
    assert!(
        !run_ui(visual, &root, |prototype, cx| prototype
            .ui
            .update_manager
            .read(cx)
            .modal_visible()),
        "a ready release gets the toast, not the modal"
    );

    let toast = update_toast(visual, &root).expect("the ready toast");
    assert_eq!(toast.item.variant, ToastVariant::Success);
    assert_eq!(toast.item.title, "Update ready");
    let action = toast
        .action
        .clone()
        .expect("the ready toast offers Restart");
    assert_eq!(action.label.as_ref(), "Restart");

    click_toast_action(visual, &toast);
    visual.run_until_parked();
    assert!(!exit::restart_requested());
    visual.simulate_prompt_answer("Cancel");
    visual.run_until_parked();
    assert!(!exit::restart_requested());
    let toast = update_toast(visual, &root).expect("cancelling preserves the restart action");
    click_toast_action(visual, &toast);
    visual.run_until_parked();
    visual.simulate_prompt_answer("Restart anyway");
    visual.run_until_parked();
    assert!(
        exit::restart_requested(),
        "the toast action must ask the process to restart"
    );
    exit::clear_restart_request();
    assert!(!exit::restart_requested());
}

#[gpui_kit::test]
fn an_automatic_download_skips_the_available_modal_and_offers_install(cx: &mut TestAppContext) {
    let updates = Arc::new(MockUpdates::new(Some("1.4.0")));
    let mut runtime = test_runtime_with_updates(updates.clone());
    let config = AppConfig {
        auto_download_updates: true,
        ..AppConfig::default()
    };
    let (root, visual) = open_window(cx, &mut runtime, config);
    updates.gate_download();

    // Wait until the window adopted the saved download switch.
    pump_until(visual, "the automatic download preference", |visual| {
        run_ui(visual, &root, |prototype, cx| {
            prototype.ui.update_manager.read(cx).auto_download()
        })
    });
    visual.update(|_, cx| {
        root.update(cx, |prototype, cx| {
            prototype
                .ui
                .update_manager
                .update(cx, |manager, cx| manager.trigger_background_check(cx));
        });
    });
    wait_for_status(visual, &root, UpdateStatus::Downloading, "the download");
    assert!(
        !run_ui(visual, &root, |prototype, cx| prototype
            .ui
            .update_manager
            .read(cx)
            .modal_visible()),
        "an automatic download must not stop at the available modal"
    );
    let toast = update_toast(visual, &root).expect("the progress toast");
    assert_eq!(
        toast.item.description.as_deref(),
        Some("Version 1.4.0: 50%"),
        "the progress toast reports the percentage the download reached"
    );

    updates.release_download();
    wait_for_status(
        visual,
        &root,
        UpdateStatus::Downloaded,
        "the downloaded release",
    );
    assert!(
        run_ui(visual, &root, |prototype, cx| prototype
            .ui
            .update_manager
            .read(cx)
            .modal_visible()),
        "a downloaded release asks whether to install it"
    );
    assert!(
        visual.debug_bounds(modal::INSTALL_ID).is_some(),
        "the downloaded modal offers Install"
    );
    assert!(
        run_ui(visual, &root, |prototype, cx| prototype
            .ui
            .update_manager
            .read(cx)
            .state()
            .notes
            .is_some()),
        "the found release keeps its notes for the settings page"
    );
}

#[gpui_kit::test]
fn an_error_toast_offers_retry_and_recovers(cx: &mut TestAppContext) {
    let updates = Arc::new(MockUpdates::new(Some("1.4.0")));
    updates.queue(Err("The update server is unreachable".to_string()));
    let mut runtime = test_runtime_with_updates(updates.clone());
    let (root, visual) = open_window(cx, &mut runtime, manual_config());

    open_updates_page(visual, &root);
    click(visual, updates::CHECK_NOW_ID);
    wait_for_status(visual, &root, UpdateStatus::Error, "the failed check");
    let toast = update_toast(visual, &root).expect("the failure toast");
    assert_eq!(toast.item.variant, ToastVariant::Destructive);
    assert_eq!(toast.item.title, "Update failed");
    assert_eq!(
        toast.item.description.as_deref(),
        Some("The update server is unreachable")
    );
    let action = toast
        .action
        .clone()
        .expect("a retryable failure offers Retry");
    assert_eq!(action.label.as_ref(), "Retry");

    click_toast_action(visual, &toast);
    wait_for_status(visual, &root, UpdateStatus::Available, "the retried check");
    assert!(
        run_ui(visual, &root, |prototype, cx| prototype
            .ui
            .update_manager
            .read(cx)
            .modal_visible()),
        "the retried check shows the release it found"
    );
}

#[gpui_kit::test]
fn a_channel_switch_rechecks_the_new_channel(cx: &mut TestAppContext) {
    let updates = Arc::new(MockUpdates::new(Some("1.4.0")));
    let mut runtime = test_runtime_with_updates(updates.clone());
    let (root, visual) = open_window(cx, &mut runtime, manual_config());

    let config = run_ui(visual, &root, |prototype, _| {
        prototype.factory.config.clone()
    });
    // The production writer names the real config file, so the window's own
    // writer is replaced with one that only applies the edit to its snapshot.
    visual.update(|_, cx| {
        config.update(cx, |state, _| {
            state.set_update_settings_writer(
                crate::config_state::updates::isolated_update_settings_writer(),
            )
        })
    });
    visual.update(|_, cx| {
        std::mem::drop(config.update(cx, |state, cx| {
            state.save_update_channel("beta-dev".to_string(), cx)
        }));
    });
    pump_until(visual, "the saved channel", |visual| {
        visual.update(|_, cx| config.read(cx).config().update_channel == "beta-dev")
    });

    let beta = tterm_core::updater::policy::update_endpoint("beta-dev");
    pump_until(visual, "the check of the new channel", |_| {
        updates.endpoints().iter().any(|endpoint| endpoint == beta)
    });
    assert_eq!(
        run_ui(visual, &root, |prototype, cx| prototype
            .ui
            .update_manager
            .read(cx)
            .state()
            .channel),
        UpdateChannel::BetaDev
    );
}

#[gpui_kit::test]
fn the_tray_update_item_opens_the_updates_page_and_checks(cx: &mut TestAppContext) {
    let updates = Arc::new(MockUpdates::new(Some("1.4.0")));
    let mut runtime = test_runtime_with_updates(updates.clone());
    let services = Arc::clone(&runtime.services);
    let (root, visual) = open_window(cx, &mut runtime, manual_config());

    services
        .shared
        .events
        .emit(AppEvent::Background(BackgroundEvent::CheckUpdates))
        .expect("the window accepts the tray request");

    pump_until(visual, "the Updates settings page", |visual| {
        run_ui(visual, &root, |prototype, cx| {
            prototype.settings_is_open()
                && prototype.ui.settings_page.read(cx).active_tab() == SettingsTab::Updates
        })
    });
    let stable = tterm_core::updater::policy::update_endpoint("stable");
    pump_until(visual, "the manual check the tray asked for", |_| {
        updates
            .endpoints()
            .iter()
            .any(|endpoint| endpoint == stable)
    });
    assert!(
        run_ui(visual, &root, |prototype, cx| prototype
            .ui
            .update_manager
            .read(cx)
            .last_check_at
            .is_some()),
        "a completed check records when it finished"
    );
}

/// Reads one value from the window's prototype.
fn run_ui<T>(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    read: impl FnOnce(&Prototype, &gpui_kit::App) -> T,
) -> T {
    visual.update(|_, cx| read(root.read(cx), cx))
}
