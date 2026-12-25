//! tTerm run as an agent's hook on Windows (`--agent-report <agent> <state>`).
//!
//! Codex starts its hooks through `cmd /C` with a hidden console of their
//! own, so the hook cannot write the report to its output. It attaches to the
//! agent's console instead and writes it there, and ConPTY forwards it to the
//! tab like the agent's own output. The agent's console is the first one up
//! the hook's ancestors with a window: a hidden console has none, a
//! pseudoconsole has one, up to the nearest process of the agent. Without
//! one, the agent runs its sessions in a background server, and the report
//! goes with the session's id to every console running the agent, as on Unix.

use std::collections::{HashMap, HashSet};
use std::io::{IsTerminal, Read};

use windows::Win32::Foundation::{CloseHandle, E_FAIL};
use windows::Win32::System::Console::GetConsoleWindow;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::core::w;

use crate::agents::custom::{AGENT_REPORT_STATES, is_valid_agent_id};
use crate::agents::integration::REPORT_ARG;
use crate::terminal::console_reset::{with_console, write_sequence};

/// The most of the hook's input read for the session's id.
const MAX_INPUT_BYTES: u64 = 1 << 20;
/// The longest session id or directory a report may carry.
const MAX_SESSION_LEN: usize = 64;
const MAX_CWD_LEN: usize = 16_384;

/// The parsed flags of one `--agent-report` invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ReportArgs {
    agent: String,
    state: String,
    session: Option<String>,
    cwd: Option<String>,
    json_stdout: bool,
    process: Option<String>,
}

/// Reports for the agent when tTerm was started as its hook; returns the exit
/// code. Call first thing in `main`, before Tauri starts.
pub fn run_helper_if_requested() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) != Some(REPORT_ARG) {
        return None;
    }
    let mut report = match parse_args(&args[1..]) {
        Ok(report) => report,
        Err(code) => return Some(code),
    };
    if (report.session.is_none() || report.cwd.is_none()) && !std::io::stdin().is_terminal() {
        let metadata = read_metadata();
        if report.session.is_none() {
            report.session = metadata.session;
        }
        if report.cwd.is_none() {
            report.cwd = metadata.cwd;
        }
    }
    report_here(&report);
    if report.json_stdout {
        println!("{{}}");
    }
    // Like the hook on Unix, finding no console is not the hook's failure.
    Some(0)
}

fn parse_args(args: &[String]) -> Result<ReportArgs, i32> {
    let mut iter = args.iter();
    let Some(agent) = iter.next() else {
        return Err(2);
    };
    let Some(state) = iter.next() else {
        return Err(2);
    };
    if !is_valid_agent_id(agent) || !AGENT_REPORT_STATES.contains(&state.as_str()) {
        return Err(2);
    }
    let mut report = ReportArgs {
        agent: agent.clone(),
        state: state.clone(),
        session: None,
        cwd: None,
        json_stdout: false,
        process: None,
    };
    while let Some(flag) = iter.next() {
        match flag.as_str() {
            "--session" => {
                let value = iter.next().ok_or(2)?;
                report.session = Some(validate_session(value).ok_or(2)?);
            }
            "--cwd" => {
                let value = iter.next().ok_or(2)?;
                report.cwd = Some(validate_cwd(value).ok_or(2)?);
            }
            "--process" => {
                let value = iter.next().ok_or(2)?;
                report.process = Some(validate_process_name(value).ok_or(2)?);
            }
            "--json-stdout" => report.json_stdout = true,
            _ => return Err(2),
        }
    }
    Ok(report)
}

fn validate_session(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let first = *bytes.first()?;
    let last = *bytes.last()?;
    if bytes.len() > MAX_SESSION_LEN
        || !first.is_ascii_alphanumeric()
        || !last.is_ascii_alphanumeric()
        || value.contains("..")
        || !bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b'_' | b'.'))
    {
        return None;
    }
    Some(value.to_string())
}

fn validate_cwd(value: &str) -> Option<String> {
    if value.is_empty() || value.len() > MAX_CWD_LEN || value.chars().any(char::is_control) {
        return None;
    }
    Some(value.to_string())
}

fn validate_process_name(value: &str) -> Option<String> {
    if value.is_empty()
        || value
            .chars()
            .any(|character| character.is_control() || matches!(character, '\'' | '"' | '\\'))
    {
        return None;
    }
    Some(value.to_string())
}

