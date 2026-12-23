use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext, Entity, Modifiers, TestAppContext, VisualTestContext};
use tokio::sync::mpsc::UnboundedReceiver;
use tterm_core::background::CloseBehavior;
use tterm_core::config::AppConfig;
use tterm_core::events::terminal::TerminalEvent;
use tterm_core::i18n::language::Language;
use tterm_terminal::grid::{CellSize, GridSize};
use tterm_terminal::terminal::{Config, Terminal};
use tterm_terminal_view::view::{TerminalView, TerminalViewConfig};

use super::super::session_workspace;
use super::*;
use crate::app_window::logical_bounds::LogicalBounds;
use crate::app_window::state::{SaveQueue, SavedWindowState, StateWriter, WindowGeometry};
use crate::app_window::theme;
use crate::config_state::{CloseBehaviorWriter, ConfigState};
use crate::locale::{Locale, LocaleGlobal};
use crate::sftp_drawer::dialog_state::SftpDialogState;
use crate::sftp_drawer::edit_state::RemoteFileEditState;
use crate::sftp_drawer::loader::SftpDirectoryLoader;
use crate::terminal_demo::binding::SessionManager;
use crate::terminal_demo::command::CommandSpec;
use crate::terminal_demo::keymap::{KeymapRouter, encoder_config};
use crate::terminal_demo::runtime::{GpuiRuntime, test_runtime};
use crate::terminal_demo::window::{Prototype, PrototypeStartup};

const CLOSE_DIALOG: &str = "close-request-dialog";
const CLOSE_QUIT: &str = "close-request-quit";
const CLOSE_BACKGROUND: &str = "close-request-background";
const REMEMBER: &str = "close-request-remember";
const SAVE_RETRY: &str = "close-request-save-retry";
const QUIT_DIALOG: &str = "quit-guard-dialog";
const QUIT_QUIT: &str = "quit-guard-quit";
const CLOSE_ERROR_DIALOG: &str = "close-error-dialog";
const CLOSE_ERROR_CANCEL: &str = "close-error-cancel";

fn close() -> AppEvent {
    AppEvent::Background(BackgroundEvent::CloseRequested)
}

fn quit(blockers: QuitBlockers) -> AppEvent {
    AppEvent::Background(BackgroundEvent::QuitRequested(blockers))
}

fn will_quit() -> AppEvent {
    AppEvent::Background(BackgroundEvent::WillQuit)
}

fn blockers() -> QuitBlockers {
    QuitBlockers {
        tunnels: 2,
        unuploaded_files: vec!["nginx.conf".to_string()],
    }
}

fn no_write() -> CloseBehaviorWriter {
    Arc::new(|_| Ok(()))
}

#[test]
fn a_close_request_becomes_pending() {
    let mut pending = PendingRequests::default();

    assert!(pending.record(&close()));

    assert!(pending.close);
    assert_eq!(pending.quit, None);
}

#[test]
fn a_quit_request_keeps_the_blockers_it_arrived_with() {
    let blockers = blockers();
    let mut pending = PendingRequests::default();

    assert!(pending.record(&quit(blockers.clone())));

    assert_eq!(pending.quit.as_ref(), Some(&blockers));
    assert!(!pending.close);
}

/// The core treats a second ask as the user insisting and stops asking, so
/// a repeat can only come from a duplicated delivery. It must leave the
/// prompt the user is looking at untouched.
#[test]
fn repeated_requests_leave_the_pending_state_alone() {
    let blockers = QuitBlockers {
        tunnels: 1,
        ..QuitBlockers::default()
    };
    let mut pending = PendingRequests::default();
    pending.record(&close());
    pending.record(&quit(blockers.clone()));

    let later = QuitBlockers {
        tunnels: 4,
        ..QuitBlockers::default()
    };
    assert!(pending.record(&close()));
    assert!(pending.record(&quit(later)));

    assert_eq!(
        pending,
        PendingRequests {
            close: true,
            quit: Some(blockers),
        }
    );
}

#[test]
fn cancelling_a_close_clears_it_without_touching_a_quit() {
    let mut pending = PendingRequests::default();
    pending.record(&close());

    assert_eq!(
        pending.take(Action::Cancel),
        Some(Resolution {
            close: true,
            quit: false,
            action: Action::Cancel,
        })
    );
    assert_eq!(pending, PendingRequests::default());
}

#[test]
fn quitting_a_quit_request_clears_its_blockers() {
    let mut pending = PendingRequests::default();
    pending.record(&quit(blockers()));

    assert_eq!(
        pending.take(Action::Quit),
        Some(Resolution {
            close: false,
            quit: true,
            action: Action::Quit,
        })
    );
    assert_eq!(pending, PendingRequests::default());
}

