//! Recognizes password prompts on the terminal's cursor line.

pub(crate) mod context;

use std::sync::LazyLock;

use regress::{Match, Regex};

use crate::js_text::{from_utf16_units_lossy, js_trim, utf16_len, utf16_units};
use crate::snapshot::Snapshot;

/// A recognized password prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PasswordPromptMatch {
    /// The prompt as displayed, trimmed; the backend checks it is still
    /// waiting.
    pub prompt: String,
    /// The account whose password is requested, or `None` when the prompt
    /// does not say.
    pub user: Option<String>,
}

/// The cursor line and the non-empty logical lines immediately above it.
///
/// Bare PAM prompts such as `Password:` or `密码：` need the preceding lines
/// (for example a two-line `[sudo: authenticate]` header, a Polkit banner, or
/// the `sudo`/`su`/`doas` command line) to separate privilege elevation from
/// unrelated prompts such as `ssh` or database clients.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PromptLineContext {
    /// The visible text before the cursor, including earlier wrapped rows.
    pub line: String,
    /// Non-empty logical lines immediately above the cursor line, nearest first.
    pub preceding_lines: Vec<String>,
}

/// A long line cannot be a password prompt; skip matching it.
pub const MAX_PROMPT_CHARS: usize = 256;

/// Password-word alternatives shared across localized PAM and sudo prompts.
const PASSWORD_WORDS: &str = "password|passwort|passwd|mot de passe|contrase[ñn]a|contrasenya|senha|пароль|密码|密碼|口令|パスワード|비밀번호|암호|has[łl]o|wachtwoord|l[öo]senord|passord|adgangskode|salasana|heslo|parol[aă]|şifre|sifre|jelsz[óo]|kata sandi|sandi|m[ậa]t kh[ẩa]u|κωδικ[όo]ς";

static NAMED_USER_PROMPTS: LazyLock<[Option<Regex>; 6]> = LazyLock::new(|| {
    [
        Regex::with_flags(
            r#"^(?:\[(?:sudo|dzdo)(?:\s*:[^\]]+)?\]|(?:sudo|dzdo))\s+password\s+for\s+['"‘]?(\S+?)['"’]?\s*[:：]$"#,
            "i",
        )
        .ok(),
        Regex::with_flags(
            r"^\[(?:sudo|dzdo)(?:\s*:[^\]]+)?\]\s+(\S+)\s+的(?:密[码碼]|口令)\s*[:：]$",
            "i",
        )
        .ok(),
        Regex::with_flags(
            r"^\[(?:sudo|dzdo)(?:\s*:[^\]]+)?\]\s+(\S+)\s*のパスワード\s*[:：]$",
            "i",
        )
        .ok(),
        Regex::with_flags(
            r"^\[(?:sudo|dzdo)(?:\s*:[^\]]+)?\]\s+(\S+)의\s*(?:비밀번호|암호)\s*[:：]$",
            "i",
        )
        .ok(),
        Regex::with_flags(r"^doas\s+\((\S+?)(?:@[^)]*)?\)\s+password\s*[:：]$", "i").ok(),
        Regex::with_flags(
            r#"^(?:open)?doas\s+password\s+for\s+['"‘]?(\S+?)['"’]?\s*[:：]$"#,
            "i",
        )
        .ok(),
    ]
});

static EXPLICIT_TOOL_PASSWORD_PROMPT: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::with_flags(
        &format!(r"^(?:enter\s+)?(?:sudo|doas|opendoas|dzdo)\s+(?:{PASSWORD_WORDS})\s*[:：]$"),
        "i",
    )
    .ok()
});

static DOAS_COLON_PASSWORD_PROMPT: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::with_flags(r"^(?:open)?doas\s*[:：]\s*password\s*[:：]$", "i").ok());

static SUDO_TAGGED_PROMPT: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::with_flags(r"^\[(?:sudo|dzdo)\s*:[^\]]+\]\s+(.+?)\s*[:：]$", "i").ok());

static SUDO_BARE_PROMPT: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::with_flags(r"^\[(?:sudo|dzdo)\]\s+(.+?)\s*[:：]$", "i").ok());

static LOCALIZED_SUDO_PROMPT: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::with_flags(r"^\[(?:sudo|dzdo)(?:\s*:[^\]]+)?\]\s+.+[:：]$", "i").ok());

