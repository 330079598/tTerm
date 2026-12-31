use super::{
    CommandSpec, TabLaunch, join_arguments, local_options, select_saved_profile_by_id,
    select_saved_profile_by_name, select_saved_profile_from_cli,
};
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::profiles::launch::{SavedProfileLaunch, SavedProfileSummary};
use tterm_core::profiles::types::SavedProfile;
use tterm_core::serial::settings::default_serial_options;
use tterm_core::workspace::tab::{Tab, TabType};

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|arg| arg.to_string()).collect()
}

#[test]
fn the_command_line_picks_a_local_shell_a_program_or_a_saved_profile() {
    assert_eq!(CommandSpec::from_args(&[]), Ok(CommandSpec::Shell));
    assert_eq!(
        CommandSpec::from_args(&args(&["--ssh", "Production"])),
        Ok(CommandSpec::SshProfile {
            selector: "Production".to_string()
        })
    );
    assert_eq!(
        CommandSpec::from_args(&args(&["--exec", "vim", "notes.txt"])),
        Ok(CommandSpec::Program {
            program: "vim".to_string(),
            args: args(&["notes.txt"]),
        })
    );
    assert!(CommandSpec::from_args(&args(&["--ssh"])).is_err());
    assert!(CommandSpec::from_args(&args(&["--ssh", "one", "extra"])).is_err());
    assert!(CommandSpec::from_args(&args(&["--exec"])).is_err());
    assert!(CommandSpec::from_args(&args(&["--unknown"])).is_err());
}

#[test]
fn positional_folders_keep_their_order_and_spaces() {
    let cwd = std::env::temp_dir();
    let command = CommandSpec::from_args_in(
        &args(&["first folder", "two words", ".", "--", "-dash", "--"]),
        &cwd,
    )
    .expect("folder arguments");
    assert!(command.uses_saved_workspace());
    let CommandSpec::Folders(dirs) = command else {
        panic!("folder arguments open folders");
    };
    let paths: Vec<_> = dirs
        .iter()
        .map(|dir| std::path::PathBuf::from(dir.path()))
        .collect();
    let base = std::path::absolute(&cwd).expect("absolute directory");
    assert_eq!(
        paths,
        [
            base.join("first folder"),
            base.join("two words"),
            base.clone(),
            base.join("-dash"),
            base.join("--"),
        ]
    );
    assert!(dirs[2].exists());
}

#[test]
fn positional_launches_reject_unknown_options() {
    let cwd = std::env::temp_dir();
    assert!(CommandSpec::from_args_in(&args(&["--unknown"]), &cwd).is_err());
    assert!(CommandSpec::from_args_in(&args(&["-x"]), &cwd).is_err());
    assert!(CommandSpec::from_args_in(&args(&["folder", "-x"]), &cwd).is_err());
    assert!(CommandSpec::from_args_in(&args(&["-x", "--", "folder"]), &cwd).is_err());
    assert_eq!(
        CommandSpec::from_args_in(&args(&["--"]), &cwd),
        Ok(CommandSpec::Shell)
    );
}

#[test]
fn explicit_modes_stay_strict_and_do_not_take_folders() {
    let cwd = std::env::temp_dir();
    assert!(CommandSpec::from_args_in(&args(&["--ssh", "one", "folder"]), &cwd).is_err());
    assert!(CommandSpec::from_args_in(&args(&["--ssh", ""]), &cwd).is_err());
    assert_eq!(
        CommandSpec::from_args_in(&args(&["--exec", "prog", "--flag", "folder"]), &cwd),
        Ok(CommandSpec::Program {
            program: "prog".to_string(),
            args: args(&["--flag", "folder"]),
        })
    );
    assert!(
        !CommandSpec::Program {
            program: "prog".to_string(),
            args: Vec::new(),
        }
        .uses_saved_workspace()
    );
}

#[cfg(target_os = "windows")]
#[test]
fn a_quoted_drive_root_resolves_as_a_folder() {
    let cwd = std::env::temp_dir();
    let drive = cwd.to_string_lossy()[..2].to_string();
    let quoted = format!("{drive}\"");
    let command = CommandSpec::from_args_in(&args(&[&quoted]), &cwd).expect("quoted drive root");
    let CommandSpec::Folders(dirs) = command else {
        panic!("the drive root is a folder");
    };
    assert_eq!(dirs[0].path(), format!("{drive}\\"));
    assert!(dirs[0].exists());
}

