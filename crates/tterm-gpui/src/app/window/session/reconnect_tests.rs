//! The SSH reconnect lifecycle, its banners and the press that reconnects.
//!
//! Every test drives the production window: the events travel the real
//! dispatch path, the banners land in the real terminal model and the
//! strip's labels are the ones the pane draws. A tab is marked as an SSH
//! session with [`TabBinding::set_test_sftp_connection`], so no test opens a
//! socket to a server, and its local tab runs `quiet_child`, so the model
//! only ever holds lines a test dispatched itself.

use std::sync::Arc;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use tterm_core::config::AppConfig;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::events::AppEvent;
use tterm_core::events::ssh::{SshConnectionProgressPayload, SshEvent};
use tterm_core::events::terminal::TerminalEvent;
use tterm_core::i18n::language::Language;
use tterm_core::proxy::ProxyChoice;
use tterm_core::services::AppServices;
use tterm_terminal::terminal::Terminal;

use super::super::Prototype;
use super::super::lifecycle::events::exited_state;
use super::keyboard::{reconnects_on_key, reconnects_on_keystroke};
use super::reconnect::{press_any_key_hint_for_locale, reconnect_hint_content};
use super::split_session_tests::make_workspace_with;
use crate::app::binding::scoped::ConnectionState;
use crate::app::command::CommandSpec;
use crate::app::runtime::test_runtime;
use crate::app::session::SessionReplay;
use crate::app::test_support::quiet_child;
use crate::locale::Locale;

mod connection_header;
mod failed_tab;
mod jump_route_popover;
mod local_shell_exited_bar;
mod local_shell_failed_bar;
mod notices;
mod press_any_key;

/// A program no machine has, so starting it answers with an error.
pub(in crate::app::window) fn broken_shell() -> CommandSpec {
    CommandSpec::Program {
        program: "tterm-no-such-shell".to_string(),
        args: Vec::new(),
    }
}

/// SSH options for a tab that only has to look connected. Nothing dials it in
/// the lifecycle tests; a reconnect reaches the closed port and fails at once.
///
/// The proxy is direct so that launching a session never reads the config
/// file: the default choice would initialize the process-wide config and key
/// vault, which the SSH storage tests expect to stay untouched.
pub(in crate::app::window) fn ssh_options(shell_integration: Option<bool>) -> PtyConnectionOptions {
    PtyConnectionOptions {
        connection_type: Some("ssh".to_string()),
        host: Some("127.0.0.1".to_string()),
        port: Some(1),
        username: Some("user".to_string()),
        ssh_shell_integration: shell_integration,
        proxy: ProxyChoice::Direct,
        ..PtyConnectionOptions::default()
    }
}

/// Opens a workspace with one local tab and hands it to `run`.
pub(in crate::app::window) fn with_workspace(
    cx: &mut TestAppContext,
    command: CommandSpec,
    config: AppConfig,
    run: impl FnOnce(Entity<Prototype>, &mut VisualTestContext, Arc<AppServices>),
) {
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
    let services = Arc::clone(&runtime.services);
    let (root, visual) =
        cx.add_window_view(|_, cx| make_workspace_with(&runtime, events, command, config, cx));
    visual
        .update(|window, cx| root.update(cx, |workspace, cx| workspace.select_tab(1, window, cx)));
    visual.update(|window, cx| window.render_frame(cx));
    run(root, visual, services);
    visual.update(|window, _| window.remove_window());
}

/// Marks a local tab as an SSH session without opening a connection.
pub(in crate::app::window) fn mark_ssh(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    tab_id: usize,
    options: PtyConnectionOptions,
) {
    visual.update(|_, cx| {
        let binding = root
            .read(cx)
            .tabs
            .get(tab_id)
            .and_then(|tab| tab.binding.clone())
            .expect("the tab has a live binding");
        binding.set_test_sftp_connection(&options);
    });
}