#[test]
fn a_background_answer_clears_both_requests_at_once() {
    let mut pending = PendingRequests::default();
    pending.record(&close());
    pending.record(&quit(blockers()));

    assert_eq!(
        pending.take(Action::Background),
        Some(Resolution {
            close: true,
            quit: true,
            action: Action::Background,
        })
    );
    assert_eq!(pending, PendingRequests::default());
}

#[test]
fn an_unknown_answer_leaves_the_request_for_the_panel() {
    let mut pending = PendingRequests::default();
    pending.record(&close());
    let before = pending.clone();

    assert_eq!(pending.take_id("dismiss"), None);

    assert_eq!(pending, before);
}

#[test]
fn a_repeated_answer_does_not_run_again() {
    let mut pending = PendingRequests::default();
    pending.record(&close());

    assert!(pending.take(Action::Cancel).is_some());
    assert_eq!(pending.take(Action::Cancel), None);
    assert_eq!(pending.take(Action::Quit), None);
    assert_eq!(pending, PendingRequests::default());
}

#[test]
fn every_other_event_keeps_its_route() {
    let mut pending = PendingRequests::default();

    for event in [
        will_quit(),
        AppEvent::Background(BackgroundEvent::OpenTunnels),
        AppEvent::Background(BackgroundEvent::CheckUpdates),
        AppEvent::Terminal(TerminalEvent::Bell {
            tab_id: "tab-1".to_string(),
            session_nonce: 0,
        }),
    ] {
        assert!(
            !pending.record(&event),
            "{event:?} is not a close or quit request"
        );
    }
    assert_eq!(pending, PendingRequests::default());
}

fn make_workspace(
    runtime: &GpuiRuntime,
    events: UnboundedReceiver<AppEvent>,
    writer: CloseBehaviorWriter,
    initial_geometry: Option<SavedWindowState>,
    queue: SaveQueue,
    cx: &mut Context<Prototype>,
) -> Prototype {
    let config = AppConfig::default();
    let keymap = Rc::new(KeymapRouter::new(&config.keymap, cfg!(target_os = "macos")));
    let locale = cx.new(|_| Locale::new(Language::En));
    LocaleGlobal::set(cx, locale.clone());
    let handle = runtime._runtime.handle();
    let geometry = cx.new(|_| WindowGeometry::new(initial_geometry, Default::default(), queue));
    let config = cx.new(|_| ConfigState::with_close_behavior_writer(config, handle, writer));
    Prototype::new(
        cx,
        PrototypeStartup {
            command: CommandSpec::Shell,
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

fn open_window_with_writer<'a>(
    cx: &'a mut TestAppContext,
    runtime: &mut GpuiRuntime,
    writer: CloseBehaviorWriter,
) -> (WindowRoot<Prototype>, &'a mut VisualTestContext) {
    open_window_configured(cx, runtime, writer, None, Arc::new(|_| Ok(())))
}

fn open_window_configured<'a>(
    cx: &'a mut TestAppContext,
    runtime: &mut GpuiRuntime,
    writer: CloseBehaviorWriter,
    initial_geometry: Option<SavedWindowState>,
    state_writer: StateWriter,
) -> (WindowRoot<Prototype>, &'a mut VisualTestContext) {
    let core_events = std::mem::replace(
        &mut runtime.events,
        tokio::sync::mpsc::unbounded_channel().1,
    );
    let queue = SaveQueue::start(runtime._runtime.handle(), state_writer);
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        tterm_terminal_view::view::bind_keys(cx);
    });
    let (root, visual) = cx.add_window_view(|_, cx| {
        make_workspace(runtime, core_events, writer, initial_geometry, queue, cx)
    });
    (WindowRoot::new(root, &*visual), visual)
}

fn open_window<'a>(
    cx: &'a mut TestAppContext,
    runtime: &mut GpuiRuntime,
) -> (WindowRoot<Prototype>, &'a mut VisualTestContext) {
    open_window_with_writer(cx, runtime, no_write())
}

fn install(visual: &mut VisualTestContext, root: &Entity<Prototype>) {
    visual.update(|window, cx| install_close_handler(window, cx, root.clone()));
}

