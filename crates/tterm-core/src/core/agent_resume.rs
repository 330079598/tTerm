//! Safe commands for resuming an AI agent after a terminal restart.
//!
//! The values in a saved workspace are untrusted. This module is the only
//! place that turns them into text that may be sent to a shell, so callers
//! cannot accidentally replay saved screen text as a command.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::agents::custom::CustomAgent;

/// The agents whose sessions tTerm can resume.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ResumeAgent {
    ClaudeCode,
    Codex,
    #[serde(alias = "opencode")]
    OpenCode,
    Pi,
}

/// A shell recognized from the shell integration report or local shell name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResumeShell {
    Posix,
    Fish,
    PowerShell,
    Cmd,
}

/// Untrusted information needed to construct one resume command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumeRequest<'a> {
    pub agent: ResumeAgent,
    pub session_id: &'a str,
    pub cwd: &'a str,
    pub shell: &'a str,
}

/// Builds one line that changes directory and invokes the agent's official
/// resume command. `None` means the saved values are not safe to use.
pub fn build_resume_command(request: &ResumeRequest<'_>) -> Option<String> {
    validate_session_id(request.session_id)?;
    validate_cwd(request.cwd)?;
    let shell = ResumeShell::parse(request.shell)?;
    let resume = match request.agent {
        ResumeAgent::ClaudeCode => "claude --resume",
        ResumeAgent::Codex => "codex resume",
        ResumeAgent::OpenCode => "opencode --session",
        ResumeAgent::Pi => "pi --session-id",
    };
    let command = match shell {
        ResumeShell::Posix => format!(
            "cd -- {} && {resume} {}",
            quote_posix(request.cwd),
            quote_posix(request.session_id)
        ),
        ResumeShell::Fish => format!(
            "cd -- {} && {resume} {}",
            quote_fish(request.cwd),
            quote_fish(request.session_id)
        ),
        ResumeShell::PowerShell => format!(
            "Set-Location -LiteralPath {}; if ($?) {{ {resume} {} }}",
            quote_powershell(request.cwd),
            quote_powershell(request.session_id)
        ),
        ResumeShell::Cmd => {
            let cwd = quote_cmd(request.cwd)?;
            format!("cd /d {cwd} && {resume} {}", request.session_id)
        }
    };
    (!command.chars().any(char::is_control)).then_some(command)
}

impl ResumeShell {
    fn parse(value: &str) -> Option<Self> {
        let basename = value.rsplit(['/', '\\']).next()?;
        let name = basename
            .trim_start_matches('-')
            .strip_suffix(".exe")
            .unwrap_or_else(|| basename.trim_start_matches('-'))
            .to_ascii_lowercase();
        match name.as_str() {
            "bash" | "zsh" | "sh" => Some(Self::Posix),
            "fish" => Some(Self::Fish),
            "powershell" | "pwsh" => Some(Self::PowerShell),
            "cmd" => Some(Self::Cmd),
            _ => None,
        }
    }
}

fn validate_session_id(value: &str) -> Option<()> {
    let bytes = value.as_bytes();
    let first = *bytes.first()?;
    let last = *bytes.last()?;
    (bytes.len() <= 64
        && first.is_ascii_alphanumeric()
        && last.is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b'_' | b'.'))
        && !value.contains(".."))
    .then_some(())
}

fn validate_cwd(value: &str) -> Option<()> {
    (!value.is_empty() && !value.chars().any(char::is_control)).then_some(())
}

