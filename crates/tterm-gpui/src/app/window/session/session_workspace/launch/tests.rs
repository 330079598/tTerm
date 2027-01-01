use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use tterm_core::config::AppConfig;
use tterm_terminal::grid::{CellSize, GridSize};
use tterm_terminal::terminal::Terminal;

use super::{
    SshProfileSelector, folder_launch, launch_for_tab, launch_for_tab_with_profile_source,
    local_options, local_options_for_choice, ssh_selector,
};
use crate::app::binding::SessionManager;
use crate::app::runtime::test_runtime;
use tterm_core::connections::quick_connect::{QuickConnection, build_quick_connect_tab};
use tterm_core::profiles::types::SavedProfile;
use tterm_core::workspace::local_shells::connections::local_shell_connection;
use tterm_core::workspace::local_shells::types::LocalShellChoice;
use tterm_core::workspace::tab::{ConnectionType, Tab, TabConnection, TabType};

const WIDE_GRID: GridSize = GridSize {
    columns: 400,
    screen_lines: 24,
};
const CELL: CellSize = CellSize {
    width: 8,
    height: 16,
};

#[test]
fn a_folder_launch_uses_the_configured_default_shell_and_its_directory() {
    let config = AppConfig {
        terminal_shell: "custom".to_string(),
        terminal_shell_custom_path: "/opt/my shell".to_string(),
        terminal_shell_custom_args: "-l".to_string(),
        ..AppConfig::default()
    };
    let launch = folder_launch("tab-4".to_string(), "/work/a folder", &config);
    let options = launch.connection_options().expect("folder launch options");
    assert_eq!(options.cwd.as_deref(), Some("/work/a folder"));
    assert_eq!(options.terminal_shell.as_deref(), Some("custom"));
    assert_eq!(
        options.terminal_shell_custom_path.as_deref(),
        Some("/opt/my shell")
    );
    assert_eq!(options.terminal_shell_custom_args.as_deref(), Some("-l"));
    assert_eq!(
        launch.saved().connection.as_ref().and_then(|connection| {
            connection
                .saved_field("cwd")
                .and_then(serde_json::Value::as_str)
        }),
        Some("/work/a folder")
    );
}

/// A program that prints its physical directory, so the test reads the
/// PTY's actual working directory rather than the saved connection.
fn cwd_program() -> AppConfig {
    #[cfg(windows)]
    let (program, args) = (
        std::env::var("COMSPEC").unwrap_or_else(|_| r"C:\Windows\System32\cmd.exe".to_string()),
        "/C cd".to_string(),
    );
    #[cfg(not(windows))]
    let (program, args) = ("/bin/pwd".to_string(), String::new());
    AppConfig {
        terminal_shell: "custom".to_string(),
        terminal_shell_custom_path: program,
        terminal_shell_custom_args: args,
        ..AppConfig::default()
    }
}