fn render(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        window.render_frame(cx);
    });
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    render(visual);
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} should be laid out"));
    let center = bounds.center();
    visual.simulate_mouse_down(center, gpui_kit::MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_up(center, gpui_kit::MouseButton::Left, Modifiers::default());
    visual.run_until_parked();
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

fn pending_close(visual: &mut VisualTestContext, root: &Entity<Prototype>) -> bool {
    visual.update(|_, cx| root.read(cx).background.pending.close)
}

#[gpui_kit::test]
fn a_native_close_uses_the_shared_ask_policy_instead_of_starting_the_save(cx: &mut TestAppContext) {
    let mut runtime = test_runtime();
    let (root, visual) = open_window(cx, &mut runtime);
    install(visual, &root);

    assert!(
        !visual.simulate_close(),
        "the native window must wait for the close answer"
    );
    pump_until(visual, "the close prompt", |visual| {
        pending_close(visual, &root)
    });
    assert_eq!(visual.cx.windows().len(), 1, "the window stays open");
    assert!(
        !visual.update(|_, cx| root.read(cx).closing),
        "the close entry must not start the save gate itself"
    );
    assert_eq!(
        visual.update(|_, cx| root.read(cx).background.pending.request()),
        Some(Request::Close),
        "the close entry reached the shared ask policy"
    );
}

#[gpui_kit::test]
fn a_native_close_uses_the_shared_tray_policy_without_asking(cx: &mut TestAppContext) {
    let mut runtime = test_runtime();
    let services = runtime.services.clone();
    background::apply_config(
        &services.app.close_behavior,
        &app_context::tray(&services),
        &AppConfig {
            close_behavior: "tray".to_string(),
            ..AppConfig::default()
        },
    );
    let (root, visual) = open_window(cx, &mut runtime);
    install(visual, &root);

    assert!(
        !visual.simulate_close(),
        "the native window is kept for the tray"
    );
    visual.run_until_parked();
    assert_eq!(visual.cx.windows().len(), 1);
    assert!(!visual.update(|_, cx| root.read(cx).closing));
    assert!(!pending_close(visual, &root));
    assert!(
        !visual.update(|_, cx| root.read(cx).background.pending.is_pending()),
        "the tray policy sends the window back without asking"
    );
}

#[test]
fn the_close_entry_hands_quit_to_the_shared_exit_guard() {
    let mut runtime = test_runtime();
    let services = runtime.services.clone();
    background::apply_config(
        &services.app.close_behavior,
        &app_context::tray(&services),
        &AppConfig {
            close_behavior: "quit".to_string(),
            ..AppConfig::default()
        },
    );
    let mut core_events = std::mem::replace(
        &mut runtime.events,
        tokio::sync::mpsc::unbounded_channel().1,
    );
    let context = app_context::background(&services, vec!["draft.txt".to_string()]);

    assert!(
        delegate_close(&context),
        "the shared close policy prevents the platform from removing the window"
    );
    let event = core_events
        .try_recv()
        .expect("the exit guard emits its confirmation");
    match event {
        AppEvent::Background(BackgroundEvent::QuitRequested(blockers)) => {
            assert_eq!(
                blockers.unuploaded_files,
                vec!["draft.txt".to_string()],
                "the shared guard keeps the blockers it was given"
            );
        }
        other => panic!("expected a held quit, got {other:?}"),
    }
}

#[gpui_kit::test]
fn escape_cancels_the_ask_without_quitting_and_restores_focus(cx: &mut TestAppContext) {
    let mut runtime = test_runtime();
    let (root, visual) = open_window(cx, &mut runtime);
    install(visual, &root);
    let probe = probe_view(visual, &root);
    visual.update(|window, cx| {
        probe.read(cx).focus_handle().focus(window, cx);
    });

    assert!(!visual.simulate_close());
    pump_until(visual, "the close prompt", |visual| {
        pending_close(visual, &root)
    });
    render(visual);
    assert!(visual.debug_bounds(CLOSE_DIALOG).is_some());
    assert_eq!(
        visual.update(|_, cx| root.read(cx).background.pending.request()),
        Some(Request::Close)
    );

    visual.simulate_keystrokes("escape");
    pump_until(visual, "the cancelled prompt", |visual| {
        !visual.update(|_, cx| root.read(cx).background.pending.is_pending())
    });

    assert_eq!(visual.cx.windows().len(), 1, "cancel keeps the window");
    assert!(!visual.update(|_, cx| root.read(cx).closing));
    assert!(
        visual.update(|window, cx| probe.read(cx).focus_handle().is_focused(window)),
        "cancel restores the focus that opened the prompt"
    );
    assert!(
        !visual.update(|_, cx| root.read(cx).closing),
        "cancel must not quit or start the final save"
    );
}

#[gpui_kit::test]
fn a_close_answer_quit_checks_the_live_shared_blockers_before_saving(cx: &mut TestAppContext) {
    let mut runtime = test_runtime();
    let (root, visual) = open_window(cx, &mut runtime);
    visual.update(|_, cx| {
        root.update(cx, |prototype, _| {
            prototype.background.test_unuploaded_files = vec!["draft.txt".to_string()];
        });
    });
    install(visual, &root);

    assert!(!visual.simulate_close());
    pump_until(visual, "the close prompt", |visual| {
        pending_close(visual, &root)
    });
    click(visual, CLOSE_QUIT);
    pump_until(visual, "the quit guard", |visual| {
        visual.update(|_, cx| root.read(cx).background.pending.quit.is_some())
    });

    let pending = visual.update(|_, cx| root.read(cx).background.pending.clone());
    assert_eq!(pending.request(), Some(Request::Quit));
    assert_eq!(
        pending
            .quit
            .as_ref()
            .map(|blockers| &blockers.unuploaded_files),
        Some(&vec!["draft.txt".to_string()]),
        "the close panel must resolve through the shared guard, not skip it"
    );
    assert!(
        !visual.update(|_, cx| root.read(cx).closing),
        "asking for quit must not start the final save directly"
    );
    assert!(
        !visual.update(|_, cx| root.read(cx).closing),
        "the shared guard holds the quit instead of saving immediately"
    );
    render(visual);
    assert!(visual.debug_bounds(QUIT_DIALOG).is_some());
    assert!(
        visual.debug_bounds(CLOSE_BACKGROUND).is_none(),
        "the quit guard only offers cancel and quit"
    );
    assert!(
        visual.debug_bounds(REMEMBER).is_none(),
        "the quit guard has no remembered close choice"
    );
}

#[gpui_kit::test]
fn the_quit_guard_quit_reaches_the_final_save_through_will_quit(cx: &mut TestAppContext) {
    let mut runtime = test_runtime();
    let (root, visual) = open_window(cx, &mut runtime);
    visual.update(|_, cx| {
        root.update(cx, |prototype, _| {
            prototype.background.test_unuploaded_files = vec!["draft.txt".to_string()];
        });
    });
    install(visual, &root);
    assert!(!visual.simulate_close());
    pump_until(visual, "the close prompt", |visual| {
        pending_close(visual, &root)
    });
    click(visual, CLOSE_QUIT);
    pump_until(visual, "the quit guard", |visual| {
        visual.update(|_, cx| root.read(cx).background.pending.quit.is_some())
    });

    click(visual, QUIT_QUIT);
    pump_until(visual, "the final save to remove the window", |visual| {
        visual.cx.windows().is_empty()
    });

    assert_eq!(
        visual.cx.update(|cx| root.read(cx).close_error.clone()),
        None,
        "the confirmed quit must finish the final save"
    );
}

#[gpui_kit::test]
fn a_remembered_close_choice_is_saved_before_its_effect_runs_once(cx: &mut TestAppContext) {
    let attempts = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&attempts);
    let writer: CloseBehaviorWriter = Arc::new(move |behavior| {
        recorded.lock().expect("attempts").push(behavior);
        Ok(())
    });
    let mut runtime = test_runtime();
    let (root, visual) = open_window_with_writer(cx, &mut runtime, writer);
    install(visual, &root);
    assert!(!visual.simulate_close());
    pump_until(visual, "the close prompt", |visual| {
        pending_close(visual, &root)
    });

    click(visual, REMEMBER);
    visual.update(|window, cx| {
        root.update(cx, |prototype, cx| {
            // A double click while the first save is in flight must not run
            // the remembered action twice.
            prototype.answer_background_request(Action::Quit, window, cx);
            prototype.answer_background_request(Action::Quit, window, cx);
            assert!(prototype.background.saving);
        });
    });
    assert!(
        visual.update(|_, cx| root.read(cx).background.pending.is_pending()),
        "the close waits for the config write to succeed"
    );

    pump_until(visual, "the final save to remove the window", |visual| {
        visual.cx.windows().is_empty()
    });
    assert_eq!(
        *attempts.lock().expect("attempts"),
        vec![CloseBehavior::Quit],
        "the remembered choice is written exactly once"
    );
}

