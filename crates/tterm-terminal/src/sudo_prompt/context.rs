//! Context extraction for password prompts that do not name `sudo` on the cursor line.
//!
//! Some privilege-escalation tools print a bare `Password:` (or localized
//! equivalent) on the cursor line, relying on earlier lines for context:
//! two-line `sudo-rs` headers (`[sudo: authenticate]`), Polkit banners
//! (`run0` / `pkexec`), or the shell command line that invoked `sudo`, `su`,
//! `doas`, `run0`, `pkexec`, `dzdo`, or `pbrun`. Reading those lines from the
//! terminal snapshot lets bare PAM prompts offer a saved password without
//! firing on unrelated programs such as `ssh` or `mysql`.

use std::sync::LazyLock;

use regress::Regex;

use crate::js_text::js_trim;

/// Maximum number of non-empty logical lines inspected above the cursor line.
pub(crate) const MAX_CONTEXT_LINES: usize = 8;
/// Maximum number of physical rows scanned above the cursor row to collect
/// [`MAX_CONTEXT_LINES`] non-empty logical lines.
pub(crate) const MAX_SCAN_ROWS: usize = 16;

/// Context derived from the lines immediately above a bare password prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ElevationContext {
    /// The account explicitly named by a banner such as Polkit's
    /// `Authenticating as: Alice (alice)`, or `None` when no user is named.
    pub user: Option<String>,
}

static SUDO_HEADER_LINE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::with_flags(r"^\[(?:sudo|dzdo)(?:\s*:[^\]]+)?\]$", "i").ok());

static POLKIT_AUTHENTICATING_AS: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::with_flags(r"^authenticating as:\s*(.+)$", "i").ok());

static RETRY_OR_FAILURE_LINE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::with_flags(
        r"try again|incorrect password|authentication fail|wrong password|sorry,\s|permission denied|认证失败|驗證失敗|密码错误|密碼錯誤|口令错误|重试|重試|もう一度|다시 시도",
        "i",
    )
    .ok()
});

static SUDO_LECTURE_LINE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::with_flags(
        r"we trust you have received|administrator\.|boils down to these|#[123]\)|respect the privacy|think before you type|with great power|for third-party|privacy policy",
        "i",
    )
    .ok()
});

static POLKIT_INFO_LINE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::with_flags(
        r"^authentication is required|^multiple identities can be used|^choose identity",
        "i",
    )
    .ok()
});

/// Inspects lines above the cursor (ordered nearest-first) for a privilege-
/// escalation banner or command.
///
/// Stops at the first line that is neither an elevation banner/command nor an
/// expected intervening prompt/retry/lecture line, so an older `sudo` earlier
/// in scrollback can never match a later `ssh` or database password prompt.
pub(super) fn elevation_context(
    preceding_lines: &[String],
    is_standalone_prompt: impl Fn(&str) -> bool,
) -> Option<ElevationContext> {
    for raw in preceding_lines.iter().take(MAX_CONTEXT_LINES) {
        let line = js_trim(raw);
        if line.is_empty() {
            continue;
        }
        if matches_regex(&SUDO_HEADER_LINE, line) {
            return Some(ElevationContext { user: None });
        }
        if let Some(user) = polkit_authenticating_user(line) {
            return Some(ElevationContext { user });
        }
        if line.starts_with("==== AUTHENTICATING FOR ") {
            return Some(ElevationContext { user: None });
        }
        if invokes_elevation_command(line) {
            return Some(ElevationContext { user: None });
        }
        if is_standalone_prompt(line)
            || matches_regex(&RETRY_OR_FAILURE_LINE, line)
            || matches_regex(&SUDO_LECTURE_LINE, line)
            || matches_regex(&POLKIT_INFO_LINE, line)
        {
            continue;
        }
        return None;
    }
    None
}

/// Splits out the active right-hand pane segment when a terminal multiplexer
/// (`tmux`, `zellij`, `screen`) draws a box-drawing vertical border on the row.
pub(super) fn after_pane_separator(line: &str) -> Option<&str> {
    let (_, right) = line.rsplit_once(['│', '┃', '║'])?;
    let trimmed = js_trim(right);
    (!trimmed.is_empty()).then_some(trimmed)
}

fn polkit_authenticating_user(line: &str) -> Option<Option<String>> {
    let pattern = POLKIT_AUTHENTICATING_AS.as_ref()?;
    let found = pattern.find(line)?;
    let detail = found
        .group(1)
        .map(|range| js_trim(&line[range]))
        .unwrap_or("");
    if detail.is_empty() {
        return Some(None);
    }
    if let Some(open) = detail.rfind('(')
        && let Some(close) = detail[open + 1..].find(')')
    {
        let user = js_trim(&detail[open + 1..open + 1 + close]);
        if !user.is_empty() && !user.chars().any(char::is_whitespace) {
            return Some(Some(user.to_owned()));
        }
    }
    if !detail.chars().any(char::is_whitespace) {
        return Some(Some(detail.to_owned()));
    }
    Some(None)
}

