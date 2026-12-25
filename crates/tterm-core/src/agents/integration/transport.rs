//! Hook commands that carry an agent report to the terminal that runs it.
//!
//! Each transport is a small POSIX script built from validated values. The
//! Claude Code transport prints the sequence in the JSON field Claude writes;
//! the TTY walk finds the agent's terminal through the process table; the
//! direct transport writes to `/dev/tty` itself.

use crate::agents::custom::{AGENT_REPORT_STATES, HookTransport, is_valid_agent_id};
use crate::agents::integration::hook_input;

/// A ready-to-use guide for reporting through OSC 777 or `--agent-report`.
pub fn protocol_snippet(agent_id: &str) -> String {
    format!(
        "Report to tTerm with OSC 777 on the terminal device, or with the --agent-report helper when the terminal is not reachable:\n\n  report() {{\n    s=\"\\033]777;tterm-agent;{agent_id};$1\\007\"\n    [ -n \"$TMUX\" ] && s=\"\\033Ptmux;\\033$s\\033\\134\"\n    printf '%b' \"$s\" > /dev/tty 2>/dev/null || true\n  }}\n\n  report processing   # working on a turn\n  report waiting      # waiting for you\n  report done         # finished a turn\n  report error        # the turn failed\n  report idle         # stopped by you\n  report ended        # the agent quit\n\nOn Windows, or from a hook without a terminal, run tTerm itself:\n\n  tTerm --agent-report {agent_id} <state>\n"
    )
}

/// The hook command reporting `state` for `agent_id` through `transport`.
pub(super) fn command(
    agent_id: &str,
    transport: &HookTransport,
    process_name: &str,
    state: &str,
) -> Result<String, String> {
    validate_agent_id(agent_id)?;
    validate_state(state)?;
    match transport {
        HookTransport::ClaudeTerminalSequence => Ok(claude_command(agent_id, state)),
        HookTransport::PosixTtyWalk => posix_tty_walk_command(agent_id, process_name, state, false),
        HookTransport::PosixTtyWalkJsonStdout => {
            posix_tty_walk_command(agent_id, process_name, state, true)
        }
        HookTransport::DirectTty => Ok(direct_tty_command(agent_id, state)),
    }
}

fn validate_agent_id(agent_id: &str) -> Result<(), String> {
    if is_valid_agent_id(agent_id) {
        Ok(())
    } else {
        Err(format!(
            "The agent id '{agent_id}' is not a valid lowercase agent identifier."
        ))
    }
}

fn validate_state(state: &str) -> Result<(), String> {
    if AGENT_REPORT_STATES.contains(&state) {
        Ok(())
    } else {
        Err(format!(
            "The state '{state}' is not one of {}.",
            AGENT_REPORT_STATES.join(", ")
        ))
    }
}

fn validate_process_name(process_name: &str) -> Result<(), String> {
    if process_name.is_empty()
        || process_name
            .chars()
            .any(|character| character.is_control() || matches!(character, '\'' | '"' | '\\'))
    {
        return Err(
            "The process name cannot be empty or contain control characters, quotes or backslashes."
                .to_string(),
        );
    }
    Ok(())
}

/// Reads and validates `session_id` and `cwd` from stdin, then prints the OSC
/// sequence in the JSON shape Claude Code writes to its terminal.
fn claude_command(agent_id: &str, state: &str) -> String {
    let input = hook_input::script();
    format!(
        r#"{input}; if [ -n "$sid" ]; then printf '%s' '{{"terminalSequence":"\u001b]777;tterm-agent;{agent_id};{state};'$sid';direct;'$cwd'\u0007"}}'; else printf '%s' '{{"terminalSequence":"\u001b]777;tterm-agent;{agent_id};{state}\u0007"}}'; fi"#
    )
}

/// Walk the process table for the agent's terminal. When the hook has no
/// terminal of its own, write to every terminal running the agent with the
/// session's id so tTerm can route it to the tab that submitted it.
fn posix_tty_walk_command(
    agent_id: &str,
    process_name: &str,
    state: &str,
    json_stdout: bool,
) -> Result<String, String> {
    let process_name = if process_name.is_empty() {
        agent_id
    } else {
        process_name
    };
    validate_process_name(process_name)?;
    let script = [
        hook_input::script(),
        format!(
            r#"ps -A -o pid= -o ppid= -o tty= -o comm= 2>/dev/null | awk -v h=$PPID -v pn='{process_name}' '{AWK}' | while read x t b; do r="{agent_id};{state}"; if [ "$b" = 1 ]; then [ -n "$sid" ] || continue; r="$r;$sid;broadcast"; elif [ -n "$sid" ]; then r="$r;$sid;direct"; fi; [ -z "$sid" ] || r="$r;$cwd"; s="\033]777;tterm-agent;$r\007"; [ "$x" = 0 ] || s="\033Ptmux;\033$s\033\134"; {{ printf "%b" "$s" > "/dev/$t"; }} 2>/dev/null; done"#
        ),
    ]
    .join("; ");
    let script = if json_stdout {
        format!("{script}; printf '{{}}'")
    } else {
        script
    };
    Ok(quote_sh_c(&script))
}