#[gpui_kit::test]
fn a_failed_remembered_save_keeps_the_prompt_and_retries_the_same_action(cx: &mut TestAppContext) {
    let attempts = Arc::new(Mutex::new(Vec::new()));
    let fail = Arc::new(AtomicBool::new(true));
    let recorded = Arc::clone(&attempts);
    let failing = Arc::clone(&fail);
    let writer: CloseBehaviorWriter = Arc::new(move |behavior| {
        recorded.lock().expect("attempts").push(behavior);
        if failing.swap(false, Ordering::SeqCst) {
            Err("the settings file is read-only".to_string())
        } else {
            Ok(())
        }
    });
    let mut runtime = test_runtime();
    let (root, visual) = open_window_with_writer(cx, &mut runtime, writer);
    install(visual, &root);
    assert!(!visual.simulate_close());
    pump_until(visual, "the close prompt", |visual| {
        pending_close(visual, &root)
    });

    click(visual, REMEMBER);
    click(visual, CLOSE_QUIT);
    pump_until(visual, "the save error", |visual| {
        visual.update(|_, cx| root.read(cx).background.save_error.is_some())
    });
    assert_eq!(
        *attempts.lock().expect("attempts"),
        vec![CloseBehavior::Quit],
        "the failed write is attempted once"
    );
    assert!(
        visual.update(|_, cx| root.read(cx).background.pending.is_pending()),
        "a failed remembered save leaves the answer pending"
    );
    assert_eq!(
        visual.update(|_, cx| root.read(cx).background.retry_action),
        Some(Action::Quit)
    );
    assert_eq!(
        visual.cx.windows().len(),
        1,
        "a failed remembered save must not close the window"
    );
    render(visual);
    assert!(visual.debug_bounds(SAVE_RETRY).is_some());
    assert!(visual.debug_bounds(CLOSE_DIALOG).is_some());

    click(visual, SAVE_RETRY);
    pump_until(visual, "the retried final save", |visual| {
        visual.cx.windows().is_empty()
    });
    assert_eq!(
        *attempts.lock().expect("attempts"),
        vec![CloseBehavior::Quit, CloseBehavior::Quit],
        "retry writes the same remembered choice again"
    );
}

