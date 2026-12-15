//! The shared UI state's round trips against an in-memory `app_meta`.

use rusqlite::Connection;
use serde_json::{Value, json};
use tterm_core::db::Database;
use tterm_core::db::meta;
use tterm_core::sftp::view::sort::{
    DEFAULT_SFTP_VIEW_PREFERENCES, SftpSort, SftpSortColumn, SftpSortDirection, SftpViewPreferences,
};

use super::{
    ReplayViewPreferences, load_command_composer_line_by_line_from,
    load_command_composer_open_from, load_replay_view_from, load_serial_send_echo_from,
    load_sftp_column_widths_from, load_sftp_view_from, save_command_composer_line_by_line_to,
    save_command_composer_open_to, save_replay_view_to, save_serial_send_echo_to,
    save_sftp_column_widths_to, save_sftp_view_to, serial_send_echo_from_value,
};
use crate::sftp_drawer::column_widths::SftpColumnWidths;

/// A fresh database with the migrations the app database has.
fn database() -> Database {
    Database::open_in_memory().expect("an in-memory database opens")
}

/// The value stored under one `app_meta` key, as Tauri stores it.
fn stored(database: &Database, key: &str) -> Option<Value> {
    database
        .read(|connection| meta::get(connection, key))
        .expect("the stored value is read")
}

/// Writes one value the way Tauri writes it, bypassing this crate's savers.
fn store(database: &Database, key: &str, value: &Value) {
    database
        .write(|connection| meta::set(connection, key, value))
        .expect("the value is stored");
}

/// Every `app_meta` key, sorted.
fn app_meta_keys(database: &Database) -> Vec<String> {
    database
        .read(|connection| {
            let mut statement = connection
                .prepare("SELECT key FROM app_meta ORDER BY key")
                .map_err(|error| error.to_string())?;
            let rows = statement
                .query_map([], |row| row.get::<_, String>(0))
                .map_err(|error| error.to_string())?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|error| error.to_string())
        })
        .expect("the app metadata keys are read")
}

/// How many rows one key has.
fn row_count(connection: &Connection, key: &str) -> i64 {
    connection
        .query_row(
            "SELECT COUNT(*) FROM app_meta WHERE key = ?1",
            [key],
            |row| row.get(0),
        )
        .expect("the row count is read")
}

#[test]
fn sftp_column_widths_round_trip_keeps_the_tauri_array_shape() {
    let database = database();
    let widths = SftpColumnWidths::restored(&[260.44, 190.24, 120.0, 90.0, 100.0, 130.0]);
    database
        .write(|connection| save_sftp_column_widths_to(connection, widths))
        .expect("the widths are saved");

    assert_eq!(
        stored(&database, "frontend.sftp_column_widths"),
        Some(json!([260.4, 190.2, 120.0, 90.0, 100.0, 130.0])),
        "Tauri reads a six-number array rounded to the tenth"
    );
    let loaded = database
        .read(|connection| Ok(load_sftp_column_widths_from(connection)))
        .expect("the widths are read");
    assert_eq!(loaded, widths);
}

#[test]
fn saved_column_widths_fall_back_for_null_wrong_lengths_and_bad_items() {
    let database = database();

    store(&database, "frontend.sftp_column_widths", &Value::Null);
    assert_eq!(
        database
            .read(|connection| Ok(load_sftp_column_widths_from(connection)))
            .expect("the widths are read"),
        SftpColumnWidths::default()
    );

    store(
        &database,
        "frontend.sftp_column_widths",
        &json!([300.0, 170.0, 100.0]),
    );
    assert_eq!(
        database
            .read(|connection| Ok(load_sftp_column_widths_from(connection)))
            .expect("the widths are read"),
        SftpColumnWidths::default(),
        "a list of the wrong length is ignored whole"
    );

    store(
        &database,
        "frontend.sftp_column_widths",
        &json!([1.0, "170", 100.0, 100.0, 126.0, 148.0]),
    );
    assert_eq!(
        database
            .read(|connection| Ok(load_sftp_column_widths_from(connection)))
            .expect("the widths are read")
            .weights(),
        [180.0, 170.0, 100.0, 100.0, 126.0, 148.0],
        "a value below its minimum is raised and a non-number keeps its default"
    );
}

#[test]
fn sftp_view_round_trip_keeps_the_tauri_object_shape() {
    let database = database();
    let preferences = SftpViewPreferences {
        sort: SftpSort {
            column: SftpSortColumn::Modified,
            direction: SftpSortDirection::Desc,
        },
        show_hidden: false,
    };
    database
        .write(|connection| save_sftp_view_to(connection, preferences))
        .expect("the preferences are saved");

    assert_eq!(
        stored(&database, "frontend.sftp_view"),
        Some(json!({
            "sort": { "column": "modified", "direction": "desc" },
            "showHidden": false
        }))
    );
    let loaded = database
        .read(|connection| Ok(load_sftp_view_from(connection)))
        .expect("the preferences are read");
    assert_eq!(loaded, preferences);
}

