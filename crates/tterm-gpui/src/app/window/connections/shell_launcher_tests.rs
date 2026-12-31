use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::test::TestWindowExt as _;

use super::*;
use tterm_core::config::local_shells_file::ShellListEdit;
use tterm_core::connections::profile_recents::{
    RecentProfile, read_recent_profiles, record_recent_profile,
};
use tterm_core::connections::quick_connect::{
    JumpHostConnection, QuickConnectEndpoint, QuickConnection, format_endpoint,
};
use tterm_core::connections::quick_connect_recents::{
    QUICK_CONNECT_RECENTS_FILE, RecentQuickConnectJump, RecentQuickConnectTarget,
};
use tterm_core::db::meta;
use tterm_core::events::ssh::{AuthUsedPayload, SshConnectionProgressPayload, SshEvent};
use tterm_core::events::terminal::TerminalEvent;
use tterm_core::frontend_state::FRONTEND_RECENT_QUICK_CONNECTIONS_KEY;
use tterm_core::paths::AppPaths;
use tterm_core::profiles::launch::{SavedProfileSummary, SavedSshProfileSummary};
use tterm_core::profiles::storage::{get_profile, upsert_profile};
use tterm_core::profiles::types::SavedProfile;
use tterm_core::terminal::pty::TerminalShellProfile;
use tterm_core::workspace::local_shells::detected_shell_key;
use tterm_core::workspace::tab::ConnectionType;

use crate::app::window::connections::shell_launcher::recent::{Fixture, use_production_history};

const RECENT_LABEL: &str = "Recent";
const EMPTY_RECENT_LABEL: &str = "No recent SSH connections yet.";
const RECENT_WAIT: Duration = Duration::from_secs(5);
const HISTORY_ROOT_ENV: &str = "TTERM_GPUI_TEST_QUICK_HISTORY_ROOT";
const HISTORY_A: &str =
    r#"[{"username":"deploy","host":"disk-before.example","port":2222,"lastUsedAt":20}]"#;
const HISTORY_B: &str = r#"[{"username":"deploy","host":"disk-after.example","port":2200,"lastUsedAt":21},{"username":"ops","host":"disk-other.example","port":22,"lastUsedAt":19}]"#;
/// Two quick endpoints share a host, and one of them has a jump route, so
/// forgetting by label or by endpoint alone would remove the wrong row.
const HISTORY_FORGET: &str = r#"[
  {"username":"deploy","host":"disk-keep.example","port":2222,"lastUsedAt":21},
  {"username":"deploy","host":"disk-forget.example","port":2222,"lastUsedAt":20},
  {"username":"ops","host":"disk-jump.example","port":22,"lastUsedAt":19,"jumpHosts":[{"username":"bastion","host":"disk-bastion.example","port":2200}]},
  {"username":"ops","host":"disk-jump.example","port":22,"lastUsedAt":18}
]"#;
const HISTORY_FAILED_WRITE: &str =
    r#"[{"username":"deploy","host":"disk-fail.example","port":2222,"lastUsedAt":20}]"#;

/// Applies one shell-list edit and waits for the configuration to accept it.
async fn edit_shell_list(harness: &mut Harness<'_>, edit: ShellListEdit) {
    let edit = harness.visual.update(|_, cx| {
        harness
            .config
            .update(cx, |state, cx| state.edit_shell_list(edit, cx))
    });
    assert!(edit.await.is_ok(), "the shell list edit should be accepted");
}

/// The accessible label of the open launcher's choice at `index`.
fn menu_choice(visual: &mut VisualTestContext, index: usize) -> Option<String> {
    visual.update(|window, _| {
        window
            .within("popup-menu")
            .try_find(index)
            .and_then(|choice| choice.label().map(str::to_string))
    })
}

/// The checked state of the open launcher's choice at `index`.
fn menu_checked(visual: &mut VisualTestContext, index: usize) -> Option<bool> {
    visual.update(|window, _| {
        window
            .within("popup-menu")
            .try_find(index)
            .and_then(|choice| choice.checked())
    })
}

/// Every label the open launcher lists, in order.
fn menu_labels(visual: &mut VisualTestContext) -> Vec<String> {
    let mut labels = Vec::new();
    for index in 0..64 {
        let Some(label) = menu_choice(visual, index) else {
            break;
        };
        labels.push(label);
    }
    labels
}

/// Asserts that Recent is one fixed submenu at the end of the launcher.
fn assert_recent_is_last(visual: &mut VisualTestContext) -> Vec<String> {
    let labels = menu_labels(visual);
    assert_eq!(
        labels.iter().filter(|label| *label == RECENT_LABEL).count(),
        1,
        "the launcher has exactly one Recent submenu: {labels:?}"
    );
    assert_eq!(
        labels.last().map(String::as_str),
        Some(RECENT_LABEL),
        "Recent follows every shell choice: {labels:?}"
    );
    labels
}

fn click_menu_index(visual: &mut VisualTestContext, index: usize) {
    visual.update(|window, cx| window.within("popup-menu").click(index, cx));
    visual.update(|window, cx| window.render_frame(cx));
}

fn open_recent_submenu(visual: &mut VisualTestContext) {
    let labels = assert_recent_is_last(visual);
    click_menu_index(visual, labels.len() - 1);
}

fn open_launcher_search(visual: &mut VisualTestContext) {
    click(visual, "new-shell-menu");
    let labels = menu_labels(visual);
    let index = labels
        .iter()
        .position(|label| label == "Search by name, host, username, or group")
        .unwrap();
    click_menu_index(visual, index);
    visual.run_until_parked();
}

fn launcher_labels(root: &Entity<Prototype>, visual: &mut VisualTestContext) -> Vec<String> {
    visual.update(|_, cx| {
        let picker = root.read(cx).picker.as_ref();
        let Some(crate::app::window::tabs::picker::TabPicker::Launcher(panel)) = picker else {
            panic!("the launcher search is not open");
        };
        panel.read(cx).test_labels(cx)
    })
}

#[gpui_kit::test]
fn launcher_search_edits_filters_and_confirms_only_a_matching_id(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let visual = harness.visual;
    install_recent(
        visual,
        vec![ssh_summary("web", "Web"), ssh_summary("db", "Database")],
    );
    open_launcher_search(visual);
    visual.simulate_input("Datax");
    assert!(
        !launcher_labels(&harness.root, visual)
            .iter()
            .any(|row| row.starts_with("Database ·"))
    );
    press(visual, "backspace");
    click(visual, "launcher-row-0");
    wait_for_confirmed(visual, "db");
    install_recent(
        visual,
        vec![ssh_summary("web", "Web"), ssh_summary("db", "Database")],
    );
    open_launcher_search(visual);
    visual.simulate_input("Database");
    press(visual, &format!("{}-a backspace", modifier()));
    assert!(
        launcher_labels(&harness.root, visual)
            .iter()
            .any(|row| row.starts_with("Web ·"))
    );
    press(visual, "escape");
    assert_eq!(confirmed_recent(visual), None);
    open_launcher_search(visual);
    visual.simulate_input("Data");
    press(visual, "enter");
    wait_for_confirmed(visual, "db");
    install_recent(visual, vec![ssh_summary("one", "One")]);
    open_launcher_search(visual);
    visual.simulate_input("deploy");
    press(visual, "escape");
    assert_eq!(confirmed_recent(visual), None);
    visual.update(|window, cx| {
        let workspace = harness.root.read(cx);
        assert!(workspace.picker.is_none());
        assert!(
            workspace
                .tabs
                .active()
                .view
                .read(cx)
                .focus_handle()
                .is_focused(window)
        );
        window.remove_window();
    });
}