fn quote_posix(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn quote_powershell(value: &str) -> String {
    let mut literal = String::from("'");
    for character in value.chars() {
        // PowerShell recognizes typographic apostrophes as string delimiters too.
        if matches!(
            character,
            '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}'
        ) {
            literal.push(character);
        }
        literal.push(character);
    }
    literal.push('\'');
    literal
}

fn quote_fish(value: &str) -> String {
    // Fish interprets escaped backslashes even inside single quotes.
    format!("'{}'", value.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// Cmd has no literal single-quoted string and expands `%NAME%` before it
/// runs a command. Rejecting those metacharacters is safer than guessing at
/// cmd's context-dependent percent escaping.
fn quote_cmd(value: &str) -> Option<String> {
    if value
        .chars()
        .any(|character| matches!(character, '"' | '%' | '&' | '|' | '<' | '>' | '^' | '!'))
    {
        return None;
    }
    Some(format!("\"{value}\""))
}

const MAX_RESUME_ARGS: usize = 16;

/// The resume arguments for a built-in or custom agent, by report id or
/// settings key, or `None` when the agent has no safe resume command.
pub fn resolve_resume_argv(
    agent: &str,
    custom_agents: &BTreeMap<String, CustomAgent>,
) -> Option<Vec<String>> {
    let builtin: &[&str] = match agent {
        "claude" | "claudeCode" => &["claude", "--resume", "{session}"],
        "codex" => &["codex", "resume", "{session}"],
        "opencode" | "openCode" => &["opencode", "--session", "{session}"],
        "pi" => &["pi", "--session-id", "{session}"],
        "agy" => &["agy", "--conversation", "{session}"],
        _ => {
            let custom = custom_agents.get(agent)?;
            validate_resume_argv(&custom.resume_argv)?;
            return Some(custom.resume_argv.clone());
        }
    };
    Some(builtin.iter().map(|token| (*token).to_string()).collect())
}

/// Untrusted argv and metadata needed to construct one resume command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArgvResumeRequest<'a> {
    pub argv: &'a [String],
    pub session_id: &'a str,
    pub cwd: &'a str,
    pub shell: &'a str,
}

/// Builds one line that changes directory and runs a validated argv resume
/// command. Every token is checked and quoted for the shell; `None` means the
/// saved values or the command are not safe to use.
pub fn build_resume_command_for_argv(request: &ArgvResumeRequest<'_>) -> Option<String> {
    validate_session_id(request.session_id)?;
    validate_cwd(request.cwd)?;
    validate_resume_argv(request.argv)?;
    let shell = ResumeShell::parse(request.shell)?;
    let tokens: Vec<String> = request
        .argv
        .iter()
        .map(|token| token.replace("{session}", request.session_id))
        .collect();
    let command = match shell {
        ResumeShell::Posix => render_posix(&tokens, request.cwd),
        ResumeShell::Fish => render_fish(&tokens, request.cwd),
        ResumeShell::PowerShell => render_powershell(&tokens, request.cwd),
        ResumeShell::Cmd => render_cmd(&tokens, request.cwd)?,
    };
    (!command.chars().any(char::is_control)).then_some(command)
}

fn validate_resume_argv(argv: &[String]) -> Option<()> {
    if argv.is_empty() || argv.len() > MAX_RESUME_ARGS {
        return None;
    }
    for token in argv {
        if token.is_empty() || token.chars().any(char::is_control) {
            return None;
        }
    }
    let executable = &argv[0];
    if executable.chars().any(|character| {
        character.is_whitespace()
            || matches!(
                character,
                ';' | '|'
                    | '&'
                    | '<'
                    | '>'
                    | '`'
                    | '$'
                    | '\''
                    | '"'
                    | '*'
                    | '?'
                    | '('
                    | ')'
                    | '['
                    | ']'
                    | '{'
                    | '}'
                    | '!'
                    | '#'
                    | '~'
                    | '%'
                    | '^'
            )
    }) {
        return None;
    }
    if !argv
        .iter()
        .skip(1)
        .any(|argument| argument.contains("{session}"))
    {
        return None;
    }
    Some(())
}

fn is_plain_program(token: &str) -> bool {
    !token.is_empty()
        && token.chars().all(|character| {
            character.is_alphanumeric()
                || matches!(character, '/' | '.' | '_' | '-' | '+' | ':' | '@')
        })
}

fn join_arguments(arguments: &[String]) -> String {
    if arguments.is_empty() {
        String::new()
    } else {
        format!(" {}", arguments.join(" "))
    }
}

fn render_posix(tokens: &[String], cwd: &str) -> String {
    let program = if is_plain_program(&tokens[0]) {
        tokens[0].clone()
    } else {
        quote_posix(&tokens[0])
    };
    let arguments: Vec<String> = tokens[1..].iter().map(|token| quote_posix(token)).collect();
    format!(
        "cd -- {} && {program}{}",
        quote_posix(cwd),
        join_arguments(&arguments)
    )
}

fn render_fish(tokens: &[String], cwd: &str) -> String {
    let program = if is_plain_program(&tokens[0]) {
        tokens[0].clone()
    } else {
        quote_fish(&tokens[0])
    };
    let arguments: Vec<String> = tokens[1..].iter().map(|token| quote_fish(token)).collect();
    format!(
        "cd -- {} && {program}{}",
        quote_fish(cwd),
        join_arguments(&arguments)
    )
}

fn render_powershell(tokens: &[String], cwd: &str) -> String {
    // PowerShell only runs a quoted program string through the call operator.
    let program = if is_plain_program(&tokens[0]) {
        tokens[0].clone()
    } else {
        format!("& {}", quote_powershell(&tokens[0]))
    };
    let arguments: Vec<String> = tokens[1..]
        .iter()
        .map(|token| quote_powershell(token))
        .collect();
    format!(
        "Set-Location -LiteralPath {}; if ($?) {{ {program}{} }}",
        quote_powershell(cwd),
        join_arguments(&arguments)
    )
}

fn render_cmd(tokens: &[String], cwd: &str) -> Option<String> {
    let cwd = quote_cmd(cwd)?;
    let program = if is_plain_program(&tokens[0]) {
        tokens[0].clone()
    } else {
        quote_cmd(&tokens[0])?
    };
    let arguments: Vec<String> = tokens[1..]
        .iter()
        .map(|token| quote_cmd(token))
        .collect::<Option<Vec<_>>>()?;
    Some(format!(
        "cd /d {cwd} && {program}{}",
        join_arguments(&arguments)
    ))
}

#[cfg(test)]
mod tests;
