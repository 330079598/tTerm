//! Searching the plain-text bodies of historical session logs.

use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use super::library::{self, LogSession};

/// Matches returned when the caller does not choose a limit.
pub const DEFAULT_MAX_MATCHES: usize = 50;
/// Largest number of matches a request may ask for.
pub const MAX_SEARCH_MATCHES: usize = 200;
/// Context lines returned before and after a match by default.
pub const DEFAULT_CONTEXT_LINES: usize = 1;
/// Largest context window a request may ask for on either side of a match.
pub const MAX_CONTEXT_LINES: usize = 5;
/// Most sessions one search reads.
pub const MAX_SCANNED_SESSIONS: usize = 50;
/// Most decompressed log bytes one search reads.
pub const MAX_SCANNED_BYTES: u64 = 16 * 1024 * 1024;

/// Defensive per-line cap so a log without newlines cannot exhaust memory.
const MAX_LINE_BYTES: usize = 64 * 1024;
const CANCELLED_MESSAGE: &str = "The session log search was cancelled.";

/// What to search for and how much surrounding context to return.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionLogSearchRequest {
    /// Text to look for in plain-text log lines.
    pub query: String,
    /// Whether matching treats letter case as significant.
    pub case_sensitive: bool,
    /// When set, only this session id is searched.
    pub session_id: Option<String>,
    /// Maximum matches to return, clamped to `1..=MAX_SEARCH_MATCHES`.
    pub max_matches: usize,
    /// Lines of context on each side of a match, clamped to `0..=MAX_CONTEXT_LINES`.
    pub context_lines: usize,
}

/// One matching line together with its session metadata and adjacent lines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionLogMatch {
    /// Id of the session whose log was searched.
    pub session_id: String,
    /// Connection kind recorded in the log header.
    pub session_type: String,
    /// Profile name recorded in the log header.
    pub profile: String,
    /// Host name recorded in the log header.
    pub host: String,
    /// Port recorded in the log header, when it was set.
    pub port: Option<u16>,
    /// Username recorded in the log header, when it was set.
    pub username: Option<String>,
    /// Session start time in Unix milliseconds.
    pub started_at_ms: i64,
    /// One-based line number in the session's plain-text output.
    pub line_number: usize,
    /// Text of the matching line without its newline.
    pub line: String,
    /// Up to the requested number of lines before the match.
    pub before: Vec<String>,
    /// Up to the requested number of lines after the match.
    pub after: Vec<String>,
}

/// Matches found and whether scanning stopped before reading everything.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionLogSearchOutcome {
    /// Matching lines in session order and, within a session, line order.
    pub matches: Vec<SessionLogMatch>,
    /// Number of sessions whose logs were read.
    pub searched_sessions: usize,
    /// Whether sessions, lines or bytes were left unsearched.
    pub truncated: bool,
}

struct SearchConfig {
    needle: String,
    case_sensitive: bool,
    max_matches: usize,
    context_lines: usize,
}

struct SearchProgress {
    remaining_bytes: u64,
    truncated: bool,
    searched_sessions: usize,
    matches: Vec<SessionLogMatch>,
}

struct PendingAfter {
    match_index: usize,
    remaining: usize,
}

enum SessionStop {
    Continue,
    StopAll,
}

enum LineStep {
    Line(String),
    Eof,
    Limit,
    Cancelled,
}