fn report_here(report: &ReportArgs) {
    let processes = processes();
    let mut consoles = HashSet::new();
    let own = report_sequence(
        &report.agent,
        &report.state,
        report.session.as_deref(),
        report.cwd.as_deref(),
        false,
    );
    let process_name = report.process.as_deref().unwrap_or(&report.agent);
    let mut seen = HashSet::new();
    let mut pid = processes.get(&std::process::id()).map(|process| process.0);
    // A parent id may have been reused; the set ends a cycle that makes.
    while let Some(current) = pid.filter(|&pid| pid != 0 && seen.insert(pid)) {
        if write_to_console(current, &own, &mut consoles) {
            return;
        }
        let Some((parent, name)) = processes.get(&current) else {
            break;
        };
        // The nearest agent runs the hook. Without a console it is the
        // background server, whose parent may be the agent that started it.
        if process_matches(name, process_name) {
            break;
        }
        pid = Some(*parent);
    }
    let Some(session) = report.session.as_deref() else {
        return;
    };
    let addressed = report_sequence(
        &report.agent,
        &report.state,
        Some(session),
        report.cwd.as_deref(),
        true,
    );
    for (pid, (_, name)) in &processes {
        if process_matches(name, process_name) {
            write_to_console(*pid, &addressed, &mut consoles);
        }
    }
}

fn process_matches(name: &str, expected: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let expected = expected.to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    let expected = expected.strip_suffix(".exe").unwrap_or(&expected);
    name == expected
}

/// Scope distinguishes a report from this console from the shared server's fanout.
fn report_sequence(
    agent: &str,
    state: &str,
    session: Option<&str>,
    cwd: Option<&str>,
    broadcast: bool,
) -> String {
    let scope = if broadcast { "broadcast" } else { "direct" };
    let cwd = cwd
        .map(|cwd| {
            percent_encoding::utf8_percent_encode(cwd, percent_encoding::NON_ALPHANUMERIC)
                .to_string()
        })
        .unwrap_or_default();
    match session {
        Some(session) => {
            format!("\x1b]777;tterm-agent;{agent};{state};{session};{scope};{cwd}\x07")
        }
        None => format!("\x1b]777;tterm-agent;{agent};{state}\x07"),
    }
}

/// Writes `sequence` to the console process `pid` runs in if that console
/// has a window, once per console. Returns whether it has one.
fn write_to_console(pid: u32, sequence: &str, consoles: &mut HashSet<usize>) -> bool {
    let mut found = false;
    let _ = with_console(pid, w!("CONOUT$"), |output| {
        let window = unsafe { GetConsoleWindow() };
        if window.is_invalid() {
            return Err(E_FAIL.into());
        }
        found = true;
        if !consoles.insert(window.0 as usize) {
            return Ok(());
        }
        write_sequence(output, sequence)
    });
    found
}

/// Every process's parent and executable name, by id.
fn processes() -> HashMap<u32, (u32, String)> {
    let mut processes = HashMap::new();
    let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return processes;
    };
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut next = unsafe { Process32FirstW(snapshot, &mut entry) };
    while next.is_ok() {
        let length = entry
            .szExeFile
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(entry.szExeFile.len());
        let name = String::from_utf16_lossy(&entry.szExeFile[..length]);
        processes.insert(entry.th32ProcessID, (entry.th32ParentProcessID, name));
        next = unsafe { Process32NextW(snapshot, &mut entry) };
    }
    let _ = unsafe { CloseHandle(snapshot) };
    processes
}

#[derive(Default)]
struct HookMetadata {
    session: Option<String>,
    cwd: Option<String>,
}

fn read_metadata() -> HookMetadata {
    let mut input = Vec::new();
    if std::io::stdin()
        .take(MAX_INPUT_BYTES)
        .read_to_end(&mut input)
        .is_err()
    {
        return HookMetadata::default();
    }
    parse_metadata(&input)
}

/// Never interpolate raw JSON into an OSC; validate then encode its directory.
fn parse_metadata(input: &[u8]) -> HookMetadata {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(input) else {
        return HookMetadata::default();
    };
    let session = session_from_metadata(&value);
    let cwd = value
        .get("cwd")
        .and_then(|value| value.as_str())
        .and_then(validate_cwd);
    HookMetadata { session, cwd }
}

