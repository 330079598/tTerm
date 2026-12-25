//! The press that reconnects a waiting SSH or serial pane.
//!
//! Every test drives the production window: the events travel the real
//! dispatch path, the press travels the window's own key handler and the
//! banners land in the terminal model the pane draws.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, KeyDownEvent, Keystroke, Modifiers, TestAppContext, VisualTestContext};
use tterm_core::config::AppConfig;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::events::AppEvent;
use tterm_core::events::ssh::SshConnectionProgressPayload;
use tterm_core::events::terminal::TerminalEvent;
use tterm_core::i18n::language::Language;
use tterm_core::serial::settings::default_serial_options;
use tterm_core::workspace::tab::{Tab, TabType};
use tterm_terminal::terminal::Terminal;

use super::super::Prototype;
use super::{
    binding, dispatch, exit, mark_ssh, model, progress, quiet_child, scoped, screen, ssh_options,
    with_workspace,
};
use crate::terminal_demo::binding::scoped::ConnectionState;
use crate::terminal_demo::command::TabLaunch;
use crate::terminal_demo::window::reconnect::RECONNECT_HINT_ID;

/// One keydown as the platform delivers it.
fn key_down(
    key: &str,
    key_char: Option<&str>,
    modifiers: Modifiers,
    prefer_character_input: bool,
) -> KeyDownEvent {
    KeyDownEvent {
        keystroke: Keystroke {
            key: key.to_string(),
            key_char: key_char.map(str::to_string),
            modifiers,
        },
        is_held: false,
        prefer_character_input,
    }
}

/// Delivers one keydown through the window's production key handler.
fn deliver(visual: &mut VisualTestContext, root: &Entity<Prototype>, event: &KeyDownEvent) {
    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.workspace_key(event, window, cx);
        });
    });
}

/// Whether the active tab's pane holds the window's keyboard focus.
fn active_view_focused(visual: &mut VisualTestContext, root: &Entity<Prototype>) -> bool {
    visual.update(|window, cx| {
        root.read(cx)
            .tabs
            .active()
            .view
            .read(cx)
            .focus_handle()
            .is_focused(window)
    })
}

/// Whether a tab's pane still accepts platform text input.
fn text_input_enabled(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    tab_id: usize,
) -> bool {
    visual.update(|_, cx| {
        root.read(cx)
            .tabs
            .get(tab_id)
            .expect("the tab exists")
            .view
            .read(cx)
            .text_input_enabled()
    })
}

/// The screen's text without the placeholders a wide glyph leaves behind.
///
/// A CJK character fills two cells: the glyph itself and a blank spacer that
/// draws nothing. The shared `screen` helper keeps both, which would put a
/// space between every character of a localized line.
fn wide_text(model: &Terminal) -> String {
    model
        .snapshot()
        .rows()
        .iter()
        .flat_map(|row| row.cells())
        .filter(|cell| !cell.attributes.wide_spacer)
        .map(|cell| cell.ch)
        .collect()
}

/// The model a tab's pane draws, for a tab whose generation never started.
fn pane_model(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    tab_id: usize,
) -> Arc<Terminal> {
    visual.update(|_, cx| {
        root.read(cx)
            .tabs
            .get(tab_id)
            .expect("the tab exists")
            .view
            .read(cx)
            .model()
    })
}

/// A serial launch for a device that is not connected.
fn serial_launch(port: &str) -> TabLaunch {
    TabLaunch::serial(
        Tab::new("saved-serial", "Console", TabType::Serial),
        serial_options(port),
    )
}

/// Serial options for a port that cannot open in a test.
fn serial_options(port: &str) -> PtyConnectionOptions {
    let mut serial = default_serial_options();
    serial.port = port.to_string();
    PtyConnectionOptions {
        connection_type: Some("serial".to_string()),
        serial: Some(serial),
        ..PtyConnectionOptions::default()
    }
}

/// Marks a tab as a serial session without opening a device.
fn mark_serial(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    tab_id: usize,
    options: PtyConnectionOptions,
) {
    let binding = binding(visual, root, tab_id);
    visual.update(|_, _| binding.set_test_serial_connection(&options));
}

/// A terminal output event for `gpui-1`.
fn output(session_nonce: u32, text: &str) -> AppEvent {
    AppEvent::Terminal(TerminalEvent::Output {
        tab_id: "gpui-1".to_string(),
        session_nonce,
        text: text.to_string(),
    })
}