static PAM_PASSWORD_WORD: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::with_flags(PASSWORD_WORDS, "i").ok());

static STANDALONE_PASSWORD_LABEL: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::with_flags(
        &format!(
            r"^(?:enter\s+)?(?:(?:sudo|su|doas|opendoas|dzdo|unix|current|user|login|system)\s+)?(?:{PASSWORD_WORDS})$"
        ),
        "i",
    )
    .ok()
});

static STANDALONE_PASSWORD_PROMPT: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::with_flags(
        &format!(
            r"^(?:enter\s+)?(?:(?:sudo|su|doas|opendoas|dzdo|unix|current|user|login|system)\s+)?(?:{PASSWORD_WORDS})\s*[:：]$"
        ),
        "i",
    )
    .ok()
});

static SECOND_FACTOR_WORD: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::with_flags(
        r"\b(?:pin|otp|totp|hotp|passcode|token|yubikey|fido2?|u2f|duo|mfa|2fa)\b|one[- ]time|verification\s+code|authenticator|security\s+key|验证码|驗證碼|动态口令|動態口令|一次性",
        "i",
    )
    .ok()
});

/// Compiles user-configured prompt patterns, dropping invalid ones.
///
/// A named group `user` identifies the account; without it the prompt is
/// matched for any user. The patterns follow ECMAScript syntax through
/// `regress`, which does not yet implement Unicode property escapes.
pub fn compile_prompt_patterns(patterns: &[String]) -> Vec<Regex> {
    patterns
        .iter()
        .filter_map(|pattern| {
            let source = js_trim(pattern);
            if source.is_empty() {
                return None;
            }
            Regex::new(source).ok()
        })
        .collect()
}

/// Whether `pattern` is a regular expression the frontend would accept.
pub fn is_valid_prompt_pattern(pattern: &str) -> bool {
    Regex::new(pattern).is_ok()
}

/// Whether `line` is `prompt` followed only by the remote's echoed mask.
///
/// Remote sudo and PAM printers with `pwfeedback` enabled, as on Ubuntu by
/// default, echo mask characters such as `*`, `•` or `●` after the prompt colon
/// as the user types. Those echoes no longer equal the plain prompt, so the
/// caller needs this check to still recognize the prompt and attach it to the
/// active request.
pub fn is_remote_masked_prompt_line(line: &str, prompt: &str) -> bool {
    let prompt = js_trim(prompt);
    if prompt.is_empty() {
        return false;
    }
    is_masked_after_prompt(line, prompt)
        || context::after_pane_separator(line)
            .is_some_and(|segment| is_masked_after_prompt(segment, prompt))
}

fn is_masked_after_prompt(line: &str, prompt: &str) -> bool {
    let Some(suffix) = js_trim(line).strip_prefix(prompt) else {
        return false;
    };
    !suffix.is_empty()
        && suffix.chars().any(is_password_mask_char)
        && suffix
            .chars()
            .all(|ch| is_password_mask_char(ch) || matches!(ch, ' ' | '\t'))
}

/// Whether `ch` is a character a remote password prompt uses to mask input.
fn is_password_mask_char(ch: char) -> bool {
    matches!(ch, '*' | '∗' | '•' | '●' | '·' | '▪' | '■')
}

/// Matches a terminal line against the built-in and custom password prompts.
///
/// `known_user` is the session's login name, used to recognize localized
/// sudo prompts whose wording is not known ahead of time.
pub fn match_password_prompt(
    line: &str,
    known_user: Option<&str>,
    custom_patterns: &[Regex],
) -> Option<PasswordPromptMatch> {
    match_password_prompt_with_context(line, &[], known_user, custom_patterns)
}

/// Matches a terminal line against built-in, context-aware, and custom prompts.
///
/// `preceding_lines` are the non-empty logical lines immediately above the
/// cursor (nearest first). They let bare PAM prompts such as `Password:` or
/// `密码：` match after `sudo`, `su`, `doas`, `run0`, `pkexec`, or a two-line
/// `[sudo: authenticate]` header without firing on unrelated prompts.
pub fn match_password_prompt_with_context(
    line: &str,
    preceding_lines: &[String],
    known_user: Option<&str>,
    custom_patterns: &[Regex],
) -> Option<PasswordPromptMatch> {
    if let Some(found) = match_candidate(line, preceding_lines, known_user, custom_patterns) {
        return Some(found);
    }
    let segment = context::after_pane_separator(line)?;
    let pane_preceding: Vec<String> = preceding_lines
        .iter()
        .map(|entry| {
            context::after_pane_separator(entry)
                .unwrap_or(entry)
                .to_owned()
        })
        .collect();
    match_candidate(segment, &pane_preceding, known_user, custom_patterns)
}