/// Reads the first non-empty session key, preferring `session_id` and
/// falling back to Antigravity CLI's conversation ids.
fn session_from_metadata(value: &serde_json::Value) -> Option<String> {
    for key in ["session_id", "rootConversationId", "conversationId"] {
        if let Some(session) = value.get(key).and_then(|value| value.as_str())
            && !session.is_empty()
        {
            return validate_session(session);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_string()).collect()
    }

    #[test]
    fn parses_the_same_flags_as_the_unix_helper() {
        let report = parse_args(&args(&[
            "codex",
            "done",
            "--session",
            "abc_1.2",
            "--cwd",
            "C:\\work dir",
            "--process",
            "my-agent",
            "--json-stdout",
        ]))
        .expect("valid report arguments");
        assert_eq!(report.agent, "codex");
        assert_eq!(report.state, "done");
        assert_eq!(report.session.as_deref(), Some("abc_1.2"));
        assert_eq!(report.cwd.as_deref(), Some("C:\\work dir"));
        assert_eq!(report.process.as_deref(), Some("my-agent"));
        assert!(report.json_stdout);
    }

    #[test]
    fn rejects_invalid_agents_states_sessions_and_flags() {
        for values in [
            vec![],
            vec!["codex"],
            vec!["Codex", "done"],
            vec!["-codex", "done"],
            vec!["", "done"],
            vec!["codex", "sleeping"],
            vec!["codex", "done\x07"],
            vec!["codex", "done", "--unknown"],
            vec!["codex", "done", "--session"],
            vec!["codex", "done", "--cwd"],
            vec!["codex", "done", "--process"],
            vec!["codex", "done", "--session", "a..b"],
            vec!["codex", "done", "--session", "-abc"],
            vec!["codex", "done", "--session", "abc; rm -rf ~"],
            vec!["codex", "done", "--cwd", "/bad\nline"],
            vec!["codex", "done", "--process", "bad\\name"],
            vec!["codex", "done", "--process", ""],
        ] {
            assert_eq!(parse_args(&args(&values)), Err(2), "{values:?}");
        }
    }

    #[test]
    fn matches_process_names_with_or_without_exe() {
        assert!(process_matches("codex.exe", "codex"));
        assert!(process_matches("CODEX.EXE", "codex"));
        assert!(process_matches("codex", "codex.exe"));
        assert!(process_matches("codex.exe", "codex.exe"));
        assert!(process_matches("my-agent.exe", "MY-AGENT"));
        assert!(!process_matches("claude.exe", "codex"));
        assert!(!process_matches("codex", "my-agent"));
    }

    #[test]
    fn both_agents_report_their_session_to_their_own_console() {
        for agent in ["claude", "codex"] {
            assert_eq!(
                report_sequence(agent, "processing", Some("abc-123"), None, false),
                format!("\x1b]777;tterm-agent;{agent};processing;abc-123;direct;\x07")
            );
        }
        assert_eq!(
            report_sequence("codex", "done", Some("abc-123"), None, true),
            "\x1b]777;tterm-agent;codex;done;abc-123;broadcast;\x07"
        );
        assert_eq!(
            report_sequence("claude", "done", None, None, false),
            "\x1b]777;tterm-agent;claude;done\x07"
        );
    }

    #[test]
    fn hook_json_cwd_is_validated_and_encoded_with_session() {
        let metadata = parse_metadata(br#"{"session_id":"abc-123","cwd":"C:\\work dir;name"}"#);
        assert_eq!(metadata.session.as_deref(), Some("abc-123"));
        assert_eq!(
            report_sequence(
                "claude",
                "done",
                metadata.session.as_deref(),
                metadata.cwd.as_deref(),
                false
            ),
            "\x1b]777;tterm-agent;claude;done;abc-123;direct;C%3A%5Cwork%20dir%3Bname\x07"
        );
        for cwd in [
            "/bad\nline",
            "/bad\rline",
            "/bad\tline",
            "/bad\0line",
            "/bad\u{1b}line",
            "/bad\u{85}line",
        ] {
            let input = serde_json::json!({"session_id":"abc-123", "cwd":cwd});
            assert!(parse_metadata(input.to_string().as_bytes()).cwd.is_none());
        }
        assert!(
            parse_metadata(br#"{"session_id":"abc; rm -rf ~"}"#)
                .session
                .is_none()
        );
        assert_eq!(
            parse_metadata(br#"{"session_id":"abc_1.2"}"#)
                .session
                .as_deref(),
            Some("abc_1.2")
        );
        assert!(
            parse_metadata(br#"{"session_id":"a..b"}"#)
                .session
                .is_none()
        );
        assert!(parse_metadata(b"{").session.is_none());
    }

    #[test]
    fn finds_a_live_child_and_its_known_parent() {
        use std::io::{BufRead, BufReader};
        use std::process::{Command, Stdio};

        let mut child = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "[Console]::WriteLine('ready'); [void][Console]::ReadLine()",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let child_id = child.id();
        let parent_id = std::process::id();
        let mut ready = String::new();
        let handshake = BufReader::new(child.stdout.take().unwrap()).read_line(&mut ready);
        let snapshot = processes();
        let status = child.wait().unwrap();

        handshake.unwrap();
        assert_eq!(ready.trim_end(), "ready");
        assert!(status.success(), "child {child_id} exited with {status}");
        let (parent, executable) = snapshot
            .get(&child_id)
            .unwrap_or_else(|| panic!("missing child {child_id} of {parent_id}"));
        assert_eq!(*parent, parent_id, "parent of child {child_id}");
        assert!(executable.eq_ignore_ascii_case("powershell.exe"));
        assert!(
            snapshot.contains_key(&parent_id),
            "missing parent {parent_id}"
        );
    }
}
