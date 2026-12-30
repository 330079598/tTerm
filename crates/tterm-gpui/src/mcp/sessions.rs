//! Session visibility, summaries and plain-text extraction for MCP.

use std::collections::HashSet;

use serde_json::Value;
use tterm_core::events::mcp::{SessionReadMode, SessionReadPreview};
use tterm_terminal::mode::Modes;
use tterm_terminal::search::SEARCH_CHUNK_ROWS;
use tterm_terminal::snapshot::Row;
use tterm_terminal::terminal::Terminal;

use tterm_mcp::backend::ConnectionInfo;
use tterm_mcp::tools::HostRef;
use tterm_mcp::tools::sessions::{
    DEFAULT_READ_SESSION_LINES, MAX_READ_SESSION_LINES, ReadSessionMode,
    SESSION_WRITE_SSH_ONLY_MESSAGE, SessionSummary, SessionText, unavailable_session_message,
};

use super::catalog::{Catalog, visible_host_ids, visible_hosts};
use super::pump::TabSnapshot;

/// The error returned when a tab has no shell-integration command marks.
pub(crate) const NO_COMMAND_MARKS: &str = "This tab has no shell integration, so the previous command cannot be located. Use mode=\"tail\" instead.";

/// The rendered text of one session read.
pub(crate) struct SessionRender {
    /// The mode that produced the text.
    pub mode: ReadSessionMode,
    /// Whether `tail` or `last_command` fell back to the screen.
    pub fell_back_to_screen: bool,
    /// Plain text without ANSI sequences.
    pub text: String,
}

/// Filters snapshots down to the tabs the user made visible to MCP.
pub(crate) fn filter_visible_sessions(
    snapshots: Vec<TabSnapshot>,
    catalog: &Catalog,
    connection: &ConnectionInfo,
) -> Vec<TabSnapshot> {
    let visible_hosts = visible_host_ids(catalog, connection);
    snapshots
        .into_iter()
        .filter(|snapshot| is_session_visible(snapshot, catalog, &visible_hosts))
        .collect()
}

pub(crate) fn is_session_visible(
    snapshot: &TabSnapshot,
    catalog: &Catalog,
    visible_hosts: &HashSet<String>,
) -> bool {
    match snapshot.kind.as_str() {
        "ssh" => snapshot
            .host_id
            .as_deref()
            .is_some_and(|host_id| visible_hosts.contains(host_id)),
        "local" | "serial" => catalog.settings.local_sessions_visible,
        _ => false,
    }
}

fn session_summary(snapshot: &TabSnapshot) -> SessionSummary {
    SessionSummary {
        id: snapshot.id.clone(),
        title: snapshot.title.clone(),
        kind: snapshot.kind.clone(),
        host_id: snapshot.host_id.clone(),
        is_active: snapshot.is_active,
        window_id: snapshot.window_id.clone(),
        last_active_at: snapshot.last_active_at,
        alternate_screen: snapshot.model.modes().contains(Modes::ALT_SCREEN),
        working_directory: snapshot.working_directory.clone(),
        agent_running: snapshot.agent_running,
    }
}

/// Converts visible tabs into outward session summaries.
pub(crate) fn session_summaries(snapshots: &[TabSnapshot]) -> Vec<SessionSummary> {
    snapshots.iter().map(session_summary).collect()
}

/// Resolves the target tab id and validates the bridge's session nonce.
pub(crate) fn resolve_session<'a>(
    snapshots: &'a [TabSnapshot],
    connection: &ConnectionInfo,
    requested: &str,
) -> Result<&'a TabSnapshot, String> {
    if requested == "current" {
        let Some(context) = &connection.tab_context else {
            return Err(
                "This connection did not identify a current tab. Pass a tab id from list_sessions."
                    .to_string(),
            );
        };
        let snapshot = snapshots
            .iter()
            .find(|snapshot| snapshot.id == context.tab_id)
            .ok_or_else(|| {
                "The current tab is no longer open. Run list_sessions to see the visible tabs."
                    .to_string()
            })?;
        check_nonce(snapshot, context.session_nonce)?;
        return Ok(snapshot);
    }
    let snapshot = snapshots
        .iter()
        .find(|snapshot| snapshot.id == requested)
        .ok_or_else(|| unavailable_session_message(requested))?;
    if let Some(context) = &connection.tab_context
        && context.tab_id == snapshot.id
    {
        check_nonce(snapshot, context.session_nonce)?;
    }
    Ok(snapshot)
}