fn invokes_elevation_command(line: &str) -> bool {
    let command = extract_command_segment(line);
    let tokens: Vec<&str> = command.split_whitespace().collect();
    let Some((index, program)) = first_command_token(&tokens) else {
        return false;
    };
    let name = program.rsplit('/').next().unwrap_or(program);
    match name {
        "sudo" | "sudoedit" | "doas" | "opendoas" | "run0" | "pkexec" | "dzdo" | "pbrun"
        | "ksu" => true,
        "su" => su_targets_root(&tokens[index + 1..]),
        _ => false,
    }
}

/// Extracts the command portion of a shell prompt line.
///
/// Supports standard prompt endings (`$ `, `# `, `% `, `❯ `, `» `, `› `, `> `),
/// Oh My Zsh arrow prompts (`➜  ~ sudo -i`, `➜  dir git:(main) sudo -i`), and
/// bare command lines from two-line prompts such as Starship or Powerlevel10k.
fn extract_command_segment(line: &str) -> &str {
    let delimiters = ["$ ", "# ", "% ", "❯ ", "» ", "› ", "> "];
    if let Some((position, len)) = delimiters
        .iter()
        .filter_map(|delimiter| line.rfind(delimiter).map(|pos| (pos, delimiter.len())))
        .max_by_key(|(pos, _)| *pos)
    {
        return js_trim(&line[position + len..]);
    }
    if let Some(rest) = line.strip_prefix('➜') {
        let mut rest = rest.trim_start();
        // Skip the directory token (e.g. `~` or `project`), then any VCS status
        // tokens such as `git:(main)` or `✗`.
        if let Some((_, after_dir)) = split_first_token(rest) {
            rest = after_dir;
            while let Some((token, after)) = split_first_token(rest) {
                if is_omz_status_token(token) {
                    rest = after;
                } else {
                    break;
                }
            }
            return rest;
        }
    }
    line
}

fn split_first_token(text: &str) -> Option<(&str, &str)> {
    let trimmed = text.trim_start();
    if trimmed.is_empty() {
        return None;
    }
    match trimmed.find(char::is_whitespace) {
        Some(end) => Some((&trimmed[..end], trimmed[end..].trim_start())),
        None => Some((trimmed, "")),
    }
}

fn is_omz_status_token(token: &str) -> bool {
    token.starts_with("git:(")
        || token.starts_with("hg:(")
        || token.starts_with("svn:(")
        || matches!(token, "✗" | "×" | "✔" | "⚡" | "±" | "*")
}

fn first_command_token<'a>(tokens: &[&'a str]) -> Option<(usize, &'a str)> {
    let mut index = 0;
    while index < tokens.len() {
        let token = tokens[index];
        if is_env_assignment(token) {
            index += 1;
            continue;
        }
        let base = token.rsplit('/').next().unwrap_or(token);
        if matches!(
            base,
            "env" | "exec" | "stdbuf" | "command" | "time" | "noglob" | "nocorrect"
        ) {
            index += 1;
            while index < tokens.len() && tokens[index].starts_with('-') {
                index += 1;
            }
            continue;
        }
        return Some((index, token));
    }
    None
}

fn is_env_assignment(token: &str) -> bool {
    let Some((name, _)) = token.split_once('=') else {
        return false;
    };
    !name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

/// True when `su` asks for the root account (e.g. `su`, `su -`, `su -l`,
/// `su root`, `su - root`, `su -s /bin/zsh`), not another named user such as
/// `su bob` or `su - postgres`.
fn su_targets_root(args: &[&str]) -> bool {
    let mut index = 0;
    while index < args.len() {
        let arg = args[index];
        if arg == "-" || arg == "-l" || arg == "--login" || arg == "-m" || arg == "-p" {
            index += 1;
            continue;
        }
        if matches!(
            arg,
            "-s" | "--shell" | "-c" | "--command" | "-g" | "--group" | "-G" | "--supp-group"
        ) {
            index += 2;
            continue;
        }
        if arg.starts_with('-') {
            index += 1;
            continue;
        }
        return arg == "root";
    }
    true
}

fn matches_regex(pattern: &LazyLock<Option<Regex>>, text: &str) -> bool {
    pattern
        .as_ref()
        .and_then(|regex| regex.find(text))
        .is_some()
}