/// The binding of a tab that is open.
pub(in crate::app::window) fn binding(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    tab_id: usize,
) -> std::rc::Rc<crate::app::binding::TabBinding> {
    visual.update(|_, cx| {
        root.read(cx)
            .tabs
            .get(tab_id)
            .and_then(|tab| tab.binding.clone())
            .expect("the tab has a live binding")
    })
}

/// The session-scoped state of a tab's current generation.
pub(in crate::app::window) fn scoped(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    tab_id: usize,
) -> crate::app::binding::scoped::SessionScopedState {
    visual.update(|_, cx| {
        root.read(cx)
            .tabs
            .get(tab_id)
            .and_then(|tab| tab.binding.clone())
            .expect("the tab has a live binding")
            .scoped_state()
    })
}

/// Sends one event through the window's production dispatch.
pub(in crate::app::window) fn dispatch(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    services: &AppServices,
    tab_id: usize,
    event: AppEvent,
) -> bool {
    let binding = binding(visual, root, tab_id);
    visual.update(|_, cx| {
        root.update(cx, |prototype, cx| {
            prototype.dispatch_tab_event(&binding, event, services, cx)
        })
    })
}

/// The text currently drawn in a terminal model.
pub(in crate::app::window) fn screen(model: &Terminal) -> String {
    model
        .snapshot()
        .rows()
        .iter()
        .flat_map(|row| row.cells())
        .map(|cell| cell.ch)
        .collect()
}

/// The model behind a tab's current session.
pub(in crate::app::window) fn model(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    tab_id: usize,
) -> Arc<Terminal> {
    binding(visual, root, tab_id)
        .session()
        .expect("the tab runs a session")
        .model()
}

