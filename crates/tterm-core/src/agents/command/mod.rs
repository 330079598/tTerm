//! Recognizing the agent a shell command line starts.
//!
//! The temporary hint in the notifications uses this to name an agent as soon
//! as the user runs it, before the agent's hooks report anything.

use std::collections::BTreeMap;

use crate::agents::custom::CustomAgent;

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

/// Antigravity CLI subcommands that manage the install or run without the TUI.
const AGY_HEADLESS: &[&str] = &[
    "acp",
    "agents",
    "agent",
    "changelog",
    "conversations",
    "help",
    "install",
    "login",
    "logout",
    "mcp",
    "mic-serve",
    "models",
    "plugin",
    "plugins",
    "remote-control",
    "update",
];

/// The agents this recognizer knows, by the name their reports give.
const AGENTS: [&str; 5] = ["claude", "codex", "opencode", "pi", "agy"];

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
        "agy" => AGY_HEADLESS,
        _ => &[],
    }
}

/// Options that make an agent run one prompt and exit instead of opening its UI.
fn headless_flags(agent: &str) -> &'static [&'static str] {
    match agent {
        "claude" => &["-p", "--print"],
        "pi" => &["-p", "--print", "--mode", "--export", "--list-models"],
        "agy" => &["-p", "--print", "--prompt"],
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
        "agy" => &[
            "--mode",
            "--model",
            "--effort",
            "--agent",
            "--add-dir",
            "--conversation",
            "-i",
            "--prompt-interactive",
            "--output-format",
            "--input-format",
            "--json-schema",
            "--print-timeout",
            "--settings",
            "--project",
            "--log-file",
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
    let base = executable_base(name);
    AGENTS.iter().copied().find(|agent| *agent == base)
}

fn executable_base(name: &str) -> &str {
    name.strip_suffix(".exe")
        .or_else(|| name.strip_suffix(".cmd"))
        .unwrap_or(name)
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

/// The tokens of a command line after the safe-token checks and wrappers.
fn split_command(command: &str) -> Option<(&str, Vec<&str>)> {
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
    Some((executable, args.to_vec()))
}

/// The package and remaining arguments of `npx`/`bunx`'s arguments.
fn wrapper_package<'a>(args: &'a [&'a str]) -> Option<(&'a str, &'a [&'a str])> {
    let (first, _) = args.split_first()?;
    let rest = match *first {
        "-y" | "--yes" => &args[1..],
        other if other.starts_with('-') => return None,
        _ => args,
    };
    let (package, rest) = rest.split_first()?;
    Some((*package, rest))
}

/// The agent a shell command line starts, if it starts one directly.
///
/// Built-in agents are recognized as their executable, or as the package
/// `npx` or `bunx` runs. A command line that a shell could read another way,
/// or an invocation that selects a headless subcommand, returns `None`
/// instead of a guess.
pub fn agent_for_command(command: &str) -> Option<&'static str> {
    let (executable, args) = split_command(command)?;
    if let Some(agent) = agent_for_executable(executable) {
        return is_interactive_arguments(agent, &args).then_some(agent);
    }
    if !is_wrapper(executable) {
        return None;
    }
    let (package, args) = wrapper_package(&args)?;
    let agent = agent_for_package(package)?;
    is_interactive_arguments(agent, args).then_some(agent)
}

/// The agent a command line starts, checking built-ins first and then the
/// user's custom agents with the same safe token and argument rules.
pub fn agent_for_command_with_custom(
    command: &str,
    custom_agents: &BTreeMap<String, CustomAgent>,
) -> Option<String> {
    if let Some(agent) = agent_for_command(command) {
        return Some(agent.to_string());
    }
    let (executable, args) = split_command(command)?;
    custom_agents
        .values()
        .find_map(|custom| custom_matches(custom, executable, &args).then(|| custom.id.clone()))
}

fn custom_matches(custom: &CustomAgent, executable: &str, args: &[&str]) -> bool {
    if custom
        .executables
        .iter()
        .any(|item| executable_matches(item, executable))
    {
        return custom_interactive(custom, args);
    }
    if !is_wrapper(executable) {
        return false;
    }
    let Some((package, args)) = wrapper_package(args) else {
        return false;
    };
    let package_matches = custom.packages.iter().any(|item| item == package)
        || ((package.contains('/') || package.contains('\\'))
            && command_basename(package).is_some_and(|base| {
                custom
                    .executables
                    .iter()
                    .any(|item| executable_matches(item, base))
            }));
    package_matches && custom_interactive(custom, args)
}

fn executable_matches(configured: &str, executable: &str) -> bool {
    let configured = command_basename(configured).unwrap_or(configured);
    executable_base(configured) == executable_base(executable)
}

fn custom_interactive(custom: &CustomAgent, args: &[&str]) -> bool {
    let headless_commands: Vec<&str> = custom
        .headless_subcommands
        .iter()
        .map(String::as_str)
        .collect();
    let headless_flags: Vec<&str> = custom.headless_flags.iter().map(String::as_str).collect();
    let value_options: Vec<&str> = custom.value_options.iter().map(String::as_str).collect();
    accepts_interactive(args, &headless_commands, &headless_flags, &value_options)
}

/// Whether the arguments after an agent's name keep it in its interactive UI.
///
/// Each agent's own flags decide the outcome. Unknown switches are accepted
/// because this list is not meant to exhaust a CLI, but known one-shot flags,
/// headless subcommands, missing option values and more than one positional are
/// rejected. A value that looks like a switch is treated as missing.
fn is_interactive_arguments(agent: &str, args: &[&str]) -> bool {
    accepts_interactive(
        args,
        headless_commands(agent),
        headless_flags(agent),
        value_options(agent),
    )
}

fn accepts_interactive(
    args: &[&str],
    headless_commands: &[&str],
    headless_flags: &[&str],
    values: &[&str],
) -> bool {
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
mod tests;
