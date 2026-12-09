//! Recognizing the agent a shell command line starts.
//!
//! The temporary hint in the notifications uses this to name an agent as soon
//! as the user runs it, before the agent's hooks report anything.

/// OpenCode subcommands that do not open the TUI, as listed by 2.5.0's --help.
const OPENCODE_HEADLESS: &[&str] = &[
    "run",
    "serve",
    "models",
    "export",
    "import",
    "upgrade",
    "update",
    "uninstall",
    "completion",
    "help",
    "acp",
    "api",
    "debug",
    "auth",
    "mcp",
    "plugin",
    "stats",
    "session",
    "service",
    "reload",
    "machine",
    "pair",
];

/// Codex subcommands that run without the interactive prompt.
const CODEX_HEADLESS: &[&str] = &[
    "exec",
    "review",
    "login",
    "logout",
    "mcp",
    "mcp-server",
    "app-server",
    "completion",
    "update",
    "apply",
    "debug",
    "help",
];

/// Claude Code subcommands that manage the install or run without the prompt.
const CLAUDE_HEADLESS: &[&str] = &[
    "mcp",
    "config",
    "doctor",
    "update",
    "install",
    "setup-token",
    "agents",
    "plugin",
    "auth",
    "login",
    "logout",
    "migrate-installer",
    "rm",
    "add",
    "help",
];

/// Pi subcommands that manage the install or run without the TUI.
const PI_HEADLESS: &[&str] = &[
    "install",
    "remove",
    "uninstall",
    "update",
    "list",
    "config",
    "auth",
    "mcp",
    "help",
];

/// The agents this recognizer knows, by the name their reports give.
const AGENTS: [&str; 4] = ["claude", "codex", "opencode", "pi"];

/// Packages that install each agent, as `npx` or `bunx` names them.
const PACKAGES: [(&str, &str); 6] = [
    ("opencode", "opencode"),
    ("opencode-ai", "opencode"),
    ("@openai/codex", "codex"),
    ("@anthropic-ai/claude-code", "claude"),
    ("@mariozechner/pi-coding-agent", "pi"),
    ("@earendil-works/pi-coding-agent", "pi"),
];

/// Subcommands that do not open each agent's interactive UI.
fn headless_commands(agent: &str) -> &'static [&'static str] {
    match agent {
        "claude" => CLAUDE_HEADLESS,
        "codex" => CODEX_HEADLESS,
        "opencode" => OPENCODE_HEADLESS,
        "pi" => PI_HEADLESS,
        _ => &[],
    }
}

/// Options that make an agent run one prompt and exit instead of opening its UI.
fn headless_flags(agent: &str) -> &'static [&'static str] {
    match agent {
        "claude" => &["-p", "--print"],
        "pi" => &["-p", "--print", "--mode", "--export", "--list-models"],
        _ => &[],
    }
}

/// Options that consume the token after them as their value.
fn value_options(agent: &str) -> &'static [&'static str] {
    match agent {
        "claude" => &["-m", "--model"],
        "codex" => &[
            "-m",
            "--model",
            "-c",
            "--config",
            "-p",
            "--profile",
            "-s",
            "--sandbox",
            "-a",
            "--ask-for-approval",
            "-C",
            "--cd",
            "--add-dir",
        ],
        "opencode" => &["-s", "--session"],
        "pi" => &[
            "-m",
            "--model",
            "--provider",
            "--thinking",
            "--session",
            "--session-id",
            "--fork",
            "--agent-dir",
            "--tui-mode",
        ],
        _ => &[],
    }
}

/// Whether a base name is a package runner.
fn is_wrapper(name: &str) -> bool {
    matches!(
        name,
        "npx" | "npx.exe" | "npx.cmd" | "bunx" | "bunx.exe" | "bunx.cmd"
    )
}

/// The agent an executable base name starts, ignoring a Windows shim suffix.
fn agent_for_executable(name: &str) -> Option<&'static str> {
    let base = name
        .strip_suffix(".exe")
        .or_else(|| name.strip_suffix(".cmd"))
        .unwrap_or(name);
    AGENTS.iter().copied().find(|agent| *agent == base)
}

/// The agent `npx` or `bunx` starts for a package, or for a path to an executable.
fn agent_for_package(token: &str) -> Option<&'static str> {
    if let Some((_, agent)) = PACKAGES.iter().find(|(package, _)| *package == token) {
        return Some(*agent);
    }
    if !token.contains('/') && !token.contains('\\') {
        // `npx opencode` and its Windows shims worked before packages were mapped.
        return (agent_for_executable(token) == Some("opencode")).then_some("opencode");
    }
    agent_for_executable(command_basename(token)?)
}