/// A scratch folder under the workspace target, so the test stays inside
/// the build tree instead of the user's profile or a system directory.
fn temp_folder() -> std::path::PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/gpui-test-launch-dirs")
        .join(format!(
            "tterm-gpui-folder-{}-{} with space",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    std::fs::create_dir_all(&dir).expect("create the test folder");
    dir
}

fn compact_text(model: &Terminal) -> String {
    model
        .snapshot()
        .rows()
        .iter()
        .flat_map(|row| row.cells())
        .map(|cell| cell.ch)
        .filter(|ch| !ch.is_whitespace())
        .collect()
}

#[test]
fn a_folder_launch_starts_the_pty_in_that_folder() {
    let dir = temp_folder();
    let leaf = dir
        .file_name()
        .expect("a folder name")
        .to_string_lossy()
        .into_owned();
    let dir_text = dir.to_string_lossy().into_owned();
    let launch = folder_launch("tab-1".to_string(), &dir_text, &cwd_program());
    let options = launch.connection_options().expect("folder launch options");
    assert_eq!(options.cwd.as_deref(), Some(dir_text.as_str()));

    let runtime = test_runtime();
    let manager = SessionManager::new(Arc::clone(&runtime.services), Default::default());
    let binding = manager.open("folder-cwd", options, WIDE_GRID, CELL);
    binding.enter();
    let attachment = binding.attach().expect("the folder session starts");
    let model = attachment.model();
    let expected = leaf
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect::<String>();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let text = compact_text(&model);
        if text.contains(&expected) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the PTY did not start in {dir_text}: {text:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    binding.leave();
    drop(attachment);
    drop(binding);
    drop(manager);
    let _ = std::fs::remove_dir_all(&dir);
}

fn connection_tab(
    connection_type: ConnectionType,
    profile_id: Option<&str>,
    profile_name: Option<&str>,
) -> Tab {
    let mut connection = TabConnection::default();
    connection.set_connection_type(Some(connection_type));
    connection.set_profile_id(profile_id.map(str::to_string));
    connection.set_profile_name(profile_name.map(str::to_string));
    let mut tab = Tab::new("tab-1", "Saved", TabType::Ssh);
    tab.set_connection(Some(connection));
    tab
}

#[test]
fn a_saved_ssh_tab_keeps_exact_ids_and_legacy_names_separate() {
    assert_eq!(
        ssh_selector(&connection_tab(
            ConnectionType::Ssh,
            Some("profile-1"),
            Some("Renamed"),
        )),
        Some(SshProfileSelector::Id("profile-1".to_string()))
    );
    assert_eq!(
        ssh_selector(&connection_tab(
            ConnectionType::Ssh,
            None,
            Some("Production"),
        )),
        Some(SshProfileSelector::Name("Production".to_string()))
    );
    assert_eq!(
        ssh_selector(&connection_tab(
            ConnectionType::Ssh,
            Some("  "),
            Some("Production"),
        )),
        Some(SshProfileSelector::Name("Production".to_string()))
    );
}

#[test]
fn a_saved_tab_of_another_type_is_not_an_ssh_launch() {
    assert_eq!(
        ssh_selector(&connection_tab(
            ConnectionType::Terminal,
            Some("profile-1"),
            None,
        )),
        None
    );
}

#[test]
fn a_selected_choice_keeps_its_shell_and_custom_values() {
    let custom = LocalShellChoice {
        shell: "custom".to_string(),
        custom_path: Some(" /bin/sh ".to_string()),
        custom_args: Some(" -l ".to_string()),
        ..LocalShellChoice::default()
    };
    let options = local_options_for_choice(&custom).expect("selected custom shell");
    assert_eq!(options.terminal_shell.as_deref(), Some("custom"));
    assert_eq!(
        options.terminal_shell_custom_path.as_deref(),
        Some("/bin/sh")
    );
    assert_eq!(options.terminal_shell_custom_args.as_deref(), Some("-l"));

    for shell in ["auto", "cmd", "powershell", "pwsh", "git-bash"] {
        let choice = LocalShellChoice {
            shell: shell.to_string(),
            ..LocalShellChoice::default()
        };
        assert_eq!(
            local_options_for_choice(&choice)
                .expect("a supported shell")
                .terminal_shell
                .as_deref(),
            Some(shell)
        );
    }
}

#[test]
fn an_unsupported_selected_shell_is_not_replaced_with_auto() {
    let unknown = LocalShellChoice {
        shell: "made-up".to_string(),
        ..LocalShellChoice::default()
    };
    assert!(local_options_for_choice(&unknown).is_err());

    let missing_path = LocalShellChoice {
        shell: "custom".to_string(),
        ..LocalShellChoice::default()
    };
    assert!(local_options_for_choice(&missing_path).is_err());
}

/// A saved local tab carrying `value` as its `sessionLog`, so restoration
/// can be checked against the policy the user chose.
fn local_tab_with_session_log(value: Option<&str>) -> Tab {
    let mut connection = local_shell_connection(&LocalShellChoice::default(), None);
    connection.set_session_log(value.map(str::to_string));
    let mut tab = Tab::new("tab-log", "Local", TabType::Terminal);
    tab.set_connection(Some(connection));
    tab
}

#[test]
fn a_local_shell_without_a_saved_policy_follows_the_logging_setting() {
    let options = local_options_for_choice(&LocalShellChoice::default())
        .expect("the platform's default shell");
    assert!(options.session_log.is_none());

    let options = local_options(&local_tab_with_session_log(None), &AppConfig::default())
        .expect("a restored local shell");
    assert!(options.session_log.is_none());
}

#[test]
fn a_restored_local_tab_keeps_its_saved_session_log_policy() {
    let config = AppConfig::default();
    for (saved, expected) in [
        (Some("always"), Some("always")),
        (Some("never"), Some("never")),
        (Some("sometimes"), None),
        (None, None),
    ] {
        let launch = launch_for_tab(&local_tab_with_session_log(saved), &config);
        assert!(launch.is_restored(), "saved {saved:?} restores the tab");
        let options = launch.connection_options().expect("a restored local shell");
        assert_eq!(options.session_log.as_deref(), expected, "saved {saved:?}");
    }
}

#[test]
fn a_restored_quick_tab_offers_no_target_to_record() {
    let saved = build_quick_connect_tab(&QuickConnection {
        title: "deploy@web.example".to_string(),
        username: "deploy".to_string(),
        host: "web.example".to_string(),
        port: 2222,
        private_key_path: None,
        agent_forward: None,
        keepalive_interval_secs: None,
        keepalive_count_max: None,
        jump_hosts: None,
    });
    assert_eq!(saved.quick_connect, Some(true));

    let reopened = crate::app::window::tabs::tab_reopen::session_launch(
        saved.clone(),
        true,
        &AppConfig::default(),
    );
    let reopened = reopened.connection_options().unwrap();
    assert_eq!(reopened.host.as_deref(), Some("web.example"));
    assert_eq!(reopened.port, Some(2222));
    let launch = launch_for_tab(&saved, &AppConfig::default());

    assert!(launch.is_restored());
    let options = launch.connection_options().unwrap();
    assert_eq!(options.host.as_deref(), Some("web.example"));
    assert_eq!(options.port, Some(2222));
    assert_eq!(options.profile_id, None);
    assert!(
        launch.quick_connection_target().is_none(),
        "restoring a temporary tab never records another use"
    );
}

fn serial_tab(connection: serde_json::Value) -> Tab {
    serde_json::from_value(serde_json::json!({
        "id": "tab-serial",
        "title": "Console",
        "type": "serial",
        "connection": connection,
    }))
    .expect("saved serial tab")
}

fn serial_profile(port: &str) -> SavedProfile {
    serde_json::from_value(serde_json::json!({
        "id": "console",
        "name": "Console",
        "connection_type": "serial",
        "serial": { "port": port, "baudRate": 9600 },
    }))
    .expect("saved serial profile")
}

#[test]
fn a_restored_serial_tab_reopens_its_saved_profile() {
    let tab = serial_tab(serde_json::json!({
        "type": "serial",
        "profileId": "console",
        "profileName": "Console",
        "serial": { "port": "/dev/ttyOLD" },
    }));

    let launch = launch_for_tab_with_profile_source(&tab, &AppConfig::default(), &|id| {
        Ok((id == "console").then(|| serial_profile("/dev/ttyUSB0")))
    });

    assert!(launch.is_serial());
    assert!(!launch.is_ssh());
    assert!(
        !launch.may_resume_agent(),
        "a serial port has no shell agent to resume"
    );
    let options = launch
        .connection_options()
        .expect("the saved profile opens");
    let serial = options.serial.expect("serial settings");
    assert_eq!(serial.port, "/dev/ttyUSB0");
    assert_eq!(serial.baud_rate, 9600);
}

#[test]
fn a_restored_serial_tab_without_a_profile_opens_its_own_connection() {
    let tab = serial_tab(serde_json::json!({
        "type": "serial",
        "serial": { "port": " /dev/ttyUSB0 ", "baudRate": 57600 },
    }));

    let launch = launch_for_tab_with_profile_source(&tab, &AppConfig::default(), &|_| Ok(None));

    assert!(launch.is_serial());
    let options = launch.connection_options().expect("the saved port opens");
    assert_eq!(options.connection_type.as_deref(), Some("serial"));
    let serial = options.serial.expect("serial settings");
    assert_eq!(serial.port, "/dev/ttyUSB0");
    assert_eq!(serial.baud_rate, 57_600);
}

#[test]
fn a_deleted_saved_serial_connection_falls_back_to_the_tabs_port() {
    let tab = serial_tab(serde_json::json!({
        "type": "serial",
        "profileId": "deleted",
        "serial": { "port": "/dev/ttyUSB9" },
    }));

    let launch = launch_for_tab_with_profile_source(&tab, &AppConfig::default(), &|_| Ok(None));

    assert!(launch.is_serial());
    let options = launch.connection_options().expect("the tab's port opens");
    let serial = options.serial.expect("serial settings");
    assert_eq!(serial.port, "/dev/ttyUSB9");
}

#[test]
fn a_serial_tab_without_a_port_stays_inert() {
    let tab = serial_tab(serde_json::json!({
        "type": "serial",
        "profileId": "deleted",
        "serial": { "port": "   " },
    }));

    let launch = launch_for_tab_with_profile_source(&tab, &AppConfig::default(), &|_| Ok(None));

    assert!(launch.is_restored());
    assert!(!launch.is_serial());
    assert!(
        launch
            .connection_options()
            .expect_err("no port to reopen")
            .contains("no port to reopen")
    );
}

#[test]
fn network_tabs_reach_the_terminal_without_opening_an_ssh_drawer() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use tterm_core::core::session::types::PtyConnectionOptions;
    let runtime = test_runtime();
    let manager = SessionManager::new(Arc::clone(&runtime.services), Default::default());
    for protocol in ["tcp", "telnet"] {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let options = PtyConnectionOptions {
            connection_type: Some(protocol.into()),
            host: Some("127.0.0.1".into()),
            port: Some(listener.local_addr().unwrap().port()),
            ..Default::default()
        };
        let binding = manager.open(protocol, options, WIDE_GRID, CELL);
        binding.enter();
        let attachment = binding.attach().unwrap();
        assert!(binding.sftp_connection().is_none());
        assert!(binding.network_connection().is_some());
        assert!(!binding.is_serial() && !binding.is_ssh());
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut peer = loop {
            if let Ok((peer, _)) = listener.accept() {
                break peer;
            }
            assert!(Instant::now() < deadline, "No socket for {protocol}");
            std::thread::sleep(Duration::from_millis(10));
        };
        peer.set_nonblocking(false).unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        peer.write_all(b"device-ready").unwrap();
        while !compact_text(&attachment.model()).contains("device-ready") {
            assert!(Instant::now() < deadline, "No output for {protocol}");
            std::thread::sleep(Duration::from_millis(10));
        }
        attachment.input()(b"ok\r");
        let expected: &[u8] = if protocol == "telnet" {
            b"ok\r\n"
        } else {
            b"ok\r"
        };
        let mut data = vec![0; expected.len()];
        peer.read_exact(&mut data).unwrap();
        assert_eq!(data, expected);
        binding.leave();
    }
}
