//! The ended local shell alert: its copy, its restart path and its close action.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    Entity, KeyDownEvent, Keystroke, Modifiers, MouseButton, TestAppContext, VisualTestContext,
};
use tterm_core::config::AppConfig;
use tterm_core::config::keymap::KeymapConfig;
use tterm_core::config::local_shells::LocalShell;
use tterm_core::events::AppEvent;
use tterm_core::events::terminal::{CwdPayload, TerminalEvent};
use tterm_core::i18n::language::Language;
use tterm_core::keymap::actions::KeymapActionId;
use tterm_core::workspace::tab::{TabConnection, TerminalShellType};

use super::{binding, broken_shell, dispatch, exit, mark_ssh, scoped, ssh_options, with_workspace};
use crate::app::window::Prototype;
use crate::app::window::session::local_shell_failed_bar::FAILED_BAR_ID;
use crate::app::window::session::local_shell_failed_bar::local_shell_exited_bar::{
    EXITED_BAR_ID, EXITED_CLOSE_HINT_ID, EXITED_CLOSE_ID, EXITED_RESTART_HINT_ID,
    EXITED_RESTART_ID, local_shell_exited_copy,
};
use crate::app::window::session::reconnect::RECONNECT_HINT_ID;
use crate::locale::Locale;

/// Delivers one keydown through the window's production key handler.
fn deliver_key(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    key: &str,
    modifiers: Modifiers,
    is_held: bool,
) {
    let event = KeyDownEvent {
        keystroke: Keystroke {
            key: key.to_string(),
            key_char: None,
            modifiers,
        },
        is_held,
        prefer_character_input: false,
    };
    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.workspace_key(&event, window, cx);
        });
    });
    visual.update(|window, cx| window.render_frame(cx));
}

/// Renders a frame and reports whether the element was drawn.
fn drawn(visual: &mut VisualTestContext, selector: &'static str) -> bool {
    visual.update(|window, cx| window.render_frame(cx));
    visual.debug_bounds(selector).is_some()
}

