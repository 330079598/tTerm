//! The UI state the WebView keeps in `app_meta`, read and written by the
//! GPUI client.
//!
//! The rows and their JSON shapes are the ones Tauri and React use; see
//! [`tterm_core::frontend_state`]. Both clients share them, so the values here must
//! keep the same shape and the same defaults. A write replaces one row in
//! place: it never deletes a `frontend.` row and never touches
//! `frontend.migrated` or a `frontend.synced.*` fingerprint.

#[cfg(test)]
use rusqlite::Connection;
use serde_json::{Value, json};
#[cfg(not(test))]
use tterm_core::frontend_state::load_value;
use tterm_core::frontend_state::save_value;
#[cfg(test)]
use tterm_core::frontend_state::{read_value, write_value};
use tterm_core::serial::send_store::parse_serial_send_echo;
use tterm_core::session_log::replay::clamp_replay_font_size;
use tterm_core::sftp::view::sort::{
    DEFAULT_SFTP_VIEW_PREFERENCES, SftpSortDirection, SftpViewPreferences,
    normalize_sftp_view_preferences,
};

use crate::sftp_drawer::column_widths::{SFTP_COLUMN_COUNT, SftpColumnWidths};

/// The command key of the SFTP table's column widths.
const SFTP_COLUMN_WIDTHS_KEY: &str = "sftpColumnWidths";
/// The command key of the SFTP listing's sort and hidden-file choice.
const SFTP_VIEW_KEY: &str = "sftpView";
/// The command key of the connections whose serial send bar hides its echo.
const SERIAL_SEND_ECHO_KEY: &str = "serialSendEcho";
/// The command key of whether the compose bar was left open.
const COMMAND_COMPOSER_OPEN_KEY: &str = "commandComposerOpen";
/// The command key of whether the compose bar sends line by line.
const COMMAND_COMPOSER_LINE_BY_LINE_KEY: &str = "commandComposerLineByLine";
/// The command key of the log replay view's font size and fit choice.
const REPLAY_VIEW_KEY: &str = "replayView";

/// How the log library's replay view is drawn; remembered across sessions.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct ReplayViewPreferences {
    /// The replay's own font size, or `None` to use the terminal's.
    pub font_size: Option<f64>,
    /// Draw at the largest font size that fits the panel.
    pub fit_panel: bool,
}

/// The JSON array a saved column layout has, rounded to the tenth a drag
/// reports.
fn sftp_column_widths_value(widths: SftpColumnWidths) -> Value {
    Value::Array(
        widths
            .weights()
            .into_iter()
            .map(|weight| json!((f64::from(weight) * 10.0).round() / 10.0))
            .collect(),
    )
}

/// Reads a saved column layout, falling back to the defaults for anything
/// malformed.
fn sftp_column_widths_from_value(value: &Value) -> SftpColumnWidths {
    let Some(items) = value.as_array() else {
        return SftpColumnWidths::default();
    };
    if items.len() != SFTP_COLUMN_COUNT {
        return SftpColumnWidths::default();
    }
    let stored: Vec<f32> = items
        .iter()
        .map(|item| {
            item.as_f64()
                .filter(|weight| weight.is_finite())
                .map(|weight| weight as f32)
                .unwrap_or(f32::NAN)
        })
        .collect();
    SftpColumnWidths::restored(&stored)
}

/// The JSON object Tauri stores for the listing's preferences.
fn sftp_view_value(preferences: SftpViewPreferences) -> Value {
    let direction = match preferences.sort.direction {
        SftpSortDirection::Asc => "asc",
        SftpSortDirection::Desc => "desc",
    };
    json!({
        "sort": {
            "column": preferences.sort.column.as_str(),
            "direction": direction,
        },
        "showHidden": preferences.show_hidden,
    })
}

/// Reads saved listing preferences through the shared normalizer, which
/// supplies the defaults for a missing or malformed field.
fn sftp_view_from_value(value: &Value) -> SftpViewPreferences {
    serde_json::to_string(value)
        .map(|raw| normalize_sftp_view_preferences(Some(&raw)))
        .unwrap_or(DEFAULT_SFTP_VIEW_PREFERENCES)
}

/// The JSON array of connections whose send bar hides its echo.
fn serial_send_echo_value(hidden: &[String]) -> Value {
    Value::Array(hidden.iter().cloned().map(Value::String).collect())
}

/// Reads the hidden-echo list through the shared parser, which drops items
/// that are not strings.
fn serial_send_echo_from_value(value: &Value) -> Vec<String> {
    serde_json::to_string(value)
        .map(|raw| parse_serial_send_echo(Some(&raw)))
        .unwrap_or_default()
}

/// Reads one boolean flag, treating anything that is not a boolean as off.
fn flag_from_value(value: &Value) -> bool {
    value.as_bool().unwrap_or(false)
}