/// Searches plain-text session logs under `root` that pass `allow_session`,
/// ordered newest-first, stopping early on limits or cancellation.
pub fn search_session_logs_in<F>(
    root: &Path,
    request: &SessionLogSearchRequest,
    allow_session: F,
    cancelled: &AtomicBool,
) -> Result<SessionLogSearchOutcome, String>
where
    F: Fn(&LogSession) -> bool,
{
    if request.query.trim().is_empty() {
        return Err("Search query cannot be empty".to_string());
    }
    check_cancelled(cancelled)?;
    if !root.exists() {
        return Ok(SessionLogSearchOutcome {
            matches: Vec::new(),
            searched_sessions: 0,
            truncated: false,
        });
    }
    let config = SearchConfig {
        needle: if request.case_sensitive {
            request.query.clone()
        } else {
            request.query.to_lowercase()
        },
        case_sensitive: request.case_sensitive,
        max_matches: request.max_matches.clamp(1, MAX_SEARCH_MATCHES),
        context_lines: request.context_lines.clamp(0, MAX_CONTEXT_LINES),
    };
    let mut sessions = library::list_sessions_in(root)?;
    check_cancelled(cancelled)?;
    sessions.sort_by(|left, right| {
        right
            .modified_at_ms
            .cmp(&left.modified_at_ms)
            .then_with(|| right.started_at_ms.cmp(&left.started_at_ms))
            .then_with(|| left.id.cmp(&right.id))
    });
    let mut candidates: Vec<LogSession> = sessions
        .into_iter()
        .filter(|session| session.has_plain)
        .filter(|session| {
            request
                .session_id
                .as_deref()
                .is_none_or(|id| session.id.as_str() == id)
        })
        .filter(allow_session)
        .collect();
    let mut truncated = false;
    if candidates.len() > MAX_SCANNED_SESSIONS {
        candidates.truncate(MAX_SCANNED_SESSIONS);
        truncated = true;
    }
    let candidate_count = candidates.len();
    let mut progress = SearchProgress {
        remaining_bytes: MAX_SCANNED_BYTES,
        truncated,
        searched_sessions: 0,
        matches: Vec::new(),
    };
    for (index, session) in candidates.iter().enumerate() {
        check_cancelled(cancelled)?;
        progress.searched_sessions += 1;
        if matches!(
            scan_session(root, session, &config, &mut progress, cancelled)?,
            SessionStop::StopAll
        ) {
            if progress.matches.len() >= config.max_matches
                && !progress.truncated
                && index + 1 < candidate_count
            {
                progress.truncated = true;
            }
            break;
        }
    }
    check_cancelled(cancelled)?;
    Ok(SessionLogSearchOutcome {
        matches: progress.matches,
        searched_sessions: progress.searched_sessions,
        truncated: progress.truncated,
    })
}

fn check_cancelled(cancelled: &AtomicBool) -> Result<(), String> {
    if cancelled.load(Ordering::Relaxed) {
        Err(CANCELLED_MESSAGE.to_string())
    } else {
        Ok(())
    }
}

fn scan_session(
    root: &Path,
    session: &LogSession,
    config: &SearchConfig,
    progress: &mut SearchProgress,
    cancelled: &AtomicBool,
) -> Result<SessionStop, String> {
    let paths = library::plain_paths_of(root, &session.id)?;
    if paths.is_empty() {
        return Ok(SessionStop::Continue);
    }
    let mut line_number = 0usize;
    let mut before: Vec<String> = Vec::new();
    let mut pending: Vec<PendingAfter> = Vec::new();
    let mut max_reached = false;
    let mut peeking = false;
    for path in &paths {
        check_cancelled(cancelled)?;
        let mut reader = BufReader::new(library::open_log(path)?);
        let mut first_line = true;
        loop {
            let step = read_step(
                &mut reader,
                &mut progress.remaining_bytes,
                &mut progress.truncated,
                cancelled,
                path,
            )?;
            let line = match step {
                LineStep::Line(line) => line,
                LineStep::Eof => break,
                LineStep::Limit => return Ok(SessionStop::StopAll),
                LineStep::Cancelled => return Err(CANCELLED_MESSAGE.to_string()),
            };
            if first_line {
                first_line = false;
                if line.starts_with(library::PLAIN_HEADER) {
                    let metadata = read_step(
                        &mut reader,
                        &mut progress.remaining_bytes,
                        &mut progress.truncated,
                        cancelled,
                        path,
                    )?;
                    match metadata {
                        LineStep::Line(_) | LineStep::Eof => continue,
                        LineStep::Limit => return Ok(SessionStop::StopAll),
                        LineStep::Cancelled => return Err(CANCELLED_MESSAGE.to_string()),
                    }
                }
            }
            if peeking {
                progress.truncated = true;
                return Ok(SessionStop::StopAll);
            }
            line_number += 1;
            fill_after(&mut progress.matches, &mut pending, &line);
            if !max_reached && line_matches(&line, config) {
                let index = progress.matches.len();
                progress
                    .matches
                    .push(build_match(session, line_number, &line, &before));
                if config.context_lines > 0 {
                    pending.push(PendingAfter {
                        match_index: index,
                        remaining: config.context_lines,
                    });
                }
                if progress.matches.len() >= config.max_matches {
                    max_reached = true;
                }
            } else if max_reached && line_matches(&line, config) {
                progress.truncated = true;
            }
            if config.context_lines > 0 {
                if before.len() == config.context_lines {
                    before.remove(0);
                }
                before.push(line);
            }
            if max_reached && pending.is_empty() {
                peeking = true;
            }
        }
    }
    Ok(if max_reached {
        SessionStop::StopAll
    } else {
        SessionStop::Continue
    })
}

