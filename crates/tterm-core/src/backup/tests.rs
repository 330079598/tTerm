use crate::backup::apply::apply_database_payload;
use crate::backup::apply::import_serial_sends;
use crate::backup::apply::keep_device_settings;
use crate::backup::apply::merge_arrays_by_keys;
use crate::backup::apply::to_backup_value;
use crate::backup::archive::build_archive_for_version;
use crate::backup::archive::decode_archive;
use crate::backup::archive::decrypt_payload;
use crate::backup::archive::derive_key;
use crate::backup::archive::encrypt_payload;
use crate::backup::archive::validate_relative_path;
use crate::backup::automatic::adopt_automatic_backup_settings;
use crate::backup::automatic::read_automatic_backup_settings;
use crate::backup::automatic::validate_automatic_backup_settings;
use crate::backup::automatic::write_automatic_backup_settings;
use crate::backup::export::filter_frontend_state;
use crate::backup::export::secret_travels;
use crate::backup::export::strip_sensitive_fields;
use crate::backup::snapshot::DatabaseSnapshot;
use crate::backup::snapshot::restore_database;
use crate::backup::snapshot::snapshot_database;
use crate::backup::*;
use crate::config::AppConfig;
use crate::db::meta;
use crate::ssh::secret_store::{
    crypto::SecretKey as DataKey, store::get_secret, store::put_secret, store::snapshot_secrets,
};
use chrono::Utc;
use std::fs;

fn db_profile(id: &str, name: &str, group: &str) -> Value {
    serde_json::json!({
        "id": id, "name": name, "group": group, "connection_type": "ssh",
        "host": format!("{id}.example"), "port": 22, "username": "root",
        "auth_method": "password", "private_key_path": null
    })
}

fn db_known_host(host: &str, fingerprint: &str) -> Value {
    serde_json::json!({
        "profile_id": null, "profile_name": host, "host": host, "port": 22,
        "algorithm": "ssh-ed25519", "fingerprint": fingerprint, "trusted_at": 1
    })
}

fn database_selection() -> BackupSelection {
    BackupSelection {
        profiles: true,
        known_hosts: true,
        sftp_directories: true,
        ..BackupSelection::default()
    }
}

fn import_options(strategy: &str) -> BackupImportOptions {
    BackupImportOptions {
        selection: database_selection(),
        backup_password: None,
        use_webdav_password: false,
        conflict_strategy: strategy.to_string(),
    }
}

/// Seeds the database with profiles a and b, group "ops", tunnel t1, proxy
/// x, a known host and an SFTP directory.
fn seed_database(connection: &rusqlite::Connection) {
    let payload = {
        let mut payload = BackupPayload::default();
        payload.profiles = Some(serde_json::json!([
            db_profile("a", "Alpha", "ops"),
            db_profile("b", "Beta", "")
        ]));
        payload.profile_groups = Some(serde_json::json!(["ops"]));
        payload.tunnels = Some(serde_json::json!([{
            "id": "t1", "name": "db", "profileId": "a", "kind": "local",
            "bindHost": "127.0.0.1", "bindPort": 5432,
            "destHost": "db", "destPort": 5432
        }]));
        payload.proxies = Some(serde_json::json!([{
            "id": "x", "name": "Office", "kind": "http", "host": "proxy.corp", "port": 8080
        }]));
        payload.known_hosts =
            Some(serde_json::json!({ "entries": [db_known_host("a.example", "old")] }));
        payload.sftp_directories = Some(serde_json::json!({ "entries": [
            { "host": "a.example", "port": 22, "username": "root", "last_path": "/a" }
        ]}));
        payload
    };
    apply_database_payload(connection, &payload, &import_options("replace")).expect("seed");
}

fn incoming_payload() -> BackupPayload {
    let mut payload = BackupPayload::default();
    payload.profiles = Some(serde_json::json!([
        db_profile("b", "Beta renamed", "dev"),
        db_profile("c", "Gamma", "dev")
    ]));
    payload.profile_groups = Some(serde_json::json!(["dev"]));
    payload.known_hosts = Some(serde_json::json!({ "entries": [
        db_known_host("a.example", "old"),
        db_known_host("c.example", "new")
    ]}));
    payload.sftp_directories = Some(serde_json::json!({ "entries": [
        { "host": "a.example", "port": 22, "username": "root", "last_path": "/b" }
    ]}));
    payload
}

fn profile_summary(connection: &rusqlite::Connection) -> Vec<(String, String, String)> {
    crate::profiles::storage::list_saved_profiles(connection)
        .unwrap()
        .into_iter()
        .map(|p| (p.id, p.name, p.group_id.unwrap_or_default()))
        .collect()
}

/// The ids of the groups, which for groups named in older backups are their names.
fn group_ids(connection: &rusqlite::Connection) -> Result<Vec<String>, String> {
    Ok(crate::profiles::groups::list_groups(connection)?
        .into_iter()
        .map(|group| group.id)
        .collect())
}

fn owned(rows: &[(&str, &str, &str)]) -> Vec<(String, String, String)> {
    rows.iter()
        .map(|(a, b, c)| (a.to_string(), b.to_string(), c.to_string()))
        .collect()
}

fn webdav_settings(url: &str) -> remote::WebDavBackupSettings {
    remote::WebDavBackupSettings {
        url: url.to_string(),
        username: "me".to_string(),
        ..remote::WebDavBackupSettings::default()
    }
}

fn settings_and_session_selection() -> BackupSelection {
    BackupSelection {
        settings: true,
        session: true,
        themes: true,
        ..BackupSelection::default()
    }
}

/// Settings, upload history, a session and a theme as this device has them.
fn seed_settings(connection: &rusqlite::Connection) -> Result<(), String> {
    write_automatic_backup_settings(
        connection,
        &AutomaticBackupSettings {
            frequency: "weekly".to_string(),
            ..AutomaticBackupSettings::default()
        },
    )?;
    meta::set(connection, AUTOMATIC_LAST_BACKUP_AT_KEY, &7_i64)?;
    remote::restore_settings(connection, webdav_settings("https://a.example/dav"))?;
    meta::set(connection, "backup.webdav.last_backup_at", &8_i64)?;
    meta::set(connection, remote::LAST_ERROR_KEY, &"timeout")?;
    crate::sync::restore_settings(
        connection,
        &crate::sync::SyncSettings {
            enabled: true,
            ..crate::sync::SyncSettings::default()
        },
    )?;
    crate::session_restore::write_session(
        connection,
        crate::session_restore::SessionData {
            active_tab_id: Some("mine".to_string()),
            ..crate::session_restore::SessionData::default()
        },
    )?;
    crate::app_state::set_collapsed_profile_group_keys(connection, &["mine".to_string()])?;
    crate::themes::replace_themes(connection, &[serde_json::json!({"id": "mine"})])
}