#[gpui_kit::test]
fn a_native_tray_close_without_an_icon_uses_the_shared_fallback(cx: &mut TestAppContext) {
    let mut runtime = test_runtime();
    let services = runtime.services.clone();
    background::apply_config(
        &services.app.close_behavior,
        &app_context::tray(&services),
        &AppConfig {
            close_behavior: "tray".to_string(),
            ..AppConfig::default()
        },
    );
    let (root, visual) = open_window(cx, &mut runtime);
    install(visual, &root);

    assert!(!visual.simulate_close());
    visual.run_until_parked();

    assert_eq!(
        visual.cx.windows().len(),
        1,
        "the window stays alive in the background"
    );
    assert!(!visual.update(|_, cx| root.read(cx).background.pending.is_pending()));
}

#[gpui_kit::test]
fn will_quit_from_the_core_waits_for_the_real_window_and_runs_the_final_save(
    cx: &mut TestAppContext,
) {
    let mut runtime = test_runtime();
    let (root, visual) = open_window(cx, &mut runtime);
    runtime
        .services
        .shared
        .events
        .emit(will_quit())
        .expect("the core delivers the quit");

    // The event arrives before the window handler exists. It must stay
    // pending instead of being processed from an arbitrary active window.
    visual.run_until_parked();
    assert_eq!(visual.cx.windows().len(), 1);
    assert!(visual.update(|_, cx| root.read(cx).background.will_quit_is_pending()));
    install(visual, &root);

    pump_until(visual, "the final save to remove the window", |visual| {
        visual.cx.windows().is_empty()
    });
    assert_eq!(
        visual.cx.update(|cx| root.read(cx).close_error.clone()),
        None
    );
}

#[gpui_kit::test]
fn a_second_will_quit_is_ignored_after_the_first_one_closed_the_window(cx: &mut TestAppContext) {
    let mut runtime = test_runtime();
    let (root, visual) = open_window(cx, &mut runtime);
    install(visual, &root);
    runtime
        .services
        .shared
        .events
        .emit(will_quit())
        .expect("the first quit is delivered");
    runtime
        .services
        .shared
        .events
        .emit(will_quit())
        .expect("a duplicate quit is still delivered before the save finishes");
    pump_until(visual, "the first final save", |visual| {
        visual.cx.windows().is_empty()
    });

    assert_eq!(visual.cx.windows().len(), 0);
    assert_eq!(
        visual.cx.update(|cx| root.read(cx).close_error.clone()),
        None
    );
}

fn saved_geometry() -> SavedWindowState {
    SavedWindowState {
        bounds: LogicalBounds {
            x: 40.0,
            y: 40.0,
            width: 1024.0,
            height: 720.0,
        },
        maximized: false,
    }
}

fn assert_modal_focus(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    expected: impl Fn(&super::DialogFocus, &gpui_kit::Window) -> bool,
) {
    visual.update(|window, cx| {
        let prototype = root.read(cx);
        let focus = &prototype.background.focus;
        let underlying = prototype.tabs.active().view.read(cx).focus_handle();
        assert!(
            !focus.dialog.is_focused(window),
            "the dialog boundary must not be a tab stop"
        );
        assert!(
            !underlying.is_focused(window),
            "tab must not escape to the workspace below the modal"
        );
        assert!(
            expected(focus, window),
            "focus must stay on an available modal control"
        );
    });
}

fn assert_close_focus(visual: &mut VisualTestContext, root: &Entity<Prototype>) -> [bool; 4] {
    visual.update(|window, cx| {
        let focus = &root.read(cx).background.focus;
        assert!(!focus.dialog.is_focused(window));
        assert!(
            !root
                .read(cx)
                .tabs
                .active()
                .view
                .read(cx)
                .focus_handle()
                .is_focused(window)
        );
        [
            focus.cancel.is_focused(window),
            focus.quit.is_focused(window),
            focus.background.is_focused(window),
            focus.remember.is_focused(window),
        ]
    })
}