fn match_candidate(
    line: &str,
    preceding_lines: &[String],
    known_user: Option<&str>,
    custom_patterns: &[Regex],
) -> Option<PasswordPromptMatch> {
    let prompt = js_trim(line);
    if prompt.is_empty() || utf16_len(prompt) > MAX_PROMPT_CHARS {
        return None;
    }
    if !prompt.ends_with(':') && !prompt.ends_with('：') {
        return None;
    }
    let units = utf16_units(prompt);

    for pattern in NAMED_USER_PROMPTS.iter().flatten() {
        if let Some(found) = pattern.find_from_ucs2(&units, 0).next() {
            return Some(PasswordPromptMatch {
                prompt: prompt.to_owned(),
                user: group_text(&units, &found, 1),
            });
        }
    }

    if matches_ucs2(&EXPLICIT_TOOL_PASSWORD_PROMPT, &units)
        || matches_ucs2(&DOAS_COLON_PASSWORD_PROMPT, &units)
    {
        return Some(PasswordPromptMatch {
            prompt: prompt.to_owned(),
            user: None,
        });
    }

    if let Some(pattern) = SUDO_TAGGED_PROMPT.as_ref()
        && let Some(found) = pattern.find_from_ucs2(&units, 0).next()
        && let Some(description) = group_text(&units, &found, 1)
    {
        let description_units = utf16_units(&description);
        if matches_ucs2(&PAM_PASSWORD_WORD, &description_units)
            && !matches_ucs2(&SECOND_FACTOR_WORD, &description_units)
        {
            return Some(PasswordPromptMatch {
                prompt: prompt.to_owned(),
                user: None,
            });
        }
    }

    if let Some(pattern) = SUDO_BARE_PROMPT.as_ref()
        && let Some(found) = pattern.find_from_ucs2(&units, 0).next()
        && let Some(description) = group_text(&units, &found, 1)
    {
        let description_units = utf16_units(js_trim(&description));
        if matches_ucs2(&STANDALONE_PASSWORD_LABEL, &description_units) {
            return Some(PasswordPromptMatch {
                prompt: prompt.to_owned(),
                user: None,
            });
        }
    }

    if let Some(known_user) = known_user.filter(|known_user| !known_user.is_empty())
        && matches_ucs2(&LOCALIZED_SUDO_PROMPT, &units)
        && let Some(rest) = strip_bracket_prefix(prompt)
        && !matches_ucs2(&SECOND_FACTOR_WORD, &utf16_units(rest))
    {
        let token = format!(r"(^|[\s(]){}($|[\s):：'’])", escape_reg_exp(known_user));
        if let Ok(pattern) = Regex::new(&token)
            && pattern
                .find_from_ucs2(&utf16_units(rest), 0)
                .next()
                .is_some()
        {
            return Some(PasswordPromptMatch {
                prompt: prompt.to_owned(),
                user: Some(known_user.to_owned()),
            });
        }
    }

    if !preceding_lines.is_empty()
        && matches_ucs2(&STANDALONE_PASSWORD_PROMPT, &units)
        && let Some(found) = context::elevation_context(preceding_lines, is_standalone_prompt)
    {
        return Some(PasswordPromptMatch {
            prompt: prompt.to_owned(),
            user: found.user,
        });
    }

    for pattern in custom_patterns {
        if let Some(found) = pattern.find_from_ucs2(&units, 0).next() {
            return Some(PasswordPromptMatch {
                prompt: prompt.to_owned(),
                user: found
                    .named_group("user")
                    .map(|range| from_utf16_units_lossy(&units[range])),
            });
        }
    }
    None
}

fn is_standalone_prompt(line: &str) -> bool {
    let trimmed = js_trim(line);
    if trimmed.is_empty() || utf16_len(trimmed) > MAX_PROMPT_CHARS {
        return false;
    }
    matches_ucs2(&STANDALONE_PASSWORD_PROMPT, &utf16_units(trimmed))
}

