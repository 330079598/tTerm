use super::*;

fn command_for(agent: &str, transport: &HookTransport, process: &str, state: &str) -> String {
    command(agent, transport, process, state).expect("valid hook command")
}

#[cfg(all(test, unix))]
fn claude_command(state: &str) -> String {
    command_for("claude", &HookTransport::ClaudeTerminalSequence, "", state)
}

#[cfg(all(test, unix))]
fn codex_command(state: &str) -> String {
    command_for("codex", &HookTransport::PosixTtyWalk, "codex", state)
}

#[cfg(all(test, unix))]
fn script(command: &str) -> String {
    let escaped = command
        .strip_prefix("sh -c \"")
        .unwrap()
        .strip_suffix('"')
        .unwrap();
    let mut chars = escaped.chars();
    let mut script = String::new();
    while let Some(c) = chars.next() {
        script.push(if c == '\\' { chars.next().unwrap() } else { c });
    }
    script
}

#[cfg(all(test, unix))]
#[test]
fn hook_is_one_quoted_posix_script() {
    for command in [
        codex_command("waiting"),
        command_for("agy", &HookTransport::PosixTtyWalkJsonStdout, "agy", "done"),
        command_for("my-agent", &HookTransport::DirectTty, "", "processing"),
    ] {
        let status = std::process::Command::new("sh")
            .args(["-n", "-c", &script(&command)])
            .status()
            .unwrap();
        assert!(status.success());
    }
}

#[cfg(all(test, unix))]
fn run_hook_with(
    agent: &str,
    transport: &HookTransport,
    process_name: &str,
    state: &str,
    stdin: &str,
    table: &str,
) -> (Vec<(String, String)>, String) {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;

    let dir = std::env::temp_dir().join(format!("tterm-agent-hook-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    // `/dev/../<dir>/<name>` is the file.
    let tty = format!("..{}", dir.display());
    let me = std::process::id();
    let table = table.replace("ME", &me.to_string()).replace("TTY", &tty);
    std::fs::write(dir.join("table"), table).unwrap();
    let ps = dir.join("ps");
    std::fs::write(
        &ps,
        format!("#!/bin/sh\ncat '{}'\n", dir.join("table").display()),
    )
    .unwrap();
    std::fs::set_permissions(&ps, std::fs::Permissions::from_mode(0o755)).unwrap();

    let command = command_for(agent, transport, process_name, state);
    let mut child = std::process::Command::new("sh")
        .args(["-c", &script(&command)])
        .env(
            "PATH",
            format!("{}:{}", dir.display(), std::env::var("PATH").unwrap()),
        )
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());

    let mut written: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.starts_with("tty"))
        .map(|name| {
            let text = std::fs::read_to_string(dir.join(&name)).unwrap();
            (name, text)
        })
        .collect();
    written.sort();
    std::fs::remove_dir_all(&dir).unwrap();
    (written, String::from_utf8(output.stdout).unwrap())
}

#[cfg(all(test, unix))]
fn run_hook(state: &str, stdin: &str, table: &str) -> Vec<(String, String)> {
    run_hook_with(
        "codex",
        &HookTransport::PosixTtyWalk,
        "codex",
        state,
        stdin,
        table,
    )
    .0
}

#[cfg(all(test, unix))]
const INPUT: &str = r#"{"session_id":"01a12490-4b68-76d0","turn_id":"t","tool_input":{"command":"echo \"session_id\":\"x\""}}"#;

#[cfg(all(test, unix))]
#[test]
fn hook_writes_to_the_codex_it_runs_under() {
    let table = "ME 500 ?? zsh\n\
                 500 400 TTY/ttyA codex\n\
                 400 300 TTY/ttyA zsh\n\
                 300 1 ?? tmux\n\
                 600 1 TTY/ttyB /opt/homebrew/bin/codex\n";
    assert_eq!(
        run_hook("done", INPUT, table),
        [(
            "ttyA".to_string(),
            "\u{1b}Ptmux;\u{1b}\u{1b}]777;tterm-agent;codex;done;01a12490-4b68-76d0;direct;\u{7}\u{1b}\\"
                .to_string()
        )]
    );
}

#[cfg(all(test, unix))]
#[test]
fn hook_under_the_shared_server_writes_to_every_codex_with_the_session() {
    let table = "ME 700 ?? zsh\n\
                 700 1 ?? /Users/me/.codex/packages/bin/codex\n\
                 500 400 TTY/ttyA codex\n\
                 400 300 TTY/ttyA -zsh\n\
                 300 1 ?? tmux: server\n\
                 600 1 TTY/ttyB /opt/homebrew/bin/codex\n\
                 610 1 TTY/ttyB codex\n\
                 800 1 TTY/ttyC zsh\n\
                 900 1 ? Codex (Service)\n";
    let report = "\u{1b}]777;tterm-agent;codex;processing;01a12490-4b68-76d0;broadcast;\u{7}";
    assert_eq!(
        run_hook("processing", INPUT, table),
        [
            (
                "ttyA".to_string(),
                format!("\u{1b}Ptmux;\u{1b}{report}\u{1b}\\")
            ),
            ("ttyB".to_string(), report.to_string()),
        ]
    );
    assert_eq!(run_hook("processing", "{}", table), []);
}

#[cfg(all(test, unix))]
#[test]
fn hook_under_a_server_started_by_a_codex_writes_to_every_codex() {
    let table = "ME 700 ?? zsh\n\
                 700 600 ?? /Users/me/.codex/packages/app-server-daemon/bin/codex\n\
                 600 550 TTY/ttyB codex\n\
                 550 1 TTY/ttyB -zsh\n\
                 500 450 TTY/ttyA codex\n\
                 450 1 TTY/ttyA -zsh\n";
    let report = "\u{1b}]777;tterm-agent;codex;done;01a12490-4b68-76d0;broadcast;\u{7}";
    assert_eq!(
        run_hook("done", INPUT, table),
        [
            ("ttyA".to_string(), report.to_string()),
            ("ttyB".to_string(), report.to_string()),
        ]
    );
}

