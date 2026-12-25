use std::collections::BTreeMap;

use super::{agent_for_command, agent_for_command_with_custom};
use crate::agents::custom::CustomAgent;

fn accepts(commands: &[&str]) {
    for command in commands {
        assert_eq!(agent_for_command(command), Some("opencode"), "{command}");
    }
}

fn rejects(commands: &[&str]) {
    for command in commands {
        assert_eq!(agent_for_command(command), None, "{command}");
    }
}

#[test]
fn accepts_the_opencode_executable_and_paths() {
    accepts(&[
        "opencode",
        "opencode.exe",
        "  opencode  ",
        "./opencode",
        "../bin/opencode",
        "/usr/local/bin/opencode",
        "/opt/opencode/bin/opencode.exe",
        r"C:\tools\opencode.exe",
        r".\bin\opencode",
        r"..\bin\opencode.exe",
        r"\\server\share\opencode.exe",
    ]);
}

#[test]
fn accepts_tui_options_and_one_directory() {
    accepts(&[
        "opencode --continue",
        "opencode -c",
        "opencode --standalone",
        "opencode --model=fast",
        "opencode --",
        "opencode /tmp/project",
        "opencode ./project",
        "opencode ../project",
        "opencode project",
        "opencode ./session",
        "opencode --model fast",
        "opencode C:/tools/project",
        r"opencode C:\tools\project",
        r"opencode \\server\share\project",
        "opencode --continue /tmp/project",
        "opencode -s abc-123",
        "opencode --session abc-123",
        "opencode --session=abc-123",
        "opencode -s abc-123 /tmp/project",
        "opencode /tmp/project -s abc-123",
    ]);
}

#[test]
fn strips_assignments_and_bare_prefixes() {
    accepts(&[
        "FOO=1 opencode",
        "FOO=bar BAZ=qux opencode",
        "PATH=/usr/local/bin:/usr/bin opencode",
        "sudo opencode",
        "sudo FOO=1 env BAR=2 opencode",
        "env opencode",
        "env FOO=1 sudo opencode",
        "sudo env sudo env opencode",
        "FOO=1 opencode --continue",
        r"sudo C:\tools\opencode.exe",
        r"env ..\bin\opencode",
    ]);
    rejects(&["sudo", "env", "FOO=1"]);
    rejects(&[
        "sudo -E opencode",
        "env -i opencode",
        "sudo --preserve-env opencode",
    ]);
}

#[test]
fn accepts_npx_and_bunx_wrappers() {
    accepts(&[
        "npx opencode",
        "npx -y opencode",
        "npx --yes opencode",
        "npx -y opencode --continue",
        "npx opencode --standalone",
        "npx opencode /tmp/project",
        "bunx opencode /tmp/project",
        "npx -y opencode -s abc-123",
        "npx --yes opencode --session=abc-123",
        "npx.exe opencode",
        "npx.cmd opencode",
        "bunx opencode",
        "bunx -y opencode",
        "bunx --yes opencode.exe",
        "bunx.exe opencode",
        "bunx.cmd opencode",
        "/usr/local/bin/npx -y /usr/local/bin/opencode",
        "sudo env npx --yes /opt/bin/opencode.exe --continue",
        r"C:\tools\npx.cmd C:\tools\opencode.exe",
        r"C:\tools\npx.cmd -y C:\tools\opencode.exe",
        r".\bin\npx --yes ..\bin\opencode.exe",
        r"\\server\share\npx.cmd \\server\share\opencode.exe",
        r"C:\tools\bunx.exe -y C:\tools\opencode.exe --model=fast",
        r"C:\tools\npx.cmd C:\tools\opencode.exe C:\tools\project",
    ]);
}

#[test]
fn rejects_headless_subcommands() {
    rejects(&[
        "opencode run",
        "opencode serve",
        "opencode models",
        "opencode export",
        "opencode import",
        "opencode upgrade",
        "opencode uninstall",
        "opencode completion",
        "opencode help",
        "opencode update",
        "opencode acp",
        "opencode api",
        "opencode debug",
        "opencode auth",
        "opencode mcp",
        "opencode plugin",
        "opencode stats",
        "opencode session",
        "opencode service",
        "opencode reload",
        "opencode machine",
        "opencode pair",
        "opencode --continue run",
        "opencode -s abc-123 serve",
        "npx opencode run",
        "npx -y opencode run",
        "bunx opencode models",
        "npx opencode auth",
        r"C:\tools\opencode.exe run",
        r"C:\tools\npx.cmd C:\tools\opencode.exe run",
    ]);
}