#[test]
fn saved_sftp_view_defaults_each_missing_or_malformed_field() {
    let database = database();

    store(
        &database,
        "frontend.sftp_view",
        &json!({ "sort": { "column": "size", "direction": "asc" }, "showHidden": false }),
    );
    assert_eq!(
        database
            .read(|connection| Ok(load_sftp_view_from(connection)))
            .expect("the preferences are read"),
        SftpViewPreferences {
            sort: SftpSort {
                column: SftpSortColumn::Size,
                direction: SftpSortDirection::Asc,
            },
            show_hidden: false,
        }
    );

    store(
        &database,
        "frontend.sftp_view",
        &json!({ "showHidden": false }),
    );
    assert_eq!(
        database
            .read(|connection| Ok(load_sftp_view_from(connection)))
            .expect("the preferences are read"),
        SftpViewPreferences {
            sort: DEFAULT_SFTP_VIEW_PREFERENCES.sort,
            show_hidden: false,
        },
        "a missing sort keeps the default one"
    );

    store(
        &database,
        "frontend.sftp_view",
        &json!({ "sort": { "column": "bogus", "direction": "sideways" }, "showHidden": "no" }),
    );
    assert_eq!(
        database
            .read(|connection| Ok(load_sftp_view_from(connection)))
            .expect("the preferences are read"),
        DEFAULT_SFTP_VIEW_PREFERENCES
    );

    store(&database, "frontend.sftp_view", &Value::Null);
    assert_eq!(
        database
            .read(|connection| Ok(load_sftp_view_from(connection)))
            .expect("the preferences are read"),
        DEFAULT_SFTP_VIEW_PREFERENCES
    );
}

#[test]
fn serial_send_echo_round_trip_keeps_the_tauri_string_array() {
    let database = database();
    let hidden = vec!["profile:abc".to_string(), "port:COM1".to_string()];
    database
        .write(|connection| save_serial_send_echo_to(connection, &hidden))
        .expect("the list is saved");

    assert_eq!(
        stored(&database, "frontend.serial_send_echo"),
        Some(json!(["profile:abc", "port:COM1"]))
    );
    assert_eq!(
        database
            .read(|connection| Ok(load_serial_send_echo_from(connection)))
            .expect("the list is read"),
        hidden
    );
}

#[test]
fn serial_send_echo_decoding_drops_items_that_are_not_strings() {
    assert_eq!(
        serial_send_echo_from_value(&json!(["port:COM1", 42, null, { "key": "x" }, "profile:abc"])),
        vec!["port:COM1".to_string(), "profile:abc".to_string()]
    );
    assert!(serial_send_echo_from_value(&json!({ "port:COM1": true })).is_empty());
    assert!(serial_send_echo_from_value(&Value::Null).is_empty());
}

#[test]
fn serial_send_echo_reading_rejects_a_mixed_array() {
    let database = database();
    store(
        &database,
        "frontend.serial_send_echo",
        &json!(["port:COM1", 42]),
    );
    assert!(
        database
            .read(|connection| Ok(load_serial_send_echo_from(connection)))
            .expect("the list is read")
            .is_empty(),
        "the shared whitelist rejects a row that is not all strings"
    );
}

#[test]
fn command_composer_flags_round_trip_as_json_booleans() {
    let database = database();
    database
        .write(|connection| {
            save_command_composer_open_to(connection, true)?;
            save_command_composer_line_by_line_to(connection, false)
        })
        .expect("the flags are saved");

    assert_eq!(
        stored(&database, "frontend.command_composer_open"),
        Some(json!(true))
    );
    assert_eq!(
        stored(&database, "frontend.command_composer_line_by_line"),
        Some(json!(false))
    );
    assert!(
        database
            .read(|connection| Ok(load_command_composer_open_from(connection)))
            .expect("the flag is read")
    );
    assert!(
        !database
            .read(|connection| Ok(load_command_composer_line_by_line_from(connection)))
            .expect("the flag is read")
    );
}

#[test]
fn saved_command_composer_flags_default_to_false() {
    let database = database();
    store(&database, "frontend.command_composer_open", &json!("true"));
    store(
        &database,
        "frontend.command_composer_line_by_line",
        &json!(1),
    );

    assert!(
        !database
            .read(|connection| Ok(load_command_composer_open_from(connection)))
            .expect("the flag is read")
    );
    assert!(
        !database
            .read(|connection| Ok(load_command_composer_line_by_line_from(connection)))
            .expect("the flag is read")
    );
}

