//! The rows the log library lists and the labels it prints for them.
//!
//! The WebView receives the same fields as JSON from `list_terminal_logs`; the
//! native client decodes that shape into [`LogEntry`] and formats it the way
//! `logSessions.ts` and `terminalLogRecording.ts` do.

use chrono::TimeZone as _;
use serde::Deserialize;

/// One logged session, as `list_terminal_logs` reports it.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) struct LogEntry {
    pub(super) id: String,
    pub(super) session_type: String,
    pub(super) profile: String,
    pub(super) host: String,
    pub(super) port: u16,
    pub(super) username: String,
    pub(super) tab_id: String,
    pub(super) started_at_ms: u64,
    pub(super) modified_at_ms: u64,
    pub(super) raw_bytes: u64,
    pub(super) plain_bytes: u64,
    pub(super) has_raw: bool,
    pub(super) has_plain: bool,
    pub(super) recording: bool,
}

impl LogEntry {
    /// What the list calls a session: its connection, or `local` for a local
    /// shell, as `logSessionTitle` does.
    pub(super) fn title(&self, local: &str) -> String {
        if self.session_type != "ssh" {
            return local.to_string();
        }
        if !self.profile.is_empty() {
            return self.profile.clone();
        }
        if !self.host.is_empty() {
            return self.host.clone();
        }
        self.id.clone()
    }

    /// Where an SSH session went; nothing for a local shell.
    pub(super) fn target(&self) -> Option<String> {
        if self.session_type != "ssh" {
            return None;
        }
        let host = if self.port != 0 && self.port != 22 {
            format!("{}:{}", self.host, self.port)
        } else {
            self.host.clone()
        };
        if self.username.is_empty() {
            Some(host)
        } else {
            Some(format!("{}@{host}", self.username))
        }
    }

    /// The folders the session's files are in below the log directory, or `""`
    /// at the top.
    pub(super) fn folder(&self) -> &str {
        self.id.rsplit_once('/').map_or("", |(folder, _)| folder)
    }

    /// The session's base file name, without its folders.
    pub(super) fn base_name(&self) -> &str {
        self.id.rsplit_once('/').map_or(&self.id, |(_, base)| base)
    }

    /// The bytes every file of the session takes.
    pub(super) fn size_bytes(&self) -> u64 {
        self.raw_bytes.saturating_add(self.plain_bytes)
    }

    /// The session's start in the machine's local time, or `unknown`.
    pub(super) fn started_label(&self, unknown: &str) -> String {
        if self.started_at_ms == 0 {
            return unknown.to_string();
        }
        let Ok(milliseconds) = i64::try_from(self.started_at_ms) else {
            return unknown.to_string();
        };
        chrono::Local
            .timestamp_millis_opt(milliseconds)
            .single()
            .map(|moment| moment.format("%Y-%m-%d %H:%M").to_string())
            .unwrap_or_else(|| unknown.to_string())
    }
    /// Whether this session matches the list filter, matching `matchesLogFilter`.
    pub(super) fn matches_filter(&self, query: &str) -> bool {
        let needle = query.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return true;
        }
        [&self.profile, &self.host, &self.username, &self.id]
            .into_iter()
            .any(|field| field.to_ascii_lowercase().contains(&needle))
    }
}

/// The newest log a tab wrote, if it wrote one.
///
/// Prefers ids recorded for `tab_id` in the current run (newest first), then
/// falls back to matching `entry.tab_id` by start and modification times, as
/// `findTabLog` does.
pub(super) fn find_tab_log<'a>(
    entries: &'a [LogEntry],
    tab_id: &str,
    logged_ids: &[String],
) -> Option<&'a LogEntry> {
    for id in logged_ids.iter().rev() {
        if let Some(entry) = entries.iter().find(|entry| &entry.id == id) {
            return Some(entry);
        }
    }
    entries
        .iter()
        .filter(|entry| entry.tab_id == tab_id)
        .max_by_key(|entry| (entry.started_at_ms, entry.modified_at_ms))
}

/// A byte count in the units the reference panels print.
pub(super) fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    if bytes == 0 {
        return "0 B".to_string();
    }
    let mut index = 0;
    let mut value = bytes as f64;
    while value >= 1024.0 && index + 1 < UNITS.len() {
        value /= 1024.0;
        index += 1;
    }
    if value >= 10.0 || index == 0 {
        format!("{value:.0} {}", UNITS[index])
    } else {
        format!("{value:.1} {}", UNITS[index])
    }
}
