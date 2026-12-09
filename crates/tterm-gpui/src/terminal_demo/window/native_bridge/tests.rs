//! Behaviour of the production window and background-config bridge.

use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gpui_kit::{AppContext, TestAppContext};
use tokio::sync::mpsc::UnboundedReceiver;
use tterm_core::background::{CloseBehavior, CloseBehaviorState};
use tterm_core::config::AppConfig;
use tterm_core::i18n::language::Language;

use super::*;
use crate::app_window::state::{SaveQueue, WindowGeometry};
use crate::app_window::theme;
use crate::locale::{Locale, LocaleGlobal};
use crate::terminal_demo::binding::SessionManager;
use crate::terminal_demo::command::CommandSpec;
use crate::terminal_demo::keymap::{KeymapRouter, encoder_config};
use crate::terminal_demo::runtime::{GpuiRuntime, test_runtime};
use crate::terminal_demo::window::PrototypeStartup;
use crate::terminal_demo::window::session_workspace;

fn config(close_behavior: &str, language: &str) -> AppConfig {
    AppConfig {
        close_behavior: close_behavior.to_string(),
        language: language.to_string(),
        ..AppConfig::default()
    }
}

/// A tray handle whose host has never applied an icon, so it reports no icon.
/// Creating a real one needs the event loop a unit test does not have.
fn tray_without_an_icon() -> Arc<TrayHandle> {
    let (actions, _receiver) = mpsc::unbounded_channel();
    let (handle, _host) = native_tray::channel(actions);
    Arc::new(handle)
}

#[test]
fn only_macos_and_windows_hide_a_real_window_for_the_tray() {
    let present = TrayAvailability {
        queued: true,
        live: true,
    };
    assert_eq!(
        background_action(Platform::MacOs, present),
        BackgroundAction::HideToTray
    );
    assert_eq!(
        background_action(Platform::Windows, present),
        BackgroundAction::HideToTray
    );
    assert_eq!(
        background_action(Platform::Linux, present),
        BackgroundAction::Minimize,
        "Linux keeps the window manager's recoverable minimize"
    );
}

/// The core reads the icon when it queues the request, so the queued value
/// alone can be stale: a close waiting for a save may run after the icon was
/// removed. Hiding then would leave the window with no way back.
#[test]
fn a_request_without_a_live_tray_icon_always_minimizes() {
    let stale = TrayAvailability {
        queued: true,
        live: false,
    };
    let none = TrayAvailability {
        queued: false,
        live: false,
    };
    let late = TrayAvailability {
        queued: false,
        live: true,
    };
    for tray in [stale, none, late] {
        for platform in [Platform::MacOs, Platform::Windows, Platform::Linux] {
            assert_eq!(
                background_action(platform, tray),
                BackgroundAction::Minimize,
                "{platform:?} must keep the window reachable for {tray:?}"
            );
        }
    }
}

#[test]
fn background_config_is_applied_only_when_its_fields_change() {
    let mut applied = AppliedBackgroundConfig::from_config(&config("ask", "en"));

    assert!(applied.take_change(&config("ask", "en")).is_none());
    assert_eq!(
        applied
            .take_change(&config("tray", "en"))
            .map(|config| (config.close_behavior, config.language)),
        Some(("tray".to_string(), "en".to_string()))
    );
    assert!(applied.take_change(&config("tray", "en")).is_none());
    assert_eq!(
        applied
            .take_change(&config("tray", "zh"))
            .map(|config| (config.close_behavior, config.language)),
        Some(("tray".to_string(), "zh".to_string()))
    );
    assert!(applied.take_change(&config("tray", "zh")).is_none());
}

/// The startup call must publish the close policy before it returns: the
/// observer is installed after it, and the first close would otherwise read the
/// default "ask".
#[test]
fn startup_publishes_the_close_policy_before_it_returns() {
    let runtime = test_runtime();
    // "quit" only removes the icon, so the test neither builds a native tray
    // nor reads the tunnel database.
    apply_startup_background_config(&runtime.services, &config("quit", "en"));
    assert_eq!(
        runtime.services.app.close_behavior.current(),
        CloseBehavior::Quit
    );
}