/// A selector with the tab's key in it, leaked for the test-only lookup.
pub(in crate::app::window) fn selector(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

/// One SSH progress event for `gpui-1`.
pub(in crate::app::window) fn progress(payload: SshConnectionProgressPayload) -> AppEvent {
    AppEvent::Ssh(SshEvent::ConnectionProgress {
        tab_id: "gpui-1".to_string(),
        payload,
    })
}

/// The exit of `gpui-1`'s session.
pub(in crate::app::window) fn exit(reason: Option<&str>) -> AppEvent {
    AppEvent::Terminal(TerminalEvent::Exit {
        tab_id: "gpui-1".to_string(),
        reason: reason.map(str::to_string),
    })
}

#[test]
fn a_closed_session_with_a_reason_is_an_error_and_without_one_a_disconnect() {
    assert_eq!(
        exited_state(Some("connection reset")),
        ConnectionState::Error
    );
    assert_eq!(exited_state(None), ConnectionState::Disconnected);
}

#[test]
fn a_plain_disconnect_hint_names_the_connection_and_the_retry_key() {
    let locale = Locale::new(Language::En);
    let hint = press_any_key_hint_for_locale(&locale);
    let options = ssh_options(None);
    let content = reconnect_hint_content(
        &locale,
        Some(&options),
        ConnectionState::Disconnected,
        None,
        &hint,
    );
    assert_eq!(content.title, "user@127.0.0.1:1: connection disconnected");
    assert_eq!(content.detail, "Press any key to retry");
}

#[test]
fn a_failed_reconnect_hint_shows_the_saved_start_error_below_its_status() {
    let locale = Locale::new(Language::En);
    let hint = press_any_key_hint_for_locale(&locale);
    let content = reconnect_hint_content(
        &locale,
        None,
        ConnectionState::Error,
        Some("the serial port is busy"),
        &hint,
    );
    assert_eq!(content.title, "Reconnect failed");
    assert_eq!(content.detail, "the serial port is busy");
}

#[test]
fn a_failed_reconnect_without_a_saved_error_still_says_how_to_retry() {
    let locale = Locale::new(Language::En);
    let hint = press_any_key_hint_for_locale(&locale);
    let content = reconnect_hint_content(&locale, None, ConnectionState::Error, None, &hint);
    assert_eq!(content.title, "Reconnect failed");
    assert_eq!(content.detail, hint);
}

#[test]
fn a_pure_modifier_never_counts_as_the_reconnect_press() {
    for key in [
        "shift", "control", "alt", "platform", "function", "cmd", "meta", "",
    ] {
        assert!(!reconnects_on_key(key), "{key:?} is not a press");
    }
    for key in ["a", "enter", "space", "escape", "f1"] {
        assert!(reconnects_on_key(key), "{key:?} is a press");
    }
}

#[test]
fn a_clipboard_chord_never_counts_as_the_reconnect_press() {
    let keystroke = |key: &str, modifiers: gpui_kit::Modifiers| gpui_kit::Keystroke {
        key: key.to_string(),
        key_char: None,
        modifiers,
    };
    let platform = gpui_kit::Modifiers {
        platform: true,
        ..gpui_kit::Modifiers::default()
    };
    for key in ["c", "v", "a", "x"] {
        assert!(
            !reconnects_on_keystroke(&keystroke(key, platform)),
            "a platform chord on {key:?} belongs to the window"
        );
    }
    if cfg!(target_os = "macos") {
        assert!(reconnects_on_keystroke(&keystroke(
            "c",
            gpui_kit::Modifiers::default()
        )));
    } else {
        let clipboard = gpui_kit::Modifiers {
            control: true,
            shift: true,
            ..gpui_kit::Modifiers::default()
        };
        for key in ["c", "v"] {
            assert!(
                !reconnects_on_keystroke(&keystroke(key, clipboard)),
                "the non-macOS clipboard chord on {key:?} belongs to the clipboard"
            );
        }
        assert!(reconnects_on_keystroke(&keystroke("a", clipboard)));
    }
    assert!(reconnects_on_keystroke(&keystroke(
        "a",
        gpui_kit::Modifiers::default()
    )));
}

#[gpui_kit::test]
fn a_retrying_phase_marks_the_session_reconnecting(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            mark_ssh(visual, &root, 1, ssh_options(None));
            let event = progress(
                SshConnectionProgressPayload::new("retrying", "Reconnecting")
                    .reason("connection reset")
                    .retry_attempt(1, 2.0)
                    .retry_max(5),
            );
            assert!(dispatch(visual, &root, &services, 1, event));
            let state = scoped(visual, &root, 1);
            assert_eq!(state.connection_state(), ConnectionState::Reconnecting);
            assert!(state.saw_retrying_phase());
        },
    );
}

#[gpui_kit::test]
fn a_ready_after_a_retry_announces_the_connection_was_re_established(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            mark_ssh(visual, &root, 1, ssh_options(None));
            let retrying = progress(
                SshConnectionProgressPayload::new("retrying", "Reconnecting")
                    .reason("connection reset")
                    .retry_attempt(1, 2.0)
                    .retry_max(5),
            );
            dispatch(visual, &root, &services, 1, retrying);
            let ready = progress(SshConnectionProgressPayload::new("ready", "connected"));
            dispatch(visual, &root, &services, 1, ready);
            let state = scoped(visual, &root, 1);
            assert_eq!(state.connection_state(), ConnectionState::Connected);
            assert!(!state.saw_retrying_phase());
            let text = screen(&model(visual, &root, 1));
            assert!(
                text.contains("[Connection re-established]"),
                "the pane announced the re-established connection: {text}"
            );

            // A second ready without a retry writes no second banner.
            let ready = progress(SshConnectionProgressPayload::new("ready", "connected"));
            dispatch(visual, &root, &services, 1, ready);
            let occurrences = screen(&model(visual, &root, 1))
                .matches("[Connection re-established]")
                .count();
            assert_eq!(occurrences, 1);
        },
    );
}