#[gpui_kit::test]
fn tab_and_shift_tab_cycle_through_the_available_close_controls(cx: &mut TestAppContext) {
    let mut runtime = test_runtime();
    let (root, visual) = open_window(cx, &mut runtime);
    runtime
        .services
        .shared
        .events
        .emit(close())
        .expect("the close request is delivered");
    pump_until(visual, "the close prompt", |visual| {
        pending_close(visual, &root)
    });
    render(visual);

    let mut seen = [false; 4];
    for _ in 0..8 {
        visual.simulate_keystrokes("tab");
        render(visual);
        let focused = assert_close_focus(visual, &root);
        assert_eq!(
            focused.iter().filter(|focused| **focused).count(),
            1,
            "exactly one close control owns focus"
        );
        for (index, focused) in focused.into_iter().enumerate() {
            seen[index] |= focused;
        }
    }
    assert!(
        seen.iter().all(|visited| *visited),
        "tab visits every control"
    );

    let mut seen = [false; 4];
    for _ in 0..8 {
        visual.simulate_keystrokes("shift-tab");
        render(visual);
        let focused = assert_close_focus(visual, &root);
        for (index, focused) in focused.into_iter().enumerate() {
            seen[index] |= focused;
        }
    }
    assert!(
        seen.iter().all(|visited| *visited),
        "shift-tab visits every control"
    );
}

#[gpui_kit::test]
fn tab_and_shift_tab_stay_on_the_quit_guard_controls(cx: &mut TestAppContext) {
    let mut runtime = test_runtime();
    let (root, visual) = open_window(cx, &mut runtime);
    runtime
        .services
        .shared
        .events
        .emit(quit(blockers()))
        .expect("the quit request is delivered");
    pump_until(visual, "the quit guard", |visual| {
        visual.update(|_, cx| root.read(cx).background.pending.quit.is_some())
    });
    render(visual);

    for keys in ["tab", "shift-tab", "tab", "shift-tab"] {
        visual.simulate_keystrokes(keys);
        render(visual);
        assert_modal_focus(visual, &root, |focus, window| {
            focus.cancel.is_focused(window) || focus.quit.is_focused(window)
        });
    }
}

#[gpui_kit::test]
fn a_cancelled_failed_close_rearms_the_next_exit_and_its_latest_blockers(cx: &mut TestAppContext) {
    let flushes = Arc::new(AtomicU32::new(0));
    let attempts = Arc::clone(&flushes);
    let state_writer: StateWriter = Arc::new(move |_| {
        if attempts.fetch_add(1, Ordering::SeqCst) == 0 {
            Err("the window disk is full".to_string())
        } else {
            Ok(())
        }
    });
    let mut runtime = test_runtime();
    let (root, visual) = open_window_configured(
        cx,
        &mut runtime,
        no_write(),
        Some(saved_geometry()),
        state_writer,
    );
    visual.update(|_, cx| {
        root.update(cx, |prototype, _| {
            prototype.background.test_unuploaded_files = vec!["first.txt".to_string()];
        });
    });
    install(visual, &root);

    assert!(!visual.simulate_close());
    pump_until(visual, "the close prompt", |visual| {
        pending_close(visual, &root)
    });
    click(visual, CLOSE_QUIT);
    pump_until(visual, "the quit guard", |visual| {
        visual.update(|_, cx| root.read(cx).background.pending.quit.is_some())
    });
    let pending = visual.update(|_, cx| root.read(cx).background.pending.clone());
    assert_eq!(
        pending
            .quit
            .as_ref()
            .map(|blockers| &blockers.unuploaded_files),
        Some(&vec!["first.txt".to_string()]),
        "the first exit sees the blockers it started with"
    );

    click(visual, QUIT_QUIT);
    pump_until(visual, "the failed final save", |visual| {
        visual.update(|_, cx| root.read(cx).close_error.is_some())
    });
    assert_eq!(flushes.load(Ordering::SeqCst), 1);
    assert_eq!(visual.cx.windows().len(), 1, "the window stays open");
    render(visual);
    assert!(visual.debug_bounds(CLOSE_ERROR_DIALOG).is_some());
    assert!(visual.debug_bounds(CLOSE_ERROR_CANCEL).is_some());

    runtime
        .services
        .shared
        .events
        .emit(will_quit())
        .expect("a duplicate quit from the same attempt is delivered");
    visual.run_until_parked();
    assert_eq!(
        flushes.load(Ordering::SeqCst),
        1,
        "a duplicate WillQuit in the same attempt must not save again"
    );
    assert!(
        visual.update(|_, cx| root.read(cx).close_error.is_some()),
        "the duplicate must not dismiss the failed attempt"
    );

    for keys in ["tab", "shift-tab", "tab", "shift-tab"] {
        visual.simulate_keystrokes(keys);
        render(visual);
        assert_modal_focus(visual, &root, |focus, window| {
            focus.retry.is_focused(window) || focus.cancel.is_focused(window)
        });
    }

    visual.simulate_keystrokes("escape");
    pump_until(visual, "the continued session", |visual| {
        !visual.update(|_, cx| root.read(cx).background_modal_active())
    });
    assert_eq!(visual.cx.windows().len(), 1);

    visual.update(|_, cx| {
        root.update(cx, |prototype, _| {
            prototype.background.test_unuploaded_files = vec!["second.txt".to_string()];
        });
    });
    assert!(!visual.simulate_close());
    pump_until(visual, "the second close prompt", |visual| {
        pending_close(visual, &root)
    });
    click(visual, CLOSE_QUIT);
    pump_until(visual, "the second quit guard", |visual| {
        visual.update(|_, cx| root.read(cx).background.pending.quit.is_some())
    });
    let pending = visual.update(|_, cx| root.read(cx).background.pending.clone());
    assert_eq!(
        pending
            .quit
            .as_ref()
            .map(|blockers| &blockers.unuploaded_files),
        Some(&vec!["second.txt".to_string()]),
        "the next exit must ask about the latest blockers"
    );

    click(visual, QUIT_QUIT);
    pump_until(visual, "the retried final save", |visual| {
        visual.cx.windows().is_empty()
    });
    assert_eq!(
        flushes.load(Ordering::SeqCst),
        2,
        "the retried attempt flushes the window geometry once more"
    );
}