#[cfg(all(test, unix))]
#[test]
fn json_stdout_transport_prints_an_empty_object_for_strict_hosts() {
    let table = "ME 500 ?? zsh\n\
                 500 400 TTY/ttyA agy\n\
                 400 1 TTY/ttyA zsh\n";
    let (written, stdout) = run_hook_with(
        "agy",
        &HookTransport::PosixTtyWalkJsonStdout,
        "agy",
        "done",
        INPUT,
        table,
    );
    assert_eq!(stdout, "{}");
    assert_eq!(
        written,
        [(
            "ttyA".to_string(),
            "\u{1b}]777;tterm-agent;agy;done;01a12490-4b68-76d0;direct;\u{7}".to_string()
        )]
    );
}

#[cfg(all(test, unix))]
#[test]
fn hook_prints_the_json_claude_code_expects() {
    let output = std::process::Command::new("sh")
        .arg("-c")
        .arg(claude_command("waiting"))
        .stdin(std::process::Stdio::piped())
        .output()
        .unwrap();
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        value["terminalSequence"],
        "\u{1b}]777;tterm-agent;claude;waiting\u{7}"
    );
}

#[cfg(all(test, unix))]
#[test]
fn hook_includes_a_valid_session_id_and_discards_shell_text() {
    use std::io::Write;
    let mut child = std::process::Command::new("sh")
        .arg("-c")
        .arg(claude_command("processing"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(br#"{"session_id":"abc-123; rm -rf ~","cwd":"/safe"}"#)
        .unwrap();
    let output = child.wait_with_output().unwrap();
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        value["terminalSequence"],
        "\u{1b}]777;tterm-agent;claude;processing\u{7}"
    );
}

#[test]
fn direct_tty_wraps_reports_for_tmux() {
    let command = command_for("my-agent", &HookTransport::DirectTty, "", "done");
    assert!(command.contains("/dev/tty"));
    assert!(command.contains("$TMUX"));
    assert!(command.contains("Ptmux;"));
    assert!(command.contains("777;tterm-agent;"));
}

#[test]
fn validates_ids_states_and_process_names() {
    assert!(command("Bad", &HookTransport::DirectTty, "", "done").is_err());
    assert!(command("claude", &HookTransport::DirectTty, "", "sleeping").is_err());
    assert!(command("codex", &HookTransport::PosixTtyWalk, "bad\\name", "done").is_err());
    assert!(command("codex", &HookTransport::PosixTtyWalk, "bad'name", "done").is_err());
}

#[test]
fn protocol_snippet_lists_every_state_both_channels_and_tmux() {
    let snippet = protocol_snippet("my-agent");
    for state in AGENT_REPORT_STATES {
        assert!(snippet.contains(state), "{state}");
    }
    assert!(snippet.contains("Ptmux;"));
    assert!(snippet.contains("--agent-report my-agent"));
    assert!(snippet.contains("\\033]777;tterm-agent;my-agent;"));
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::super::super::json::Json;
    use super::super::*;
    use crate::agents::integration::registry::Integration;
    use crate::agents::integration::registry::find_spec;
    use std::collections::BTreeMap;

    #[test]
    fn hook_on_windows_runs_tterm_itself() {
        let spec = find_spec("codex", &BTreeMap::new()).unwrap();
        let Integration::Hooks(hooks) = spec.integration else {
            panic!()
        };
        let preview = hooks.preview().unwrap();
        let Some(Json::Object(events)) = preview.get("hooks") else {
            panic!()
        };
        let Some(Json::Array(groups)) = events.get("PermissionRequest") else {
            panic!()
        };
        let Json::Object(group) = &groups[0] else {
            panic!()
        };
        let Some(Json::Array(handlers)) = group.get("hooks") else {
            panic!()
        };
        let Json::Object(handler) = &handlers[0] else {
            panic!()
        };
        let exe = std::env::current_exe().unwrap();
        assert_eq!(
            handler.get("commandWindows").and_then(Json::as_str),
            Some(format!("{} --agent-report codex waiting", exe.display()).as_str())
        );
    }

    #[test]
    fn hook_path_never_needs_quotes() {
        assert!(is_cmd_word(r"C:\Users\张三\AppData\Local\tTerm\tTerm.exe"));
        assert!(!is_cmd_word(r"C:\Program Files\tTerm\tTerm.exe"));
        assert!(!is_cmd_word(r#""C:\tTerm\tTerm.exe""#));
        assert!(!is_cmd_word(r"C:\A&B\tTerm.exe"));
        assert!(!is_cmd_word(r"C:\%PATH%\tTerm.exe"));
    }

    #[test]
    fn cmd_runs_the_hook_as_codex_starts_it() {
        let id = std::process::id();
        for name in [format!("tterm-hook-{id}"), format!("tterm hook {id}")] {
            let dir = std::env::temp_dir().join(name);
            std::fs::create_dir_all(&dir).unwrap();
            let exe = dir.join("tTerm.cmd");
            std::fs::write(&exe, "@echo %*\r\n").unwrap();
            let output = report_command(&exe, "codex", "waiting").map(|command| {
                std::process::Command::new("cmd")
                    .arg("/C")
                    .arg(command)
                    .output()
                    .unwrap()
            });
            std::fs::remove_dir_all(&dir).unwrap();
            let Some(output) = output else {
                continue;
            };
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(
                String::from_utf8_lossy(&output.stdout).trim(),
                "--agent-report codex waiting"
            );
        }
    }
}