#[test]
fn program_arguments_are_quoted_for_the_core_custom_shell_parser() {
    let joined = join_arguments(&args(&["one", "two words"])).expect("join arguments");
    if cfg!(windows) {
        assert_eq!(joined, r#"one "two words""#);
    } else {
        assert_eq!(joined, "'one' 'two words'");
    }
}

#[test]
fn local_options_use_the_core_auto_or_custom_shell_path() {
    let shell = CommandSpec::Shell
        .connection_options()
        .expect("local shell options");
    assert_eq!(shell.connection_type.as_deref(), Some("terminal"));
    assert_eq!(shell.terminal_shell.as_deref(), Some("auto"));

    let program = CommandSpec::Program {
        program: "vim".to_string(),
        args: args(&["two words"]),
    }
    .connection_options()
    .expect("program options");
    assert_eq!(program.terminal_shell_custom_path.as_deref(), Some("vim"));
    assert!(
        program
            .terminal_shell_custom_args
            .as_deref()
            .is_some_and(|value| value.contains("two words"))
    );
}

#[test]
fn local_options_leave_the_session_log_policy_to_the_config() {
    // `None` is `SessionLogPolicy::Default`, so a shell started from the
    // command line follows the user's logging setting instead of pinning
    // logging off for every such tab.
    let shell = local_options(None, &[]).expect("local shell options");
    assert_eq!(shell.session_log, None);

    let program =
        local_options(Some(&"vim".to_string()), &args(&["notes.txt"])).expect("program options");
    assert_eq!(program.session_log, None);
}

#[test]
fn saved_profiles_are_selected_by_id_before_name() {
    let profile = |id: &str, name: &str| -> SavedProfile {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": name, "connection_type": "ssh",
            "host": "example.com", "username": "user"
        }))
        .expect("profile")
    };
    let profiles = vec![profile("prod", "Production"), profile("other", "prod")];

    assert_eq!(
        select_saved_profile_from_cli("prod", &profiles)
            .expect("id")
            .name,
        "Production"
    );
    assert_eq!(
        select_saved_profile_from_cli("production", &profiles)
            .expect("case-insensitive name")
            .id,
        "prod"
    );
}

#[test]
fn ambiguous_saved_profile_names_are_rejected() {
    let profile = |id: &str| -> SavedProfile {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": "Production", "connection_type": "ssh",
            "host": "example.com", "username": "user"
        }))
        .expect("profile")
    };
    let profiles = vec![profile("one"), profile("two")];
    assert!(select_saved_profile_from_cli("production", &profiles).is_err());
    assert!(select_saved_profile_by_name("Production", &profiles).is_err());
}

#[test]
fn exact_ids_and_legacy_names_never_borrow_each_others_lookup() {
    let profile = |id: &str, name: &str| -> SavedProfile {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": name, "connection_type": "ssh",
            "host": "example.com", "username": "user"
        }))
        .expect("profile")
    };
    let profiles = vec![profile("prod", "Production"), profile("other", "prod")];

    assert_eq!(
        select_saved_profile_by_id("prod", &profiles)
            .expect("exact id")
            .name,
        "Production"
    );
    assert_eq!(
        select_saved_profile_by_name("prod", &profiles)
            .expect("name-only legacy tab")
            .id,
        "other"
    );
    assert!(select_saved_profile_by_id("Production", &profiles).is_err());
}

fn serial_connection(port: &str) -> PtyConnectionOptions {
    let mut serial = default_serial_options();
    serial.port = port.to_string();
    PtyConnectionOptions {
        connection_type: Some("serial".to_string()),
        serial: Some(serial),
        ..PtyConnectionOptions::default()
    }
}

fn serial_summary() -> SavedProfileSummary {
    SavedProfileSummary {
        id: "console".to_string(),
        name: "Console".to_string(),
        connection_type: "serial".to_string(),
        distro: None,
        username: None,
        host: None,
        port: None,
        group_path: None,
        auth_method: None,
        use_jump_host: None,
        jump_hosts: Vec::new(),
        serial_port: Some("/dev/ttyUSB0".to_string()),
        serial_summary: Some("115200 8N1".to_string()),
    }
}

#[test]
fn a_saved_serial_profile_is_a_serial_launch_without_agent_resume() {
    let launch = TabLaunch::saved_profile(
        "tab-1",
        SavedProfileLaunch {
            summary: serial_summary(),
            connection: serial_connection("/dev/ttyUSB0"),
            saved_tab: Tab::new("tab-1", "Console", TabType::Serial),
        },
    );

    assert!(launch.is_serial());
    assert!(!launch.is_ssh());
    assert!(
        !launch.may_resume_agent(),
        "a serial port has no shell agent to resume"
    );
    assert_eq!(launch.search_kind(), "serial");
    assert_eq!(
        launch
            .connection_options()
            .expect("the saved connection opens")
            .serial
            .map(|serial| serial.port),
        Some("/dev/ttyUSB0".to_string())
    );
}

#[test]
fn a_restored_serial_tab_is_a_serial_launch_that_credits_its_profile() {
    let mut connection = serial_connection("/dev/ttyUSB1");
    connection.profile_id = Some("console".to_string());
    let launch = TabLaunch::serial(Tab::new("tab-2", "Console", TabType::Serial), connection);

    assert!(launch.is_serial());
    assert!(launch.is_restored());
    assert!(!launch.may_resume_agent());
    let options = launch.connection_options().expect("the saved port opens");
    assert_eq!(
        launch.saved_profile_id(&options).as_deref(),
        Some("console")
    );
}