fn read_step(
    reader: &mut impl BufRead,
    budget: &mut u64,
    truncated: &mut bool,
    cancelled: &AtomicBool,
    path: &Path,
) -> Result<LineStep, String> {
    read_line_capped(reader, budget, truncated, cancelled)
        .map_err(|error| format!("Failed to read terminal log '{}': {error}", path.display()))
}

fn read_line_capped(
    reader: &mut impl BufRead,
    budget: &mut u64,
    truncated: &mut bool,
    cancelled: &AtomicBool,
) -> std::io::Result<LineStep> {
    let mut kept: Vec<u8> = Vec::new();
    let mut saw_any = false;
    loop {
        if cancelled.load(Ordering::Relaxed) {
            return Ok(LineStep::Cancelled);
        }
        let (consume, complete) = {
            let available = match reader.fill_buf() {
                Ok(buffer) => buffer,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            if available.is_empty() {
                return Ok(if saw_any {
                    LineStep::Line(decode_line(&kept))
                } else {
                    LineStep::Eof
                });
            }
            if *budget == 0 {
                *truncated = true;
                return Ok(LineStep::Limit);
            }
            let take = available
                .len()
                .min(usize::try_from(*budget).unwrap_or(usize::MAX));
            let newline = available[..take].iter().position(|&byte| byte == b'\n');
            let (consume, content_len, complete) = match newline {
                Some(index) => (index + 1, index, true),
                None => (take, take, false),
            };
            append_kept(&mut kept, &available[..content_len]);
            (consume, complete)
        };
        reader.consume(consume);
        *budget -= consume as u64;
        saw_any = true;
        if complete {
            return Ok(LineStep::Line(decode_line(&kept)));
        }
    }
}

fn append_kept(kept: &mut Vec<u8>, data: &[u8]) {
    if kept.len() >= MAX_LINE_BYTES {
        return;
    }
    let room = MAX_LINE_BYTES - kept.len();
    kept.extend_from_slice(&data[..data.len().min(room)]);
}

fn decode_line(bytes: &[u8]) -> String {
    let mut text = String::from_utf8_lossy(bytes).into_owned();
    if text.ends_with('\r') {
        text.pop();
    }
    text
}

fn fill_after(matches: &mut [SessionLogMatch], pending: &mut Vec<PendingAfter>, line: &str) {
    for entry in pending.iter_mut() {
        if let Some(session_match) = matches.get_mut(entry.match_index) {
            session_match.after.push(line.to_string());
        }
        entry.remaining = entry.remaining.saturating_sub(1);
    }
    pending.retain(|entry| entry.remaining > 0);
}

fn line_matches(line: &str, config: &SearchConfig) -> bool {
    if config.case_sensitive {
        line.contains(&config.needle)
    } else {
        line.to_lowercase().contains(&config.needle)
    }
}

fn build_match(
    session: &LogSession,
    line_number: usize,
    line: &str,
    before: &[String],
) -> SessionLogMatch {
    SessionLogMatch {
        session_id: session.id.clone(),
        session_type: session.session_type.clone(),
        profile: session.profile.clone(),
        host: session.host.clone(),
        port: (session.port != 0).then_some(session.port),
        username: (!session.username.is_empty()).then(|| session.username.clone()),
        started_at_ms: i64::try_from(session.started_at_ms).unwrap_or(i64::MAX),
        line_number,
        line: line.to_string(),
        before: before.to_vec(),
        after: Vec::new(),
    }
}

#[cfg(test)]
mod tests;