#[gpui_kit::test]
fn an_exhausted_retry_announces_the_give_up_line(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            mark_ssh(visual, &root, 1, ssh_options(None));
            let retrying = progress(
                SshConnectionProgressPayload::new("retrying", "Reconnecting")
                    .reason("connection reset")
                    .retry_attempt(5, 2.0)
                    .retry_max(5),
            );
            dispatch(visual, &root, &services, 1, retrying);
            let exhausted = progress(
                SshConnectionProgressPayload::new(
                    "retry_exhausted",
                    "Reconnect attempts exhausted",
                )
                .reason("connection reset")
                .retry_max(5),
            );
            dispatch(visual, &root, &services, 1, exhausted);
            assert_eq!(
                scoped(visual, &root, 1).connection_state(),
                ConnectionState::Error
            );
            let text = screen(&model(visual, &root, 1));
            assert!(
                text.contains("[Automatic reconnect failed · 5 attempts (connection reset)]"),
                "the pane showed the given-up connection: {text}"
            );
        },
    );
}

#[gpui_kit::test]
fn an_ssh_exit_shows_the_disconnected_banner_and_waits_for_a_key(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            mark_ssh(visual, &root, 1, ssh_options(None));
            assert!(dispatch(
                visual,
                &root,
                &services,
                1,
                exit(Some("connection reset"))
            ));
            let state = scoped(visual, &root, 1);
            assert_eq!(state.connection_state(), ConnectionState::Error);
            assert!(state.waiting_for_reconnect());
            let text = screen(&model(visual, &root, 1));
            assert!(
                text.contains("user@127.0.0.1:1: connection disconnected"),
                "the pane said the connection disconnected: {text}"
            );
            assert!(
                text.contains("Press any key to retry"),
                "the pane said how to try again: {text}"
            );
        },
    );
}

#[gpui_kit::test]
fn an_ssh_exit_without_a_reason_is_a_plain_disconnect(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            mark_ssh(visual, &root, 1, ssh_options(None));
            dispatch(visual, &root, &services, 1, exit(None));
            let state = scoped(visual, &root, 1);
            assert_eq!(state.connection_state(), ConnectionState::Disconnected);
            assert!(state.waiting_for_reconnect());
        },
    );
}

#[gpui_kit::test]
fn a_local_exit_leaves_the_notice_to_the_sink(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            dispatch(visual, &root, &services, 1, exit(Some("exit code 1")));
            let state = scoped(visual, &root, 1);
            assert_eq!(state.connection_state(), ConnectionState::Error);
            assert!(
                !state.waiting_for_reconnect(),
                "a local shell does not reconnect on a key"
            );
            let text = screen(&model(visual, &root, 1));
            assert!(
                !text.contains("connection disconnected"),
                "a local tab shows no SSH banner: {text}"
            );
        },
    );
}

#[gpui_kit::test]
fn a_waiting_ssh_pane_offers_a_reconnect_hint(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            use crate::app::window::session::reconnect::{
                RECONNECT_HINT_ACTION_ID, RECONNECT_HINT_ID,
            };

            mark_ssh(visual, &root, 1, ssh_options(None));
            visual.update(|window, cx| window.render_frame(cx));
            assert!(
                visual.debug_bounds(RECONNECT_HINT_ID).is_none(),
                "a connected pane shows no hint"
            );
            dispatch(visual, &root, &services, 1, exit(None));
            visual.update(|window, cx| window.render_frame(cx));
            let action = visual
                .debug_bounds(RECONNECT_HINT_ACTION_ID)
                .expect("the waiting pane offers its reconnect action");
            assert!(
                visual.debug_bounds(RECONNECT_HINT_ID).is_some(),
                "the waiting pane shows its hint bar"
            );
            visual.simulate_click(action.center(), gpui_kit::Modifiers::default());
            visual.update(|window, cx| window.render_frame(cx));
            let after = scoped(visual, &root, 1);
            assert!(
                !after.waiting_for_reconnect(),
                "the hint's action opened a fresh generation"
            );
            assert!(
                visual.debug_bounds(RECONNECT_HINT_ID).is_none(),
                "a connected pane takes the hint away"
            );
        },
    );
}