fn settings_summary(connection: &rusqlite::Connection) -> Value {
    let automatic = read_automatic_backup_settings(connection).unwrap();
    let webdav = remote::read_settings(connection).unwrap();
    serde_json::json!({
        "automatic": [automatic.frequency, automatic.last_backup_at],
        "webdav": [webdav.url, webdav.last_backup_at, webdav.last_error],
        "sync": crate::sync::read_settings(connection).unwrap().enabled,
        "session": crate::session_restore::read_session(connection).unwrap().and_then(|s| s.active_tab_id),
        "themes": crate::themes::list_themes(connection).unwrap(),
        "collapsed": crate::app_state::collapsed_profile_group_keys(connection).unwrap(),
    })
}

#[test]
fn imported_settings_and_session_land_in_the_database_and_roll_back() {
    let database = crate::db::Database::open_in_memory().unwrap();
    database
        .write(|connection| {
            seed_settings(connection)?;
            let before = settings_summary(connection);
            let snapshot = snapshot_database(connection, &settings_and_session_selection())?;

            let mut payload = BackupPayload::default();
            payload.automatic_backup = Some(AutomaticBackupSettings {
                frequency: "daily".to_string(),
                // Another device's history never replaces this one's.
                last_backup_at: Some(1),
                ..AutomaticBackupSettings::default()
            });
            payload.webdav_backup = Some(remote::WebDavBackupSettings {
                last_backup_at: Some(1),
                last_error: Some("theirs".to_string()),
                ..webdav_settings("https://b.example/dav")
            });
            payload.sync = Some(crate::sync::SyncSettings::default());
            payload.session = Some(serde_json::json!({
                "tabs": [], "active_tab_id": "theirs", "last_saved": 2
            }));
            payload.frontend_state = Some(serde_json::json!({"customThemes": [{"id": "theirs"}]}));
            payload.collapsed_profile_group_keys = Some(vec!["theirs".to_string()]);
            let options = BackupImportOptions {
                selection: settings_and_session_selection(),
                backup_password: None,
                use_webdav_password: false,
                conflict_strategy: "replace".to_string(),
            };
            apply_database_payload(connection, &payload, &options)?;

            assert_eq!(
                settings_summary(connection),
                serde_json::json!({
                    "automatic": ["daily", 7],
                    // A new server: the old server's error no longer applies.
                    "webdav": ["https://b.example/dav", 8, null],
                    "sync": false,
                    "session": "theirs",
                    "themes": [{"id": "theirs"}],
                    "collapsed": ["theirs"],
                })
            );
            // Saved settings never carry the upload history.
            let saved: Value = meta::get(connection, AUTOMATIC_SETTINGS_KEY)?.unwrap();
            assert!(saved.get("lastBackupAt").is_none());
            let saved: Value = meta::get(connection, remote::SETTINGS_KEY)?.unwrap();
            assert!(saved.get("lastBackupAt").is_none() && saved.get("lastError").is_none());

            restore_database(connection, &snapshot)?;
            assert_eq!(settings_summary(connection), before);
            Ok(())
        })
        .unwrap();
}

#[test]
fn unselected_settings_and_session_are_not_touched() {
    let database = crate::db::Database::open_in_memory().unwrap();
    database
        .write(|connection| {
            seed_settings(connection)?;
            let before = settings_summary(connection);
            let mut payload = BackupPayload::default();
            payload.sync = Some(crate::sync::SyncSettings::default());
            payload.session = Some(serde_json::json!({
                "tabs": [], "active_tab_id": "theirs", "last_saved": 2
            }));
            payload.collapsed_profile_group_keys = Some(vec!["theirs".to_string()]);
            apply_database_payload(connection, &payload, &import_options("replace"))?;
            assert_eq!(settings_summary(connection), before);
            Ok(())
        })
        .unwrap();
}