#[test]
fn rejects_more_than_one_directory() {
    rejects(&[
        "opencode /tmp/a /tmp/b",
        "opencode /tmp/a --continue /tmp/b",
        "opencode /tmp/a -s abc-123 /tmp/b",
        r"opencode C:\a C:\b",
        "npx -y opencode /tmp/a /tmp/b",
    ]);
}

#[test]
fn rejects_help_version_and_missing_session_values() {
    rejects(&[
        "opencode --help",
        "opencode -h",
        "opencode -v",
        "opencode --version",
        "opencode /tmp/project --help",
        "opencode -s abc-123 --version",
        "opencode -s --help",
        "npx -y opencode --help",
        "bunx opencode -v",
        r"C:\tools\opencode.exe -h",
        "opencode -s",
        "opencode --session",
        "opencode /tmp/project -s",
        "opencode --continue --session",
        "npx -y opencode -s",
    ]);
}

#[test]
fn rejects_unknown_wrapper_preflags_and_bare_wrappers() {
    rejects(&[
        "npx -p opencode",
        "npx --package opencode opencode",
        "npx -y -p opencode",
        "npx --yes --yes opencode",
        "bunx --bun opencode",
        "npx -- opencode",
        "npx",
        "npx -y",
        r"C:\tools\npx.cmd",
        r"C:\tools\npx.cmd -p C:\tools\opencode.exe",
        r"C:\tools\npx.cmd C:\tools\notopencode.exe",
    ]);
}

#[test]
fn rejects_shell_operators() {
    rejects(&[
        "opencode; rm -rf /",
        "opencode && opencode",
        "opencode &",
        "opencode | cat",
        "opencode > out",
        "opencode < in",
        "opencode `id`",
        "opencode $(id)",
    ]);
}

#[test]
fn rejects_newlines_controls_quotes_and_escapes() {
    rejects(&[
        "opencode\nopencode",
        "opencode\r--help",
        "opencode\t--help",
        "opencode\u{7}",
        "opencode \"--help\"",
        "opencode '--help'",
        "opencode \\--help",
        "FOO=\"bar\" opencode",
        "opencode --model=\"fast\"",
    ]);
}

#[test]
fn rejects_windows_path_escapes() {
    rejects(&[
        "opencode --help\\",
        "C:\\tools\\opencode.exe --help\\",
        "opencode\\ --help",
        "C:\\tools\\opencode.exe\\ --help",
        r"opencode \--help",
        r"opencode \\--help",
        "C:\\\\tools\\\\opencode.exe",
        r"\tools\opencode.exe",
        r"\\\server\share\opencode.exe",
        r"\\server\share\\opencode.exe",
        "\\\\server\\share\\",
        r"C:\tools\op*code.exe",
        r"C:\tools\opencode.exe --glob=*\fast",
        r"C:\tools\opencode.exe --path=C:\x\",
        r"C:\tools\npx.cmd \--help",
        r"C:\tools\npx.cmd C:\tools\opencode.exe\",
        r#"C:\tools\opencode.exe "--help""#,
    ]);
}

#[test]
fn rejects_echo_and_script_arguments() {
    rejects(&[
        "echo opencode",
        "echo 'opencode'",
        "script -q opencode",
        "script -c opencode /dev/null",
    ]);
}

/// The command matrix the TypeScript test reads too.
const SHARED_MATRIX: &str = include_str!("../../../tests/fixtures/agent_command.json");

#[derive(serde::Deserialize)]
struct SharedMatrix {
    accepted: Vec<SharedAccepted>,
    rejected: Vec<String>,
}

#[derive(serde::Deserialize)]
struct SharedAccepted {
    command: String,
    agent: String,
}