#[gpui_kit::test]
fn a_key_press_reconnects_a_waiting_ssh_tab(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            mark_ssh(visual, &root, 1, ssh_options(None));
            dispatch(visual, &root, &services, 1, exit(Some("connection reset")));
            let before = scoped(visual, &root, 1);
            assert!(before.waiting_for_reconnect());
            visual.update(|window, cx| window.render_frame(cx));
            visual.simulate_keystrokes("a");
            let after = scoped(visual, &root, 1);
            assert!(
                after.session_nonce() != before.session_nonce(),
                "the press opened a fresh generation"
            );
            assert!(!after.waiting_for_reconnect());
        },
    );
}

#[gpui_kit::test]
fn a_pure_modifier_does_not_reconnect_a_waiting_ssh_tab(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            mark_ssh(visual, &root, 1, ssh_options(None));
            dispatch(visual, &root, &services, 1, exit(Some("connection reset")));
            let before = scoped(visual, &root, 1);
            visual.update(|window, cx| window.render_frame(cx));
            visual.simulate_keystrokes("shift");
            let after = scoped(visual, &root, 1);
            assert_eq!(after.session_nonce(), before.session_nonce());
            assert!(after.waiting_for_reconnect());
        },
    );
}

#[gpui_kit::test]
fn output_marks_a_lagging_connection_connected(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            mark_ssh(visual, &root, 1, ssh_options(None));
            let retrying = progress(
                SshConnectionProgressPayload::new("retrying", "Reconnecting")
                    .reason("connection reset")
                    .retry_attempt(1, 2.0)
                    .retry_max(5),
            );
            dispatch(visual, &root, &services, 1, retrying);
            assert_eq!(
                scoped(visual, &root, 1).connection_state(),
                ConnectionState::Reconnecting
            );
            // The shell answering is what proves the connection came back
            // when the progress event lags behind the stream.
            let output = AppEvent::Terminal(TerminalEvent::Output {
                tab_id: "gpui-1".to_string(),
                session_nonce: scoped(visual, &root, 1).session_nonce(),
                text: "user@host:~$".to_string(),
            });
            dispatch(visual, &root, &services, 1, output);
            assert_eq!(
                scoped(visual, &root, 1).connection_state(),
                ConnectionState::Connected
            );
        },
    );
}

#[gpui_kit::test]
fn the_cold_path_connecting_line_marks_the_session_connecting(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            mark_ssh(visual, &root, 1, ssh_options(None));
            let output = AppEvent::Terminal(TerminalEvent::Output {
                tab_id: "gpui-1".to_string(),
                session_nonce: scoped(visual, &root, 1).session_nonce(),
                text: "[Connecting to 127.0.0.1]".to_string(),
            });
            dispatch(visual, &root, &services, 1, output);
            assert_eq!(
                scoped(visual, &root, 1).connection_state(),
                ConnectionState::Connecting
            );
        },
    );
}

#[gpui_kit::test]
fn a_generation_is_forgotten_when_the_session_restarts(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            mark_ssh(visual, &root, 1, ssh_options(None));
            dispatch(visual, &root, &services, 1, exit(Some("connection reset")));
            assert!(scoped(visual, &root, 1).waiting_for_reconnect());
            let options = ssh_options(None);
            visual.update(|_, cx| {
                root.update(cx, |workspace, _cx| {
                    let binding = workspace.factory.sessions.open_with_history(
                        "gpui-1",
                        options,
                        super::super::INITIAL_GRID,
                        super::super::INITIAL_CELL,
                        tterm_terminal::palette::TerminalPalette::default(),
                        SessionReplay::default(),
                    );
                    assert!(!binding.scoped_state().waiting_for_reconnect());
                });
            });
        },
    );
}