/// The screen rows whose text contains `needle`.
fn rows_containing(model: &Terminal, needle: &str) -> Vec<usize> {
    let snapshot = model.snapshot();
    (0..snapshot.line_count())
        .filter(|&line| {
            snapshot.row(line).is_some_and(|row| {
                row.cells()
                    .iter()
                    .map(|cell| cell.ch)
                    .collect::<String>()
                    .contains(needle)
            })
        })
        .collect()
}

/// One screen row's text without the padding after it.
fn trimmed_row(model: &Terminal, line: usize) -> String {
    model
        .snapshot()
        .row(line)
        .map(|row| row.cells().iter().map(|cell| cell.ch).collect::<String>())
        .unwrap_or_default()
        .trim_end()
        .to_string()
}

/// The screen row the cursor is drawn on.
fn cursor_row(model: &Terminal) -> Option<usize> {
    let snapshot = model.snapshot();
    snapshot.screen_row(snapshot.cursor().point.line)
}

/// Waits until the quiet child's PTY has stopped repainting.
///
/// On Windows the bundled ConPTY repaints shortly after startup and after the
/// 80ms resize debounce, and a late repaint moves the cursor the banner
/// assertions read. Four unchanged 5ms polls and 200ms without a content
/// change clear both.
fn settle_quiet_pty(model: &Terminal, visual: &mut VisualTestContext) {
    let mut quiet = 0;
    let mut stable_since = Instant::now();
    for _ in 0..400 {
        let version = model.content_version();
        std::thread::sleep(Duration::from_millis(5));
        visual.run_until_parked();
        if model.content_version() == version {
            quiet += 1;
        } else {
            quiet = 0;
            stable_since = Instant::now();
        }
        if quiet >= 4 && stable_since.elapsed() >= Duration::from_millis(200) {
            return;
        }
    }
    panic!("the quiet PTY never stopped repainting");
}

/// Switches the window's locale entity to `language`.
fn switch_language(visual: &mut VisualTestContext, root: &Entity<Prototype>, language: Language) {
    let locale = visual.update(|_, cx| root.read(cx).ui.locale.clone());
    visual.update(|_, cx| {
        locale.update(cx, |locale, cx| locale.set_language(language, cx));
    });
}

#[gpui_kit::test]
fn reconnecting_focuses_the_new_view_so_a_second_disconnect_still_reconnects_on_a_key(
    cx: &mut TestAppContext,
) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            mark_ssh(visual, &root, 1, ssh_options(None));
            let first = scoped(visual, &root, 1).session_nonce();
            dispatch(visual, &root, &services, 1, exit(Some("connection reset")));
            visual.update(|window, cx| window.render_frame(cx));
            assert!(
                scoped(visual, &root, 1).waiting_for_reconnect(),
                "the closed SSH tab waits for the press"
            );

            visual.simulate_keystrokes("a");
            let second = scoped(visual, &root, 1);
            assert_ne!(
                second.session_nonce(),
                first,
                "the press opened a fresh generation"
            );
            assert!(
                !second.waiting_for_reconnect(),
                "the new generation is not waiting for a press"
            );
            assert!(
                active_view_focused(visual, &root),
                "the reconnect moved the keyboard onto the new view"
            );

            // Neither `select_tab` nor a manual focus happens between the two
            // disconnects: the reconnect above is what left the keyboard here.
            dispatch(visual, &root, &services, 1, exit(Some("connection reset")));
            visual.update(|window, cx| window.render_frame(cx));
            assert!(
                scoped(visual, &root, 1).waiting_for_reconnect(),
                "the second disconnect waits for the next press"
            );

            visual.simulate_keystrokes("enter");
            let third = scoped(visual, &root, 1).session_nonce();
            assert_ne!(
                third,
                second.session_nonce(),
                "the second press opened a fresh generation"
            );
            assert_ne!(third, first, "every reconnect opens its own generation");
            assert!(
                active_view_focused(visual, &root),
                "the second reconnect still moved the keyboard onto the new view"
            );
        },
    );
}