fn check_nonce(snapshot: &TabSnapshot, expected: Option<u64>) -> Result<(), String> {
    if expected.is_some_and(|nonce| snapshot.session_nonce != Some(nonce)) {
        return Err(
            "The tab's session changed since this connection was opened. Run list_sessions to see the current tab."
                .to_string(),
        );
    }
    Ok(())
}

/// Filters to visible tabs and resolves one requested session, including the
/// bridge's current tab and its nonce.
pub(crate) fn resolve_visible_session(
    snapshots: Vec<TabSnapshot>,
    catalog: &Catalog,
    connection: &ConnectionInfo,
    requested: &str,
) -> Result<TabSnapshot, String> {
    let visible = filter_visible_sessions(snapshots, catalog, connection);
    resolve_session(&visible, connection, requested).cloned()
}

/// Resolves a visible SSH tab on a granted host for `send_to_session`.
///
/// Hidden, unknown and ungranted tabs report the same unavailable-session
/// message as `read_session`; a visible local or serial tab is refused with
/// the SSH-only message.
pub(crate) fn resolve_session_write_target(
    snapshots: Vec<TabSnapshot>,
    catalog: &Catalog,
    connection: &ConnectionInfo,
    requested: &str,
) -> Result<(TabSnapshot, HostRef), String> {
    let visible = filter_visible_sessions(snapshots, catalog, connection);
    let snapshot = resolve_session(&visible, connection, requested)?.clone();
    if snapshot.kind != "ssh" {
        return Err(SESSION_WRITE_SSH_ONLY_MESSAGE.to_string());
    }
    let Some(host_id) = snapshot.host_id.clone() else {
        return Err(unavailable_session_message(requested));
    };
    let host = visible_hosts(catalog, connection)
        .into_iter()
        .find(|host| host.id == host_id)
        .ok_or_else(|| unavailable_session_message(requested))?;
    Ok((
        snapshot,
        HostRef {
            id: host.id,
            name: host.name,
        },
    ))
}

fn argument<'a>(arguments: &'a Value, key: &str) -> Option<&'a Value> {
    arguments.as_object().and_then(|map| map.get(key))
}

fn required_string(arguments: &Value, key: &str) -> Result<String, String> {
    match argument(arguments, key) {
        None | Some(Value::Null) => Err(format!("Missing required argument \"{key}\".")),
        Some(Value::String(text)) => Ok(text.clone()),
        Some(_) => Err(format!("Argument \"{key}\" must be a string.")),
    }
}

fn optional_string(arguments: &Value, key: &str) -> Result<Option<String>, String> {
    match argument(arguments, key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(format!("Argument \"{key}\" must be a string.")),
    }
}

fn bounded_integer(
    arguments: &Value,
    key: &str,
    default: u64,
    minimum: u64,
    maximum: u64,
) -> Result<u64, String> {
    let value = match argument(arguments, key) {
        None | Some(Value::Null) => default,
        Some(value) => match value.as_u64() {
            Some(number) => number,
            None => {
                return Err(format!(
                    "Argument \"{key}\" must be an integer between {minimum} and {maximum}."
                ));
            }
        },
    };
    if value < minimum || value > maximum {
        return Err(format!(
            "Argument \"{key}\" must be between {minimum} and {maximum}."
        ));
    }
    Ok(value)
}

/// Builds the `read_session` approval preview and the resolved tab's host id.
///
/// The arguments are parsed with the same defaults and bounds as the real
/// tool call, and the tab is resolved through the same visibility filter so
/// the dialog shows exactly the tab that will be read.
pub(crate) fn build_session_read_preview(
    snapshots: Vec<TabSnapshot>,
    catalog: &Catalog,
    connection: &ConnectionInfo,
    arguments: &Value,
) -> Result<(SessionReadPreview, Option<String>), String> {
    let session = required_string(arguments, "session")?;
    let requested_mode = match optional_string(arguments, "mode")? {
        Some(mode) => ReadSessionMode::parse(&mode).ok_or_else(|| {
            "Argument \"mode\" must be \"screen\", \"tail\" or \"last_command\".".to_string()
        })?,
        None => ReadSessionMode::Tail,
    };
    let lines = bounded_integer(
        arguments,
        "lines",
        u64::from(DEFAULT_READ_SESSION_LINES),
        1,
        u64::from(MAX_READ_SESSION_LINES),
    )? as u32;
    let snapshot = resolve_visible_session(snapshots, catalog, connection, &session)?;
    let alternate = snapshot.model.modes().contains(Modes::ALT_SCREEN);
    let mode = if alternate {
        SessionReadMode::Screen
    } else {
        match requested_mode {
            ReadSessionMode::Screen => SessionReadMode::Screen,
            ReadSessionMode::Tail => SessionReadMode::Tail,
            ReadSessionMode::LastCommand => SessionReadMode::LastCommand,
        }
    };
    let host_id = if snapshot.kind == "ssh" {
        snapshot.host_id.clone()
    } else {
        None
    };
    Ok((
        SessionReadPreview {
            session_id: snapshot.id,
            title: snapshot.title,
            mode,
            lines,
        },
        host_id,
    ))
}