fn wait_until(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// An older update must not finish after a newer one and overwrite the close
/// policy, so one consumer applies the tray work in submission order.
#[test]
fn a_slow_tray_update_cannot_override_a_newer_close_policy() {
    let close = Arc::new(CloseBehaviorState::default());
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("build a test runtime");
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let release_rx = Mutex::new(release_rx);
    let applied = Arc::new(Mutex::new(Vec::new()));
    let recorder = Arc::clone(&applied);
    let apply: TrayApply = Arc::new(move |config| {
        let label = format!("{}/{}", config.close_behavior, config.language);
        if label == "tray/en" {
            started_tx
                .send(())
                .expect("the test waits for the slow update");
            release_rx
                .lock()
                .expect("the release channel")
                .recv()
                .expect("the test releases the slow update");
        }
        recorder.lock().expect("recorded tray updates").push(label);
    });
    let queue = TrayQueue::new(
        Arc::clone(&close),
        spawn_tray_queue(runtime.handle().clone(), apply),
    );

    queue.submit(config("tray", "en"));
    started_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the slow update started");
    queue.submit(config("quit", "zh"));

    assert_eq!(
        close.current(),
        CloseBehavior::Quit,
        "the newer policy is published while the older tray update still runs"
    );

    release_tx.send(()).expect("release the slow update");
    wait_until("both tray updates", || {
        applied.lock().expect("recorded tray updates").len() == 2
    });
    assert_eq!(
        *applied.lock().expect("recorded tray updates"),
        vec!["tray/en".to_string(), "quit/zh".to_string()],
        "the queue applies tray updates in submission order"
    );
    assert_eq!(
        close.current(),
        CloseBehavior::Quit,
        "the older tray update must not change the close policy"
    );
}

#[test]
fn a_window_request_after_the_foreground_task_stopped_reports_itself() {
    let (commands, receiver) = mpsc::unbounded_channel();
    let relay = WindowRelay { commands };
    drop(receiver);

    assert!(relay.send_to_background(true).is_err());
    assert!(relay.show_and_focus().is_err());
    assert!(relay.reveal_for_prompt().is_err());
    assert!(relay.set_attention(true).is_err());
}

#[cfg(windows)]
#[test]
fn tray_badge_restore_returns_before_the_window_queue_is_drained() {
    use tterm_platform::native::badge::NativeAppBadge;
    use tterm_platform::notifications::AppBadge;

    let (commands, mut queue) = mpsc::unbounded_channel();
    let relay = Arc::new(WindowRelay { commands });
    let badge = NativeAppBadge::new("tTerm", Some(relay.clone()));

    relay.show_and_focus().expect("queue the window reveal");
    badge
        .restore()
        .expect("queue the overlay without waiting for the UI thread");

    assert!(matches!(queue.try_recv(), Ok(WindowCommand::ShowAndFocus)));
    assert!(matches!(
        queue.try_recv(),
        Ok(WindowCommand::DispatchNative(_))
    ));
}

#[test]
fn save_before_update_does_not_wait_forever_after_the_window_stopped() {
    let (commands, receiver) = mpsc::unbounded_channel();
    let relay = WindowRelay { commands };
    drop(receiver);

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("build a test runtime");
    let result = runtime.block_on(relay.save_before_update());
    assert!(result.is_err());
}

fn make_workspace(
    runtime: &GpuiRuntime,
    events: UnboundedReceiver<tterm_core::events::AppEvent>,
    cx: &mut gpui_kit::Context<Prototype>,
) -> Prototype {
    let config = AppConfig::default();
    let keymap = Rc::new(KeymapRouter::new(&config.keymap, cfg!(target_os = "macos")));
    let locale = cx.new(|_| Locale::new(Language::En));
    LocaleGlobal::set(cx, locale.clone());
    let handle = runtime._runtime.handle();
    let queue = SaveQueue::start(handle, Arc::new(|_| Ok(())));
    let geometry = cx.new(|_| WindowGeometry::new(None, Default::default(), queue));
    let config = cx.new(|_| crate::config_state::ConfigState::new(config, handle));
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

#[gpui_kit::test]
fn showing_the_window_restores_focus_to_the_active_pane(cx: &mut TestAppContext) {
    let mut runtime = test_runtime();
    let events = std::mem::replace(
        &mut runtime.events,
        tokio::sync::mpsc::unbounded_channel().1,
    );
    let (_dummy_tx, dummy_rx) = tokio::sync::mpsc::unbounded_channel();
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        tterm_terminal_view::view::bind_keys(cx);
    });
    let (root, visual) = cx.add_window_view(|_, cx| make_workspace(&runtime, dummy_rx, cx));
    let (commands, receiver) = mpsc::unbounded_channel();
    let relay = WindowRelay { commands };
    let focus = visual.update(|window, cx| {
        let focus = root.read(cx).tabs.active().view.read(cx).focus_handle();
        install_window_commands(
            cx,
            window.window_handle(),
            root.clone(),
            tray_without_an_icon(),
            receiver,
        );
        focus
    });
    let _ = events;

    relay
        .show_and_focus()
        .expect("the foreground task is running");
    visual.run_until_parked();

    visual.update(|window, _| {
        assert!(
            focus.is_focused(window),
            "bringing the window back must focus the active pane"
        );
    });
}

#[gpui_kit::test]
fn a_queued_window_request_after_the_window_closed_is_ignored(cx: &mut TestAppContext) {
    let mut runtime = test_runtime();
    let events = std::mem::replace(
        &mut runtime.events,
        tokio::sync::mpsc::unbounded_channel().1,
    );
    let (_dummy_tx, dummy_rx) = tokio::sync::mpsc::unbounded_channel();
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        tterm_terminal_view::view::bind_keys(cx);
    });
    let (root, visual) = cx.add_window_view(|_, cx| make_workspace(&runtime, dummy_rx, cx));
    let (commands, receiver) = mpsc::unbounded_channel();
    let relay = WindowRelay { commands };
    visual.update(|window, cx| {
        install_window_commands(
            cx,
            window.window_handle(),
            root.clone(),
            tray_without_an_icon(),
            receiver,
        );
        window.remove_window();
    });
    let _ = events;

    assert!(relay.show_and_focus().is_ok(), "the queue is still open");
    visual.run_until_parked();
    assert!(
        visual.cx.windows().is_empty(),
        "an old request must not revive or crash the closed window"
    );
}
