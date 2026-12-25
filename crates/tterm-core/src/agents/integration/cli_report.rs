//! The cross-platform `--agent-report` helper: `tTerm --agent-report <agent> <state>`.
//!
//! On Windows it delegates to the console report helper. On Unix it writes the
//! OSC 777 report to the controlling terminal when there is one, and follows the
//! process table to the agent's terminal otherwise, like the hooks do.

#[cfg(unix)]
use crate::agents::custom::{AGENT_REPORT_STATES, is_valid_agent_id};
#[cfg(unix)]
use crate::agents::integration::REPORT_ARG;
#[cfg(unix)]
use std::collections::HashSet;

/// The most of a hook's stdin JSON read for session metadata.
#[cfg(unix)]
const MAX_INPUT_BYTES: u64 = 1 << 20;
/// The longest session id or directory a report may carry.
#[cfg(unix)]
const MAX_SESSION_LEN: usize = 64;
#[cfg(unix)]
const MAX_CWD_LEN: usize = 16_384;

/// The parsed flags of one `--agent-report` invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg(unix)]
struct ReportArgs {
    agent: String,
    state: String,
    session: Option<String>,
    cwd: Option<String>,
    json_stdout: bool,
    process: Option<String>,
}

/// Reports for the agent when tTerm was started as its hook; returns the
/// exit code, or `None` when the arguments do not request a report.
#[cfg(windows)]
pub fn run_helper_if_requested() -> Option<i32> {
    crate::agents::integration::console_report::run_helper_if_requested()
}

/// Reports for the agent when tTerm was started as its hook; returns the
/// exit code, or `None` when the arguments do not request a report.
#[cfg(unix)]
pub fn run_helper_if_requested() -> Option<i32> {
    use std::io::IsTerminal;

    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) != Some(REPORT_ARG) {
        return None;
    }
    let mut report = match parse_args(&args[1..]) {
        Ok(report) => report,
        Err(code) => return Some(code),
    };
    if (report.session.is_none() || report.cwd.is_none()) && !std::io::stdin().is_terminal() {
        let metadata = read_stdin_metadata();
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
    Some(0)
}

#[cfg(unix)]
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

#[cfg(unix)]
#[derive(Default, Debug, PartialEq, Eq)]
struct HookMetadata {
    session: Option<String>,
    cwd: Option<String>,
}

#[cfg(unix)]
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
#[cfg(unix)]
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