#[cfg(target_os = "macos")]
#[gpui_kit::test]
fn cmd_q_is_an_explicit_quit_even_when_close_behavior_is_tray(cx: &mut TestAppContext) {
    let mut runtime = test_runtime();
    let services = runtime.services.clone();
    background::apply_config(
        &services.app.close_behavior,
        &app_context::tray(&services),
        &AppConfig {
            close_behavior: "tray".to_string(),
            ..AppConfig::default()
        },
    );
    let (root, visual) = open_window(cx, &mut runtime);
    visual.update(|window, cx| {
        root.read(cx)
            .tabs
            .active()
            .view
            .read(cx)
            .focus_handle()
            .focus(window, cx);
    });
    render(visual);

    // Cmd+Q before the window handler exists must wait for the real target,
    // not exit on the platform's own schedule.
    visual.simulate_keystrokes("cmd-q");
    visual.run_until_parked();
    assert_eq!(
        visual.cx.windows().len(),
        1,
        "the explicit quit waits for its target window"
    );
    assert!(
        visual.update(|_, cx| root.read(cx).background.will_quit_is_pending()),
        "Cmd+Q must hand the final save to the installed window"
    );
    assert!(
        !visual.update(|_, cx| root.read(cx).background.pending.is_pending()),
        "an explicit quit must not ask the close preference again"
    );

    install(visual, &root);
    pump_until(visual, "the final save to remove the window", |visual| {
        visual.cx.windows().is_empty()
    });
    assert_eq!(
        visual.cx.update(|cx| root.read(cx).close_error.clone()),
        None,
        "the explicit quit must finish the final save"
    );
}

#[cfg(target_os = "macos")]
#[gpui_kit::test]
fn cmd_q_checks_live_blockers_before_saving_and_cancel_keeps_the_window(cx: &mut TestAppContext) {
    let mut runtime = test_runtime();
    let services = runtime.services.clone();
    background::apply_config(
        &services.app.close_behavior,
        &app_context::tray(&services),
        &AppConfig {
            close_behavior: "tray".to_string(),
            ..AppConfig::default()
        },
    );
    let (root, visual) = open_window(cx, &mut runtime);
    visual.update(|_, cx| {
        root.update(cx, |prototype, _| {
            prototype.background.test_unuploaded_files = vec!["draft.txt".to_string()];
        });
    });
    install(visual, &root);
    visual.update(|window, cx| {
        root.read(cx)
            .tabs
            .active()
            .view
            .read(cx)
            .focus_handle()
            .focus(window, cx);
    });
    render(visual);

    visual.simulate_keystrokes("cmd-q");
    pump_until(visual, "the quit guard", |visual| {
        visual.update(|_, cx| root.read(cx).background.pending.quit.is_some())
    });

    let pending = visual.update(|_, cx| root.read(cx).background.pending.clone());
    assert_eq!(
        pending.request(),
        Some(Request::Quit),
        "Cmd+Q must show the quit guard, not the close preference"
    );
    assert_eq!(
        pending
            .quit
            .as_ref()
            .map(|blockers| &blockers.unuploaded_files),
        Some(&vec!["draft.txt".to_string()]),
        "the guard must see the blockers the live context reports"
    );
    assert!(
        !visual.update(|_, cx| root.read(cx).closing),
        "a held quit must not start the final save"
    );
    assert_eq!(
        visual.cx.windows().len(),
        1,
        "the real target window stays open"
    );

    render(visual);
    visual.simulate_keystrokes("escape");
    pump_until(visual, "the cancelled quit", |visual| {
        !visual.update(|_, cx| root.read(cx).background.pending.is_pending())
    });
    assert_eq!(visual.cx.windows().len(), 1, "cancel keeps the window");
    assert!(!visual.update(|_, cx| root.read(cx).closing));

    visual.update(|_, cx| {
        root.update(cx, |prototype, _| {
            prototype.background.test_unuploaded_files = vec!["second.txt".to_string()];
        });
    });
    visual.simulate_keystrokes("cmd-q");
    pump_until(visual, "the second quit guard", |visual| {
        visual.update(|_, cx| root.read(cx).background.pending.quit.is_some())
    });
    let pending = visual.update(|_, cx| root.read(cx).background.pending.clone());
    assert_eq!(
        pending
            .quit
            .as_ref()
            .map(|blockers| &blockers.unuploaded_files),
        Some(&vec!["second.txt".to_string()]),
        "a cancelled exit must ask about the latest blockers"
    );

    click(visual, QUIT_QUIT);
    pump_until(visual, "the final save to remove the window", |visual| {
        visual.cx.windows().is_empty()
    });
    assert_eq!(
        visual.cx.update(|cx| root.read(cx).close_error.clone()),
        None
    );
}