#[test]
fn matches_the_shared_command_matrix() {
    let matrix: SharedMatrix =
        serde_json::from_str(SHARED_MATRIX).expect("shared command matrix parses");
    for case in &matrix.accepted {
        assert_eq!(
            agent_for_command(&case.command),
            Some(case.agent.as_str()),
            "{}",
            case.command
        );
    }
    for command in &matrix.rejected {
        assert_eq!(agent_for_command(command), None, "{command}");
    }
}

fn custom_agent(id: &str, executable: &str) -> CustomAgent {
    serde_json::from_value(serde_json::json!({
        "id": id,
        "displayName": "Custom Agent",
        "executables": [executable],
        "packages": ["@scope/custom"],
        "headlessSubcommands": ["run"],
        "headlessFlags": ["-p"],
        "valueOptions": ["--model"]
    }))
    .expect("custom agent")
}

#[test]
fn no_longer_treats_aider_gemini_or_cursor_as_builtins() {
    for command in [
        "aider",
        "aider.exe",
        "aider --model gpt",
        "aider -m hello",
        "aider --message hello",
        "aider --message-file prompt.txt",
        "aider --model",
        "aider --help",
        "gemini",
        "gemini --model pro",
        "npx @google/gemini-cli",
        "cursor-agent",
        "cursor-agent --model fast",
    ] {
        assert_eq!(agent_for_command(command), None, "{command}");
    }
}

#[test]
fn recognizes_antigravity_cli_and_rejects_headless_invocations() {
    for command in [
        "agy",
        "agy.exe",
        "C:\\tools\\agy.cmd",
        "agy --continue",
        "agy --model gemini-4-neon",
        "agy --conversation abc-123",
        "agy --mode plan",
        "agy --effort high",
    ] {
        assert_eq!(agent_for_command(command), Some("agy"), "{command}");
    }
    for command in [
        "agy -p hi",
        "agy --print hi",
        "agy --prompt hi",
        "agy login",
        "agy models",
        "agy acp",
        "agy --help",
        "agy --model",
        "agy --conversation",
        "agy -i",
    ] {
        assert_eq!(agent_for_command(command), None, "{command}");
    }
}

#[test]
fn recognizes_custom_agents_by_executable_path_and_wrapper() {
    let mut custom = BTreeMap::new();
    let agent = custom_agent("my-agent", "my-agent");
    custom.insert(agent.id.clone(), agent);
    for command in [
        "my-agent",
        "my-agent.exe",
        "my-agent.cmd",
        "./bin/my-agent",
        "C:\\tools\\my-agent.exe",
        "npx @scope/custom",
        "bunx -y @scope/custom",
        "npx -y /usr/local/bin/my-agent",
        "my-agent --model fast",
        "my-agent project",
    ] {
        assert_eq!(
            agent_for_command_with_custom(command, &custom),
            Some("my-agent".to_string()),
            "{command}"
        );
    }
    for command in [
        "my-agent -p hello",
        "my-agent run",
        "my-agent --help",
        "my-agent --model",
        "my-agent a b",
        "my-agent; rm -rf /",
        "echo my-agent",
        "my-agent \"--help\"",
        "npx -p @scope/custom",
    ] {
        assert_eq!(
            agent_for_command_with_custom(command, &custom),
            None,
            "{command}"
        );
    }
}

#[test]
fn custom_recognition_accepts_a_configured_path_and_windows_shim() {
    let mut custom = BTreeMap::new();
    let agent = custom_agent("other-agent", r"C:\tools\other-agent.exe");
    custom.insert(agent.id.clone(), agent);
    for command in ["other-agent", "other-agent.cmd", "/bin/other-agent"] {
        assert_eq!(
            agent_for_command_with_custom(command, &custom),
            Some("other-agent".to_string()),
            "{command}"
        );
    }
}

#[test]
fn builtins_win_over_custom_agents_and_empty_maps_change_nothing() {
    let mut custom = BTreeMap::new();
    let agent = custom_agent("my-agent", "my-agent");
    custom.insert(agent.id.clone(), agent);
    assert_eq!(
        agent_for_command_with_custom("claude", &custom),
        Some("claude".to_string())
    );
    assert_eq!(
        agent_for_command_with_custom("unknown", &BTreeMap::new()),
        None
    );
}