#[gpui_kit::test]
fn a_prefer_character_input_key_still_reconnects_a_waiting_ssh_tab(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            mark_ssh(visual, &root, 1, ssh_options(None));
            dispatch(visual, &root, &services, 1, exit(None));
            visual.update(|window, cx| window.render_frame(cx));
            let before = scoped(visual, &root, 1).session_nonce();

            let event = key_down("a", Some("a"), Modifiers::default(), true);
            deliver(visual, &root, &event);

            let after = scoped(visual, &root, 1);
            assert_ne!(
                after.session_nonce(),
                before,
                "the character key opened a fresh generation"
            );
            assert!(
                !after.waiting_for_reconnect(),
                "the character key ended the wait"
            );
        },
    );
}

#[gpui_kit::test]
fn disconnect_disables_terminal_text_input_and_retry_or_reconnect_re_enables_it(
    cx: &mut TestAppContext,
) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            mark_ssh(visual, &root, 1, ssh_options(None));
            assert!(
                text_input_enabled(visual, &root, 1),
                "a connected pane takes platform text input"
            );

            dispatch(visual, &root, &services, 1, exit(None));
            assert!(
                !text_input_enabled(visual, &root, 1),
                "a waiting pane must not let the input method take the press"
            );

            let retrying = progress(
                SshConnectionProgressPayload::new("retrying", "Reconnecting")
                    .reason("connection reset")
                    .retry_attempt(1, 2.0)
                    .retry_max(5),
            );
            dispatch(visual, &root, &services, 1, retrying);
            assert!(
                !scoped(visual, &root, 1).waiting_for_reconnect(),
                "an automatic retry ends the wait for a key"
            );
            assert!(
                text_input_enabled(visual, &root, 1),
                "the retrying generation takes platform text input again"
            );
        },
    );
}

#[gpui_kit::test]
fn a_platform_chord_does_not_reconnect_a_waiting_ssh_tab(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            mark_ssh(visual, &root, 1, ssh_options(None));
            dispatch(visual, &root, &services, 1, exit(Some("connection reset")));
            visual.update(|window, cx| window.render_frame(cx));
            let before = scoped(visual, &root, 1).session_nonce();

            let platform = Modifiers {
                platform: true,
                ..Modifiers::default()
            };
            let event = key_down("c", None, platform, false);
            deliver(visual, &root, &event);

            let after = scoped(visual, &root, 1);
            assert_eq!(
                after.session_nonce(),
                before,
                "a platform chord belongs to the window, not to the dead session"
            );
            assert!(
                after.waiting_for_reconnect(),
                "the pane keeps waiting for a real press"
            );
        },
    );
}

#[gpui_kit::test]
fn an_unfocused_window_with_no_other_input_still_reconnects_the_active_waiting_tab(
    cx: &mut TestAppContext,
) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            mark_ssh(visual, &root, 1, ssh_options(None));
            dispatch(visual, &root, &services, 1, exit(None));
            visual.update(|window, cx| window.render_frame(cx));
            let before = scoped(visual, &root, 1).session_nonce();

            visual.update(|window, cx| {
                window.blur(cx);
                assert!(
                    window.focused(cx).is_none(),
                    "the window has no focused element left"
                );
            });
            // With no focused element the platform has no dispatch path down
            // to the workspace's key listener, so the press is delivered to
            // the same handler the window's root runs for a real keydown.
            let space = key_down("space", Some(" "), Modifiers::default(), false);
            deliver(visual, &root, &space);

            let after = scoped(visual, &root, 1);
            assert_ne!(
                after.session_nonce(),
                before,
                "the press reached the waiting pane even without window focus"
            );
            assert!(
                !after.waiting_for_reconnect(),
                "the fresh generation is not waiting for a press"
            );
            assert!(
                active_view_focused(visual, &root),
                "the reconnect gave the keyboard back to the new view"
            );
        },
    );
}

#[gpui_kit::test]
fn chinese_locale_shows_disconnected_banner_and_retry_hint(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            // The test workspace builds its locale entity directly instead of
            // replaying the startup config, so the language is switched here.
            switch_language(visual, &root, Language::Zh);
            mark_ssh(visual, &root, 1, ssh_options(None));
            let model = model(visual, &root, 1);
            settle_quiet_pty(&model, visual);
            dispatch(visual, &root, &services, 1, exit(None));
            visual.update(|window, cx| window.render_frame(cx));

            let text = wide_text(&model);
            assert!(
                text.contains("连接已断开"),
                "the pane named the disconnected connection in Chinese: {text}"
            );
            assert!(
                text.contains("按任意键重试"),
                "the pane said how to retry in Chinese: {text}"
            );
            assert!(
                visual.debug_bounds(RECONNECT_HINT_ID).is_some(),
                "the waiting pane draws its hint bar"
            );
        },
    );
}