/// Write the report to the terminal device directly, wrapped for tmux
/// passthrough when the hook runs inside tmux.
fn direct_tty_command(agent_id: &str, state: &str) -> String {
    let script = [
        hook_input::script(),
        format!(
            r#"r="{agent_id};{state}"; if [ -n "$sid" ]; then r="$r;$sid;direct;$cwd"; fi; s="\033]777;tterm-agent;$r\007"; if [ -n "$TMUX" ]; then s="\033Ptmux;\033$s\033\134"; fi; {{ printf "%b" "$s" > /dev/tty; }} 2>/dev/null || true"#
        ),
    ]
    .join("; ");
    quote_sh_c(&script)
}

fn quote_sh_c(script: &str) -> String {
    let escaped = script
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('$', "\\$")
        .replace('`', "\\`");
    format!("sh -c \"{escaped}\"")
}

/// awk is single quoted inside the POSIX script. `?` or `??` stands for no
/// terminal; tmux's server is `tmux` or `tmux: server`. The nearest process
/// named `pn` up the hook's ancestors runs it: with a terminal it is the
/// agent on its own, without one the shared server, even when an agent with a
/// terminal started that server and is its parent.
const AWK: &str = concat!(
    r#"function has(p) { return t[p] != "" && t[p] !~ /^[?]/ } "#,
    r#"function emit(p, b,  q, x) { if (t[p] in s) return; s[t[p]] = 1; x = 0; for (q = p; q > 1; q = pp[q]) if (n[q] ~ /^tmux/) x = 1; print x, t[p], b } "#,
    r#"{ pp[$1] = $2; t[$1] = $3; c = $4; for (i = 5; i <= NF; i++) c = c " " $i; sub(/.*\//, "", c); n[$1] = c } "#,
    r#"END { for (p = h; p > 1 && !has(p) && n[p] != pn; p = pp[p]); if (p > 1 && has(p)) emit(p, 0); else for (p in n) if (n[p] == pn && has(p)) emit(p, 1) }"#,
);

/// tTerm's own executable run as the hook on Windows; none if it cannot be
/// located or named without quotes.
pub(super) fn windows_report_command(agent_id: &str, state: &str) -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    report_command(&exe, agent_id, state)
}

/// The command running `exe` to report `state` for `agent_id`.
fn report_command(exe: &std::path::Path, agent_id: &str, state: &str) -> Option<String> {
    let exe = cmd_word(exe)?;
    Some(format!(
        "{exe} {} {agent_id} {state}",
        crate::agents::integration::REPORT_ARG
    ))
}

/// The path as one word cmd reads verbatim, if it or its short name is one.
fn cmd_word(path: &std::path::Path) -> Option<String> {
    let long = path.to_str()?;
    if is_cmd_word(long) {
        return Some(long.to_string());
    }
    short_path(path).filter(|short| is_cmd_word(short))
}

/// Whether cmd reads `text` as one word without changing it: no spaces,
/// separators (`,;=`), quotes, or characters it expands or escapes.
fn is_cmd_word(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_alphanumeric() || r"\:._-~+#$@[]{}'".contains(c))
}

/// The 8.3 name of an existing path, which has no spaces unless the volume
/// does not keep short names.
#[cfg(windows)]
fn short_path(path: &std::path::Path) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::GetShortPathNameW;
    use windows::core::PCWSTR;

    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let needed = unsafe { GetShortPathNameW(PCWSTR(wide.as_ptr()), None) };
    let mut buffer = vec![0u16; usize::try_from(needed).ok()?];
    let length = unsafe { GetShortPathNameW(PCWSTR(wide.as_ptr()), Some(&mut buffer)) };
    let length = usize::try_from(length).ok()?;
    if length == 0 || length >= buffer.len() {
        return None;
    }
    String::from_utf16(&buffer[..length]).ok()
}

#[cfg(not(windows))]
fn short_path(_path: &std::path::Path) -> Option<String> {
    None
}

#[cfg(test)]
mod tests;