#[cfg(unix)]
fn read_stdin_metadata() -> HookMetadata {
    use std::io::Read;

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

#[cfg(unix)]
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

#[cfg(unix)]
fn validate_cwd(value: &str) -> Option<String> {
    if value.is_empty() || value.len() > MAX_CWD_LEN || value.chars().any(char::is_control) {
        return None;
    }
    Some(value.to_string())
}

#[cfg(unix)]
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

#[cfg(unix)]
fn format_sequence(
    agent: &str,
    state: &str,
    session: Option<&str>,
    scope: Option<&str>,
    cwd: Option<&str>,
) -> String {
    let mut sequence = format!("\x1b]777;tterm-agent;{agent};{state}");
    if let Some(session) = session {
        let scope = scope.unwrap_or("direct");
        let cwd = cwd
            .map(|cwd| {
                percent_encoding::utf8_percent_encode(cwd, percent_encoding::NON_ALPHANUMERIC)
                    .to_string()
            })
            .unwrap_or_default();
        sequence.push_str(&format!(";{session};{scope};{cwd}"));
    }
    sequence.push('\x07');
    sequence
}

#[cfg(unix)]
fn wrap_tmux(sequence: &str, in_tmux: bool) -> String {
    if in_tmux {
        format!("\x1bPtmux;\x1b{sequence}\x1b\\")
    } else {
        sequence.to_string()
    }
}

#[cfg(unix)]
fn in_tmux() -> bool {
    std::env::var("TMUX")
        .map(|value| !value.is_empty())
        .unwrap_or(false)
}

#[cfg(unix)]
fn write_tty_path(path: &std::path::Path, sequence: &str) -> Result<(), String> {
    use std::io::Write;

    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .map_err(|error| format!("Failed to open {}: {error}", path.display()))?;
    file.write_all(sequence.as_bytes())
        .map_err(|error| format!("Failed to write {}: {error}", path.display()))
}

#[cfg(unix)]
fn report_here(report: &ReportArgs) {
    let tmux = in_tmux();
    let direct = format_sequence(
        &report.agent,
        &report.state,
        report.session.as_deref(),
        Some("direct"),
        report.cwd.as_deref(),
    );
    if write_tty_path(std::path::Path::new("/dev/tty"), &wrap_tmux(&direct, tmux)).is_ok() {
        return;
    }
    let process_name = report.process.as_deref().unwrap_or(&report.agent);
    let table = read_process_table();
    let targets = tty_targets(std::process::id(), process_name, &table);
    for target in targets {
        if target.broadcast && report.session.is_none() {
            continue;
        }
        let scope = if target.broadcast {
            "broadcast"
        } else {
            "direct"
        };
        let sequence = format_sequence(
            &report.agent,
            &report.state,
            report.session.as_deref(),
            Some(scope),
            report.cwd.as_deref(),
        );
        let path = std::path::PathBuf::from(format!("/dev/{}", target.tty));
        let _ = write_tty_path(&path, &wrap_tmux(&sequence, target.tmux));
    }
}

#[cfg(unix)]
fn read_process_table() -> String {
    let output = std::process::Command::new("ps")
        .args([
            "-A", "-o", "pid=", "-o", "ppid=", "-o", "tty=", "-o", "comm=",
        ])
        .output();
    match output {
        Ok(output) if output.status.success() => {
            String::from_utf8_lossy(&output.stdout).into_owned()
        }
        _ => String::new(),
    }
}

#[cfg(unix)]
struct ProcessInfo {
    parent: u32,
    tty: String,
    comm: String,
}

#[cfg(unix)]
fn parse_process_table(table: &str) -> std::collections::BTreeMap<u32, ProcessInfo> {
    let mut processes = std::collections::BTreeMap::new();
    for line in table.lines() {
        let mut parts = line.split_whitespace();
        let Some(pid) = parts.next().and_then(|value| value.parse::<u32>().ok()) else {
            continue;
        };
        let Some(parent) = parts.next().and_then(|value| value.parse::<u32>().ok()) else {
            continue;
        };
        let Some(tty) = parts.next() else {
            continue;
        };
        let comm = parts.collect::<Vec<_>>().join(" ");
        let comm = comm.rsplit('/').next().unwrap_or(&comm).to_string();
        processes.insert(
            pid,
            ProcessInfo {
                parent,
                tty: tty.to_string(),
                comm,
            },
        );
    }
    processes
}

#[cfg(unix)]
fn tty_path_valid(tty: &str) -> bool {
    !tty.is_empty()
        && !tty.starts_with('?')
        && !tty.starts_with('/')
        && !tty.contains("..")
        && tty.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '/' | '-' | '_' | '.')
        })
}

#[cfg(unix)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct TtyTarget {
    tty: String,
    broadcast: bool,
    tmux: bool,
}

#[cfg(unix)]
fn process_in_tmux(pid: u32, processes: &std::collections::BTreeMap<u32, ProcessInfo>) -> bool {
    let mut seen: HashSet<u32> = HashSet::new();
    let mut current = pid;
    while current > 1 && seen.insert(current) {
        let Some(process) = processes.get(&current) else {
            break;
        };
        if process.comm.starts_with("tmux") {
            return true;
        }
        current = process.parent;
    }
    false
}

#[cfg(unix)]
fn tty_targets(me: u32, process_name: &str, table: &str) -> Vec<TtyTarget> {
    let processes = parse_process_table(table);
    let has = |pid: u32| {
        processes
            .get(&pid)
            .is_some_and(|process| tty_path_valid(&process.tty))
    };
    let mut pid = me;
    let mut visited: HashSet<u32> = HashSet::new();
    while pid > 1
        && visited.insert(pid)
        && !has(pid)
        && processes
            .get(&pid)
            .is_some_and(|process| process.comm != process_name)
    {
        match processes.get(&pid) {
            Some(process) => pid = process.parent,
            None => {
                pid = 0;
                break;
            }
        }
    }
    if pid > 1 && has(pid) {
        return processes
            .get(&pid)
            .filter(|process| tty_path_valid(&process.tty))
            .map(|process| {
                vec![TtyTarget {
                    tty: process.tty.clone(),
                    broadcast: false,
                    tmux: process_in_tmux(pid, &processes),
                }]
            })
            .unwrap_or_default();
    }
    let mut targets: Vec<TtyTarget> = Vec::new();
    for (&target_pid, process) in &processes {
        if process.comm == process_name
            && tty_path_valid(&process.tty)
            && !targets.iter().any(|target| target.tty == process.tty)
        {
            targets.push(TtyTarget {
                tty: process.tty.clone(),
                broadcast: true,
                tmux: process_in_tmux(target_pid, &processes),
            });
        }
    }
    targets.sort_by(|left, right| left.tty.cmp(&right.tty));
    targets
}

#[cfg(all(test, unix))]
mod tests;