fn strip_bracket_prefix(prompt: &str) -> Option<&str> {
    let close = prompt.find(']')?;
    let rest = prompt.get(close + 1..)?;
    Some(rest.strip_prefix(' ').unwrap_or(rest))
}

fn matches_ucs2(pattern: &LazyLock<Option<Regex>>, units: &[u16]) -> bool {
    pattern
        .as_ref()
        .and_then(|regex| regex.find_from_ucs2(units, 0).next())
        .is_some()
}

/// Reads the visible text before the cursor, including earlier wrapped rows.
///
/// The frontend reads xterm's buffer here. In the native model the snapshot
/// has the visible rows and the cursor; a prompt that began above the
/// viewport is not in the frame, which the shell integration that starts
/// sessions does not produce.
pub fn read_cursor_line(snapshot: &Snapshot) -> String {
    read_cursor_logical_line(snapshot).map_or_else(String::new, |(text, _)| text)
}

/// Reads the cursor line and the non-empty logical lines immediately above it.
pub fn read_prompt_context(snapshot: &Snapshot) -> PromptLineContext {
    let Some((line, top_row)) = read_cursor_logical_line(snapshot) else {
        return PromptLineContext::default();
    };
    let mut preceding_lines = Vec::new();
    let mut row = top_row;
    let mut scanned = 0;
    while row > 0
        && preceding_lines.len() < context::MAX_CONTEXT_LINES
        && scanned < context::MAX_SCAN_ROWS
    {
        row -= 1;
        scanned += 1;
        let (logical, start_row) = read_logical_row(snapshot, row);
        scanned += row - start_row;
        row = start_row;
        let trimmed = js_trim(&logical);
        if !trimmed.is_empty() {
            preceding_lines.push(trimmed.to_owned());
        }
    }
    PromptLineContext {
        line,
        preceding_lines,
    }
}

fn read_cursor_logical_line(snapshot: &Snapshot) -> Option<(String, usize)> {
    let cursor = snapshot.cursor().point;
    let row = snapshot.screen_row(cursor.line)?;
    let mut text = row_text(snapshot, row, cursor.column, true);
    let mut current_row = row;
    while current_row > 0
        && utf16_len(&text) <= MAX_PROMPT_CHARS
        && row_is_wrapped(snapshot, current_row)
    {
        current_row -= 1;
        text = format!(
            "{}{}",
            row_text(snapshot, current_row, usize::MAX, false),
            text
        );
    }
    Some((text, current_row))
}

fn read_logical_row(snapshot: &Snapshot, row: usize) -> (String, usize) {
    let mut text = row_text(snapshot, row, usize::MAX, true);
    let mut current_row = row;
    while current_row > 0
        && utf16_len(&text) <= MAX_PROMPT_CHARS
        && row_is_wrapped(snapshot, current_row)
    {
        current_row -= 1;
        text = format!(
            "{}{}",
            row_text(snapshot, current_row, usize::MAX, false),
            text
        );
    }
    (text, current_row)
}

fn row_text(snapshot: &Snapshot, row: usize, end: usize, trim_right: bool) -> String {
    let Some(line) = snapshot.row(row) else {
        return String::new();
    };
    let end = end.min(line.len());
    let mut text = String::new();
    for cell in &line.cells()[..end] {
        if cell.attributes.wide_spacer || cell.attributes.leading_wide_spacer {
            continue;
        }
        text.push(cell.ch);
        if let Some(zerowidth) = &cell.zerowidth {
            text.extend(zerowidth.iter().copied());
        }
    }
    if trim_right {
        text = text.trim_end_matches([' ', '\t']).to_owned();
    }
    text
}

fn row_is_wrapped(snapshot: &Snapshot, row: usize) -> bool {
    let Some(previous) = row.checked_sub(1).and_then(|line| snapshot.row(line)) else {
        return false;
    };
    previous
        .cells()
        .last()
        .is_some_and(|cell| cell.attributes.wrapline)
}

fn group_text(units: &[u16], found: &Match, index: usize) -> Option<String> {
    found
        .group(index)
        .map(|range| from_utf16_units_lossy(&units[range]))
}

fn escape_reg_exp(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        if matches!(
            character,
            '.' | '*' | '+' | '?' | '^' | '$' | '{' | '}' | '(' | ')' | '|' | '[' | ']' | '\\'
        ) {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}

#[cfg(test)]
mod tests;