#[gpui_kit::test]
fn chinese_locale_shows_failed_reconnect_before_the_retry_hint(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            switch_language(visual, &root, Language::Zh);
            mark_serial(visual, &root, 1, serial_options("tterm-no-such-port"));
            let model = model(visual, &root, 1);
            settle_quiet_pty(&model, visual);
            dispatch(visual, &root, &services, 1, exit(Some("device unplugged")));
            visual.update(|window, cx| window.render_frame(cx));
            assert!(
                scoped(visual, &root, 1).waiting_for_reconnect(),
                "the disconnected pane waits for the press that retries"
            );

            // The failed generation never starts, so the banner lands in the
            // model the pane already draws; the tab's binding drops its
            // session when the new launch takes over the tab.
            visual.simulate_keystrokes("a");

            let text = wide_text(&model);
            let prefix = "重新连接失败：";
            let failed = text
                .find(prefix)
                .expect("the failed reconnect says it failed in Chinese");
            let after_failure = &text[failed + prefix.len()..];
            let hint = after_failure
                .find("按任意键重试")
                .expect("the failed reconnect says how to retry in Chinese");
            assert!(
                !after_failure[..hint].trim().is_empty(),
                "the pane shows the reconnect reason before the retry hint: {text}"
            );
        },
    );
}

#[gpui_kit::test]
fn a_local_exit_never_shows_the_reconnect_hint_bar(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            dispatch(visual, &root, &services, 1, exit(None));
            visual.update(|window, cx| window.render_frame(cx));

            assert!(
                visual.debug_bounds(RECONNECT_HINT_ID).is_none(),
                "a local shell has no connection to reopen"
            );
            assert!(
                !text_input_enabled(visual, &root, 1),
                "an ended local shell waits for an explicit restart, not typed input"
            );
        },
    );
}

#[gpui_kit::test]
fn a_failed_initial_serial_launch_waits_for_a_key_and_shows_the_hint_bar(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, _services| {
            let tab_id = visual.update(|_, cx| {
                root.update(cx, |workspace, cx| {
                    let launch = serial_launch("tterm-no-such-port");
                    workspace.tabs.push(|id| {
                        workspace
                            .factory
                            .open_launch(id, launch, &workspace.ui.locale, cx)
                    });
                    let id = workspace.tabs.active_id();
                    workspace.splits.open(id);
                    id
                })
            });
            visual.update(|window, cx| window.render_frame(cx));

            let state = scoped(visual, &root, tab_id);
            assert_eq!(
                state.connection_state(),
                ConnectionState::Error,
                "the launch that could not open its port is an error"
            );
            assert!(
                state.waiting_for_reconnect(),
                "a connection that could not start waits for a press"
            );

            let (has_serial_bar, text_input_enabled) = visual.update(|_, cx| {
                let tab = root
                    .read(cx)
                    .tabs
                    .get(tab_id)
                    .expect("the serial tab exists");
                (
                    tab.serial_bar.is_some(),
                    tab.view.read(cx).text_input_enabled(),
                )
            });
            assert!(
                has_serial_bar,
                "a serial tab keeps the bar that can reopen its port"
            );
            assert!(
                !text_input_enabled,
                "a waiting serial pane must not let the input method take the press"
            );

            let text = screen(&pane_model(visual, &root, tab_id));
            assert!(
                text.contains("Press any key to retry"),
                "the failed launch says how to try again: {text}"
            );
            assert!(
                visual.debug_bounds(RECONNECT_HINT_ID).is_some(),
                "the failed launch draws its hint bar"
            );
        },
    );
}

