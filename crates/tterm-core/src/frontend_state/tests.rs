use super::*;
use crate::db::Database;

fn legacy_state() -> HashMap<String, String> {
    HashMap::from([
        (
            "recentCommands".to_string(),
            json!([{"id": "c1", "commandText": "ls"}]).to_string(),
        ),
        (
            "recentProfiles".to_string(),
            json!([{"profileId": "p1", "lastUsedAt": 1}]).to_string(),
        ),
        (
            "sftpView".to_string(),
            json!({"showHidden": false}).to_string(),
        ),
        ("commandComposerOpen".to_string(), "true".to_string()),
    ])
}

fn stored_fingerprint(connection: &Connection, key: &str) -> Option<String> {
    meta::get(
        connection,
        fingerprint_key(key).expect("the test key is in the whitelist"),
    )
    .unwrap()
}

#[test]
fn first_start_moves_valid_values_and_marks_the_migration() {
    let database = Database::open_in_memory().unwrap();
    let state = database
        .write(|connection| migrate(connection, &legacy_state()))
        .unwrap();
    assert_eq!(state["recentCommands"][0]["id"], "c1");
    assert_eq!(state["recentProfiles"][0]["profileId"], "p1");
    assert_eq!(state["sftpView"]["showHidden"], false);
    assert_eq!(state["commandComposerOpen"], true);
    let marker = database
        .read(|connection| meta::get::<Value>(connection, MIGRATED_KEY))
        .unwrap()
        .unwrap();
    assert_eq!(marker["version"], MIGRATION_VERSION);
    assert!(marker["migratedAt"].as_i64().unwrap_or_default() > 0);
    database
        .read(|connection| {
            assert_eq!(
                stored_fingerprint(connection, "recentCommands"),
                Some(canonical(&state["recentCommands"]).unwrap())
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn a_stored_value_that_no_longer_parses_is_replaced_by_the_legacy_value() {
    let database = Database::open_in_memory().unwrap();
    database
        .write(|connection| meta::put_raw(connection, "frontend.recent_commands", Some("{broken")))
        .unwrap();
    let state = database
        .write(|connection| migrate(connection, &legacy_state()))
        .unwrap();
    assert_eq!(state["recentCommands"][0]["id"], "c1");
}

#[test]
fn existing_backend_values_win_on_the_first_migration() {
    let database = Database::open_in_memory().unwrap();
    let backend = json!([{"id": "from-gpui"}]);
    database
        .write(|connection| meta::set(connection, "frontend.recent_commands", &backend))
        .unwrap();

    let state = database
        .write(|connection| migrate(connection, &legacy_state()))
        .unwrap();

    assert_eq!(state["recentCommands"], backend);
    assert_eq!(state["recentProfiles"][0]["profileId"], "p1");
    database
        .read(|connection| {
            assert_eq!(
                stored_fingerprint(connection, "recentCommands"),
                Some(canonical(&backend).unwrap())
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn an_unreadable_stored_value_is_reimported_after_the_migration_marker_exists() {
    let database = Database::open_in_memory().unwrap();
    database
        .write(|connection| migrate(connection, &legacy_state()))
        .unwrap();
    database
        .write(|connection| meta::put_raw(connection, "frontend.recent_commands", Some("{broken")))
        .unwrap();
    let state = database
        .write(|connection| migrate(connection, &legacy_state()))
        .unwrap();
    assert_eq!(state["recentCommands"][0]["id"], "c1");
}

#[test]
fn an_older_versions_change_is_imported_again() {
    let database = Database::open_in_memory().unwrap();
    database
        .write(|connection| migrate(connection, &legacy_state()))
        .unwrap();
    let mut changed = legacy_state();
    changed.insert(
        "recentCommands".to_string(),
        json!([{"id": "newer"}]).to_string(),
    );
    let state = database
        .write(|connection| migrate(connection, &changed))
        .unwrap();
    assert_eq!(state["recentCommands"][0]["id"], "newer");
    database
        .read(|connection| {
            assert_eq!(
                stored_fingerprint(connection, "recentCommands"),
                Some(canonical(&json!([{"id": "newer"}])).unwrap())
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn a_local_copy_left_by_a_failed_mirror_does_not_override_the_backend() {
    let database = Database::open_in_memory().unwrap();
    database
        .write(|connection| migrate(connection, &legacy_state()))
        .unwrap();
    let newer = json!([{"id": "newer"}]);
    database
        .write(|connection| write_synced_value(connection, "recentCommands", &newer))
        .unwrap();

    let state = database
        .write(|connection| migrate(connection, &legacy_state()))
        .unwrap();
    assert_eq!(state["recentCommands"][0]["id"], "newer");
}

#[test]
fn a_matching_fingerprint_does_not_reimport_the_legacy_value() {
    let database = Database::open_in_memory().unwrap();
    database
        .write(|connection| migrate(connection, &legacy_state()))
        .unwrap();
    let newer = json!([{"id": "newer"}]);
    database
        .write(|connection| {
            write_synced_value(connection, "recentCommands", &newer)?;
            acknowledge_synced_value(connection, "recentCommands", &newer)
        })
        .unwrap();
    let mut local = legacy_state();
    local.insert("recentCommands".to_string(), newer.to_string());

    let state = database
        .write(|connection| migrate(connection, &local))
        .unwrap();
    assert_eq!(state["recentCommands"][0]["id"], "newer");
}

#[test]
fn a_corrupt_legacy_value_does_not_override_the_backend() {
    let database = Database::open_in_memory().unwrap();
    database
        .write(|connection| migrate(connection, &legacy_state()))
        .unwrap();
    let newer = json!([{"id": "newer"}]);
    database
        .write(|connection| {
            write_synced_value(connection, "recentCommands", &newer)?;
            acknowledge_synced_value(connection, "recentCommands", &newer)
        })
        .unwrap();
    let mut local = legacy_state();
    local.insert("recentCommands".to_string(), "{not json".to_string());

    let state = database
        .write(|connection| migrate(connection, &local))
        .unwrap();
    assert_eq!(state["recentCommands"][0]["id"], "newer");
}

#[test]
fn acknowledging_a_stale_value_does_not_replace_the_fingerprint() {
    let database = Database::open_in_memory().unwrap();
    database
        .write(|connection| migrate(connection, &legacy_state()))
        .unwrap();
    let before = database
        .read(|connection| Ok(stored_fingerprint(connection, "recentCommands")))
        .unwrap();
    let error = database
        .write(|connection| acknowledge_synced_value(connection, "recentCommands", &json!([])))
        .unwrap_err();
    assert!(error.contains("changed"), "{error}");
    assert_eq!(
        database
            .read(|connection| Ok(stored_fingerprint(connection, "recentCommands")))
            .unwrap(),
        before
    );
}

#[test]
fn an_unknown_legacy_key_is_skipped_without_stopping_the_migration() {
    let database = Database::open_in_memory().unwrap();
    let mut state = legacy_state();
    state.insert("anything".to_string(), "1".to_string());
    let migrated = database
        .write(|connection| migrate(connection, &state))
        .unwrap();
    assert_eq!(migrated["recentCommands"][0]["id"], "c1");
    assert!(!migrated.contains_key("anything"));
    let marker = database
        .read(|connection| meta::get::<Value>(connection, MIGRATED_KEY))
        .unwrap();
    assert!(marker.is_some());
}

#[test]
fn invalid_json_and_wrong_types_are_skipped_without_stopping_the_others() {
    let database = Database::open_in_memory().unwrap();
    let state = database
        .write(|connection| {
            migrate(
                connection,
                &HashMap::from([
                    ("recentCommands".to_string(), "{not json".to_string()),
                    (
                        "recentProfiles".to_string(),
                        json!("not an array").to_string(),
                    ),
                    (
                        "recentQuickConnections".to_string(),
                        json!([{"host": "example.com"}]).to_string(),
                    ),
                    ("commandComposerOpen".to_string(), "1".to_string()),
                ]),
            )
        })
        .unwrap();
    assert!(!state.contains_key("recentCommands"));
    assert!(!state.contains_key("recentProfiles"));
    assert_eq!(state["recentQuickConnections"][0]["host"], "example.com");
    assert!(!state.contains_key("commandComposerOpen"));
    let marker = database
        .read(|connection| meta::get::<Value>(connection, MIGRATED_KEY))
        .unwrap();
    assert!(marker.is_some());
}

#[test]
fn one_key_reads_and_writes_and_an_unknown_key_is_rejected() {
    let database = Database::open_in_memory().unwrap();
    database
        .write(|connection| meta::set(connection, "frontend.sftp_view", &json!(null)))
        .unwrap();
    let value = database
        .read(|connection| meta::get::<Value>(connection, "frontend.sftp_view"))
        .unwrap();
    assert_eq!(value, Some(Value::Null));
    assert!(has_valid_shape("sftpView", &json!(null)));
    assert!(state_key("anything").is_none());
    assert!(state_key("recentCommands").is_some());
    let error = database
        .write(|connection| write_synced_value(connection, "anything", &json!(1)))
        .unwrap_err();
    assert!(error.contains("anything"), "{error}");
}

#[test]
fn the_backup_state_has_the_same_fields_and_defaults_as_before() {
    let database = Database::open_in_memory().unwrap();
    let empty = database.read(backup_state).unwrap();
    assert_eq!(
        empty,
        json!({
            "recentCommands": [],
            "recentQuickConnections": [],
            "recentProfiles": [],
            "sftpColumnWidths": null,
            "sftpView": null,
        })
    );

    database
        .write(|connection| {
            meta::set(
                connection,
                "frontend.recent_commands",
                &json!([{"id": "c"}]),
            )?;
            meta::set(connection, "frontend.sftp_column_widths", &json!([1, 2]))?;
            meta::set(connection, "frontend.serial_send_echo", &json!(["port:1"]))
        })
        .unwrap();
    let state = database.read(backup_state).unwrap();
    assert_eq!(state["recentCommands"], json!([{"id": "c"}]));
    assert_eq!(state["sftpColumnWidths"], json!([1, 2]));
    assert!(state.get("serialSendEcho").is_none());
}

#[test]
fn importing_a_backup_writes_only_the_fields_it_carries() {
    let database = Database::open_in_memory().unwrap();
    database
        .write(|connection| {
            meta::set(
                connection,
                "frontend.recent_profiles",
                &json!([{"profileId": "old"}]),
            )
        })
        .unwrap();
    database
        .write(|connection| {
            apply_backup_state(
                connection,
                &json!({
                    "recentCommands": [{"id": "imported"}],
                    "sftpView": null,
                    "customThemes": [{"id": "ignored"}],
                }),
            )
        })
        .unwrap();
    let state = database.read(read_all).unwrap();
    assert_eq!(state["recentCommands"][0]["id"], "imported");
    assert_eq!(state["recentProfiles"][0]["profileId"], "old");
    assert!(!state.contains_key("sftpView"));
    assert!(!state.contains_key("customThemes"));
    assert_eq!(backup_meta_keys().count(), 5);
}

#[test]
fn values_that_no_longer_parse_read_as_missing() {
    let database = Database::open_in_memory().unwrap();
    database
        .write(|connection| meta::put_raw(connection, "frontend.sftp_view", Some("{broken")))
        .unwrap();
    assert!(!database.read(read_all).unwrap().contains_key("sftpView"));
}

#[test]
fn read_value_uses_the_whitelisted_key_and_reports_an_unknown_one() {
    let database = Database::open_in_memory().unwrap();
    let stored = json!([{"host": "db"}]);
    database
        .write(|connection| meta::set(connection, FRONTEND_RECENT_QUICK_CONNECTIONS_KEY, &stored))
        .unwrap();

    let value = database
        .read(|connection| read_value(connection, "recentQuickConnections"))
        .unwrap();
    assert_eq!(value, Some(stored));

    let missing = database
        .read(|connection| read_value(connection, "recentCommands"))
        .unwrap();
    assert_eq!(missing, None);

    let error = database
        .read(|connection| read_value(connection, "anything"))
        .unwrap_err();
    assert!(error.contains("anything"), "{error}");
}

#[test]
fn read_value_reports_a_stored_value_with_the_wrong_shape_as_missing() {
    let database = Database::open_in_memory().unwrap();
    database
        .write(|connection| {
            meta::set(
                connection,
                FRONTEND_RECENT_COMMANDS_KEY,
                &json!("not a list"),
            )
        })
        .unwrap();

    assert_eq!(
        database
            .read(|connection| read_value(connection, "recentCommands"))
            .unwrap(),
        None
    );
}

#[test]
fn write_value_replaces_the_row_and_leaves_the_migration_markers_alone() {
    let database = Database::open_in_memory().unwrap();
    database
        .write(|connection| write_value(connection, "recentCommands", &json!([{"id": "one"}])))
        .unwrap();
    database
        .write(|connection| write_value(connection, "recentCommands", &json!([{"id": "two"}])))
        .unwrap();

    let stored = database
        .read(|connection| meta::get_raw(connection, FRONTEND_RECENT_COMMANDS_KEY))
        .unwrap()
        .expect("the row is still there");
    assert_eq!(
        serde_json::from_str::<Value>(&stored).unwrap(),
        json!([{"id": "two"}])
    );
    database
        .read(|connection| {
            assert!(!meta::contains(connection, MIGRATED_KEY)?);
            assert!(!meta::contains(
                connection,
                "frontend.synced.recent_commands"
            )?);
            Ok(())
        })
        .unwrap();
}

#[test]
fn write_value_rejects_an_unknown_key_and_a_value_with_the_wrong_shape() {
    let database = Database::open_in_memory().unwrap();
    let error = database
        .write(|connection| write_value(connection, "anything", &json!(1)))
        .unwrap_err();
    assert!(error.contains("anything"), "{error}");

    let error = database
        .write(|connection| write_value(connection, "recentCommands", &json!({"not": "a list"})))
        .unwrap_err();
    assert!(error.contains("recentCommands"), "{error}");
    assert!(
        database
            .read(|connection| meta::get_raw(connection, FRONTEND_RECENT_COMMANDS_KEY))
            .unwrap()
            .is_none()
    );
}

#[test]
fn is_migrated_follows_the_marker() {
    let database = Database::open_in_memory().unwrap();
    assert!(!database.read(is_migrated).unwrap());

    database
        .write(|connection| migrate(connection, &HashMap::new()))
        .unwrap();
    assert!(database.read(is_migrated).unwrap());
}

#[test]
fn has_legacy_user_data_needs_a_row_in_one_of_the_older_stores() {
    let database = Database::open_in_memory().unwrap();
    assert!(!database.read(has_legacy_user_data).unwrap());

    for statement in [
        "INSERT INTO profiles (id, position, data) VALUES ('p1', 0, '{\"name\":\"db\"}')",
        "INSERT INTO saved_commands (id, name, command_text, created_at, updated_at) \
         VALUES ('c1', 'ls', 'ls', 0, 0)",
        "INSERT INTO custom_themes (id, position, data) VALUES ('t1', 0, '{}')",
        "INSERT INTO proxies (id, position, data) VALUES ('x1', 0, '{}')",
    ] {
        let seeded = Database::open_in_memory().unwrap();
        seeded
            .write(|connection| {
                connection
                    .execute(statement, [])
                    .map_err(|error| format!("Failed to seed a test row: {error}"))?;
                Ok(())
            })
            .unwrap();
        assert!(seeded.read(has_legacy_user_data).unwrap(), "{statement}");
    }

    assert!(!database.read(has_legacy_user_data).unwrap());
}