/// The JSON object Tauri stores for the replay view.
fn replay_view_value(preferences: ReplayViewPreferences) -> Value {
    json!({
        "fontSize": preferences.font_size,
        "fitPanel": preferences.fit_panel,
    })
}

/// Reads the replay view, clamping a finite font size and defaulting a
/// missing or malformed field.
fn replay_view_from_value(value: &Value) -> ReplayViewPreferences {
    let Some(stored) = value.as_object() else {
        return ReplayViewPreferences::default();
    };
    let font_size = stored
        .get("fontSize")
        .and_then(Value::as_f64)
        .filter(|font_size| font_size.is_finite())
        .map(clamp_replay_font_size);
    let fit_panel = stored
        .get("fitPanel")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    ReplayViewPreferences {
        font_size,
        fit_panel,
    }
}

/// Reads a value from the app database, returning `None` when the database
/// is not open yet or the read fails.
///
/// Unit tests never touch the process-wide database: parallel tests would
/// otherwise share one row and see each other's values.
#[cfg(not(test))]
fn stored_value(key: &str) -> Option<Value> {
    match load_value(key) {
        Ok(value) => value,
        Err(error) => {
            eprintln!("tterm-gpui: failed to read frontend state '{key}': {error}");
            None
        }
    }
}

#[cfg(test)]
fn stored_value(_key: &str) -> Option<Value> {
    None
}

/// Writes a value on a named worker thread so the UI thread never waits for
/// the database. A failure is logged, since the choice still holds for this
/// run and only its persistence is lost.
fn persist_value_in_background(key: &'static str, value: Value) {
    #[cfg(test)]
    {
        let _ = (key, value);
    }
    #[cfg(not(test))]
    {
        let spawned = std::thread::Builder::new()
            .name("tterm-frontend-state".to_owned())
            .spawn(move || {
                if let Err(error) = save_value(key, &value) {
                    eprintln!("tterm-gpui: failed to save frontend state '{key}': {error}");
                }
            });
        if let Err(error) = spawned {
            eprintln!("tterm-gpui: failed to start the frontend state writer for '{key}': {error}");
        }
    }
}

/// The column widths a saved layout restores.
///
/// The `_from` and `_to` helpers below take a caller's connection, so the
/// contract tests round-trip them against an in-memory `app_meta`. They are
/// compiled for tests only; the app-level helpers further down use the
/// process-wide database through the shared load and save functions.
#[cfg(test)]
pub(crate) fn load_sftp_column_widths_from(connection: &Connection) -> SftpColumnWidths {
    read_value(connection, SFTP_COLUMN_WIDTHS_KEY)
        .ok()
        .flatten()
        .map(|value| sftp_column_widths_from_value(&value))
        .unwrap_or_default()
}

/// Writes the column widths as the six-number array Tauri reads.
#[cfg(test)]
pub(crate) fn save_sftp_column_widths_to(
    connection: &Connection,
    widths: SftpColumnWidths,
) -> Result<(), String> {
    write_value(
        connection,
        SFTP_COLUMN_WIDTHS_KEY,
        &sftp_column_widths_value(widths),
    )
}

/// The listing preferences a saved layout restores.
#[cfg(test)]
pub(crate) fn load_sftp_view_from(connection: &Connection) -> SftpViewPreferences {
    read_value(connection, SFTP_VIEW_KEY)
        .ok()
        .flatten()
        .map(|value| sftp_view_from_value(&value))
        .unwrap_or(DEFAULT_SFTP_VIEW_PREFERENCES)
}

/// Writes the listing preferences as the object Tauri reads.
#[cfg(test)]
pub(crate) fn save_sftp_view_to(
    connection: &Connection,
    preferences: SftpViewPreferences,
) -> Result<(), String> {
    write_value(connection, SFTP_VIEW_KEY, &sftp_view_value(preferences))
}

/// The connections whose serial send bar hides its echo.
#[cfg(test)]
pub(crate) fn load_serial_send_echo_from(connection: &Connection) -> Vec<String> {
    read_value(connection, SERIAL_SEND_ECHO_KEY)
        .ok()
        .flatten()
        .map(|value| serial_send_echo_from_value(&value))
        .unwrap_or_default()
}

/// Writes the hidden-echo list as the string array Tauri reads.
#[cfg(test)]
pub(crate) fn save_serial_send_echo_to(
    connection: &Connection,
    hidden: &[String],
) -> Result<(), String> {
    write_value(
        connection,
        SERIAL_SEND_ECHO_KEY,
        &serial_send_echo_value(hidden),
    )
}

/// Whether the compose bar was left open.
#[cfg(test)]
pub(crate) fn load_command_composer_open_from(connection: &Connection) -> bool {
    read_value(connection, COMMAND_COMPOSER_OPEN_KEY)
        .ok()
        .flatten()
        .as_ref()
        .is_some_and(flag_from_value)
}