#[test]
fn merged_collapsed_groups_add_to_this_devices() {
    let database = crate::db::Database::open_in_memory().unwrap();
    database
        .write(|connection| {
            crate::app_state::set_collapsed_profile_group_keys(
                connection,
                &["ops".to_string(), "dev".to_string()],
            )?;
            let mut payload = BackupPayload::default();
            payload.collapsed_profile_group_keys =
                Some(vec!["dev".to_string(), "prod".to_string()]);
            let options = BackupImportOptions {
                selection: settings_and_session_selection(),
                backup_password: None,
                use_webdav_password: false,
                conflict_strategy: "merge".to_string(),
            };
            apply_database_payload(connection, &payload, &options)?;
            assert_eq!(
                crate::app_state::collapsed_profile_group_keys(connection)?,
                ["ops", "dev", "prod"]
            );

            // Backups made before the field existed leave the state alone.
            apply_database_payload(connection, &BackupPayload::default(), &options)?;
            assert_eq!(
                crate::app_state::collapsed_profile_group_keys(connection)?,
                ["ops", "dev", "prod"]
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn merge_import_keeps_existing_data_and_updates_by_key() {
    let database = crate::db::Database::open_in_memory().unwrap();
    database
        .write(|connection| {
            seed_database(connection);
            let imported =
                apply_database_payload(connection, &incoming_payload(), &import_options("merge"))?;
            assert_eq!(imported, 2);
            assert_eq!(
                profile_summary(connection),
                owned(&[
                    ("a", "Alpha", "ops"),
                    ("b", "Beta renamed", "dev"),
                    ("c", "Gamma", "dev")
                ])
            );
            assert_eq!(group_ids(connection)?, ["dev", "ops"]);
            // Tunnels and proxies missing from an old backup are left alone.
            assert_eq!(
                crate::tunnel::storage::list_tunnel_rules(connection)?.len(),
                1
            );
            assert_eq!(crate::proxy::storage::list_proxies(connection)?.len(), 1);
            let hosts = crate::ssh::store::list_known_hosts(connection)?.entries;
            assert_eq!(
                hosts.len(),
                2,
                "the duplicate known host is not added twice"
            );
            let dirs = crate::sftp::store::list_sftp_directories(connection)?.entries;
            assert_eq!(dirs.len(), 1);
            assert_eq!(dirs[0].last_path, "/b");
            Ok(())
        })
        .unwrap();
}

#[test]
fn merge_import_keeps_known_hosts_of_profiles_sharing_a_host_key() {
    let entry = |profile_id: Option<&str>, name: &str| {
        serde_json::json!({
            "profile_id": profile_id, "profile_name": name,
            "host": "10.0.0.1", "port": 7006,
            "algorithm": "ssh-ed25519", "fingerprint": "SHA256:same", "trusted_at": 1
        })
    };
    let mut payload = BackupPayload::default();
    payload.known_hosts = Some(serde_json::json!({ "entries": [
        entry(Some("p-ubuntu"), "ubuntu"),
        entry(Some("p-test"), "test"),
        entry(None, "jump:10.0.0.1:7006"),
        // Written before profile ids were recorded: no `profile_id` key.
        {
            "profile_name": "legacy", "host": "10.0.0.1", "port": 7006,
            "algorithm": "ssh-ed25519", "fingerprint": "SHA256:same", "trusted_at": 1
        }
    ]}));
    let mut options = import_options("merge");
    options.selection = BackupSelection {
        known_hosts: true,
        ..BackupSelection::default()
    };
    let database = crate::db::Database::open_in_memory().unwrap();
    database
        .write(|connection| {
            apply_database_payload(connection, &payload, &options)?;
            apply_database_payload(connection, &payload, &options)?;
            let names = crate::ssh::store::list_known_hosts(connection)?
                .entries
                .into_iter()
                .map(|entry| entry.profile_name)
                .collect::<Vec<_>>();
            assert_eq!(names, ["ubuntu", "test", "jump:10.0.0.1:7006", "legacy"]);
            Ok(())
        })
        .unwrap();
}

#[test]
fn merge_import_never_lets_a_name_only_entry_replace_a_profile_entry() {
    let mut payload = BackupPayload::default();
    payload.known_hosts = Some(serde_json::json!({ "entries": [
        {
            "profile_id": "p1", "profile_name": "K8s-master", "host": "10.0.0.31",
            "port": 22, "algorithm": "ssh-ed25519", "fingerprint": "SHA256:current",
            "trusted_at": 2
        },
        {
            "profile_id": null, "profile_name": "K8s-master", "host": "10.0.0.31",
            "port": 22, "algorithm": "ssh-ed25519", "fingerprint": "SHA256:stale",
            "trusted_at": 1
        }
    ]}));
    let mut options = import_options("merge");
    options.selection = BackupSelection {
        known_hosts: true,
        ..BackupSelection::default()
    };
    let database = crate::db::Database::open_in_memory().unwrap();
    database
        .write(|connection| {
            apply_database_payload(connection, &payload, &options)?;
            let entries = crate::ssh::store::list_known_hosts(connection)?.entries;
            assert_eq!(entries.len(), 2);
            assert_eq!(entries[0].profile_id.as_deref(), Some("p1"));
            assert_eq!(entries[0].fingerprint, "SHA256:current");
            Ok(())
        })
        .unwrap();
}

#[test]
fn replacing_profiles_keeps_passwords_of_profiles_that_stay() {
    let database = crate::db::Database::open_in_memory().unwrap();
    let data_key = DataKey::generate();
    let profile = |id: &str| -> SavedProfile {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "name": id,
            "connection_type": "ssh",
            "host": "example.com",
            "port": 22,
            "username": "root",
            "auth_method": "password",
        }))
        .unwrap()
    };
    let keys = |connection: &rusqlite::Connection| -> Vec<String> {
        snapshot_secrets(connection)
            .unwrap()
            .into_iter()
            .map(|row| row.key)
            .collect()
    };
    database
        .write(|connection| {
            crate::profiles::storage::replace_profiles(
                connection,
                &[profile("keep"), profile("gone")],
            )?;
            put_secret(connection, &data_key, "keep", "k")?;
            put_secret(connection, &data_key, "gone", "g")?;
            let before = snapshot_database(connection, &database_selection())?;

            crate::profiles::storage::replace_profiles(
                connection,
                &[profile("keep"), profile("new")],
            )?;
            assert_eq!(keys(connection), ["keep"]);

            // Undoing the import brings the removed profile's password back.
            restore_database(connection, &before)?;
            assert_eq!(keys(connection), ["gone", "keep"]);
            let restored = get_secret(connection, &data_key, "gone")?.unwrap();
            assert_eq!(restored.as_str(), "g");
            Ok(())
        })
        .unwrap();
}

#[test]
fn replace_import_drops_data_missing_from_the_backup() {
    let database = crate::db::Database::open_in_memory().unwrap();
    database
        .write(|connection| {
            seed_database(connection);
            apply_database_payload(connection, &incoming_payload(), &import_options("replace"))?;
            assert_eq!(
                profile_summary(connection),
                owned(&[("b", "Beta renamed", "dev"), ("c", "Gamma", "dev")])
            );
            assert_eq!(group_ids(connection)?, ["dev"]);
            assert_eq!(
                crate::tunnel::storage::list_tunnel_rules(connection)?.len(),
                1
            );
            assert_eq!(
                crate::ssh::store::list_known_hosts(connection)?
                    .entries
                    .len(),
                2
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn unselected_categories_are_not_touched() {
    let database = crate::db::Database::open_in_memory().unwrap();
    database
        .write(|connection| {
            seed_database(connection);
            let mut options = import_options("replace");
            options.selection = BackupSelection {
                known_hosts: true,
                ..BackupSelection::default()
            };
            apply_database_payload(connection, &incoming_payload(), &options)?;
            assert_eq!(profile_summary(connection).len(), 2);
            assert_eq!(
                crate::sftp::store::list_sftp_directories(connection)?.entries[0].last_path,
                "/a"
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn database_snapshot_undoes_an_import() {
    let database = crate::db::Database::open_in_memory().unwrap();
    database
        .write(|connection| {
            seed_database(connection);
            let before = snapshot_database(connection, &database_selection())?;
            let before_json = |s: &DatabaseSnapshot| {
                serde_json::json!({
                    "profiles": s.profiles.as_ref().map(|(p, g, t, x)| serde_json::json!([p, g, t, x])),
                    "known_hosts": s.known_hosts,
                    "sftp": s.sftp_directories,
                })
            };
            apply_database_payload(connection, &incoming_payload(), &import_options("replace"))?;
            restore_database(connection, &before)?;
            let after = snapshot_database(connection, &database_selection())?;
            assert_eq!(before_json(&after), before_json(&before));
            Ok(())
        })
        .unwrap();
}

#[test]
fn exported_data_imports_back_unchanged() {
    let source = crate::db::Database::open_in_memory().unwrap();
    source
        .write(|connection| {
            seed_database(connection);
            Ok(())
        })
        .unwrap();
    let payload = source
        .read(|connection| {
            Ok({
                let mut payload = BackupPayload::default();
                payload.profiles = Some(to_backup_value(
                    &crate::profiles::storage::list_saved_profiles(connection)?,
                )?);
                payload.profile_groups = Some(to_backup_value(
                    &crate::profiles::groups::list_groups(connection)?,
                )?);
                payload.tunnels = Some(to_backup_value(
                    &crate::tunnel::storage::list_tunnel_rules(connection)?,
                )?);
                payload.proxies = Some(to_backup_value(&crate::proxy::storage::list_proxies(
                    connection,
                )?)?);
                payload.known_hosts = Some(to_backup_value(&crate::ssh::store::list_known_hosts(
                    connection,
                )?)?);
                payload.sftp_directories = Some(to_backup_value(
                    &crate::sftp::store::list_sftp_directories(connection)?,
                )?);
                payload
            })
        })
        .unwrap();
    validate_payload(&payload).expect("exported payload validates");

    let target = crate::db::Database::open_in_memory().unwrap();
    target
        .write(|connection| {
            apply_database_payload(connection, &payload, &import_options("replace"))?;
            let copied = snapshot_database(connection, &database_selection())?;
            let original = source.read(|c| snapshot_database(c, &database_selection()))?;
            assert_eq!(
                serde_json::to_value(copied.profiles).unwrap(),
                serde_json::to_value(original.profiles).unwrap()
            );
            Ok(())
        })
        .unwrap();
}

/// Imports real backup files made before the database existed. Set
/// `TTERM_BACKUP_FIXTURES` to a `:`-separated list of copies.
#[test]
#[ignore]
fn real_pre_database_backups_import() {
    let paths = std::env::var("TTERM_BACKUP_FIXTURES").expect("TTERM_BACKUP_FIXTURES");
    for path in paths.split(':') {
        let bundle = decode_archive(Path::new(path), None).expect("decode backup");
        eprintln!("{path}: manifest {:?}", bundle.manifest.selection);
        let Some(payload) = bundle.payload.as_ref() else {
            eprintln!("  encrypted, skipped");
            continue;
        };
        validate_payload(payload).expect("old backup validates");
        let expected_profiles = payload
            .profiles
            .as_ref()
            .map(|value| {
                serde_json::from_value::<Vec<SavedProfile>>(value.clone())
                    .unwrap()
                    .len()
            })
            .unwrap_or(0);
        for strategy in ["replace", "merge"] {
            let database = crate::db::Database::open_in_memory().unwrap();
            database
                .write(|connection| {
                    let mut options = import_options(strategy);
                    options.selection = BackupSelection {
                        profiles: payload.profiles.is_some(),
                        known_hosts: payload.known_hosts.is_some(),
                        sftp_directories: payload.sftp_directories.is_some(),
                        ..BackupSelection::default()
                    };
                    // Merging twice must not duplicate anything.
                    apply_database_payload(connection, payload, &options)?;
                    apply_database_payload(connection, payload, &options)?;
                    let profiles = crate::profiles::storage::list_saved_profiles(connection)?.len();
                    let known = crate::ssh::store::list_known_hosts(connection)?.entries.len();
                    let sftp = crate::sftp::store::list_sftp_directories(connection)?
                        .entries
                        .len();
                    eprintln!(
                        "  {strategy}: {profiles} profiles, {known} known hosts, {sftp} SFTP dirs, tunnels in backup: {}",
                        payload.tunnels.is_some()
                    );
                    assert_eq!(profiles, expected_profiles);
                    if let Some(value) = payload.known_hosts.as_ref() {
                        let expected = value["entries"].as_array().map_or(0, Vec::len);
                        assert_eq!(known, expected, "{strategy} keeps every known host");
                    }
                    Ok(())
                })
                .unwrap();
        }
    }
}

#[test]
fn encrypted_payload_round_trip_and_rejects_wrong_password() {
    let plaintext = br#"{"profiles":[],"secrets":[{"key":"p","password":"secret"}]}"#;
    let (ciphertext, crypto) = encrypt_payload(plaintext, "correct horse battery staple").unwrap();
    assert_ne!(ciphertext, plaintext);
    assert_eq!(
        decrypt_payload(&ciphertext, "correct horse battery staple", &crypto).unwrap(),
        plaintext
    );
    assert!(decrypt_payload(&ciphertext, "wrong password", &crypto).is_err());
}

#[test]
fn profile_merge_updates_by_id_and_preserves_other_profiles() {
    let existing = serde_json::json!([
        {"id":"1","name":"old"},
        {"id":"2","name":"keep"}
    ]);
    let incoming = serde_json::json!([
        {"id":"1","name":"new"},
        {"id":"3","name":"add"}
    ]);
    let merged = merge_arrays_by_keys(existing, incoming, &["id"]).unwrap();
    assert_eq!(merged.as_array().unwrap().len(), 3);
    assert_eq!(merged[0]["name"], "new");
}

#[test]
fn backups_without_tunnels_still_load_and_validate() {
    let payload: BackupPayload =
        serde_json::from_str(r#"{"profiles":[]}"#).expect("old payload should deserialize");
    assert!(payload.tunnels.is_none());
    validate_payload(&payload).expect("old payload should validate");
}

#[test]
fn tunnel_data_is_validated_on_import() {
    let mut payload = BackupPayload::default();
    payload.tunnels = Some(serde_json::json!([{
        "id": "t1", "name": "db", "profileId": "p1", "kind": "local",
        "bindHost": "127.0.0.1", "bindPort": 5432,
        "destHost": "db.internal", "destPort": 5432
    }]));
    validate_payload(&payload).expect("well-formed tunnels are accepted");

    payload.tunnels = Some(serde_json::json!([{ "id": "t1", "kind": "sideways" }]));
    assert!(validate_payload(&payload).is_err());
}

#[test]
fn kdf_parameters_are_bounded() {
    assert!(derive_key("password", &[0; 16], 262_145, 3, 1).is_err());
    assert!(derive_key("password", &[0; 16], 65_536, 11, 1).is_err());
}

#[test]
fn terminal_log_paths_reject_traversal_and_platform_separators() {
    assert!(validate_relative_path("session/a.log").is_ok());
    assert!(validate_relative_path("../secret.txt").is_err());
    assert!(validate_relative_path("session\\a.log").is_err());
    assert!(validate_relative_path("/absolute.log").is_err());
}

#[test]
fn automatic_backups_never_accept_credentials() {
    let mut settings = AutomaticBackupSettings::default();
    settings.selection.secrets = true;
    assert!(validate_automatic_backup_settings(&settings).is_err());
}

#[test]
fn imported_schedule_keeps_this_devices_folder_unless_the_backups_exists() {
    let existing = std::env::temp_dir().to_string_lossy().into_owned();
    let current = AutomaticBackupSettings {
        directory: existing.clone(),
        ..AutomaticBackupSettings::default()
    };
    let adopt = |directory: &str| {
        let imported = AutomaticBackupSettings {
            frequency: "weekly".to_string(),
            directory: directory.to_string(),
            ..AutomaticBackupSettings::default()
        };
        adopt_automatic_backup_settings(imported, current.clone())
    };
    let missing = std::env::temp_dir().join("tterm-no-such-backup-folder");
    let adopted = adopt(&missing.to_string_lossy());
    assert_eq!(adopted.directory, existing);
    assert_eq!(adopted.frequency, "weekly");
    assert_eq!(adopt("relative/folder").directory, existing);
    // The default folder is valid on every device.
    assert_eq!(adopt("").directory, "");
    assert_eq!(adopt(&existing).directory, existing);
}

#[test]
fn imported_settings_keep_this_devices_unlock_mode_and_missing_paths() {
    let existing = std::env::temp_dir().to_string_lossy().into_owned();
    let missing = std::env::temp_dir()
        .join("tterm-no-such-path")
        .to_string_lossy()
        .into_owned();
    let current = AppConfig {
        secret_storage_mode: "this-device".to_string(),
        terminal_log_directory: existing.clone(),
        zmodem_download_directory: existing.clone(),
        terminal_shell: "pwsh".to_string(),
        ..AppConfig::default()
    };
    let mut imported = AppConfig {
        secret_storage_mode: "other-device".to_string(),
        terminal_log_directory: missing.clone(),
        zmodem_download_directory: String::new(),
        terminal_shell: "custom".to_string(),
        terminal_shell_custom_path: missing,
        terminal_shell_custom_args: "--login".to_string(),
        font_size: 21,
        ..AppConfig::default()
    };
    keep_device_settings(&mut imported, current.clone());
    assert_eq!(imported.secret_storage_mode, "this-device");
    assert_eq!(imported.terminal_log_directory, existing);
    assert_eq!(imported.zmodem_download_directory, "");
    assert_eq!(imported.terminal_shell, "pwsh");
    assert_eq!(imported.terminal_shell_custom_path, "");
    assert_eq!(imported.terminal_shell_custom_args, "");
    assert_eq!(imported.font_size, 21);

    // A shell found through the PATH is taken as it is.
    let mut imported = AppConfig {
        terminal_shell: "custom".to_string(),
        terminal_shell_custom_path: "nu.exe".to_string(),
        ..AppConfig::default()
    };
    keep_device_settings(&mut imported, current);
    assert_eq!(imported.terminal_shell, "custom");
    assert_eq!(imported.terminal_shell_custom_path, "nu.exe");
}

#[test]
fn imported_settings_keep_this_devices_shells_and_add_those_found_here() {
    use crate::config::local_shells::LocalShell;
    let shell = |id: &str, path: &str| LocalShell {
        id: id.to_string(),
        name: id.to_string(),
        path: path.to_string(),
        args: String::new(),
    };
    let missing = std::env::temp_dir()
        .join("tterm-no-such-shell")
        .to_string_lossy()
        .into_owned();
    let current = AppConfig {
        terminal_shell: "custom".to_string(),
        terminal_shell_custom_path: "fish".to_string(),
        terminal_shell_id: "here".to_string(),
        local_shells: vec![shell("here", "fish")],
        hidden_shells: vec!["cmd".to_string()],
        ..AppConfig::default()
    };
    let mut imported = AppConfig {
        terminal_shell: "custom".to_string(),
        terminal_shell_custom_path: missing.clone(),
        terminal_shell_id: "gone".to_string(),
        local_shells: vec![shell("gone", &missing), shell("nu", "nu")],
        hidden_shells: vec!["pwsh".to_string()],
        ..AppConfig::default()
    };
    keep_device_settings(&mut imported, current.clone());
    assert_eq!(
        imported.local_shells,
        vec![shell("here", "fish"), shell("nu", "nu")]
    );
    assert_eq!(imported.hidden_shells, vec!["cmd".to_string()]);
    assert_eq!(imported.terminal_shell_id, "here");
    assert_eq!(imported.terminal_shell_custom_path, "fish");

    // An imported default found here stays the default, as listed here.
    let mut imported = AppConfig {
        terminal_shell: "custom".to_string(),
        terminal_shell_custom_path: "old-path".to_string(),
        terminal_shell_id: "nu".to_string(),
        local_shells: vec![shell("nu", "nu")],
        ..AppConfig::default()
    };
    keep_device_settings(&mut imported, current.clone());
    assert_eq!(imported.terminal_shell_id, "nu");
    assert_eq!(imported.terminal_shell_custom_path, "nu");

    // A default WSL distribution not installed here gives way to this device's default.
    let mut imported = AppConfig {
        terminal_shell: "wsl".to_string(),
        terminal_shell_wsl_distro: "tterm-no-such-distro".to_string(),
        ..AppConfig::default()
    };
    keep_device_settings(&mut imported, current.clone());
    assert_eq!(imported.terminal_shell, "custom");
    assert_eq!(imported.terminal_shell_id, "here");
    assert_eq!(imported.terminal_shell_wsl_distro, "");

    // So does a built-in shell this device doesn't have.
    let missing_kinds = if cfg!(windows) {
        vec!["tterm-no-such-shell"]
    } else {
        vec!["tterm-no-such-shell", "pwsh", "wsl"]
    };
    for kind in missing_kinds {
        let mut imported = AppConfig {
            terminal_shell: kind.to_string(),
            ..AppConfig::default()
        };
        keep_device_settings(&mut imported, current.clone());
        assert_eq!(imported.terminal_shell, "custom", "{kind}");
        assert_eq!(imported.terminal_shell_id, "here", "{kind}");
    }
}

#[test]
fn imported_shells_under_an_id_used_here_come_in_as_their_own() {
    use crate::config::local_shells::LocalShell;
    let shell = |id: &str, path: &str| LocalShell {
        id: id.to_string(),
        name: path.to_string(),
        path: path.to_string(),
        args: String::new(),
    };
    let current = AppConfig {
        terminal_shell: "custom".to_string(),
        terminal_shell_custom_path: "fish".to_string(),
        terminal_shell_id: "default".to_string(),
        local_shells: vec![shell("default", "fish")],
        ..AppConfig::default()
    };

    // Another program under the same id gets an id of its own, the default's too.
    let mut imported = AppConfig {
        terminal_shell: "custom".to_string(),
        terminal_shell_custom_path: "nu".to_string(),
        terminal_shell_id: "default".to_string(),
        local_shells: vec![shell("default", "nu")],
        ..AppConfig::default()
    };
    keep_device_settings(&mut imported, current.clone());
    let [kept, added] = imported.local_shells.as_slice() else {
        panic!("two shells: {:?}", imported.local_shells);
    };
    assert_eq!(kept, &shell("default", "fish"));
    assert_eq!(added.path, "nu");
    assert_ne!(added.id, "default");
    assert_eq!(imported.terminal_shell_id, added.id);
    assert_eq!(imported.terminal_shell_custom_path, "nu");

    // The same backup imported again finds its shell already here.
    let first = imported.clone();
    let mut again = AppConfig {
        terminal_shell: "custom".to_string(),
        terminal_shell_custom_path: "nu".to_string(),
        terminal_shell_id: "default".to_string(),
        local_shells: vec![shell("default", "nu")],
        ..AppConfig::default()
    };
    keep_device_settings(&mut again, first.clone());
    assert_eq!(again.local_shells, first.local_shells);
    assert_eq!(again.terminal_shell_id, first.terminal_shell_id);

    // The same program under the same id is the same shell.
    let mut imported = AppConfig {
        local_shells: vec![shell("default", " fish ")],
        ..AppConfig::default()
    };
    keep_device_settings(&mut imported, current.clone());
    assert_eq!(imported.local_shells, vec![shell("default", "fish")]);

    // So is any other id, edited on one device, which stays as it is here.
    let here = AppConfig {
        local_shells: vec![shell("a1", "fish")],
        ..AppConfig::default()
    };
    let mut imported = AppConfig {
        local_shells: vec![shell("a1", "nu")],
        ..AppConfig::default()
    };
    keep_device_settings(&mut imported, here);
    assert_eq!(imported.local_shells, vec![shell("a1", "fish")]);
}

#[test]
fn imported_settings_bring_their_tab_icons_along() {
    let mut imported = AppConfig::default();
    imported.tab_icons.enabled = false;
    imported.tab_icons.shells.insert(
        "pwsh".to_string(),
        crate::config::tab_icons::TabIconStyle {
            icon: Some("rocket".to_string()),
            color: Some("#e5534b".to_string()),
        },
    );
    let expected = imported.tab_icons.clone();

    keep_device_settings(&mut imported, AppConfig::default());
    assert_eq!(imported.tab_icons, expected);
}

#[test]
fn imported_settings_bring_their_agent_badge_and_spinner_style_along() {
    let mut exported = AppConfig::default();
    exported.tab_agent_indicator.working = "braille".to_string();
    exported.tab_agent_indicator.waiting = "still".to_string();
    exported.tab_agent_indicator.working_color = "#a371f7".to_string();
    let expected = exported.tab_agent_indicator.clone();

    // A backup carries config.json as JSON and reads it back as an AppConfig.
    let mut imported: AppConfig =
        serde_json::from_value(serde_json::to_value(&exported).unwrap()).unwrap();
    keep_device_settings(&mut imported, AppConfig::default());
    assert_eq!(imported.tab_agent_indicator, expected);
}

#[test]
fn imported_settings_bring_their_custom_agents_along() {
    let mut exported = AppConfig::default();
    let agent: crate::agents::custom::CustomAgent = serde_json::from_value(serde_json::json!({
        "id": "my-agent",
        "displayName": "My Agent",
        "icon": "bot",
        "color": "#a1b2c3",
        "executables": ["my-agent"],
        "packages": ["my-agent-pkg"],
        "headlessSubcommands": ["run"],
        "headlessFlags": ["--headless"],
        "valueOptions": ["--model"],
        "reportsStops": true,
        "preferReportCwd": true,
        "resumeArgv": ["my-agent", "--resume", "{session}"],
        "integration": {
            "kind": "jsonHooks",
            "configDirEnv": "MY_AGENT_HOME",
            "underVariable": [],
            "defaultDir": [".my-agent"],
            "file": "settings.json",
            "schema": "flatCommands",
            "transport": "directTty",
            "processName": "my-agent",
            "includeVersion": true,
            "events": [{"event": "onStop", "state": "done"}]
        }
    }))
    .expect("valid custom agent");
    exported
        .custom_agents
        .insert("my-agent".to_string(), agent.clone());
    let mut payload = BackupPayload::default();
    payload.config = Some(serde_json::to_value(&exported).expect("serialize config"));
    validate_payload(&payload).expect("backup with custom agents validates");

    let config = payload.config.clone().expect("backup carries config");
    let mut imported: AppConfig =
        serde_json::from_value(config).expect("backup config deserializes");
    keep_device_settings(&mut imported, AppConfig::default());

    assert_eq!(imported.custom_agents.len(), 1);
    assert_eq!(imported.custom_agents["my-agent"], agent);
}

#[test]
fn imported_settings_drop_invalid_and_future_custom_agents() {
    let mut payload = BackupPayload::default();
    payload.config = Some(serde_json::json!({
        "theme": "default",
        "custom_agents": {
            "good": {
                "id": "good",
                "displayName": "Good Agent",
                "executables": ["good"]
            },
            "bad-env": {
                "id": "bad-env",
                "displayName": "Bad Env",
                "integration": {
                    "kind": "jsonHooks",
                    "configDirEnv": "GOOD;id",
                    "defaultDir": [".bad"],
                    "file": "settings.json",
                    "events": [{"event": "Stop", "state": "done"}]
                }
            },
            "traversal": {
                "id": "traversal",
                "displayName": "Traversal",
                "integration": {
                    "kind": "jsonHooks",
                    "defaultDir": [".."],
                    "file": "settings.json",
                    "events": [{"event": "Stop", "state": "done"}]
                }
            },
            "absolute": {
                "id": "absolute",
                "displayName": "Absolute",
                "integration": {
                    "kind": "pluginFile",
                    "defaultDir": ["/etc"],
                    "path": ["plugins", "agent.js"],
                    "content": "report(']777;tterm-agent;absolute;done')"
                }
            },
            "future-kind": {
                "id": "future-kind",
                "displayName": "Future Kind",
                "integration": {"kind": "futureIntegration", "option": true}
            }
        }
    }));
    validate_payload(&payload).expect("backup with invalid custom agents still validates");

    let imported: AppConfig = serde_json::from_value(payload.config.clone().expect("config"))
        .expect("backup config deserializes tolerantly");
    assert_eq!(imported.custom_agents.len(), 1);
    assert_eq!(imported.custom_agents["good"].display_name, "Good Agent");
}

#[test]
fn missing_key_files_are_listed_once_with_the_profiles_using_them() {
    let present = std::env::current_exe().unwrap();
    let present = present.to_string_lossy();
    let profile = |name: &str, auth: &str, key: &str| {
        serde_json::json!({
            "id": name, "name": name, "connection_type": "ssh", "host": "example.com",
            "port": 22, "username": "root", "auth_method": auth, "private_key_path": key
        })
    };
    let mut through_jump = profile("via-jump", "password", "");
    through_jump["jump_hosts"] = serde_json::json!([{
        "host": "bastion", "port": 22, "username": "root",
        "auth_method": "key", "private_key_path": "/keys/jump"
    }]);
    let mut unused_jump = through_jump.clone();
    unused_jump["name"] = "jump-off".into();
    unused_jump["use_jump_host"] = false.into();
    let profiles: Vec<SavedProfile> = serde_json::from_value(serde_json::json!([
        profile("one", "key", "/keys/shared"),
        profile("two", "key", " /keys/shared "),
        profile("has-key", "key", &present),
        // A path left over from before the profile switched to a password.
        profile("password", "password", "/keys/stale"),
        through_jump,
        unused_jump,
    ]))
    .unwrap();
    assert_eq!(
        missing_key_files(&profiles),
        [
            MissingKeyFile {
                path: "/keys/jump".to_string(),
                profiles: vec!["via-jump".to_string()],
            },
            MissingKeyFile {
                path: "/keys/shared".to_string(),
                profiles: vec!["one".to_string(), "two".to_string()],
            },
        ]
    );
}

#[test]
fn missing_certificate_files_are_listed_with_the_key_files() {
    let profiles: Vec<SavedProfile> = serde_json::from_value(serde_json::json!([{
        "id": "certified", "name": "certified", "connection_type": "ssh",
        "host": "example.com", "port": 22, "username": "root", "auth_method": "key",
        "private_key_path": "/keys/id", "certificate_path": "/keys/id-ca-cert.pub",
        "jump_hosts": [{
            "host": "bastion", "port": 22, "username": "root", "auth_method": "key",
            "private_key_path": "/keys/jump", "certificate_path": "/keys/jump-cert.pub"
        }]
    }]))
    .unwrap();
    let paths = missing_key_files(&profiles)
        .into_iter()
        .map(|missing| missing.path)
        .collect::<Vec<_>>();
    assert_eq!(
        paths,
        [
            "/keys/id",
            "/keys/id-ca-cert.pub",
            "/keys/jump",
            "/keys/jump-cert.pub"
        ]
    );
}

#[test]
fn device_setup_secrets_stay_unless_webdav_settings_travel() {
    assert!(secret_travels("profile-id", false));
    assert!(secret_travels("profile-id:jump", false));
    assert!(secret_travels("Old name:jump", false));
    assert!(!secret_travels("sync:base", true));
    for key in remote::SECRET_KEYS {
        assert!(secret_travels(key, true));
        assert!(!secret_travels(key, false));
    }
}

#[test]
fn backup_and_sync_setup_round_trips_with_its_passwords() {
    let selection = BackupSelection {
        settings: true,
        profiles: true,
        secrets: true,
        ..BackupSelection::default()
    };
    let mut payload = BackupPayload::default();
    payload.webdav_backup = Some(remote::WebDavBackupSettings {
        url: "https://dav.example.com/dav/".to_string(),
        username: "stone".to_string(),
        ..remote::WebDavBackupSettings::default()
    });
    payload.automatic_backup = Some(AutomaticBackupSettings::default());
    payload.sync = Some(crate::sync::SyncSettings {
        enabled: true,
        ..crate::sync::SyncSettings::default()
    });
    for key in remote::SECRET_KEYS {
        payload.secrets.push(MigrationSecretRecord {
            key: key.to_string(),
            password: "dav-secret".to_string(),
        });
    }
    let archive = build_archive_for_version("test", &selection, &payload, Some("password123"))
        .expect("build encrypted archive");
    let path = std::env::temp_dir().join(format!(
        "tterm-backup-setup-test-{}-{}.tterm-backup",
        std::process::id(),
        Utc::now().timestamp_nanos_opt().unwrap_or_default()
    ));
    fs::write(&path, archive).expect("write archive");
    let decoded = decode_archive(&path, Some("password123")).expect("decode archive");
    fs::remove_file(path).expect("remove archive");
    let decoded = decoded.payload.unwrap();
    assert_eq!(
        decoded.webdav_backup.as_ref().unwrap().url,
        "https://dav.example.com/dav/"
    );
    assert_eq!(decoded.automatic_backup.as_ref().unwrap().frequency, "off");
    assert!(decoded.sync.as_ref().unwrap().enabled);
    assert_eq!(decoded.secrets.len(), 2);
}

#[test]
fn frontend_state_is_filtered_by_selected_category() {
    let state = serde_json::json!({
        "customThemes": [{"id":"theme"}],
        "recentCommands": [{"id":"recent"}],
        "recentQuickConnections": [{"host":"example.com"}],
        "recentProfiles": [{"profileId":"p1","lastUsedAt":1}],
        "sftpColumnWidths": [1, 2],
        "sftpView": {"showHidden": false},
        "untrusted": "ignored"
    });
    let selection = BackupSelection {
        settings: true,
        ..Default::default()
    };
    let filtered = filter_frontend_state(&selection, Some(state)).unwrap();
    assert!(filtered.get("customThemes").is_none());
    assert!(filtered.get("recentCommands").is_some());
    assert!(filtered.get("recentQuickConnections").is_some());
    assert!(filtered.get("recentProfiles").is_some());
    assert!(filtered.get("sftpView").is_some());
    assert!(filtered.get("untrusted").is_none());
}

#[test]
fn a_legacy_backup_moves_its_frontend_state_into_app_meta() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/legacy-frontend-state.tterm-backup");
    let bundle = decode_archive(&path, None).expect("decode the old backup");
    let payload = bundle.payload.expect("the backup is not encrypted");
    let database = crate::db::Database::open_in_memory().unwrap();
    let options = BackupImportOptions {
        selection: BackupSelection {
            settings: true,
            themes: true,
            ..Default::default()
        },
        backup_password: None,
        use_webdav_password: false,
        conflict_strategy: "replace".to_string(),
    };
    database
        .write(|connection| apply_database_payload(connection, &payload, &options))
        .unwrap();

    let state = database
        .read(crate::frontend_state::read_all)
        .expect("read the imported state");
    assert_eq!(state["recentCommands"][0]["id"], "legacy-command");
    assert_eq!(state["recentQuickConnections"][0]["host"], "legacy.example");
    assert_eq!(state["recentProfiles"][0]["profileId"], "legacy-profile");
    assert_eq!(
        state["sftpColumnWidths"],
        serde_json::json!([300, 170, 100, 100, 126, 148])
    );
    assert_eq!(state["sftpView"]["sort"]["column"], "size");
}

#[test]
fn custom_themes_and_recent_records_in_one_backup_both_import() {
    let database = crate::db::Database::open_in_memory().unwrap();
    let mut payload = BackupPayload::default();
    payload.frontend_state = Some(serde_json::json!({
        "customThemes": [{"id": "theme", "name": "Mine"}],
        "recentCommands": [{"id": "command", "commandText": "ls", "lastUsedAt": 1, "useCount": 2}],
        "recentQuickConnections": [],
        "recentProfiles": [{"profileId": "profile", "lastUsedAt": 2}],
        "sftpColumnWidths": [300, 170, 100, 100, 126, 148],
        "sftpView": {"showHidden": false},
    }));
    let options = BackupImportOptions {
        selection: BackupSelection {
            settings: true,
            themes: true,
            ..Default::default()
        },
        backup_password: None,
        use_webdav_password: false,
        conflict_strategy: "replace".to_string(),
    };

    database
        .write(|connection| apply_database_payload(connection, &payload, &options))
        .unwrap();

    database
        .read(|connection| {
            assert_eq!(
                crate::themes::list_themes(connection)?,
                vec![serde_json::json!({"id": "theme", "name": "Mine"})]
            );
            let state = crate::frontend_state::read_all(connection)?;
            assert_eq!(state["recentCommands"][0]["id"], "command");
            assert_eq!(state["recentProfiles"][0]["profileId"], "profile");
            Ok(())
        })
        .unwrap();
}

#[test]
fn importing_only_themes_restores_frontend_state_and_keeps_rollback() {
    let database = crate::db::Database::open_in_memory().unwrap();
    database
        .write(|connection| {
            meta::set(
                connection,
                "frontend.recent_commands",
                &serde_json::json!([{"id": "mine"}]),
            )?;
            crate::themes::replace_themes(connection, &[serde_json::json!({"id": "mine"})])
        })
        .unwrap();
    let mut payload = BackupPayload::default();
    payload.frontend_state = Some(serde_json::json!({
        "customThemes": [{"id": "theirs"}],
        "recentCommands": [{"id": "theirs"}],
    }));
    let options = BackupImportOptions {
        selection: BackupSelection {
            themes: true,
            ..Default::default()
        },
        backup_password: None,
        use_webdav_password: false,
        conflict_strategy: "replace".to_string(),
    };

    database
        .write(|connection| {
            let snapshot = snapshot_database(connection, &options.selection)?;
            apply_database_payload(connection, &payload, &options)?;
            assert_eq!(
                crate::frontend_state::read_all(connection)?["recentCommands"][0]["id"],
                "theirs"
            );
            assert_eq!(
                crate::themes::list_themes(connection)?,
                vec![serde_json::json!({"id": "theirs"})]
            );

            restore_database(connection, &snapshot)?;
            assert_eq!(
                crate::frontend_state::read_all(connection)?["recentCommands"][0]["id"],
                "mine"
            );
            assert_eq!(
                crate::themes::list_themes(connection)?,
                vec![serde_json::json!({"id": "mine"})]
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn a_new_backup_frontend_state_matches_the_old_shape_field_by_field() {
    let database = crate::db::Database::open_in_memory().unwrap();
    database
        .write(|connection| {
            meta::set(
                connection,
                "frontend.recent_commands",
                &serde_json::json!([{"id": "new-command"}]),
            )?;
            meta::set(
                connection,
                "frontend.recent_profiles",
                &serde_json::json!([{"profileId": "new-profile", "lastUsedAt": 2}]),
            )?;
            meta::set(
                connection,
                "frontend.sftp_view",
                &serde_json::json!({"showHidden": true}),
            )
        })
        .unwrap();
    let selection = BackupSelection {
        settings: true,
        ..Default::default()
    };
    let state = database
        .read(crate::frontend_state::backup_state)
        .expect("read the backup state");
    let filtered = filter_frontend_state(&selection, Some(state)).expect("filter the state");
    assert_eq!(
        filtered,
        serde_json::json!({
            "recentCommands": [{"id": "new-command"}],
            "recentQuickConnections": [],
            "recentProfiles": [{"profileId": "new-profile", "lastUsedAt": 2}],
            "sftpColumnWidths": null,
            "sftpView": {"showHidden": true},
        })
    );
}

#[test]
fn session_sanitizer_removes_legacy_inline_credentials() {
    let value = serde_json::json!({
        "tabs": [{"connection": {"password": "do-not-export", "host": "example"}}],
        "secretStorage": "memory"
    });
    let cleaned = strip_sensitive_fields(value);
    assert!(cleaned["tabs"][0]["connection"].get("password").is_none());
    assert!(cleaned.get("secretStorage").is_none());
}

#[test]
fn encrypted_archive_round_trips_manifest_and_credentials() {
    let selection = BackupSelection {
        profiles: true,
        secrets: true,
        ..Default::default()
    };
    let mut payload = BackupPayload::default();
    payload.profiles = Some(serde_json::json!([]));
    payload.secrets.push(MigrationSecretRecord {
        key: "profile-id".to_string(),
        password: "top-secret".to_string(),
    });
    let archive = build_archive_for_version("test", &selection, &payload, Some("password123"))
        .expect("build encrypted archive");
    assert!(
        !archive
            .windows(b"top-secret".len())
            .any(|value| value == b"top-secret")
    );

    let path = std::env::temp_dir().join(format!(
        "tterm-backup-test-{}-{}.tterm-backup",
        std::process::id(),
        Utc::now().timestamp_nanos_opt().unwrap_or_default()
    ));
    fs::write(&path, archive).expect("write archive");
    let decoded = decode_archive(&path, Some("password123")).expect("decode archive");
    assert!(decoded.manifest.encrypted);
    assert_eq!(decoded.payload.unwrap().secrets.len(), 1);
    assert!(decode_archive(&path, Some("wrong-password")).is_err());
    fs::remove_file(path).expect("remove archive");
}

#[test]
fn serial_sends_merge_by_their_later_use_or_replace() {
    use crate::serial::history::SerialSendMode;
    use crate::serial::history::store;
    let sent = |connection: &rusqlite::Connection| {
        store::list_all(connection)
            .unwrap()
            .into_iter()
            .map(|send| (send.text, send.sent_at))
            .collect::<Vec<_>>()
    };
    let backup = crate::db::Database::open_in_memory().unwrap();
    let incoming = backup
        .write(|connection| {
            store::record(connection, "port:COM3", SerialSendMode::Text, "AT", 9)?;
            store::record(connection, "port:COM3", SerialSendMode::Text, "old", 1)?;
            store::list_all(connection)
        })
        .unwrap();
    let database = crate::db::Database::open_in_memory().unwrap();
    database
        .write(|connection| {
            store::record(connection, "port:COM3", SerialSendMode::Text, "AT", 5)?;
            store::record(connection, "port:COM3", SerialSendMode::Text, "old", 3)?;
            store::record(connection, "port:COM3", SerialSendMode::Text, "mine", 4)?;
            import_serial_sends(connection, &incoming, true)?;
            assert_eq!(
                sent(connection),
                [
                    ("AT".to_string(), 9),
                    ("mine".to_string(), 4),
                    ("old".to_string(), 3)
                ]
            );
            import_serial_sends(connection, &incoming, false)?;
            assert_eq!(
                sent(connection),
                [("AT".to_string(), 9), ("old".to_string(), 1)]
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn monitor_recording_backup_round_trip_respects_selection_strategy_and_rollback() {
    use crate::db::Database;
    use crate::monitor::archive::transfer::Settings;
    let source = Database::open_in_memory().unwrap();
    let target = Database::open_in_memory().unwrap();
    let id = "a".repeat(64);
    let other = "b".repeat(64);
    source
        .write(|tx| {
            tx.execute("UPDATE monitor_defaults SET mode=2,days=1,seconds=60", [])
                .unwrap();
            tx.execute("INSERT INTO monitor_preferences VALUES (?1,NULL,30)", [&id])
                .unwrap();
            tx.execute(
                "INSERT INTO monitor_history VALUES (?1,60,60,100,X'AA')",
                [&id],
            )
            .unwrap();
            Ok(())
        })
        .unwrap();
    target
        .write(|tx| {
            tx.execute(
                "INSERT INTO monitor_preferences VALUES (?1,1,NULL)",
                [&other],
            )
            .unwrap();
            tx.execute(
                "INSERT INTO monitor_history VALUES (?1,120,60,200,X'BB')",
                [&id],
            )
            .unwrap();
            Ok(())
        })
        .unwrap();
    let mut options = import_options("replace");
    options.selection = BackupSelection {
        settings: true,
        ..Default::default()
    };
    let mut payload = BackupPayload::default();
    payload.monitor_recording = Some(source.read(Settings::read).unwrap());
    let archive = build_archive_for_version("1.0.0", &options.selection, &payload, None).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.tterm");
    fs::write(&path, archive).unwrap();
    let decoded = decode_archive(&path, None).unwrap().payload.unwrap();
    assert_eq!(
        serde_json::to_value(&decoded).unwrap()["monitorRecording"],
        serde_json::json!({"defaults":{"mode":"continuous","days":1,"seconds":60},
            "servers":{(id):{"days":30}}})
    );
    let before = target.read(Settings::read).unwrap();
    let snapshot = target
        .read(|db| snapshot_database(db, &options.selection))
        .unwrap();
    target
        .write(|tx| {
            apply_database_payload(tx, &BackupPayload::default(), &options)?;
            options.selection.settings = false;
            apply_database_payload(tx, &decoded, &options)?;
            assert_eq!(Settings::read(tx)?, before);
            options.selection.settings = true;
            options.conflict_strategy = "merge".into();
            apply_database_payload(tx, &decoded, &options)?;
            assert_eq!(Settings::read(tx)?.servers.len(), 2);
            options.conflict_strategy = "replace".into();
            apply_database_payload(tx, &decoded, &options)?;
            assert_eq!(Some(Settings::read(tx)?), payload.monitor_recording);
            restore_database(tx, &snapshot)?;
            assert_eq!(Settings::read(tx)?, before);
            let rows: Vec<Vec<u8>> = tx
                .prepare("SELECT metrics FROM monitor_history")
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            assert_eq!(rows, vec![vec![0xbb]]);
            Ok(())
        })
        .unwrap();
}

#[test]
fn monitor_recording_database_is_excluded_even_if_log_directory_contains_app_data() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("data");
    fs::create_dir(&dir).unwrap();
    for name in [
        "tterm.db",
        "TTerm.db-shm",
        "tterm.db-wal",
        "tterm.db-journal",
        "session.log",
    ] {
        fs::write(dir.join(name), b"log").unwrap();
    }
    let files = crate::backup::export::collect_log_files(root.path()).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].relative_path, "data/session.log");
}