#[gpui_kit::test]
fn launcher_search_starts_with_shells_new_connection_and_recent_profiles(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    let visual = harness.visual;
    visual.update(|_, cx| {
        Fixture::install_with_recents(
            cx,
            vec![ssh_summary("web", "Web")],
            vec![RecentProfile {
                profile_id: "web".into(),
                last_used_at: 1,
            }],
        );
    });
    open_launcher_search(visual);
    let labels = launcher_labels(&root, visual);
    assert!(
        labels.iter().any(|label| label.contains("New connection")),
        "the launcher offers a new connection: {labels:?}"
    );
    assert_eq!(
        labels.last().map(String::as_str),
        Some("Web · deploy@10.0.0.5:2222"),
        "the recently used saved connection comes after the default actions: {labels:?}"
    );
    press(visual, "escape");
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn launcher_search_arrows_confirm_one_of_two_same_named_profiles(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let visual = harness.visual;
    install_recent(
        visual,
        vec![ssh_summary("first", "Twin"), ssh_summary("second", "Twin")],
    );
    open_launcher_search(visual);
    visual.simulate_input("Twin");
    press(visual, "down up down enter");
    wait_for_confirmed(visual, "second");
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn launcher_add_user_caret_and_enter_open_one_unsaved_ssh_tab(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let visual = harness.visual;
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    open_launcher_search(visual);
    visual.simulate_input("tester@127.0.0.1:65536");
    assert!(
        !launcher_labels(&harness.root, visual)
            .iter()
            .any(|row| row.starts_with("Connect to"))
    );
    press(visual, &format!("{}-a backspace", modifier()));
    let endpoint = format!("127.0.0.1:{port}");
    visual.simulate_input(&endpoint);
    press(visual, "enter");
    visual.simulate_input("tester");
    assert!(launcher_labels(&harness.root, visual)[0].contains(&format!("tester@{endpoint}")));
    press(visual, "enter");
    visual.update(|window, cx| {
        let workspace = harness.root.read(cx);
        assert!(workspace.picker.is_none());
        assert_eq!(workspace.tabs.len(), 3);
        let tab = workspace.tabs.active().saved();
        assert_eq!(tab.quick_connect, Some(true));
        let connection = tab.connection.as_ref().unwrap();
        assert_eq!(connection.host.as_deref(), Some("127.0.0.1"));
        assert_eq!(connection.port, Some(u32::from(port)));
        assert_eq!(connection.username.as_deref(), Some("tester"));
        assert!(connection.profile_id.is_none() && connection.password.is_none());
        window.remove_window();
    });
}

#[gpui_kit::test]
fn launcher_search_filters_local_shells_by_their_label(cx: &mut TestAppContext) {
    let harness = harness(
        cx,
        AppConfig {
            local_shells: vec![LocalShell {
                id: "picked".into(),
                name: "Picked shell".into(),
                path: "/bin/sh".into(),
                args: String::new(),
            }],
            ..Default::default()
        },
    );
    let root = harness.root.clone();
    let visual = harness.visual;
    open_launcher_search(visual);
    visual.simulate_input("Picked");
    let labels = launcher_labels(&root, visual);
    assert!(
        labels
            .iter()
            .any(|label| label.starts_with("Picked shell ·")),
        "the typed label keeps its local shell: {labels:?}"
    );
    press(visual, "escape");
    visual.update(|window, _| window.remove_window());
}

fn submenu_choice(visual: &mut VisualTestContext, index: usize) -> Option<String> {
    visual.update(|window, _| {
        window.try_find("submenu")?;
        window
            .within("submenu")
            .try_find(index)
            .and_then(|item| item.label().map(str::to_string))
    })
}

fn wait_for_first_recent(visual: &mut VisualTestContext, expected: &str) {
    let deadline = Instant::now() + RECENT_WAIT;
    loop {
        visual.run_until_parked();
        if submenu_choice(visual, 0).as_deref() == Some(expected) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "Recent never listed {expected:?}; it lists {:?}",
            submenu_choice(visual, 0)
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn install_recent(visual: &mut VisualTestContext, profiles: Vec<SavedProfileSummary>) {
    visual.update(|_, cx| Fixture::install(cx, profiles));
}

fn install_recent_history(
    visual: &mut VisualTestContext,
    profiles: Vec<SavedProfileSummary>,
    recents: Vec<RecentProfile>,
    quick: Vec<RecentQuickConnectTarget>,
) {
    visual.update(|_, cx| Fixture::install_with_quick(cx, profiles, recents, quick));
}

fn submenu_labels(visual: &mut VisualTestContext) -> Vec<String> {
    let mut labels = Vec::new();
    for index in 0..64 {
        let Some(label) = submenu_choice(visual, index) else {
            break;
        };
        labels.push(label);
    }
    labels
}

fn wait_for_recent_labels(visual: &mut VisualTestContext, expected: &[&str]) {
    let deadline = Instant::now() + RECENT_WAIT;
    loop {
        visual.run_until_parked();
        let labels = submenu_labels(visual);
        if labels
            .iter()
            .map(String::as_str)
            .eq(expected.iter().copied())
        {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "Recent lists {labels:?}, expected {expected:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn confirmed_recent(visual: &mut VisualTestContext) -> Option<String> {
    visual.update(|_, cx| Fixture::confirmed(cx))
}

fn wait_for_confirmed(visual: &mut VisualTestContext, expected: &str) {
    let deadline = Instant::now() + RECENT_WAIT;
    loop {
        visual.run_until_parked();
        if confirmed_recent(visual).as_deref() == Some(expected) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "Recent confirmed {:?} instead of {expected:?}",
            confirmed_recent(visual)
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn ssh_summary(id: &str, name: &str) -> SavedProfileSummary {
    SavedProfileSummary::from(SavedSshProfileSummary {
        id: id.to_string(),
        name: name.to_string(),
        username: Some("deploy".to_string()),
        host: Some("10.0.0.5".to_string()),
        port: Some(2222),
        group_path: Some("Production".to_string()),
        auth_method: None,
        use_jump_host: None,
        jump_hosts: Vec::new(),
    })
}

fn recent_item_label(profile: &SavedProfileSummary) -> String {
    format!("{} · {}", profile.name, profile.endpoint())
}

fn click_submenu_index(visual: &mut VisualTestContext, index: usize) {
    visual.update(|window, cx| window.within("submenu").click(index, cx));
    visual.update(|window, cx| window.render_frame(cx));
}

fn close_open_menus(visual: &mut VisualTestContext) {
    for _ in 0..3 {
        let open = visual.update(|window, _| {
            !window.find_all("popup-menu").is_empty() || window.try_find("submenu").is_some()
        });
        if !open {
            return;
        }
        press(visual, "escape");
    }
    panic!("the launcher did not close after Escape");
}

#[gpui_kit::test]
fn local_shell_menu_cancels_then_launches_the_saved_program(cx: &mut TestAppContext) {
    #[cfg(unix)]
    let (path, args) = ("/bin/sh", "-c \"echo PICKED_PROGRAM; read answer\"");
    #[cfg(windows)]
    let (path, args) = ("cmd.exe", "/d /q /k echo PICKED_PROGRAM");
    let harness = harness(
        cx,
        AppConfig {
            local_shells: vec![LocalShell {
                id: "picked".into(),
                name: "Picked".into(),
                path: path.into(),
                args: args.into(),
            }],
            ..Default::default()
        },
    );
    let root = harness.root.clone();
    click(harness.visual, "new-shell-menu");
    press(harness.visual, "escape");
    harness.visual.update(|window, cx| {
        assert_eq!(root.read(cx).tabs.len(), 2);
        assert_eq!(root.read(cx).tabs.active_id(), 1);
        assert!(
            root.read(cx)
                .tabs
                .active()
                .view
                .read(cx)
                .focus_handle()
                .is_focused(window)
        );
    });
    click(harness.visual, "new-shell-menu");
    press(harness.visual, "down down enter");
    let model = harness.visual.update(|_, cx| {
        let workspace = root.read(cx);
        assert_eq!(workspace.tabs.len(), 3);
        assert!(Rc::ptr_eq(&harness.first, &tab_binding(workspace, 1)));
        let binding = tab_binding(workspace, workspace.tabs.active_id());
        binding.session().expect("selected local PTY").model()
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while !output(&model).contains("PICKED_PROGRAM") {
        assert!(
            Instant::now() < deadline,
            "selected program output: {}",
            output(&model)
        );
        harness.visual.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn menu_lists_synthetic_detected_shells_and_uses_the_selected_choice(cx: &mut TestAppContext) {
    #[cfg(unix)]
    let detected = "/bin/sh";
    #[cfg(windows)]
    let detected = "cmd.exe";
    let harness = harness(cx, AppConfig::default());
    harness.visual.update(|_, app| {
        harness.config.update(app, |state, _| {
            state.set_detected_shells_for_test(vec![TerminalShellProfile {
                shell: "custom".into(),
                label: "Detected shell".into(),
                source: detected.into(),
                ..Default::default()
            }]);
        });
    });
    let root = harness.root.clone();
    click(harness.visual, "new-shell-menu");
    press(harness.visual, "down down enter");
    harness.visual.update(|_, cx| {
        let workspace = root.read(cx);
        assert_eq!(workspace.tabs.len(), 3);
        assert!(Rc::ptr_eq(&harness.first, &tab_binding(workspace, 1)));
        let connection = workspace
            .tabs
            .active()
            .saved()
            .connection
            .as_ref()
            .expect("selected local shell connection");
        assert_eq!(
            connection.saved_field("terminalShell"),
            Some(&serde_json::json!("custom"))
        );
        assert_eq!(
            connection.saved_field("terminalShellCustomPath"),
            Some(&serde_json::json!(detected))
        );
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn configured_wsl_distro_is_listed_first_checked_and_keeps_hidden_entries_out(
    cx: &mut TestAppContext,
) {
    let harness = harness(
        cx,
        AppConfig {
            terminal_shell: "wsl".into(),
            terminal_shell_wsl_distro: "Ubuntu".into(),
            hidden_shells: vec!["wsl:Ubuntu".into(), "wsl:Debian".into()],
            ..Default::default()
        },
    );
    harness.visual.update(|_, app| {
        harness.config.update(app, |state, _| {
            state.set_detected_shells_for_test(vec![
                TerminalShellProfile {
                    shell: "wsl".into(),
                    label: "Ubuntu".into(),
                    source: "wsl.exe".into(),
                    wsl_distro: Some("Ubuntu".into()),
                    default_wsl_distro: true,
                },
                TerminalShellProfile {
                    shell: "wsl".into(),
                    label: "Debian".into(),
                    source: "wsl.exe".into(),
                    wsl_distro: Some("Debian".into()),
                    ..Default::default()
                },
            ]);
        });
    });
    let root = harness.root.clone();

    click(harness.visual, "new-shell-menu");
    assert_eq!(menu_choice(harness.visual, 0).as_deref(), Some("Ubuntu"));
    assert_eq!(menu_checked(harness.visual, 0), Some(true));
    let labels = assert_recent_is_last(harness.visual);
    assert!(
        !labels.iter().any(|label| label == "Debian"),
        "a hidden non-default distribution is not listed: {labels:?}"
    );

    press(harness.visual, "escape");
    harness.visual.update(|_, cx| {
        let workspace = root.read(cx);
        assert_eq!(workspace.tabs.len(), 2);
        assert_eq!(workspace.tabs.active_id(), 1);
        assert!(Rc::ptr_eq(&harness.first, &tab_binding(workspace, 1)));
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn configured_default_without_an_entry_keeps_its_action(cx: &mut TestAppContext) {
    let path = if cfg!(windows) {
        r"C:\missing\shell.exe"
    } else {
        "/missing/shell"
    };
    let harness = harness(
        cx,
        AppConfig {
            terminal_shell: "custom".into(),
            terminal_shell_custom_path: path.into(),
            terminal_shell_custom_args: "-l".into(),
            ..Default::default()
        },
    );
    let root = harness.root.clone();

    click(harness.visual, "new-shell-menu");
    assert_eq!(
        menu_choice(harness.visual, 0).as_deref(),
        Some(path),
        "the saved path names the default even without a list entry"
    );
    assert_eq!(menu_checked(harness.visual, 0), Some(true));
    assert_eq!(
        menu_checked(harness.visual, 1),
        None,
        "Auto is not marked as the default"
    );

    press(harness.visual, "escape");
    harness.visual.update(|_, cx| {
        let workspace = root.read(cx);
        assert_eq!(workspace.tabs.len(), 2);
        assert_eq!(workspace.tabs.active_id(), 1);
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn explicit_auto_starts_auto_instead_of_the_configured_default(cx: &mut TestAppContext) {
    #[cfg(unix)]
    let (path, args) = ("/bin/sh", "-c \"echo DEFAULT_SHELL; read answer\"");
    #[cfg(windows)]
    let (path, args) = ("cmd.exe", "/d /q /k echo DEFAULT_SHELL");
    let harness = harness(
        cx,
        AppConfig {
            terminal_shell: "custom".into(),
            terminal_shell_custom_path: path.into(),
            terminal_shell_custom_args: args.into(),
            ..Default::default()
        },
    );
    let root = harness.root.clone();
    click(harness.visual, "new-shell-menu");
    press(harness.visual, "down down enter");
    harness.visual.update(|_, cx| {
        let workspace = root.read(cx);
        assert_eq!(workspace.tabs.len(), 3);
        assert!(Rc::ptr_eq(&harness.first, &tab_binding(workspace, 1)));
        let connection = workspace
            .tabs
            .active()
            .saved()
            .connection
            .as_ref()
            .expect("selected local shell connection");
        assert_eq!(
            connection.saved_field("terminalShell"),
            Some(&serde_json::json!("auto"))
        );
        assert_eq!(connection.saved_field("terminalShellCustomPath"), None);
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn ordinary_new_tab_starts_the_configured_custom_default(cx: &mut TestAppContext) {
    #[cfg(unix)]
    let (path, args, marker) = (
        "/bin/sh",
        "-c \"echo DEFAULT_CUSTOM_MARKER; read answer\"",
        "DEFAULT_CUSTOM_MARKER",
    );
    #[cfg(windows)]
    let (path, args, marker) = (
        "cmd.exe",
        "/d /q /k echo DEFAULT_CUSTOM_MARKER",
        "DEFAULT_CUSTOM_MARKER",
    );
    let shell = LocalShell {
        id: "default-custom".into(),
        name: "Default custom".into(),
        path: path.into(),
        args: args.into(),
    };
    let harness = harness(
        cx,
        AppConfig {
            terminal_shell: "custom".into(),
            terminal_shell_id: shell.id.clone(),
            terminal_shell_custom_path: "/stale/path".into(),
            terminal_shell_custom_args: "--stale".into(),
            local_shells: vec![shell],
            ..Default::default()
        },
    );
    let root = harness.root.clone();
    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| workspace.new_tab(window, cx));
    });
    let model = harness.visual.update(|_, cx| {
        let workspace = root.read(cx);
        assert_eq!(workspace.tabs.len(), 3);
        assert!(Rc::ptr_eq(&harness.first, &tab_binding(workspace, 1)));
        tab_binding(workspace, workspace.tabs.active_id())
            .session()
            .expect("selected local PTY")
            .model()
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while !output(&model).contains(marker) {
        assert!(
            Instant::now() < deadline,
            "default custom shell output: {}",
            output(&model)
        );
        harness.visual.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn menu_starts_the_selected_custom_shell_rather_than_the_default(cx: &mut TestAppContext) {
    #[cfg(unix)]
    let (path, args) = ("/bin/sh", "-c \"echo SELECTED_SHELL; read answer\"");
    #[cfg(windows)]
    let (path, args) = ("cmd.exe", "/d /q /k echo SELECTED_SHELL");
    let default = LocalShell {
        id: "default".into(),
        name: "Default".into(),
        path: path.into(),
        args: args.into(),
    };
    let selected = LocalShell {
        id: "selected".into(),
        name: "Selected".into(),
        path: path.into(),
        args: args.into(),
    };
    let harness = harness(
        cx,
        AppConfig {
            terminal_shell: "custom".into(),
            terminal_shell_id: default.id.clone(),
            terminal_shell_custom_path: default.path.clone(),
            terminal_shell_custom_args: default.args.clone(),
            local_shells: vec![default, selected.clone()],
            ..Default::default()
        },
    );
    let root = harness.root.clone();
    click(harness.visual, "new-shell-menu");
    press(harness.visual, "down down down enter");
    harness.visual.update(|_, cx| {
        let workspace = root.read(cx);
        assert_eq!(workspace.tabs.len(), 3);
        assert!(Rc::ptr_eq(&harness.first, &tab_binding(workspace, 1)));
        let connection = workspace
            .tabs
            .active()
            .saved()
            .connection
            .as_ref()
            .expect("selected local shell connection");
        assert_eq!(
            connection.saved_field("terminalShellId"),
            Some(&serde_json::json!(selected.id))
        );
        assert_eq!(
            connection.saved_field("terminalShellCustomArgs"),
            Some(&serde_json::json!(selected.args))
        );
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
async fn hiding_and_showing_a_detected_shell_follows_the_launcher(cx: &mut TestAppContext) {
    #[cfg(unix)]
    let detected = "/bin/sh";
    #[cfg(windows)]
    let detected = "cmd.exe";
    let mut harness = harness(cx, AppConfig::default());
    let profile = TerminalShellProfile {
        shell: "custom".into(),
        label: "Detected shell".into(),
        source: detected.into(),
        ..Default::default()
    };
    harness.visual.update(|_, app| {
        harness.config.update(app, |state, _| {
            state.set_detected_shells_for_test(vec![profile])
        });
    });
    let key = detected_shell_key(&TerminalShellProfile {
        shell: "custom".into(),
        source: detected.into(),
        ..Default::default()
    });
    let root = harness.root.clone();

    edit_shell_list(
        &mut harness,
        ShellListEdit::Visibility {
            key: key.clone(),
            hidden: true,
        },
    )
    .await;
    click(harness.visual, "new-shell-menu");
    assert!(
        menu_choice(harness.visual, 0).is_some(),
        "Auto is always listed"
    );
    let labels = assert_recent_is_last(harness.visual);
    assert!(
        !labels.iter().any(|label| label == "Detected shell"),
        "a hidden detected shell is not listed: {labels:?}"
    );
    press(harness.visual, "down enter");
    harness.visual.update(|_, cx| {
        let connection = root
            .read(cx)
            .tabs
            .active()
            .saved()
            .connection
            .as_ref()
            .expect("the new tab connection");
        assert_eq!(
            connection.saved_field("terminalShell"),
            Some(&serde_json::json!("auto")),
            "the only listed choice is Auto"
        );
    });

    edit_shell_list(
        &mut harness,
        ShellListEdit::Visibility { key, hidden: false },
    )
    .await;
    click(harness.visual, "new-shell-menu");
    assert_eq!(
        menu_choice(harness.visual, 1).as_deref(),
        Some("Detected shell"),
        "showing the shell lists it again"
    );
    assert_recent_is_last(harness.visual);
    press(harness.visual, "down down enter");
    harness.visual.update(|_, cx| {
        let connection = root
            .read(cx)
            .tabs
            .active()
            .saved()
            .connection
            .as_ref()
            .expect("the new tab connection");
        assert_eq!(
            connection.saved_field("terminalShell"),
            Some(&serde_json::json!("custom"))
        );
        assert_eq!(
            connection.saved_field("terminalShellCustomPath"),
            Some(&serde_json::json!(detected))
        );
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
async fn moving_a_custom_shell_changes_which_menu_choice_opens(cx: &mut TestAppContext) {
    #[cfg(unix)]
    let (path, args) = ("/bin/sh", "-c \"echo MOVED_SHELL; read answer\"");
    #[cfg(windows)]
    let (path, args) = ("cmd.exe", "/d /q /k echo MOVED_SHELL");
    let first = LocalShell {
        id: "first".into(),
        name: "First".into(),
        path: path.into(),
        args: args.into(),
    };
    let second = LocalShell {
        id: "second".into(),
        name: "Second".into(),
        path: path.into(),
        args: args.into(),
    };
    let mut harness = harness(
        cx,
        AppConfig {
            local_shells: vec![first, second.clone()],
            ..Default::default()
        },
    );
    let root = harness.root.clone();

    edit_shell_list(
        &mut harness,
        ShellListEdit::Move {
            id: second.id.clone(),
            offset: -1,
        },
    )
    .await;
    click(harness.visual, "new-shell-menu");
    assert_eq!(
        menu_choice(harness.visual, 1).as_deref(),
        Some("Second"),
        "the moved shell is listed first among the user's shells"
    );
    assert_eq!(menu_choice(harness.visual, 2).as_deref(), Some("First"));
    assert_recent_is_last(harness.visual);
    press(harness.visual, "down down enter");
    harness.visual.update(|_, cx| {
        let connection = root
            .read(cx)
            .tabs
            .active()
            .saved()
            .connection
            .as_ref()
            .expect("the new tab connection");
        assert_eq!(
            connection.saved_field("terminalShellId"),
            Some(&serde_json::json!(second.id)),
            "the same keystrokes start the shell the menu now lists there"
        );
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
async fn removing_the_active_custom_default_starts_auto_and_keeps_the_open_session(
    cx: &mut TestAppContext,
) {
    #[cfg(unix)]
    let (path, args, marker) = (
        "/bin/sh",
        "-c \"echo REMOVED_DEFAULT; read answer\"",
        "REMOVED_DEFAULT",
    );
    #[cfg(windows)]
    let (path, args, marker) = (
        "cmd.exe",
        "/d /q /k echo REMOVED_DEFAULT",
        "REMOVED_DEFAULT",
    );
    let shell = LocalShell {
        id: "default-custom".into(),
        name: "Default custom".into(),
        path: path.into(),
        args: args.into(),
    };
    let mut harness = harness(
        cx,
        AppConfig {
            terminal_shell: "custom".into(),
            terminal_shell_id: shell.id.clone(),
            terminal_shell_custom_path: path.into(),
            terminal_shell_custom_args: args.into(),
            local_shells: vec![shell.clone()],
            ..Default::default()
        },
    );
    let root = harness.root.clone();
    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| workspace.new_tab(window, cx));
    });
    let (opened, binding, model) = harness.visual.update(|_, cx| {
        let workspace = root.read(cx);
        let opened = workspace.tabs.active_id();
        let binding = tab_binding(workspace, opened);
        let model = binding.session().expect("the custom default PTY").model();
        (opened, binding, model)
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while !output(&model).contains(marker) {
        assert!(
            Instant::now() < deadline,
            "default custom shell output: {}",
            output(&model)
        );
        harness.visual.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }

    edit_shell_list(
        &mut harness,
        ShellListEdit::Remove {
            id: shell.id.clone(),
        },
    )
    .await;

    let still_open = harness.visual.update(|_, cx| {
        let workspace = root.read(cx);
        let binding_now = tab_binding(workspace, opened);
        assert!(
            Rc::ptr_eq(&binding, &binding_now),
            "the open tab keeps its binding"
        );
        binding_now.session().expect("the open PTY").model()
    });
    assert!(
        Arc::ptr_eq(&model, &still_open),
        "removing the default shell does not restart the open tab"
    );
    assert!(output(&still_open).contains(marker));
    click(harness.visual, "new-shell-menu");
    let labels = assert_recent_is_last(harness.visual);
    assert!(
        !labels.iter().any(|label| label == "Default custom"),
        "the removed shell is not listed: {labels:?}"
    );
    press(harness.visual, "escape");

    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| workspace.new_tab(window, cx));
    });
    harness.visual.update(|_, cx| {
        let workspace = root.read(cx);
        assert_eq!(workspace.tabs.len(), 4);
        let connection = workspace
            .tabs
            .active()
            .saved()
            .connection
            .as_ref()
            .expect("the new tab connection");
        assert_eq!(
            connection.saved_field("terminalShell"),
            Some(&serde_json::json!("auto")),
            "a removed default falls back to Auto"
        );
        assert_eq!(connection.saved_field("terminalShellCustomPath"), None);
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn recent_submenu_is_last_and_shows_its_empty_message(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    let first = Rc::clone(&harness.first);
    install_recent(harness.visual, Vec::new());
    assert_eq!(
        confirmed_recent(harness.visual),
        None,
        "a new fixture starts without a confirmed recent"
    );

    click(harness.visual, "new-shell-menu");
    let labels = assert_recent_is_last(harness.visual);
    assert!(
        labels.len() > 1,
        "the shells stay listed ahead of Recent: {labels:?}"
    );
    open_recent_submenu(harness.visual);
    wait_for_first_recent(harness.visual, EMPTY_RECENT_LABEL);
    assert_eq!(
        submenu_choice(harness.visual, 1),
        None,
        "an empty fixture lists only the not-found message"
    );
    assert_eq!(confirmed_recent(harness.visual), None);

    close_open_menus(harness.visual);
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert_eq!(workspace.tabs.len(), 2);
        assert_eq!(workspace.tabs.active_id(), 1);
        assert!(Rc::ptr_eq(&first, &tab_binding(workspace, 1)));
        assert!(
            workspace
                .tabs
                .active()
                .view
                .read(cx)
                .focus_handle()
                .is_focused(window),
            "closing the empty Recent submenu returns focus to the open tab"
        );
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn clicking_a_recent_ssh_profile_confirms_its_id_without_opening_a_tab(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    let first = Rc::clone(&harness.first);
    let profile = ssh_summary("prod-web", "Production web");
    install_recent(harness.visual, vec![profile.clone()]);

    click(harness.visual, "new-shell-menu");
    open_recent_submenu(harness.visual);
    let label = recent_item_label(&profile);
    wait_for_first_recent(harness.visual, &label);
    click_submenu_index(harness.visual, 0);
    wait_for_confirmed(harness.visual, &profile.id);

    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert_eq!(workspace.tabs.len(), 2, "the test double does not dial");
        assert_eq!(workspace.tabs.active_id(), 1);
        assert!(Rc::ptr_eq(&first, &tab_binding(workspace, 1)));
        assert!(window.try_find("popup-menu").is_none());
        assert!(window.try_find("submenu").is_none());
    });

    click(harness.visual, "new-shell-menu");
    close_open_menus(harness.visual);
    harness.visual.update(|_, cx| {
        let workspace = root.read(cx);
        assert_eq!(workspace.tabs.len(), 2);
        assert_eq!(workspace.tabs.active_id(), 1);
        assert!(Rc::ptr_eq(&first, &tab_binding(workspace, 1)));
    });
    assert_eq!(
        confirmed_recent(harness.visual).as_deref(),
        Some("prod-web"),
        "Esc does not replace the stable id already confirmed"
    );
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn keyboard_selection_of_a_recent_ssh_profile_confirms_it(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    let first = Rc::clone(&harness.first);
    let profile = ssh_summary("prod-db", "Production db");
    install_recent(harness.visual, vec![profile.clone()]);

    click(harness.visual, "new-shell-menu");
    assert_recent_is_last(harness.visual);
    for _ in 0..64 {
        if harness
            .visual
            .update(|window, _| window.try_find("submenu").is_some())
        {
            break;
        }
        press(harness.visual, "down");
    }
    assert!(
        harness
            .visual
            .update(|window, _| window.try_find("submenu").is_some()),
        "the keyboard never opened the Recent submenu"
    );
    wait_for_first_recent(harness.visual, &recent_item_label(&profile));
    // Opening the submenu leaves focus in the parent popup, so the first Enter
    // enters the submenu and highlights its first item; the second activates it.
    press(harness.visual, "enter enter");
    wait_for_confirmed(harness.visual, &profile.id);

    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert_eq!(workspace.tabs.len(), 2);
        assert_eq!(workspace.tabs.active_id(), 1);
        assert!(Rc::ptr_eq(&first, &tab_binding(workspace, 1)));
        assert!(window.try_find("popup-menu").is_none());
        assert!(window.try_find("submenu").is_none());
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn opening_recent_again_loads_the_current_fixture(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let first = ssh_summary("old-web", "Old web");
    let second = ssh_summary("new-db", "New db");
    install_recent(harness.visual, vec![first.clone()]);

    click(harness.visual, "new-shell-menu");
    open_recent_submenu(harness.visual);
    wait_for_first_recent(harness.visual, &recent_item_label(&first));
    close_open_menus(harness.visual);

    install_recent(harness.visual, vec![second.clone()]);
    click(harness.visual, "new-shell-menu");
    open_recent_submenu(harness.visual);
    wait_for_first_recent(harness.visual, &recent_item_label(&second));
    assert_eq!(
        submenu_choice(harness.visual, 1),
        None,
        "the refreshed fixture replaces the first list"
    );
    assert_eq!(
        confirmed_recent(harness.visual),
        None,
        "refreshing the list does not confirm a connection"
    );
    close_open_menus(harness.visual);
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn recent_submenu_lists_a_quick_connection_with_its_kind(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let visual = harness.visual;
    install_recent_history(
        visual,
        Vec::new(),
        Vec::new(),
        vec![RecentQuickConnectTarget::new(
            "deploy",
            "quick.example",
            2222,
            5,
        )],
    );

    click(visual, "new-shell-menu");
    open_recent_submenu(visual);
    wait_for_recent_labels(visual, &["deploy@quick.example:2222 · Quick connection"]);
    assert_eq!(confirmed_recent(visual), None);
    close_open_menus(visual);
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn an_empty_quick_history_keeps_the_saved_recents(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let visual = harness.visual;
    let profile = ssh_summary("prod-web", "Production web");
    install_recent_history(
        visual,
        vec![profile.clone()],
        vec![RecentProfile {
            profile_id: profile.id.clone(),
            last_used_at: 5,
        }],
        Vec::new(),
    );

    click(visual, "new-shell-menu");
    open_recent_submenu(visual);
    let label = recent_item_label(&profile);
    wait_for_recent_labels(visual, &[&label]);
    assert!(
        !submenu_labels(visual)
            .iter()
            .any(|row| row == EMPTY_RECENT_LABEL),
        "a saved recent rules out the empty message"
    );
    close_open_menus(visual);
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn recent_submenu_orders_quick_and_saved_rows_by_last_use(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let visual = harness.visual;
    let newer = ssh_summary("newer", "Newer");
    let older = ssh_summary("older", "Older");
    install_recent_history(
        visual,
        vec![newer.clone(), older.clone()],
        vec![
            RecentProfile {
                profile_id: newer.id.clone(),
                last_used_at: 10,
            },
            RecentProfile {
                profile_id: older.id.clone(),
                last_used_at: 5,
            },
        ],
        vec![
            RecentQuickConnectTarget::new("deploy", "tied.example", 22, 10),
            RecentQuickConnectTarget::new("deploy", "middle.example", 22, 7),
        ],
    );

    click(visual, "new-shell-menu");
    open_recent_submenu(visual);
    let newer_label = recent_item_label(&newer);
    let older_label = recent_item_label(&older);
    wait_for_recent_labels(
        visual,
        &[
            "deploy@tied.example · Quick connection",
            &newer_label,
            "deploy@middle.example · Quick connection",
            &older_label,
        ],
    );
    close_open_menus(visual);
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn recent_submenu_lists_at_most_eight_merged_rows(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let visual = harness.visual;
    let profiles: Vec<_> = (0..6)
        .map(|n| ssh_summary(&format!("s{n}"), &format!("Saved {n}")))
        .collect();
    let recents: Vec<_> = (0..6)
        .map(|n| RecentProfile {
            profile_id: format!("s{n}"),
            last_used_at: 50 - n,
        })
        .collect();
    let quick: Vec<_> = (0..6)
        .map(|n| RecentQuickConnectTarget::new("deploy", format!("q{n}.example"), 22, 100 - n))
        .collect();
    install_recent_history(visual, profiles.clone(), recents, quick);

    click(visual, "new-shell-menu");
    open_recent_submenu(visual);
    let mut expected: Vec<String> = (0..6)
        .map(|n| format!("deploy@q{n}.example · Quick connection"))
        .collect();
    expected.push(recent_item_label(&profiles[0]));
    expected.push(recent_item_label(&profiles[1]));
    let expected: Vec<&str> = expected.iter().map(String::as_str).collect();
    wait_for_recent_labels(visual, &expected);
    assert_eq!(submenu_labels(visual).len(), 8);
    close_open_menus(visual);
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn only_the_first_eight_quick_connections_are_listed(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let visual = harness.visual;
    let quick: Vec<_> = (0..12)
        .map(|n| RecentQuickConnectTarget::new("deploy", format!("q{n}.example"), 22, 100 - n))
        .collect();
    install_recent_history(visual, Vec::new(), Vec::new(), quick);

    click(visual, "new-shell-menu");
    open_recent_submenu(visual);
    let expected: Vec<String> = (0..8)
        .map(|n| format!("deploy@q{n}.example · Quick connection"))
        .collect();
    let expected: Vec<&str> = expected.iter().map(String::as_str).collect();
    wait_for_recent_labels(visual, &expected);
    assert_eq!(submenu_labels(visual).len(), 8);
    close_open_menus(visual);
    visual.update(|window, _| window.remove_window());
}

/// A bound but never accepted local port: the tab opens while the handshake
/// stays off the network, so no remote host is contacted.
fn local_endpoint() -> (std::net::TcpListener, u16) {
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .expect("bind a local test endpoint");
    let port = listener
        .local_addr()
        .expect("read the bound local endpoint")
        .port();
    (listener, port)
}

/// A saved profile and a quick target naming the same user, host and port, with
/// the saved profile named after the endpoint. Only the kind in the quick label
/// keeps the two rows apart.
struct SameEndpoint {
    saved: SavedProfileSummary,
    quick: RecentQuickConnectTarget,
    quick_label: String,
}

fn same_endpoint_fixture(visual: &mut VisualTestContext, port: u16) -> SameEndpoint {
    let endpoint = format!("deploy@127.0.0.1:{port}");
    let saved = SavedProfileSummary::from(SavedSshProfileSummary {
        id: "shared".into(),
        name: endpoint.clone(),
        username: Some("deploy".into()),
        host: Some("127.0.0.1".into()),
        port: Some(port),
        group_path: None,
        auth_method: None,
        use_jump_host: None,
        jump_hosts: Vec::new(),
    });
    let quick = RecentQuickConnectTarget::new("deploy", "127.0.0.1", port, 9);
    install_recent_history(
        visual,
        vec![saved.clone()],
        vec![RecentProfile {
            profile_id: saved.id.clone(),
            last_used_at: 5,
        }],
        vec![quick.clone()],
    );
    SameEndpoint {
        saved,
        quick,
        // An ephemeral port is never the SSH default, so it is printed.
        quick_label: format!("{endpoint} · Quick connection"),
    }
}

/// Asserts the launcher opened exactly one new unsaved SSH tab for `target`.
fn assert_one_quick_tab(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    target: &RecentQuickConnectTarget,
) {
    visual.update(|_, cx| {
        let workspace = root.read(cx);
        assert_eq!(
            workspace.tabs.len(),
            3,
            "one temporary tab appears beside the two panes"
        );
        let tab = workspace.tabs.active().saved();
        assert_eq!(tab.quick_connect, Some(true), "the new tab is unsaved");
        assert_eq!(
            tab.title,
            format_endpoint(&QuickConnectEndpoint {
                username: Some(target.username.clone()),
                host: target.host.clone(),
                port: Some(target.port),
            })
        );
        let connection = tab
            .connection
            .as_ref()
            .expect("the tab carries its connection");
        assert_eq!(connection.connection_type, Some(ConnectionType::Ssh));
        assert_eq!(
            connection.username.as_deref(),
            Some(target.username.as_str())
        );
        assert_eq!(connection.host.as_deref(), Some(target.host.as_str()));
        assert_eq!(connection.port, Some(u32::from(target.port)));
        assert!(
            connection.profile_id.is_none(),
            "the tab credits no saved profile"
        );
        match (&connection.jump_hosts, target.jump_hosts.is_empty()) {
            (None, true) => {}
            (Some(value), false) => {
                let jump_hosts: Vec<JumpHostConnection> =
                    serde_json::from_value(value.clone()).expect("the tab stores jump hosts");
                assert_eq!(jump_hosts.len(), target.jump_hosts.len());
                for (jump, stored) in jump_hosts.iter().zip(&target.jump_hosts) {
                    assert_eq!(jump.username, stored.username);
                    assert_eq!(jump.host, stored.host);
                    assert_eq!(jump.port, stored.port);
                    assert_eq!(jump.auth_method, "auto");
                    assert!(jump.private_key_path.is_none());
                }
            }
            (jumps, empty) => panic!(
                "the quick tab's jump hosts {jumps:?} do not match an empty-target={empty} history"
            ),
        }
    });
}

/// Opens the launcher and moves the keyboard down to the Recent submenu, which
/// renders as soon as the selection reaches it.
fn open_recent_with_keyboard(visual: &mut VisualTestContext) {
    click(visual, "new-shell-menu");
    assert_recent_is_last(visual);
    for _ in 0..64 {
        if visual.update(|window, _| window.try_find("submenu").is_some()) {
            break;
        }
        press(visual, "down");
    }
    assert!(
        visual.update(|window, _| window.try_find("submenu").is_some()),
        "the keyboard never selected the Recent submenu"
    );
}

#[gpui_kit::test]
fn a_quick_connection_and_a_same_named_saved_profile_stay_distinct(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let visual = harness.visual;
    let (_listener, port) = local_endpoint();
    let fixture = same_endpoint_fixture(visual, port);
    let saved_label = recent_item_label(&fixture.saved);
    assert_ne!(fixture.quick_label, saved_label);

    click(visual, "new-shell-menu");
    open_recent_submenu(visual);
    wait_for_recent_labels(visual, &[fixture.quick_label.as_str(), &saved_label]);
    // One click on the quick row opens one temporary tab for the stored target
    // and never confirms the same-named saved profile.
    click_submenu_index(visual, 0);
    visual.run_until_parked();
    assert_one_quick_tab(visual, &harness.root, &fixture.quick);
    assert_eq!(
        confirmed_recent(visual),
        None,
        "the quick row confirms no saved profile"
    );
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn clicking_a_saved_recent_beside_a_quick_row_confirms_its_id(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let visual = harness.visual;
    let (_listener, port) = local_endpoint();
    let fixture = same_endpoint_fixture(visual, port);

    click(visual, "new-shell-menu");
    open_recent_submenu(visual);
    let saved_label = recent_item_label(&fixture.saved);
    wait_for_recent_labels(visual, &[fixture.quick_label.as_str(), &saved_label]);
    click_submenu_index(visual, 1);
    wait_for_confirmed(visual, &fixture.saved.id);
    visual.update(|_, cx| {
        let workspace = harness.root.read(cx);
        assert_eq!(
            workspace.tabs.len(),
            2,
            "the saved row opens no temporary tab"
        );
    });
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn keyboard_activation_of_a_quick_row_opens_one_temporary_tab(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let visual = harness.visual;
    let (_inner, inner_port) = local_endpoint();
    let (_jump, jump_port) = local_endpoint();
    let mut target = RecentQuickConnectTarget::new("deploy", "127.0.0.1", inner_port, 9);
    target.jump_hosts.push(RecentQuickConnectJump {
        username: "bastion".into(),
        host: "127.0.0.1".into(),
        port: jump_port,
    });
    let quick_label =
        format!("bastion@127.0.0.1:{jump_port} → deploy@127.0.0.1:{inner_port} · Quick connection");
    install_recent_history(visual, Vec::new(), Vec::new(), vec![target.clone()]);

    open_recent_with_keyboard(visual);
    wait_for_recent_labels(visual, &[quick_label.as_str()]);
    // The first Enter focuses the submenu on the quick row; the second opens
    // it. With no saved row listed, nothing can be confirmed.
    press(visual, "enter enter");
    visual.run_until_parked();
    assert_one_quick_tab(visual, &harness.root, &target);
    assert_eq!(
        confirmed_recent(visual),
        None,
        "the quick row confirms no saved profile"
    );
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn keyboard_activation_of_a_saved_row_beside_a_quick_row_confirms_its_id(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let visual = harness.visual;
    let (_listener, port) = local_endpoint();
    let fixture = same_endpoint_fixture(visual, port);

    open_recent_with_keyboard(visual);
    let saved_label = recent_item_label(&fixture.saved);
    wait_for_recent_labels(visual, &[fixture.quick_label.as_str(), &saved_label]);
    // The first Enter focuses the submenu on the quick row, Down moves to the
    // saved row, and Enter then confirms that row's stable id.
    press(visual, "enter down enter");
    wait_for_confirmed(visual, &fixture.saved.id);
    visual.update(|_, cx| {
        let workspace = harness.root.read(cx);
        assert_eq!(
            workspace.tabs.len(),
            2,
            "the saved row opens no temporary tab"
        );
    });
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn escape_on_a_selected_quick_row_opens_no_tab(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let visual = harness.visual;
    let (_listener, port) = local_endpoint();
    let fixture = same_endpoint_fixture(visual, port);

    open_recent_with_keyboard(visual);
    let saved_label = recent_item_label(&fixture.saved);
    wait_for_recent_labels(visual, &[fixture.quick_label.as_str(), &saved_label]);
    // Enter focuses the submenu and selects the quick row; Escape then closes
    // the menu instead of opening that row.
    press(visual, "enter");
    press(visual, "escape");
    visual.update(|_, cx| {
        let workspace = harness.root.read(cx);
        assert_eq!(workspace.tabs.len(), 2, "Escape opens no tab");
        assert!(
            workspace.factory.sessions.tab("gpui-3").is_none(),
            "Escape starts no session"
        );
    });
    assert_eq!(confirmed_recent(visual), None);
    close_open_menus(visual);
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn opening_recent_again_loads_the_current_quick_history(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let visual = harness.visual;
    let first = RecentQuickConnectTarget::new("deploy", "first.example", 22, 1);
    let second = RecentQuickConnectTarget::new("deploy", "second.example", 22, 2);
    install_recent_history(visual, Vec::new(), Vec::new(), vec![first]);

    click(visual, "new-shell-menu");
    open_recent_submenu(visual);
    wait_for_recent_labels(visual, &["deploy@first.example · Quick connection"]);
    close_open_menus(visual);

    install_recent_history(visual, Vec::new(), Vec::new(), vec![second]);
    click(visual, "new-shell-menu");
    open_recent_submenu(visual);
    wait_for_recent_labels(visual, &["deploy@second.example · Quick connection"]);
    assert_eq!(
        confirmed_recent(visual),
        None,
        "refreshing the list does not confirm a connection"
    );
    close_open_menus(visual);
    visual.update(|window, _| window.remove_window());
}

/// Removes the child's temporary config root when the parent test finishes.
struct HistoryRoot {
    path: PathBuf,
}

/// Distinguishes roots created in the same clock tick. Two tests starting
/// together would otherwise receive one directory, and their child processes
/// would open the same SQLite database and lock each other out.
static NEXT_HISTORY_ROOT: AtomicU64 = AtomicU64::new(0);

impl HistoryRoot {
    fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock after the Unix epoch")
            .as_nanos();
        let serial = NEXT_HISTORY_ROOT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "tterm-gpui-quick-history-{}-{nanos}-{serial}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create the isolated history root");
        Self { path }
    }
}

impl Drop for HistoryRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// The libtest name omits the crate prefix that `module_path!` includes.
fn history_test_name(test: &str) -> String {
    let module = module_path!();
    let path = module
        .split_once("::")
        .map_or(module, |(_, without_crate)| without_crate);
    format!("{path}::{test}")
}

/// Core storage is process-global, so the disk-history scenarios run in a
/// child with its own config root. The parent returns `None` once the child
/// passed, exactly as the startup workspace regressions do.
fn isolated_history_root(test: &str, passed: &str) -> Option<PathBuf> {
    let Some(root) = std::env::var_os(HISTORY_ROOT_ENV) else {
        let temp = HistoryRoot::new();
        let test = history_test_name(test);
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &test, "--nocapture"])
            .env(HISTORY_ROOT_ENV, &temp.path)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&result.stdout);
        assert!(
            result.status.success() && stdout.contains("1 passed") && stdout.contains(passed),
            "{test}\n{stdout}\n{}",
            String::from_utf8_lossy(&result.stderr)
        );
        return None;
    };
    let root = PathBuf::from(root).canonicalize().unwrap();
    assert_eq!(
        root.parent(),
        Some(std::env::temp_dir().canonicalize().unwrap().as_path())
    );
    assert!(
        root.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("tterm-gpui-quick-history-")
    );
    Some(root)
}

fn isolated_paths_under(root: &std::path::Path) -> AppPaths {
    AppPaths {
        config_dir: root.join("config"),
        data_dir: root.join("data"),
        local_data_dir: root.join("local-data"),
        cache_dir: root.join("cache"),
        log_dir: root.join("logs"),
        download_dir: None,
        temp_dir: root.join("temp"),
    }
}

fn write_disk_history(config_dir: &std::path::Path, history: &str) {
    fs::write(config_dir.join(QUICK_CONNECT_RECENTS_FILE), history)
        .expect("write the synthetic quick-connect history");
}

/// The history file older versions wrote. Only the fallback tests seed it.
fn quick_history_path(config_dir: &std::path::Path) -> PathBuf {
    config_dir.join(QUICK_CONNECT_RECENTS_FILE)
}

/// Reads the legacy history an isolated run falls back to while the shared row
/// is absent.
fn read_legacy_quick_history(path: &std::path::Path) -> Option<Vec<RecentQuickConnectTarget>> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

/// The raw shared `app_meta` row, or `None` when no write reached the database.
fn read_quick_history_raw() -> Option<String> {
    tterm_core::db::read(|connection| {
        meta::get_raw(connection, FRONTEND_RECENT_QUICK_CONNECTIONS_KEY)
    })
    .expect("read the shared quick history row")
}

/// Reads the quick history the launcher stores in `app_meta`. A missing row
/// and unusable JSON are `None`.
fn read_quick_history() -> Option<Vec<RecentQuickConnectTarget>> {
    serde_json::from_str(&read_quick_history_raw()?).ok()
}

/// Waits until the shared row lists exactly `expected` `(host, port)` pairs in
/// that order, and returns what was stored.
fn wait_for_quick_history(expected: &[(&str, u16)]) -> Vec<RecentQuickConnectTarget> {
    let deadline = Instant::now() + RECENT_WAIT;
    loop {
        if let Some(targets) = read_quick_history()
            && targets
                .iter()
                .map(|target| (target.host.as_str(), target.port))
                .eq(expected.iter().copied())
        {
            return targets;
        }
        assert!(
            Instant::now() < deadline,
            "quick history never became {expected:?}; it stores {:?}",
            read_quick_history()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The shared row holds the WebView's `RecentQuickConnection` shape: the
/// endpoint, its title, its jump endpoints and the time, never a key path,
/// password or authentication method.
fn assert_quick_history_is_whitelisted() {
    let raw = read_quick_history_raw().expect("the shared quick history row exists");
    for forbidden in [
        "never-stored",
        "privateKeyPath",
        "private_key_path",
        "password",
        "passphrase",
        "keepalive",
        "agentForward",
    ] {
        assert!(
            !raw.contains(forbidden),
            "{forbidden} reached the shared quick history row"
        );
    }
    let entries: serde_json::Value =
        serde_json::from_str(&raw).expect("the shared quick history row is JSON");
    for entry in entries
        .as_array()
        .expect("the shared quick history row is an array")
    {
        let object = entry
            .as_object()
            .expect("a shared quick history entry is an object");
        for key in object.keys() {
            assert!(
                [
                    "host",
                    "jumpHosts",
                    "lastUsedAt",
                    "port",
                    "title",
                    "username"
                ]
                .contains(&key.as_str()),
                "only the WebView's fields are stored, not {key}"
            );
        }
        let endpoint = QuickConnectEndpoint {
            username: object["username"].as_str().map(str::to_owned),
            host: object["host"]
                .as_str()
                .expect("the entry names its host")
                .to_owned(),
            port: object["port"].as_u64().map(|port| port as u16),
        };
        let title = object["title"].as_str().expect("the entry carries a title");
        assert_eq!(
            title,
            format_endpoint(&endpoint),
            "the entry's title matches its endpoint"
        );
        assert!(
            object["lastUsedAt"].is_i64(),
            "the entry carries the time it was used"
        );
        if let Some(jumps) = object.get("jumpHosts") {
            for jump in jumps.as_array().expect("the jump hosts are an array") {
                let jump = jump.as_object().expect("a jump host is an object");
                let mut keys: Vec<&str> = jump.keys().map(String::as_str).collect();
                keys.sort_unstable();
                assert_eq!(
                    keys,
                    ["authMethod", "host", "port", "username"],
                    "only the jump endpoint is stored"
                );
                assert_eq!(jump["authMethod"], "auto");
            }
        }
    }
}

fn quick_connection(host: &str, port: u16) -> QuickConnection {
    QuickConnection {
        title: format_endpoint(&QuickConnectEndpoint {
            username: Some("deploy".to_string()),
            host: host.to_string(),
            port: Some(port),
        }),
        username: "deploy".to_string(),
        host: host.to_string(),
        port,
        private_key_path: Some("/keys/never-stored".to_string()),
        agent_forward: None,
        keepalive_interval_secs: None,
        keepalive_count_max: None,
        jump_hosts: None,
    }
}

/// Opens a quick tab through the production window path and returns the
/// session manager's tab id.
fn open_quick_tab(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    connection: QuickConnection,
) -> String {
    visual.update(|window, cx| {
        let id = root
            .update(cx, |prototype, cx| {
                prototype.open_quick_connection(connection, window, cx)
            })
            .expect("the workspace opens the quick connection");
        format!("gpui-{id}")
    })
}

/// Sends one connection-progress event through the window's production
/// handler. The bound local listeners never answer, so no remote host is
/// contacted; the event itself is synthetic.
fn send_progress(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    services: &AppServices,
    tab_id: &str,
    payload: SshConnectionProgressPayload,
) {
    let handled = visual.update(|_, cx| {
        let binding = root
            .read(cx)
            .factory
            .sessions
            .tab(tab_id)
            .expect("the quick tab has a binding");
        let locale = root.read(cx).ui.locale.clone();
        crate::app::window::lifecycle::events::handle_event(
            &binding,
            AppEvent::Ssh(SshEvent::ConnectionProgress {
                tab_id: tab_id.to_string(),
                payload,
            }),
            services,
            locale.read(cx),
        )
    });
    assert!(handled, "the window handled the progress for {tab_id}");
}

/// Takes the target a tab would still record. The ready path claims the same
/// value, so an empty result proves that no later ready can write it.
fn take_quick_claim(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    tab_id: &str,
) -> Option<QuickConnection> {
    visual.update(|_, cx| {
        root.read(cx)
            .factory
            .sessions
            .tab(tab_id)
            .expect("the quick tab has a binding")
            .take_quick_connect_target()
    })
}

/// Sends one session exit through the window's production handler.
fn send_exit(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    services: &AppServices,
    tab_id: &str,
) {
    let handled = visual.update(|_, cx| {
        let binding = root
            .read(cx)
            .factory
            .sessions
            .tab(tab_id)
            .expect("the quick tab has a binding");
        let locale = root.read(cx).ui.locale.clone();
        crate::app::window::lifecycle::events::handle_event(
            &binding,
            AppEvent::Terminal(TerminalEvent::Exit {
                tab_id: tab_id.to_string(),
                reason: Some("exited".to_string()),
            }),
            services,
            locale.read(cx),
        )
    });
    assert!(handled, "the window handled the exit for {tab_id}");
}

#[gpui_kit::test]
fn reopening_recent_reads_the_replaced_history_from_the_isolated_config_directory(
    cx: &mut TestAppContext,
) {
    let Some(root) = isolated_history_root(
        "reopening_recent_reads_the_replaced_history_from_the_isolated_config_directory",
        "quick history disk regression passed",
    ) else {
        return;
    };
    let paths = isolated_paths_under(&root);
    tterm_core::config::paths::init_config_dir(&paths)
        .expect("initialize the isolated config directory");
    tterm_core::db::init().expect("open the isolated database");
    let config_dir = tterm_core::config::paths::ensure_config_dir()
        .expect("create the isolated config directory");
    write_disk_history(&config_dir, HISTORY_A);

    let harness = harness(cx, AppConfig::default());
    let visual = harness.visual;
    visual.update(|_, cx| use_production_history(cx));

    click(visual, "new-shell-menu");
    open_recent_submenu(visual);
    wait_for_recent_labels(
        visual,
        &["deploy@disk-before.example:2222 · Quick connection"],
    );
    close_open_menus(visual);

    write_disk_history(&config_dir, HISTORY_B);
    click(visual, "new-shell-menu");
    open_recent_submenu(visual);
    wait_for_recent_labels(
        visual,
        &[
            "deploy@disk-after.example:2200 · Quick connection",
            "ops@disk-other.example · Quick connection",
        ],
    );
    assert!(
        !submenu_labels(visual)
            .iter()
            .any(|label| label.contains("disk-before.example")),
        "the replaced history must not stay in the menu"
    );
    assert_eq!(
        confirmed_recent(visual),
        None,
        "reopening the menu does not confirm a connection"
    );
    close_open_menus(visual);
    visual.update(|window, _| window.remove_window());
    println!("quick history disk regression passed");
}

/// Drives the production window handler from synthetic progress events to the
/// shared `frontend.recent_quick_connections` row, then reads that row back
/// through the Recent menu. The endpoints are bound loopback ports that never
/// answer, so no remote host is contacted and neither the personal config nor
/// the personal database is read.
#[gpui_kit::test]
fn a_ready_quick_connection_is_written_once_and_reappears_in_the_recent_menu(
    cx: &mut TestAppContext,
) {
    let passed = "quick history write regression passed";
    let Some(root) = isolated_history_root(
        "a_ready_quick_connection_is_written_once_and_reappears_in_the_recent_menu",
        passed,
    ) else {
        return;
    };
    let paths = isolated_paths_under(&root);
    tterm_core::config::paths::init_config_dir(&paths)
        .expect("initialize the isolated config directory");
    tterm_core::db::init().expect("open the isolated database");
    assert!(
        read_quick_history_raw().is_none(),
        "the child starts with no shared quick history row"
    );

    let (_failed_listener, failed_port) = local_endpoint();
    let (_cancelled_listener, cancelled_port) = local_endpoint();
    let (_first_listener, first_port) = local_endpoint();
    let (_second_listener, second_port) = local_endpoint();

    let harness = harness(cx, AppConfig::default());
    let visual = harness.visual;
    visual.update(|_, cx| use_production_history(cx));

    assert_failed_and_cancelled_attempts_write_nothing(
        visual,
        &harness.root,
        harness._runtime.services.as_ref(),
        failed_port,
        cancelled_port,
    );
    assert_first_ready_writes_once(
        visual,
        &harness.root,
        harness._runtime.services.as_ref(),
        first_port,
    );
    assert_reused_target_moves_to_front(
        visual,
        &harness.root,
        harness._runtime.services.as_ref(),
        second_port,
        first_port,
    );

    click(visual, "new-shell-menu");
    open_recent_submenu(visual);
    wait_for_recent_labels(
        visual,
        &[&quick_label_for(first_port), &quick_label_for(second_port)],
    );
    close_open_menus(visual);
    assert_eq!(confirmed_recent(visual), None);
    visual.update(|window, _| window.remove_window());
    println!("{passed}");
}

/// A failed, ended or automatically retried quick attempt keeps no claim, so a
/// ready that arrives afterwards neither adds a row nor reorders the stored
/// ones. A fresh explicit connection afterwards still writes and still lands
/// first, which proves the untouched row was the one the recorder would have
/// changed.
#[gpui_kit::test]
fn a_failed_or_retried_quick_attempt_cannot_write_a_late_ready(cx: &mut TestAppContext) {
    let passed = "quick history late-ready regression passed";
    let Some(root) = isolated_history_root(
        "a_failed_or_retried_quick_attempt_cannot_write_a_late_ready",
        passed,
    ) else {
        return;
    };
    let paths = isolated_paths_under(&root);
    tterm_core::config::paths::init_config_dir(&paths)
        .expect("initialize the isolated config directory");
    tterm_core::db::init().expect("open the isolated database");
    assert!(
        read_quick_history_raw().is_none(),
        "the child starts with no shared quick history row"
    );

    let (_failed_listener, failed_port) = local_endpoint();
    let (_ended_listener, ended_port) = local_endpoint();
    let (_first_listener, first_port) = local_endpoint();
    let (_second_listener, second_port) = local_endpoint();
    let (_control_listener, control_port) = local_endpoint();

    let harness = harness(cx, AppConfig::default());
    let visual = harness.visual;
    visual.update(|_, cx| use_production_history(cx));
    let services = harness._runtime.services.as_ref();

    assert_failed_and_ended_attempts_keep_no_claim(
        visual,
        &harness.root,
        services,
        failed_port,
        ended_port,
    );
    assert_retried_attempt_cannot_reorder(
        visual,
        &harness.root,
        services,
        first_port,
        second_port,
        control_port,
    );

    visual.update(|window, _| window.remove_window());
    println!("{passed}");
}

/// A failure and an exit both consume the claim, so their late readies write
/// no shared history row at all.
fn assert_failed_and_ended_attempts_keep_no_claim(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    services: &AppServices,
    failed_port: u16,
    ended_port: u16,
) {
    // A spent retry budget ends the attempt before any ready.
    let failed_tab = open_quick_tab(visual, root, quick_connection("127.0.0.1", failed_port));
    send_progress(
        visual,
        root,
        services,
        &failed_tab,
        SshConnectionProgressPayload::new("target_connecting", "connecting"),
    );
    send_progress(
        visual,
        root,
        services,
        &failed_tab,
        SshConnectionProgressPayload::new("retry_exhausted", "exhausted"),
    );
    assert!(
        take_quick_claim(visual, root, &failed_tab).is_none(),
        "a failure consumes the one claim"
    );
    send_progress(
        visual,
        root,
        services,
        &failed_tab,
        SshConnectionProgressPayload::new("ready", "ready"),
    );
    assert!(
        read_quick_history_raw().is_none(),
        "a failed attempt's late ready writes no shared row"
    );

    // An exit ends the session before any ready as well.
    let ended_tab = open_quick_tab(visual, root, quick_connection("127.0.0.1", ended_port));
    send_exit(visual, root, services, &ended_tab);
    assert!(
        take_quick_claim(visual, root, &ended_tab).is_none(),
        "an ended session consumes the one claim"
    );
    send_progress(
        visual,
        root,
        services,
        &ended_tab,
        SshConnectionProgressPayload::new("ready", "ready"),
    );
    assert!(
        read_quick_history_raw().is_none(),
        "an ended session's late ready writes no shared row"
    );
}

/// Ordinary progress keeps the claim, so two fresh connections write in use
/// order. A retry on the first endpoint then keeps no claim, leaving the row
/// byte for byte unchanged; the control tab's write afterwards is the barrier
/// that proves the recorder still runs.
fn assert_retried_attempt_cannot_reorder(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    services: &AppServices,
    first_port: u16,
    second_port: u16,
    control_port: u16,
) {
    let first_tab = open_quick_tab(visual, root, quick_connection("127.0.0.1", first_port));
    for phase in [
        "proxy_connecting",
        "target_connecting",
        "target_authenticating",
        "target_authenticated",
        "connecting",
    ] {
        send_progress(
            visual,
            root,
            services,
            &first_tab,
            SshConnectionProgressPayload::new(phase, phase),
        );
    }
    send_progress(
        visual,
        root,
        services,
        &first_tab,
        SshConnectionProgressPayload::new("ready", "ready"),
    );
    wait_for_quick_history(&[("127.0.0.1", first_port)]);

    let second_tab = open_quick_tab(visual, root, quick_connection("127.0.0.1", second_port));
    send_progress(
        visual,
        root,
        services,
        &second_tab,
        SshConnectionProgressPayload::new("ready", "ready"),
    );
    wait_for_quick_history(&[("127.0.0.1", second_port), ("127.0.0.1", first_port)]);
    let stored = read_quick_history_raw().expect("read the shared row before the late ready");
    let before = read_quick_history().expect("parse the shared row before the late ready");

    // Entering an automatic retry on the same endpoint ends this attempt too.
    let retried_tab = open_quick_tab(visual, root, quick_connection("127.0.0.1", first_port));
    send_progress(
        visual,
        root,
        services,
        &retried_tab,
        SshConnectionProgressPayload::new("connecting", "connecting"),
    );
    let retrying = SshConnectionProgressPayload::new("retrying", "Reconnecting in 1s")
        .reason("connection reset")
        .retry_attempt(1, 1.0)
        .retry_max(5);
    send_progress(visual, root, services, &retried_tab, retrying);
    assert!(
        take_quick_claim(visual, root, &retried_tab).is_none(),
        "an automatic retry consumes the one claim"
    );
    send_progress(
        visual,
        root,
        services,
        &retried_tab,
        SshConnectionProgressPayload::new("ready", "ready"),
    );
    assert_eq!(
        read_quick_history_raw().as_deref(),
        Some(stored.as_str()),
        "a retried attempt's late ready leaves the shared row byte for byte unchanged"
    );

    // The positive control: any write the late readies had queued would have
    // to land before this fresh tab's row.
    let control_tab = open_quick_tab(visual, root, quick_connection("127.0.0.1", control_port));
    send_progress(
        visual,
        root,
        services,
        &control_tab,
        SshConnectionProgressPayload::new("ready", "ready"),
    );
    let after = wait_for_quick_history(&[
        ("127.0.0.1", control_port),
        ("127.0.0.1", second_port),
        ("127.0.0.1", first_port),
    ]);
    assert_eq!(
        &after[1..],
        before.as_slice(),
        "the stored order and lastUsedAt values are untouched"
    );
    assert_quick_history_is_whitelisted();
}

fn quick_label_for(port: u16) -> String {
    format!("deploy@127.0.0.1:{port} · Quick connection")
}

/// Authenticating and then failing writes nothing, and the failed attempt
/// keeps no claim, so its late ready writes nothing either. Cancelling before
/// ready writes nothing, and closing the tab forgets the claim with the
/// binding.
fn assert_failed_and_cancelled_attempts_write_nothing(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    services: &AppServices,
    failed_port: u16,
    cancelled_port: u16,
) {
    let failed_tab = open_quick_tab(visual, root, quick_connection("127.0.0.1", failed_port));
    let mut authenticated =
        SshConnectionProgressPayload::new("target_authenticated", "authenticated");
    authenticated.auth = Some(AuthUsedPayload {
        method: "key",
        private_key_path: Some("/keys/never-stored".to_string()),
        reusable: true,
    });
    send_progress(visual, root, services, &failed_tab, authenticated);
    send_progress(
        visual,
        root,
        services,
        &failed_tab,
        SshConnectionProgressPayload::new("connecting", "connecting"),
    );
    // `retry_exhausted` is how the core reports a spent retry budget; no
    // producer emits a `failed` phase.
    send_progress(
        visual,
        root,
        services,
        &failed_tab,
        SshConnectionProgressPayload::new("retry_exhausted", "exhausted"),
    );
    assert!(
        take_quick_claim(visual, root, &failed_tab).is_none(),
        "a failed attempt must not keep a claim for a late ready"
    );
    send_progress(
        visual,
        root,
        services,
        &failed_tab,
        SshConnectionProgressPayload::new("ready", "ready"),
    );
    std::thread::sleep(Duration::from_millis(150));
    assert!(
        read_quick_history_raw().is_none(),
        "authentication, failure and its late ready must not write the shared row"
    );

    let cancelled_tab = open_quick_tab(visual, root, quick_connection("127.0.0.1", cancelled_port));
    visual.update(|_, cx| {
        root.read(cx)
            .factory
            .sessions
            .close_tab(&cancelled_tab)
            .expect("cancel the connecting tab")
    });
    let still_bound =
        visual.update(|_, cx| root.read(cx).factory.sessions.tab(&cancelled_tab).is_some());
    assert!(
        !still_bound,
        "closing the tab forgets the binding that held the claim"
    );
    std::thread::sleep(Duration::from_millis(150));
    assert!(
        read_quick_history_raw().is_none(),
        "cancelling before ready must not write the shared row"
    );
}

/// The first real ready of a fresh explicit connection writes the endpoint
/// once; a repeated ready, an automatic reconnect and a late failure change
/// nothing.
fn assert_first_ready_writes_once(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    services: &AppServices,
    first_port: u16,
) {
    let first_tab = open_quick_tab(visual, root, quick_connection("127.0.0.1", first_port));
    send_progress(
        visual,
        root,
        services,
        &first_tab,
        SshConnectionProgressPayload::new("ready", "ready"),
    );
    wait_for_quick_history(&[("127.0.0.1", first_port)]);
    assert_quick_history_is_whitelisted();
    let written = read_quick_history_raw().expect("read the shared row the first ready wrote");

    std::thread::sleep(Duration::from_millis(20));
    send_progress(
        visual,
        root,
        services,
        &first_tab,
        SshConnectionProgressPayload::new("ready", "ready"),
    );
    send_progress(
        visual,
        root,
        services,
        &first_tab,
        SshConnectionProgressPayload::new("retrying", "retrying"),
    );
    std::thread::sleep(Duration::from_millis(20));
    send_progress(
        visual,
        root,
        services,
        &first_tab,
        SshConnectionProgressPayload::new("ready", "ready"),
    );
    send_progress(
        visual,
        root,
        services,
        &first_tab,
        SshConnectionProgressPayload::new("retry_exhausted", "exhausted"),
    );
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(
        read_quick_history_raw(),
        Some(written),
        "only the first ready transition writes a target"
    );
}

/// Another target's success becomes the newest row. Reopening the first target
/// from that history opens one new tab, and its ready moves the same target to
/// the front without duplicating it.
fn assert_reused_target_moves_to_front(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    services: &AppServices,
    second_port: u16,
    first_port: u16,
) {
    let second_tab = open_quick_tab(visual, root, quick_connection("127.0.0.1", second_port));
    std::thread::sleep(Duration::from_millis(20));
    send_progress(
        visual,
        root,
        services,
        &second_tab,
        SshConnectionProgressPayload::new("ready", "ready"),
    );
    wait_for_quick_history(&[("127.0.0.1", second_port), ("127.0.0.1", first_port)]);

    // The launcher reads the shared row back: the second target is newest.
    click(visual, "new-shell-menu");
    open_recent_submenu(visual);
    wait_for_recent_labels(
        visual,
        &[&quick_label_for(second_port), &quick_label_for(first_port)],
    );
    click_submenu_index(visual, 1);

    let reopened_tab = visual.update(|_, cx| format!("gpui-{}", root.read(cx).tabs.active_id()));
    std::thread::sleep(Duration::from_millis(20));
    send_progress(
        visual,
        root,
        services,
        &reopened_tab,
        SshConnectionProgressPayload::new("ready", "ready"),
    );
    let targets = wait_for_quick_history(&[("127.0.0.1", first_port), ("127.0.0.1", second_port)]);
    assert_eq!(
        targets.len(),
        2,
        "a reused target moves rather than repeats"
    );
    assert_quick_history_is_whitelisted();
}

/// Every labelled item in the open Recent submenu with the index a click uses.
/// Separators have no label, so this reaches the quick-history actions below
/// the rows that `submenu_labels` stops before.
fn submenu_menu_items(visual: &mut VisualTestContext) -> Vec<(usize, String)> {
    let mut items = Vec::new();
    for index in 0..64 {
        let Some(snapshot) = visual.update(|window, _| {
            window.try_find("submenu")?;
            window.within("submenu").try_find(index)
        }) else {
            break;
        };
        if let Some(label) = snapshot.label().map(str::to_string) {
            items.push((index, label));
        }
    }
    items
}

/// Clicks the Recent submenu item with exactly this label. A quick row appends
/// its kind and a saved row appends its endpoint, so only the forget actions
/// carry the bare endpoint chain.
fn click_submenu_label(visual: &mut VisualTestContext, label: &str) {
    let deadline = Instant::now() + RECENT_WAIT;
    loop {
        visual.run_until_parked();
        if let Some((index, _)) = submenu_menu_items(visual)
            .into_iter()
            .find(|(_, item)| item == label)
        {
            click_submenu_index(visual, index);
            return;
        }
        assert!(
            Instant::now() < deadline,
            "no Recent submenu item labelled {label:?}; it lists {:?}",
            submenu_menu_items(visual)
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Waits for the prompt the quick-history actions show, so a failed write can
/// be checked instead of being treated as success.
fn wait_for_prompt(visual: &mut VisualTestContext, title: &str) -> (String, String) {
    let deadline = Instant::now() + RECENT_WAIT;
    loop {
        visual.run_until_parked();
        if let Some(prompt) = visual.pending_prompt() {
            assert_eq!(prompt.0, title);
            return prompt;
        }
        assert!(
            Instant::now() < deadline,
            "no prompt titled {title:?} appeared"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Waits until the shared quick history row satisfies `predicate`, driving the
/// foreground task that follows a prompt answer as well as the blocking write.
fn wait_for_quick_history_where(
    visual: &mut VisualTestContext,
    expectation: &str,
    predicate: impl Fn(&[RecentQuickConnectTarget]) -> bool,
) -> Vec<RecentQuickConnectTarget> {
    let deadline = Instant::now() + RECENT_WAIT;
    loop {
        visual.run_until_parked();
        if let Some(targets) = read_quick_history()
            && predicate(&targets)
        {
            return targets;
        }
        assert!(
            Instant::now() < deadline,
            "quick history never {expectation}: {:?}",
            read_quick_history()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Seeds the isolated database with a saved SSH profile used lately, so the
/// Recent menu lists it beside the temporary targets.
fn seed_saved_profile_and_recent(id: &str, name: &str, host: &str, port: u16) {
    let profile: SavedProfile = serde_json::from_value(serde_json::json!({
        "id": id,
        "name": name,
        "connection_type": "ssh",
        "host": host,
        "port": port,
        "username": "deploy",
    }))
    .expect("a saved SSH profile");
    tterm_core::db::write(|connection| upsert_profile(connection, &profile))
        .expect("save the profile in the isolated database");
    record_recent_profile(id, 15).expect("mark the saved profile as used lately");
}

fn saved_profile_exists(id: &str) -> bool {
    tterm_core::db::read(|connection| get_profile(connection, id))
        .expect("read the saved profile")
        .is_some()
}

fn saved_recent_exists(id: &str) -> bool {
    read_recent_profiles()
        .expect("read the saved recents")
        .iter()
        .any(|recent| recent.profile_id == id)
}

/// Forgets one quick target at a time and then clears the rest. The history
/// starts in the legacy file, and each action goes through the menu to the
/// shared row and back into a reopened menu. A saved profile whose name is the
/// quick row's label, and a second target on the same endpoint behind a jump
/// host, must keep their rows.
#[gpui_kit::test]
fn forgetting_and_clearing_quick_recents_touch_only_the_quick_history(cx: &mut TestAppContext) {
    let passed = "quick history forget and clear regression passed";
    let Some(root) = isolated_history_root(
        "forgetting_and_clearing_quick_recents_touch_only_the_quick_history",
        passed,
    ) else {
        return;
    };
    let paths = isolated_paths_under(&root);
    tterm_core::config::paths::init_config_dir(&paths)
        .expect("initialize the isolated config directory");
    tterm_core::db::init().expect("open the isolated database");
    let config_dir = tterm_core::config::paths::ensure_config_dir()
        .expect("create the isolated config directory");
    let history = quick_history_path(&config_dir);
    write_disk_history(&config_dir, HISTORY_FORGET);
    let keep = "deploy@disk-keep.example:2222 · Quick connection";
    let forget = "deploy@disk-forget.example:2222 · Quick connection";
    let jumped = "bastion@disk-bastion.example:2200 → ops@disk-jump.example · Quick connection";
    let direct = "ops@disk-jump.example · Quick connection";
    let saved = format!("{forget} · deploy@disk-forget.example:2222");
    seed_saved_profile_and_recent("saved-twin", forget, "disk-forget.example", 2222);

    let harness = harness(cx, AppConfig::default());
    let visual = harness.visual;
    visual.update(|_, cx| use_production_history(cx));

    click(visual, "new-shell-menu");
    open_recent_submenu(visual);
    wait_for_recent_labels(visual, &[keep, forget, jumped, direct, saved.as_str()]);
    click_submenu_label(
        visual,
        "Remove from recent · deploy@disk-forget.example:2222",
    );
    let after_forget =
        wait_for_quick_history_where(visual, "dropped the forgotten target only", |targets| {
            targets.len() == 3
                && targets
                    .iter()
                    .all(|target| target.host != "disk-forget.example")
                && targets
                    .iter()
                    .any(|target| target.host == "disk-keep.example")
                && targets
                    .iter()
                    .filter(|target| target.host == "disk-jump.example")
                    .count()
                    == 2
        });
    let route = after_forget
        .iter()
        .find(|target| !target.jump_hosts.is_empty())
        .expect("the jump route survives forgetting the direct target");
    assert_eq!(route.jump_hosts[0].host, "disk-bastion.example");
    assert_eq!(route.jump_hosts[0].username, "bastion");
    assert_eq!(
        read_legacy_quick_history(&history).map(|targets| targets.len()),
        Some(4),
        "the shared row replaced the legacy file without rewriting it"
    );
    assert_quick_history_is_whitelisted();
    assert!(saved_profile_exists("saved-twin"));
    assert!(saved_recent_exists("saved-twin"));

    click(visual, "new-shell-menu");
    open_recent_submenu(visual);
    wait_for_recent_labels(visual, &[keep, jumped, direct, saved.as_str()]);
    click_submenu_label(visual, "Remove from recent · ops@disk-jump.example");
    let after_direct = wait_for_quick_history_where(
        visual,
        "kept the same endpoint behind its jump host",
        |targets| {
            targets.len() == 2
                && targets
                    .iter()
                    .any(|target| target.host == "disk-keep.example")
                && targets.iter().any(|target| {
                    target.host == "disk-jump.example" && !target.jump_hosts.is_empty()
                })
        },
    );
    assert!(
        after_direct
            .iter()
            .all(|target| target.host != "disk-forget.example")
    );

    click(visual, "new-shell-menu");
    open_recent_submenu(visual);
    wait_for_recent_labels(visual, &[keep, jumped, saved.as_str()]);
    click_submenu_label(visual, "Clear recent quick connections");
    let (_, detail) = wait_for_prompt(visual, "Clear recent quick connections?");
    assert!(
        detail.contains("all 2 temporary SSH targets"),
        "the confirmation counts only the quick history: {detail}"
    );
    visual.simulate_prompt_answer("Clear");
    wait_for_quick_history_where(visual, "became empty", |targets| targets.is_empty());
    assert_eq!(
        read_quick_history_raw().as_deref(),
        Some("[]"),
        "clearing writes the empty array instead of deleting the row"
    );
    assert!(saved_profile_exists("saved-twin"));
    assert!(saved_recent_exists("saved-twin"));

    click(visual, "new-shell-menu");
    open_recent_submenu(visual);
    wait_for_recent_labels(visual, &[saved.as_str()]);
    let items = submenu_menu_items(visual);
    assert!(
        !items
            .iter()
            .any(|(_, label)| label.starts_with("Remove from recent · ")),
        "no quick target is left to forget: {items:?}"
    );
    assert!(
        !items
            .iter()
            .any(|(_, label)| label == "Clear recent quick connections"),
        "the clear action disappears with the last quick target: {items:?}"
    );
    assert_eq!(
        confirmed_recent(visual),
        None,
        "forgetting and clearing confirm no saved profile"
    );
    close_open_menus(visual);
    visual.update(|window, _| window.remove_window());
    println!("{passed}");
}

/// A failed history mutation shows the store's error and leaves the legacy
/// file alone. The fallback row is still listed by the next opening, so the
/// menu never reports a removal that did not reach the disk.
#[gpui_kit::test]
fn a_failed_quick_history_mutation_keeps_the_row_and_shows_the_failure(cx: &mut TestAppContext) {
    let passed = "quick history failed-mutation regression passed";
    let Some(root) = isolated_history_root(
        "a_failed_quick_history_mutation_keeps_the_row_and_shows_the_failure",
        passed,
    ) else {
        return;
    };
    let paths = isolated_paths_under(&root);
    tterm_core::config::paths::init_config_dir(&paths)
        .expect("initialize the isolated config directory");
    tterm_core::db::init().expect("open the isolated database");
    let config_dir = tterm_core::config::paths::ensure_config_dir()
        .expect("create the isolated config directory");
    let history = quick_history_path(&config_dir);
    write_disk_history(&config_dir, HISTORY_FAILED_WRITE);
    assert!(
        read_quick_history_raw().is_none(),
        "the fallback applies only before the shared row exists"
    );
    const LABEL: &str = "deploy@disk-fail.example:2222 · Quick connection";

    let harness = harness(cx, AppConfig::default());
    let visual = harness.visual;
    visual.update(|_, cx| use_production_history(cx));
    click(visual, "new-shell-menu");
    open_recent_submenu(visual);
    wait_for_recent_labels(visual, &[LABEL]);

    let before = fs::read(&history).expect("read the history before the write");
    // Replacing the file makes the read the mutation starts with fail, which
    // is the same path a failed write takes: the store returns an error and
    // keeps what was there.
    fs::remove_file(&history).expect("remove the history file");
    fs::create_dir(&history).expect("replace the history with a directory");
    click_submenu_label(visual, "Remove from recent · deploy@disk-fail.example:2222");
    let (_, detail) = wait_for_prompt(
        visual,
        "Could not remove the quick connection from recent. Try again.",
    );
    assert!(
        detail.contains("quick-connect-recents.json"),
        "the failure names the history it could not change: {detail}"
    );
    visual.simulate_prompt_answer("Close");
    visual.run_until_parked();
    assert!(
        history.is_dir(),
        "a failed mutation must not replace the path it could not read"
    );

    fs::remove_dir(&history).expect("remove the placeholder directory");
    fs::write(&history, &before).expect("restore the history");
    click(visual, "new-shell-menu");
    open_recent_submenu(visual);
    wait_for_recent_labels(visual, &[LABEL]);
    assert_eq!(
        read_legacy_quick_history(&history).map(|targets| targets.len()),
        Some(1),
        "the failed action forgot nothing"
    );
    assert!(
        read_quick_history_raw().is_none(),
        "the failed action wrote no shared row"
    );
    close_open_menus(visual);
    visual.update(|window, _| window.remove_window());
    println!("{passed}");
}

/// A saved serial profile with the framing the launcher can search.
fn serial_summary(id: &str, name: &str, port: &str) -> SavedProfileSummary {
    SavedProfileSummary {
        id: id.to_string(),
        name: name.to_string(),
        connection_type: "serial".to_string(),
        distro: None,
        username: None,
        host: None,
        port: None,
        group_path: None,
        auth_method: None,
        use_jump_host: None,
        jump_hosts: Vec::new(),
        serial_port: Some(port.to_string()),
        serial_summary: Some("115200 8N1".to_string()),
    }
}

#[gpui_kit::test]
fn launcher_search_finds_a_saved_serial_profile_by_its_port(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let visual = harness.visual;
    install_recent(
        visual,
        vec![serial_summary("console", "Console", "/dev/ttyUSB0")],
    );
    open_launcher_search(visual);
    visual.simulate_input("ttyusb0");
    visual.run_until_parked();
    let labels = launcher_labels(&harness.root, visual);
    assert!(
        labels.iter().any(|row| row.starts_with("Console ·")),
        "{labels:?}"
    );
    assert!(
        labels.iter().any(|row| row.contains("/dev/ttyUSB0")),
        "the serial row names its port: {labels:?}"
    );
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn the_recent_submenu_shows_a_serial_profiles_port(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let visual = harness.visual;
    install_recent(
        visual,
        vec![serial_summary("console", "Console", "/dev/ttyUSB0")],
    );
    click(visual, "new-shell-menu");
    open_recent_submenu(visual);
    wait_for_recent_labels(visual, &["Console · /dev/ttyUSB0"]);
    visual.update(|window, _| window.remove_window());
}