/// Renders the requested text from one tab snapshot on a worker thread.
pub(crate) fn read_snapshot_text(
    snapshot: &TabSnapshot,
    mode: ReadSessionMode,
    lines: u32,
) -> Result<SessionRender, String> {
    let count = lines.max(1) as usize;
    let model = &snapshot.model;
    let alternate = model.modes().contains(Modes::ALT_SCREEN);
    if alternate && mode != ReadSessionMode::Screen {
        return Ok(SessionRender {
            mode: ReadSessionMode::Screen,
            fell_back_to_screen: true,
            text: screen_text(model, count),
        });
    }
    let text = match mode {
        ReadSessionMode::Screen => screen_text(model, count),
        ReadSessionMode::Tail => tail_text(model, count),
        ReadSessionMode::LastCommand => last_command_text(model, count)?,
    };
    Ok(SessionRender {
        mode,
        fell_back_to_screen: false,
        text,
    })
}

/// Builds the final MCP session text result with redacted content.
pub(crate) fn session_text(
    snapshot: &TabSnapshot,
    render: SessionRender,
    text: String,
) -> SessionText {
    SessionText {
        session_id: snapshot.id.clone(),
        mode: render.mode,
        fell_back_to_screen: render.fell_back_to_screen,
        text,
    }
}

fn row_text(row: &Row) -> String {
    let mut text = String::new();
    for cell in row.cells() {
        if cell.attributes.wide_spacer || cell.attributes.leading_wide_spacer {
            continue;
        }
        text.push(cell.ch);
        if let Some(extra) = &cell.zerowidth {
            for character in extra {
                text.push(*character);
            }
        }
    }
    text.trim_end_matches([' ', '\t']).to_string()
}

fn trim_trailing_blank(rows: &mut Vec<String>) {
    while rows.last().is_some_and(|line| line.trim().is_empty()) {
        rows.pop();
    }
}

fn last_lines(mut rows: Vec<String>, lines: usize) -> String {
    trim_trailing_blank(&mut rows);
    let start = rows.len().saturating_sub(lines);
    rows[start..].join("\n")
}

fn screen_text(model: &Terminal, lines: usize) -> String {
    let snapshot = model.snapshot();
    let rows: Vec<String> = snapshot.rows().iter().map(row_text).collect();
    last_lines(rows, lines)
}

fn tail_text(model: &Terminal, lines: usize) -> String {
    let total = model.retained_rows(0, 0).total_lines();
    let screen_rows = model.grid_size().screen_lines;
    let start = total.saturating_sub(lines.saturating_add(screen_rows));
    let mut text = Vec::new();
    let mut cursor = start;
    while cursor < total {
        let remaining = total - cursor;
        let chunk = model.retained_rows(cursor, remaining.min(SEARCH_CHUNK_ROWS));
        let rows = chunk.rows();
        if rows.is_empty() {
            break;
        }
        for row in rows {
            text.push(String::from_utf16_lossy(row.units()));
        }
        let next = cursor + rows.len();
        if next <= cursor {
            break;
        }
        cursor = next;
    }
    last_lines(text, lines)
}

fn last_command_text(model: &Terminal, lines: usize) -> Result<String, String> {
    if !model.command_marks_enabled() {
        return Err(NO_COMMAND_MARKS.to_string());
    }
    let text = model
        .last_command_output_text()
        .ok_or_else(|| NO_COMMAND_MARKS.to_string())?;
    let all: Vec<&str> = text.lines().collect();
    let start = all.len().saturating_sub(lines);
    Ok(all[start..].join("\n"))
}