#[gpui_kit::test]
fn a_closed_banner_after_a_newline_needs_no_leading_blank_line(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            mark_ssh(visual, &root, 1, ssh_options(None));
            let nonce = scoped(visual, &root, 1).session_nonce();
            let model = model(visual, &root, 1);
            settle_quiet_pty(&model, visual);
            dispatch(visual, &root, &services, 1, output(nonce, "logout\r\n"));
            dispatch(visual, &root, &services, 1, exit(None));

            let logout = rows_containing(&model, "logout");
            let disconnected = rows_containing(&model, "user@127.0.0.1:1: connection disconnected");
            assert_eq!(logout.len(), 1, "the logout line was drawn once");
            assert_eq!(
                disconnected.len(),
                1,
                "the disconnected line was drawn once"
            );
            assert_eq!(
                disconnected[0],
                logout[0] + 1,
                "no blank line sits between logout and the disconnected banner"
            );
            let hints = rows_containing(&model, "Press any key to retry");
            assert_eq!(hints.len(), 1, "the hint line was drawn once");
            assert_eq!(
                cursor_row(&model),
                Some(hints[0]),
                "the cursor stays on the hint row with no extra blank line below it"
            );
        },
    );
}

#[gpui_kit::test]
fn a_closed_banner_after_a_prompt_moves_to_the_next_line(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            mark_ssh(visual, &root, 1, ssh_options(None));
            let nonce = scoped(visual, &root, 1).session_nonce();
            let model = model(visual, &root, 1);
            settle_quiet_pty(&model, visual);
            dispatch(visual, &root, &services, 1, output(nonce, "user@host:~$ "));
            dispatch(visual, &root, &services, 1, exit(None));

            let prompt = rows_containing(&model, "user@host:~$");
            let disconnected = rows_containing(&model, "user@127.0.0.1:1: connection disconnected");
            assert_eq!(prompt.len(), 1, "the prompt line was drawn once");
            assert_eq!(
                disconnected.len(),
                1,
                "the disconnected line was drawn once"
            );
            assert_eq!(
                disconnected[0],
                prompt[0] + 1,
                "the disconnected banner starts on the line below the prompt"
            );
            assert!(
                !trimmed_row(&model, prompt[0]).contains("connection disconnected"),
                "the disconnected banner did not append itself to the prompt row"
            );
            let hints = rows_containing(&model, "Press any key to retry");
            assert_eq!(hints.len(), 1, "the hint line was drawn once");
            assert_eq!(
                cursor_row(&model),
                Some(hints[0]),
                "the cursor stays on the hint row"
            );
        },
    );
}

#[gpui_kit::test]
fn a_failed_reconnect_after_the_closed_hint_starts_below_it_with_no_blank_line(
    cx: &mut TestAppContext,
) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            mark_serial(visual, &root, 1, serial_options("tterm-no-such-port"));
            let nonce = scoped(visual, &root, 1).session_nonce();
            let model = model(visual, &root, 1);
            settle_quiet_pty(&model, visual);
            dispatch(visual, &root, &services, 1, output(nonce, "logout\r\n"));
            dispatch(visual, &root, &services, 1, exit(Some("device unplugged")));
            let old_hints = rows_containing(&model, "Press any key to retry");
            assert_eq!(old_hints.len(), 1, "the disconnected banner shows one hint");
            let old_hint_row = old_hints[0];

            visual.update(|window, cx| window.render_frame(cx));
            visual.simulate_keystrokes("a");
            // Opening a missing serial port can take longer than the quiet
            // window on a loaded Windows runner, so wait for the retry's own
            // hint instead of assuming the pane has already gone quiet.
            let deadline = Instant::now() + Duration::from_secs(10);
            while rows_containing(&model, "Press any key to retry").len() < 2
                && Instant::now() < deadline
            {
                std::thread::sleep(Duration::from_millis(10));
                visual.run_until_parked();
            }
            settle_quiet_pty(&model, visual);

            let hints = rows_containing(&model, "Press any key to retry");
            assert_eq!(hints.len(), 2, "the failed reconnect adds another hint");
            let error_row = old_hint_row + 1;
            let failure = (error_row..hints[1])
                .map(|row| trimmed_row(&model, row))
                .collect::<String>();
            assert!(
                failure.starts_with("[Reconnect failed: "),
                "the failed reconnect says it failed before its reason: {failure:?}"
            );
            assert!(
                failure.len() > "[Reconnect failed: ]".len(),
                "the failed reconnect shows its reason: {failure:?}"
            );
            assert!(
                failure.ends_with(']'),
                "the reconnect error ends before the new hint: {failure:?}"
            );
            for row in error_row..hints[1] {
                assert!(
                    !trimmed_row(&model, row).is_empty(),
                    "no blank line separates the error from the hints"
                );
            }
            assert_eq!(
                cursor_row(&model),
                Some(hints[1]),
                "the cursor stays on the new hint row with no trailing blank line"
            );
        },
    );
}