#[test]
fn replay_view_round_trip_keeps_the_tauri_object_shape() {
    let database = database();
    let preferences = ReplayViewPreferences {
        font_size: Some(18.5),
        fit_panel: true,
    };
    database
        .write(|connection| save_replay_view_to(connection, preferences))
        .expect("the replay view is saved");

    assert_eq!(
        stored(&database, "frontend.replay_view"),
        Some(json!({ "fontSize": 18.5, "fitPanel": true }))
    );
    assert_eq!(
        database
            .read(|connection| Ok(load_replay_view_from(connection)))
            .expect("the replay view is read"),
        preferences
    );

    database
        .write(|connection| save_replay_view_to(connection, ReplayViewPreferences::default()))
        .expect("the empty replay view is saved");
    assert_eq!(
        stored(&database, "frontend.replay_view"),
        Some(json!({ "fontSize": null, "fitPanel": false }))
    );
}

#[test]
fn saved_replay_view_clamps_the_font_and_keeps_fit_panel() {
    let database = database();

    store(
        &database,
        "frontend.replay_view",
        &json!({ "fontSize": 100.0, "fitPanel": true }),
    );
    let loaded = database
        .read(|connection| Ok(load_replay_view_from(connection)))
        .expect("the replay view is read");
    assert_eq!(loaded.font_size, Some(48.0), "the size is clamped");
    assert!(loaded.fit_panel, "the Tauri fit choice is kept");

    database
        .write(|connection| {
            save_replay_view_to(
                connection,
                ReplayViewPreferences {
                    font_size: Some(24.0),
                    ..loaded
                },
            )
        })
        .expect("the replay view is saved");
    assert_eq!(
        stored(&database, "frontend.replay_view"),
        Some(json!({ "fontSize": 24.0, "fitPanel": true })),
        "changing the font never clears the restored fit choice"
    );

    store(
        &database,
        "frontend.replay_view",
        &json!({ "fontSize": 1.0 }),
    );
    let loaded = database
        .read(|connection| Ok(load_replay_view_from(connection)))
        .expect("the replay view is read");
    assert_eq!(loaded.font_size, Some(6.0));
    assert!(!loaded.fit_panel, "a missing fit choice means off");

    store(
        &database,
        "frontend.replay_view",
        &json!({ "fontSize": "18", "fitPanel": true }),
    );
    let loaded = database
        .read(|connection| Ok(load_replay_view_from(connection)))
        .expect("the replay view is read");
    assert_eq!(loaded.font_size, None, "a non-number font is unset");
    assert!(loaded.fit_panel);

    store(&database, "frontend.replay_view", &Value::Null);
    assert_eq!(
        database
            .read(|connection| Ok(load_replay_view_from(connection)))
            .expect("the replay view is read"),
        ReplayViewPreferences::default()
    );
}

#[test]
fn writing_never_creates_the_migration_marker_or_synced_rows() {
    let database = database();
    database
        .write(|connection| {
            save_sftp_column_widths_to(connection, SftpColumnWidths::default())?;
            save_sftp_view_to(connection, DEFAULT_SFTP_VIEW_PREFERENCES)?;
            save_serial_send_echo_to(connection, &[])?;
            save_command_composer_open_to(connection, false)?;
            save_command_composer_line_by_line_to(connection, false)?;
            save_replay_view_to(connection, ReplayViewPreferences::default())
        })
        .expect("the UI state is saved");

    let keys = app_meta_keys(&database);
    assert!(
        !keys.iter().any(|key| key == "frontend.migrated"),
        "the marker belongs to the Tauri migration alone"
    );
    assert!(
        !keys.iter().any(|key| key.starts_with("frontend.synced.")),
        "a fingerprint without the matching localStorage copy would reimport stale values"
    );
    for key in [
        "frontend.sftp_column_widths",
        "frontend.sftp_view",
        "frontend.serial_send_echo",
        "frontend.command_composer_open",
        "frontend.command_composer_line_by_line",
        "frontend.replay_view",
    ] {
        assert!(keys.iter().any(|stored| stored == key), "{key} is written");
    }
}

#[test]
fn writing_replaces_one_row_and_leaves_other_rows_alone() {
    let database = database();
    let marker = json!({ "version": 1 });
    store(&database, "frontend.migrated", &marker);
    store(&database, "frontend.recent_commands", &json!(["ls"]));

    database
        .write(|connection| save_command_composer_open_to(connection, true))
        .expect("the flag is saved");
    database
        .write(|connection| save_command_composer_open_to(connection, false))
        .expect("the flag is replaced");

    assert_eq!(
        stored(&database, "frontend.command_composer_open"),
        Some(json!(false))
    );
    assert_eq!(
        stored(&database, "frontend.recent_commands"),
        Some(json!(["ls"]))
    );
    assert_eq!(
        stored(&database, "frontend.migrated"),
        Some(marker),
        "an existing marker is left as Tauri wrote it"
    );
    assert_eq!(
        database
            .read(|connection| Ok(row_count(connection, "frontend.command_composer_open")))
            .expect("the row count is read"),
        1,
        "a write replaces the row instead of adding another"
    );
}