/// Clicks the element with `selector`, which must be on screen.
fn click(visual: &mut VisualTestContext, selector: &'static str) {
    visual.run_until_parked();
    visual.update(|window, cx| window.render_frame(cx));
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is on screen"))
        .center();
    visual.simulate_mouse_down(bounds, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(bounds, MouseButton::Left, Default::default());
    visual.update(|window, cx| window.render_frame(cx));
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

/// Edits a tab's saved connection through its canonical setters.
fn edit_connection(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    tab_id: usize,
    change: impl FnOnce(&mut TabConnection),
) {
    visual.update(|_, cx| {
        root.update(cx, |workspace, cx| {
            let tab = workspace.tabs.get_mut(tab_id).expect("the tab exists");
            let mut connection = tab.saved.connection.clone().unwrap_or_default();
            change(&mut connection);
            tab.saved.set_connection(Some(connection));
            cx.notify();
        });
    });
}

/// A scratch directory that stays inside the build tree.
fn temp_folder() -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/gpui-test-exited-dirs")
        .join(format!(
            "tterm-gpui-exited-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    std::fs::create_dir_all(&dir).expect("create the test folder");
    dir
}

/// Pumps until the tab runs a session newer than `old_nonce`.
fn wait_for_new_session(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    tab_id: usize,
    old_nonce: u32,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        visual.run_until_parked();
        visual.update(|window, cx| window.render_frame(cx));
        let session = binding(visual, root, tab_id).session();
        if let Some(session) = session
            && session.session_nonce() != old_nonce
        {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the restarted shell did not start: {:?}",
            scoped(visual, root, tab_id).start_error()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The content the bar computes for the tab.
fn content_for(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    tab_id: usize,
) -> Option<
    crate::app::window::session::local_shell_failed_bar::local_shell_exited_bar::LocalShellExitedContent,
>{
    visual.update(|_, cx| root.read(cx).local_shell_exited_content(tab_id, cx))
}

/// The connection fields of a plain local tab.
fn local_connection() -> TabConnection {
    let mut connection = TabConnection::default();
    connection.set_connection_type(Some(tterm_core::workspace::tab::ConnectionType::Terminal));
    connection
}

#[gpui_kit::test]
fn a_local_exit_shows_the_ended_bar_hides_the_reconnect_hint_and_disables_input(
    cx: &mut TestAppContext,
) {
    with_workspace(
        cx,
        super::quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            dispatch(visual, &root, &services, 1, exit(None));
            visual.update(|window, cx| window.render_frame(cx));

            assert!(
                visual.debug_bounds(EXITED_BAR_ID).is_some(),
                "a local shell that ended shows its alert"
            );
            assert!(
                visual.debug_bounds(EXITED_RESTART_ID).is_some(),
                "the ended alert offers Restart"
            );
            assert!(
                visual.debug_bounds(EXITED_CLOSE_ID).is_some(),
                "the ended alert offers Close"
            );
            assert!(
                visual.debug_bounds(RECONNECT_HINT_ID).is_none(),
                "a local shell shows no SSH reconnect hint"
            );
            assert!(
                !text_input_enabled(visual, &root, 1),
                "an ended shell waits for an explicit restart, not typed input"
            );
            let state = scoped(visual, &root, 1);
            assert!(state.waiting_for_local_restart());
            assert!(binding(visual, &root, 1).local_has_exited());
        },
    );
}

#[gpui_kit::test]
fn restart_opens_a_new_generation_and_removes_the_ended_bar(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        super::quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            edit_connection(visual, &root, 1, |connection| {
                connection.set_terminal_shell(Some(TerminalShellType::Auto));
            });
            let old_nonce = scoped(visual, &root, 1).session_nonce();
            dispatch(visual, &root, &services, 1, exit(None));
            assert!(drawn(visual, EXITED_BAR_ID));

            click(visual, EXITED_RESTART_ID);
            wait_for_new_session(visual, &root, 1, old_nonce);
            assert!(
                !drawn(visual, EXITED_BAR_ID),
                "a started shell hides the ended alert"
            );
            assert!(
                text_input_enabled(visual, &root, 1),
                "a restarted shell takes platform text input again"
            );
            let state = scoped(visual, &root, 1);
            assert!(!state.waiting_for_local_restart());
            assert!(!binding(visual, &root, 1).local_has_exited());
        },
    );
}

#[gpui_kit::test]
fn restart_uses_the_directory_the_shell_last_reported(cx: &mut TestAppContext) {
    let dir = temp_folder();
    let dir = std::fs::canonicalize(&dir).expect("canonical test folder");
    let dir_text = dir.to_string_lossy().into_owned();
    with_workspace(
        cx,
        super::quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            edit_connection(visual, &root, 1, |connection| {
                connection.set_terminal_shell(Some(TerminalShellType::Auto));
            });
            visual.update(|_, cx| {
                root.update(cx, |workspace, cx| {
                    assert!(workspace.apply_local_cwd(1, &dir_text, cx));
                });
            });
            let old_nonce = scoped(visual, &root, 1).session_nonce();
            dispatch(visual, &root, &services, 1, exit(None));
            assert!(drawn(visual, EXITED_BAR_ID));

            let folder = dir
                .file_name()
                .expect("the test folder has a name")
                .to_string_lossy()
                .into_owned();
            let content = content_for(visual, &root, 1).expect("the ended alert has content");
            assert!(
                content.detail.contains(&folder),
                "the detail names the last directory: {}",
                content.detail
            );

            click(visual, EXITED_RESTART_ID);
            wait_for_new_session(visual, &root, 1, old_nonce);
            let saved_cwd = visual.update(|_, cx| {
                root.read(cx)
                    .tabs
                    .get(1)
                    .and_then(|tab| tab.saved.connection.clone())
                    .and_then(|connection| connection.cwd.clone())
            });
            assert_eq!(
                saved_cwd.as_deref(),
                Some(dir_text.as_str()),
                "the saved tab still holds the last cwd for the next restart"
            );
            let options = visual.update(|_, cx| {
                let workspace = root.read(cx);
                let saved = workspace.tabs.get(1).expect("tab exists").saved.clone();
                let config = workspace.factory.config.read(cx).config().clone();
                crate::app::window::session::session_workspace::launch::local_options(
                    &saved, &config,
                )
                .expect("the saved local tab restarts")
            });
            assert_eq!(
                options.cwd.as_deref(),
                Some(dir_text.as_str()),
                "the restart options read the last cwd"
            );
        },
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn a_wsl_tab_shows_the_wsl_disconnected_copy(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        super::quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            edit_connection(visual, &root, 1, |connection| {
                connection.set_terminal_shell(Some(TerminalShellType::Wsl));
                connection.set_terminal_shell_wsl_distro(Some("Ubuntu".to_string()));
                connection.set_cwd(Some("/home/me/proj".to_string()));
            });
            dispatch(visual, &root, &services, 1, exit(None));
            assert!(drawn(visual, EXITED_BAR_ID));
            let content = content_for(visual, &root, 1).expect("the WSL alert has content");
            assert_eq!(content.title, "WSL disconnected");
            assert!(
                content.detail.contains("Ubuntu") && content.detail.contains("/home/me/proj"),
                "the WSL detail names the distro and last Linux cwd: {}",
                content.detail
            );
            assert!(
                !content.detail.contains("no longer exists"),
                "a Linux cwd is never treated as a missing Windows path: {}",
                content.detail
            );
        },
    );
}

#[gpui_kit::test]
fn an_ssh_exit_never_shows_the_local_ended_bar(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        super::quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            mark_ssh(visual, &root, 1, ssh_options(None));
            dispatch(visual, &root, &services, 1, exit(Some("connection reset")));
            assert!(
                !drawn(visual, EXITED_BAR_ID),
                "an SSH pane reports its disconnect in its own hint"
            );
        },
    );
}