#[gpui_kit::test]
fn escape_in_the_confirmation_writes_no_bytes_to_the_focused_pty(cx: &mut TestAppContext) {
    let mut runtime = test_runtime();
    let (root, visual) = open_window(cx, &mut runtime);
    install(visual, &root);
    let bytes = Rc::new(RefCell::new(Vec::new()));
    let probe = probe_view_with_input(visual, &root, Rc::clone(&bytes));
    workbench_focus(visual, &probe);

    assert!(!visual.simulate_close());
    pump_until(visual, "the close prompt", |visual| {
        pending_close(visual, &root)
    });
    // Even if focus escaped the dialog, the modal still owns the keyboard.
    workbench_focus(visual, &probe);
    visual.simulate_keystrokes("escape");
    pump_until(visual, "the cancelled prompt", |visual| {
        !visual.update(|_, cx| root.read(cx).background.pending.is_pending())
    });

    assert!(
        bytes.borrow().is_empty(),
        "Escape in the confirmation must not reach the PTY: {:?}",
        bytes.borrow()
    );
}

fn probe_view(visual: &mut VisualTestContext, root: &Entity<Prototype>) -> Entity<TerminalView> {
    let bytes = Rc::new(RefCell::new(Vec::new()));
    probe_view_with_input(visual, root, bytes)
}

fn probe_view_with_input(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    bytes: Rc<RefCell<Vec<u8>>>,
) -> Entity<TerminalView> {
    let model = Arc::new(Terminal::new(
        Config::default(),
        GridSize::new(80, 24),
        CellSize::new(8, 16),
    ));
    let input = Rc::new(move |data: &[u8]| {
        bytes.borrow_mut().extend_from_slice(data);
    });
    let view = visual.update(|_, cx| {
        cx.new(|cx| {
            TerminalView::new(
                cx,
                model,
                TerminalViewConfig {
                    input: Some(input),
                    ..TerminalViewConfig::default()
                },
            )
        })
    });
    visual.update(|_, cx| {
        root.update(cx, |prototype, _| {
            let id = prototype.tabs.active_id();
            if let Some(tab) = prototype.tabs.get_mut(id) {
                tab.view = view.clone();
            }
        });
    });
    view
}

fn workbench_focus(visual: &mut VisualTestContext, view: &Entity<TerminalView>) {
    visual.update(|window, cx| {
        view.read(cx).focus_handle().focus(window, cx);
    });
}

/// The built-in editor's unsaved files are quit blockers too, so a quit guard
/// names what the user typed in the drawer and not only what the external
/// editor still has open.
#[gpui_kit::test]
fn unsaved_built_in_remote_edits_hold_the_quit(cx: &mut TestAppContext) {
    let mut runtime = test_runtime();
    let (root, visual) = open_window(cx, &mut runtime);
    visual.update(|_, cx| {
        let tab_id = root
            .read(cx)
            .tabs
            .get(1)
            .and_then(|tab| tab.binding.as_ref())
            .map(|binding| binding.tab_id().to_string())
            .expect("the first tab has a live session");
        let drawer = root
            .read(cx)
            .ui
            .sftp_drawer
            .clone()
            .expect("the drawer exists");
        let controller = drawer.read(cx).controller();
        let loader: SftpDirectoryLoader = Arc::new(|_| Box::pin(std::future::pending()));
        controller.set_loader(loader);
        controller.toggle(&tab_id, Default::default());
        let mut edit = RemoteFileEditState::loading(
            "/home/user/app.log".to_string(),
            "app.log".to_string(),
            false,
        );
        edit.set_content("changed".to_string());
        controller.open_dialog(&tab_id, SftpDialogState::RemoteFileEdit(edit));
    });

    let blockers = visual.update(|_, cx| root.read(cx).background_context(cx).unuploaded_files);
    assert!(
        blockers.contains(&"app.log".to_string()),
        "the built-in edit should reach the quit blockers, got {blockers:?}"
    );

    visual.update(|window, _| window.remove_window());
}