/// The agent a shell command line starts, if it starts one directly.
///
/// The four agents with a logo are recognized as their executable, or as the
/// package `npx` or `bunx` runs. A command line that a shell could read another
/// way, or an invocation that selects a headless subcommand, returns `None`
/// instead of a guess.
pub fn agent_for_command(command: &str) -> Option<&'static str> {
    let command = command.trim();
    if command.is_empty()
        || command.chars().any(char::is_control)
        || command
            .chars()
            .any(|c| matches!(c, ';' | '&' | '|' | '<' | '>' | '`'))
        || command.contains("$(")
    {
        return None;
    }
    let tokens = command.split_ascii_whitespace().collect::<Vec<_>>();
    if !tokens.iter().copied().all(is_simple_token) {
        return None;
    }
    let mut tokens = tokens.as_slice();
    while let Some((first, rest)) = tokens.split_first() {
        if is_assignment(first) || matches!(*first, "sudo" | "env") {
            tokens = rest;
        } else {
            break;
        }
    }
    let (executable, args) = tokens.split_first()?;
    let executable = command_basename(executable)?;
    if let Some(agent) = agent_for_executable(executable) {
        return is_interactive_arguments(agent, args).then_some(agent);
    }
    if !is_wrapper(executable) {
        return None;
    }
    let (first, rest) = args.split_first()?;
    let rest = match *first {
        "-y" | "--yes" => rest,
        other if other.starts_with('-') => return None,
        _ => args,
    };
    let (package, args) = rest.split_first()?;
    let agent = agent_for_package(package)?;
    is_interactive_arguments(agent, args).then_some(agent)
}

/// Whether the arguments after an agent's name keep it in its interactive UI.
///
/// Each agent's own flags decide the outcome. Unknown switches are accepted
/// because this list is not meant to exhaust a CLI, but known one-shot flags,
/// headless subcommands, missing option values and more than one positional are
/// rejected. A value that looks like a switch is treated as missing.
fn is_interactive_arguments(agent: &str, args: &[&str]) -> bool {
    let values = value_options(agent);
    let headless_flags = headless_flags(agent);
    let headless_commands = headless_commands(agent);
    let mut positionals = 0usize;
    let mut first_positional = None;
    let mut index = 0;
    while let Some(&token) = args.get(index) {
        let (name, inline_value) = match token.split_once('=') {
            Some((name, value)) if name.starts_with('-') => (name, Some(value)),
            _ => (token, None),
        };
        if is_help_or_version(token) || is_help_or_version(name) {
            return false;
        }
        if headless_flags.contains(&name) {
            return false;
        }
        if values.contains(&name) {
            match inline_value {
                Some(value) => {
                    if value.is_empty() || value.starts_with('-') {
                        return false;
                    }
                }
                None => {
                    let Some(&value) = args.get(index + 1) else {
                        return false;
                    };
                    if value.starts_with('-') {
                        return false;
                    }
                    index += 1;
                }
            }
            index += 1;
            continue;
        }
        if !token.starts_with('-') {
            positionals += 1;
            if positionals > 1 {
                return false;
            }
            first_positional.get_or_insert(token);
        }
        index += 1;
    }
    !first_positional.is_some_and(|first| headless_commands.contains(&first))
}

/// Whether a token asks for help or the version, which never opens the TUI.
fn is_help_or_version(token: &str) -> bool {
    matches!(token, "-h" | "--help" | "-v" | "-V" | "--version")
}

/// Whether a token is plain enough for this recognizer to read literally.
///
/// Quotes join tokens in a shell, so they are never accepted here.
fn is_simple_token(token: &str) -> bool {
    !token.is_empty()
        && !token.contains(['\'', '"'])
        && (!token.contains('\\') || is_simple_windows_path(token))
}

/// Whether a token is a Windows path whose backslashes only separate segments.
///
/// Only a UNC prefix may double a backslash; a bare or trailing one joins or
/// escapes. A UNC path also needs both a server and a share, a drive path needs
/// the backslash after the colon, and a dot-relative path needs its dot prefix.
fn is_simple_windows_path(token: &str) -> bool {
    let (body, minimum_segments) = if let Some(body) = token.strip_prefix("\\\\") {
        (body, 2)
    } else if let Some(body) = token
        .strip_prefix(".\\")
        .or_else(|| token.strip_prefix("..\\"))
    {
        (body, 1)
    } else if let Some(body) = drive_path_body(token) {
        (body, 1)
    } else {
        return false;
    };
    let mut segments = 0;
    for segment in body.split('\\') {
        if segment.is_empty() || !segment.chars().all(is_path_char) {
            return false;
        }
        segments += 1;
    }
    segments >= minimum_segments
}

/// The part after `X:\` when a token starts with a drive letter and a backslash.
fn drive_path_body(token: &str) -> Option<&str> {
    let mut chars = token.chars();
    if !chars.next()?.is_ascii_alphabetic() || chars.next()? != ':' {
        return None;
    }
    token[2..].strip_prefix('\\')
}

/// Whether a character can sit beside a separator in a path read literally.
///
/// Metacharacters and glob characters are out: a backslash before one escapes it.
fn is_path_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '~' | '+' | '@' | '%' | ':')
}

/// Whether a token assigns a POSIX environment variable.
fn is_assignment(token: &str) -> bool {
    let Some((name, _)) = token.split_once('=') else {
        return false;
    };
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The last path segment of an executable token on either separator.
fn command_basename(token: &str) -> Option<&str> {
    token
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty() && !name.starts_with('-'))
}

#[cfg(test)]
mod tests {
    use super::agent_for_command;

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
    const SHARED_MATRIX: &str = include_str!("../../../src/lib/agentCommand.fixtures.json");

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
}