/// Writes whether the compose bar is open.
#[cfg(test)]
pub(crate) fn save_command_composer_open_to(
    connection: &Connection,
    open: bool,
) -> Result<(), String> {
    write_value(connection, COMMAND_COMPOSER_OPEN_KEY, &Value::Bool(open))
}

/// Whether the compose bar sends line by line.
#[cfg(test)]
pub(crate) fn load_command_composer_line_by_line_from(connection: &Connection) -> bool {
    read_value(connection, COMMAND_COMPOSER_LINE_BY_LINE_KEY)
        .ok()
        .flatten()
        .as_ref()
        .is_some_and(flag_from_value)
}

/// Writes whether the compose bar sends line by line.
#[cfg(test)]
pub(crate) fn save_command_composer_line_by_line_to(
    connection: &Connection,
    line_by_line: bool,
) -> Result<(), String> {
    write_value(
        connection,
        COMMAND_COMPOSER_LINE_BY_LINE_KEY,
        &Value::Bool(line_by_line),
    )
}

/// The replay view a saved layout restores.
#[cfg(test)]
pub(crate) fn load_replay_view_from(connection: &Connection) -> ReplayViewPreferences {
    read_value(connection, REPLAY_VIEW_KEY)
        .ok()
        .flatten()
        .map(|value| replay_view_from_value(&value))
        .unwrap_or_default()
}

/// Writes the replay view as the object Tauri reads.
#[cfg(test)]
pub(crate) fn save_replay_view_to(
    connection: &Connection,
    preferences: ReplayViewPreferences,
) -> Result<(), String> {
    write_value(connection, REPLAY_VIEW_KEY, &replay_view_value(preferences))
}

/// The column widths saved for the next drawer.
pub(crate) fn load_sftp_column_widths() -> SftpColumnWidths {
    stored_value(SFTP_COLUMN_WIDTHS_KEY)
        .map(|value| sftp_column_widths_from_value(&value))
        .unwrap_or_default()
}

/// Writes the column widths to the app database.
pub(crate) fn save_sftp_column_widths(widths: SftpColumnWidths) -> Result<(), String> {
    save_value(SFTP_COLUMN_WIDTHS_KEY, &sftp_column_widths_value(widths))
}

/// The listing preferences saved for the next drawer.
pub(crate) fn load_sftp_view() -> SftpViewPreferences {
    stored_value(SFTP_VIEW_KEY)
        .map(|value| sftp_view_from_value(&value))
        .unwrap_or(DEFAULT_SFTP_VIEW_PREFERENCES)
}

/// Writes the listing preferences to the app database.
pub(crate) fn save_sftp_view(preferences: SftpViewPreferences) -> Result<(), String> {
    save_value(SFTP_VIEW_KEY, &sftp_view_value(preferences))
}

/// The hidden-echo list saved for the next send bar.
pub(crate) fn load_serial_send_echo() -> Vec<String> {
    stored_value(SERIAL_SEND_ECHO_KEY)
        .map(|value| serial_send_echo_from_value(&value))
        .unwrap_or_default()
}

/// Saves the hidden-echo list without blocking the UI thread.
pub(crate) fn persist_serial_send_echo(hidden: Vec<String>) {
    persist_value_in_background(SERIAL_SEND_ECHO_KEY, serial_send_echo_value(&hidden));
}

/// Whether the compose bar was left open.
pub(crate) fn load_command_composer_open() -> bool {
    stored_value(COMMAND_COMPOSER_OPEN_KEY)
        .as_ref()
        .is_some_and(flag_from_value)
}

/// Saves whether the compose bar is open without blocking the UI thread.
pub(crate) fn persist_command_composer_open(open: bool) {
    persist_value_in_background(COMMAND_COMPOSER_OPEN_KEY, Value::Bool(open));
}

/// Whether the compose bar sends line by line.
pub(crate) fn load_command_composer_line_by_line() -> bool {
    stored_value(COMMAND_COMPOSER_LINE_BY_LINE_KEY)
        .as_ref()
        .is_some_and(flag_from_value)
}

/// Saves whether the compose bar sends line by line without blocking the UI
/// thread.
pub(crate) fn persist_command_composer_line_by_line(line_by_line: bool) {
    persist_value_in_background(COMMAND_COMPOSER_LINE_BY_LINE_KEY, Value::Bool(line_by_line));
}

/// The replay view saved for the next log library.
pub(crate) fn load_replay_view() -> ReplayViewPreferences {
    stored_value(REPLAY_VIEW_KEY)
        .map(|value| replay_view_from_value(&value))
        .unwrap_or_default()
}

/// Saves the replay view without blocking the UI thread.
pub(crate) fn persist_replay_view(preferences: ReplayViewPreferences) {
    persist_value_in_background(REPLAY_VIEW_KEY, replay_view_value(preferences));
}

#[cfg(test)]
mod tests;