#[gpui_kit::test]
fn a_start_failed_local_tab_keeps_only_the_failed_bar(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        broken_shell(),
        AppConfig::default(),
        |_root, visual, _services| {
            assert!(
                drawn(visual, FAILED_BAR_ID),
                "a shell that never started shows its failed alert"
            );
            assert!(
                !drawn(visual, EXITED_BAR_ID),
                "a shell that never ran has no ended alert"
            );
        },
    );
}

#[gpui_kit::test]
fn a_failed_restart_after_a_shell_ran_keeps_the_ended_bar_and_its_error(cx: &mut TestAppContext) {
    let config = AppConfig {
        local_shells: vec![LocalShell {
            id: "broken".to_string(),
            name: "Broken".to_string(),
            path: "tterm-no-such-shell".to_string(),
            args: String::new(),
        }],
        ..AppConfig::default()
    };
    with_workspace(
        cx,
        super::quiet_child(),
        config,
        |root, visual, services| {
            edit_connection(visual, &root, 1, |connection| {
                connection.set_terminal_shell(Some(TerminalShellType::Custom));
                connection.set_terminal_shell_custom_path(Some("tterm-no-such-shell".to_string()));
                connection.set_terminal_shell_id(Some("broken".to_string()));
            });
            dispatch(visual, &root, &services, 1, exit(None));
            assert!(drawn(visual, EXITED_BAR_ID));

            click(visual, EXITED_RESTART_ID);
            let state = scoped(visual, &root, 1);
            let error = state
                .start_error()
                .expect("the restarted shell could not start")
                .to_string();
            assert!(state.waiting_for_local_restart());
            assert!(
                drawn(visual, EXITED_BAR_ID),
                "the ended alert stays after a failed restart"
            );
            assert!(
                drawn(visual, EXITED_RESTART_ID),
                "the stayed alert still offers another Restart"
            );
            assert!(
                !drawn(visual, FAILED_BAR_ID),
                "a failed restart of a shell that ran does not show the fallback alert"
            );
            assert!(
                !text_input_enabled(visual, &root, 1),
                "input stays disabled until a generation actually starts"
            );
            let content = content_for(visual, &root, 1).expect("the ended alert has content");
            assert_eq!(content.detail, error);
        },
    );
}

#[gpui_kit::test]
fn a_late_cwd_report_after_a_local_exit_keeps_the_frozen_directory_and_bar(
    cx: &mut TestAppContext,
) {
    let dir = temp_folder();
    let dir_text = dir.to_string_lossy().into_owned();
    with_workspace(
        cx,
        super::quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            let nonce = scoped(visual, &root, 1).session_nonce();
            dispatch(visual, &root, &services, 1, exit(None));
            assert!(binding(visual, &root, 1).local_has_exited());
            assert!(drawn(visual, EXITED_BAR_ID));
            let before_content =
                content_for(visual, &root, 1).expect("the ended alert has content");
            let before_cwd = visual.update(|_, cx| {
                root.read(cx)
                    .tabs
                    .get(1)
                    .and_then(|tab| tab.saved.connection.clone())
                    .and_then(|connection| connection.cwd.clone())
            });

            let late = AppEvent::Terminal(TerminalEvent::Cwd {
                tab_id: "gpui-1".to_string(),
                payload: CwdPayload {
                    session_nonce: nonce,
                    cwd: dir_text.clone(),
                },
            });
            assert!(
                !dispatch(visual, &root, &services, 1, late),
                "a late Cwd event after a local exit is ignored"
            );

            let after_content = content_for(visual, &root, 1).expect("the ended alert has content");
            let after_cwd = visual.update(|_, cx| {
                root.read(cx)
                    .tabs
                    .get(1)
                    .and_then(|tab| tab.saved.connection.clone())
                    .and_then(|connection| connection.cwd.clone())
            });
            assert_eq!(
                after_cwd, before_cwd,
                "the exited tab's saved cwd stays frozen"
            );
            assert_eq!(
                after_content.detail, before_content.detail,
                "the ended bar keeps its detail after a late cwd report"
            );
        },
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn local_exit_copy_names_the_shell_and_shows_home_directories_as_tilde() {
    let home = temp_folder();
    let cwd = home.join("Code").join("tTerm");
    std::fs::create_dir_all(&cwd).expect("create the nested test folder");
    let home_text = home.to_string_lossy().into_owned();
    let cwd_text = cwd.to_string_lossy().into_owned();
    let connection = local_connection();
    let content = local_shell_exited_copy(
        &Locale::new(Language::En),
        Some(&connection),
        Some("bash"),
        Some(&cwd_text),
        Some(&home_text),
        None,
    );
    let separator = std::path::MAIN_SEPARATOR;
    assert_eq!(content.title, "bash exited");
    assert_eq!(
        content.detail,
        format!("Restart in ~{separator}Code{separator}tTerm")
    );

    let unknown = local_shell_exited_copy(
        &Locale::new(Language::En),
        Some(&connection),
        None,
        None,
        Some(&home_text),
        None,
    );
    assert_eq!(unknown.title, "The shell exited");
    assert_eq!(unknown.detail, "Restart in the home directory");
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn local_exit_copy_reports_a_missing_host_directory() {
    let missing = std::env::temp_dir().join(format!("tterm-gpui-missing-{}", std::process::id()));
    let missing = missing.to_string_lossy().into_owned();
    let connection = local_connection();
    let content = local_shell_exited_copy(
        &Locale::new(Language::En),
        Some(&connection),
        Some("zsh"),
        Some(&missing),
        None,
        None,
    );
    assert_eq!(content.title, "zsh exited");
    assert!(
        content.detail.contains("no longer exists") && content.detail.contains("home directory"),
        "a missing directory falls back to home: {}",
        content.detail
    );
}

#[test]
fn wsl_exit_copy_names_the_distro_and_uses_the_distro_home_without_a_cwd() {
    let mut connection = local_connection();
    connection.set_terminal_shell(Some(TerminalShellType::Wsl));
    connection.set_terminal_shell_wsl_distro(Some("Ubuntu".to_string()));
    let content = local_shell_exited_copy(
        &Locale::new(Language::En),
        Some(&connection),
        Some("bash"),
        Some("/home/me/proj"),
        Some("C:\\Users\\me"),
        None,
    );
    assert_eq!(content.title, "WSL disconnected");
    assert!(
        content.detail.contains("Ubuntu") && content.detail.contains("/home/me/proj"),
        "the WSL detail includes the distro and cwd: {}",
        content.detail
    );
    assert!(
        !content.detail.contains("no longer exists"),
        "a WSL Linux path is not checked against the Windows filesystem"
    );

    let home = local_shell_exited_copy(
        &Locale::new(Language::En),
        Some(&connection),
        Some("bash"),
        None,
        Some("C:\\Users\\me"),
        None,
    );
    assert_eq!(home.title, "WSL disconnected");
    assert!(
        home.detail.contains("Ubuntu") && home.detail.contains("home directory"),
        "a WSL exit with no cwd names the distro home: {}",
        home.detail
    );

    let chinese = local_shell_exited_copy(
        &Locale::new(Language::Zh),
        Some(&connection),
        Some("bash"),
        None,
        None,
        None,
    );
    assert_eq!(chinese.title, "WSL 已断开");
}

#[gpui_kit::test]
fn enter_restarts_an_ended_local_shell_while_escape_and_other_keys_leave_it_open(
    cx: &mut TestAppContext,
) {
    with_workspace(
        cx,
        super::quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            edit_connection(visual, &root, 1, |connection| {
                connection.set_terminal_shell(Some(TerminalShellType::Auto));
            });
            let old_nonce = scoped(visual, &root, 1).session_nonce();
            dispatch(visual, &root, &services, 1, exit(None));
            assert!(drawn(visual, EXITED_BAR_ID));
            assert!(
                drawn(visual, EXITED_RESTART_HINT_ID),
                "Restart displays its Enter keycap hint"
            );
            assert!(
                drawn(visual, EXITED_CLOSE_HINT_ID),
                "Close displays the active close-tab shortcut hint"
            );
            let close_hint = visual.update(|_, cx| root.read(cx).exited_close_shortcut());
            let expected_close = if cfg!(target_os = "macos") {
                "⌘⇧W"
            } else {
                "Ctrl+Shift+W"
            };
            assert_eq!(close_hint.as_deref(), Some(expected_close));

            // Escape, stray typing, modified Enter, and held Enter must not
            // restart or close the pane so scrollback stays intact.
            deliver_key(visual, &root, "escape", Modifiers::default(), false);
            deliver_key(visual, &root, "a", Modifiers::default(), false);
            deliver_key(
                visual,
                &root,
                "enter",
                Modifiers {
                    control: true,
                    ..Modifiers::default()
                },
                false,
            );
            deliver_key(
                visual,
                &root,
                "enter",
                Modifiers {
                    shift: true,
                    ..Modifiers::default()
                },
                false,
            );
            deliver_key(visual, &root, "enter", Modifiers::default(), true);
            assert!(
                drawn(visual, EXITED_BAR_ID),
                "non-Enter keys and held Enter leave the ended bar open"
            );
            assert_eq!(scoped(visual, &root, 1).session_nonce(), old_nonce);

            // A fresh unmodified Enter restarts the shell in place.
            deliver_key(visual, &root, "enter", Modifiers::default(), false);
            wait_for_new_session(visual, &root, 1, old_nonce);
            assert!(!drawn(visual, EXITED_BAR_ID));
            assert!(text_input_enabled(visual, &root, 1));
        },
    );
}

#[gpui_kit::test]
fn enter_does_not_restart_while_search_is_focused_and_escape_only_closes_search(
    cx: &mut TestAppContext,
) {
    with_workspace(
        cx,
        super::quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            edit_connection(visual, &root, 1, |connection| {
                connection.set_terminal_shell(Some(TerminalShellType::Auto));
            });
            let old_nonce = scoped(visual, &root, 1).session_nonce();
            dispatch(visual, &root, &services, 1, exit(None));
            assert!(drawn(visual, EXITED_BAR_ID));

            visual.update(|window, cx| {
                root.update(cx, |workspace, cx| workspace.open_search(window, cx));
                window.render_frame(cx);
            });
            assert!(visual.update(|_, cx| root.read(cx).active_search_is_open(cx)));

            deliver_key(visual, &root, "enter", Modifiers::default(), false);
            assert!(
                drawn(visual, EXITED_BAR_ID),
                "Enter while searching scrollback never restarts the exited pane"
            );
            assert_eq!(scoped(visual, &root, 1).session_nonce(), old_nonce);

            // First Escape closes search; a second Escape leaves the ended pane open.
            deliver_key(visual, &root, "escape", Modifiers::default(), false);
            assert!(!visual.update(|_, cx| root.read(cx).active_search_is_open(cx)));
            deliver_key(visual, &root, "escape", Modifiers::default(), false);
            assert!(drawn(visual, EXITED_BAR_ID));

            // With focus back on the exited pane, Enter restarts it.
            deliver_key(visual, &root, "enter", Modifiers::default(), false);
            wait_for_new_session(visual, &root, 1, old_nonce);
            assert!(!drawn(visual, EXITED_BAR_ID));
        },
    );
}

#[gpui_kit::test]
fn unbinding_close_shortcut_hides_the_close_button_hint(cx: &mut TestAppContext) {
    let mut keymap = KeymapConfig::default();
    keymap
        .bindings
        .insert(KeymapActionId::TabsCloseActive.as_str().to_string(), None);
    let config = AppConfig {
        keymap,
        ..AppConfig::default()
    };
    with_workspace(
        cx,
        super::quiet_child(),
        config,
        |root, visual, services| {
            dispatch(visual, &root, &services, 1, exit(None));
            assert!(drawn(visual, EXITED_BAR_ID));
            assert!(drawn(visual, EXITED_RESTART_HINT_ID));
            assert!(
                !drawn(visual, EXITED_CLOSE_HINT_ID),
                "an unbound close-tab shortcut omits the Close keycap hint"
            );
            assert_eq!(
                visual.update(|_, cx| root.read(cx).exited_close_shortcut()),
                None
            );
        },
    );
}
