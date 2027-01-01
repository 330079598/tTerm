use super::{
    SavedProfileLaunch, SavedProfileLaunchError, SavedSshLaunchError, launch_from_lookup,
    launch_from_saved_connection_profile, launch_from_saved_profile, list_mcp_host_records,
    list_saved_profile_summaries, list_saved_ssh_profile_summaries, summarize_profiles,
    summarize_saved_profiles,
};
use crate::db::Database;
use crate::distro::DistroId;
use crate::profiles::groups::put_group;
use crate::profiles::types::{ProfileGroup, SavedProfile};
use crate::workspace::tab::TabType;
use rusqlite::params;
use serde_json::{Value, json};

fn profile(overrides: Value) -> SavedProfile {
    let mut value = json!({
        "id": "prod",
        "name": "Production",
        "connection_type": "ssh",
        "host": "example.com",
        "port": 2222,
        "username": "deploy",
        "auth_method": "password",
        "password": "stored-password",
        "private_key_passphrase": "stored-passphrase"
    });
    value
        .as_object_mut()
        .expect("profile object")
        .extend(overrides.as_object().cloned().unwrap_or_default());
    serde_json::from_value(value).expect("profile")
}

#[test]
fn the_picker_lists_only_ssh_profiles_and_shows_a_safe_endpoint() {
    let mut local = profile(json!({
        "id": "local",
        "name": "Local",
        "connection_type": "terminal"
    }));
    local.password = Some("local-secret".to_string());
    local.private_key_passphrase = Some("key-secret".to_string());
    let summaries = summarize_profiles(&[profile(json!({})), local]);

    assert_eq!(summaries.len(), 1);
    assert_eq!(summaries[0].id, "prod");
    assert_eq!(summaries[0].endpoint(), "deploy@example.com:2222");
    let serialized = serde_json::to_string(&summaries).expect("summaries");
    assert!(!serialized.contains("stored-password"));
    assert!(!serialized.contains("stored-passphrase"));
}

#[test]
fn launches_use_the_exact_saved_id_and_never_a_same_named_profile() {
    let production = profile(json!({}));
    let mut renamed = profile(json!({ "id": "other", "name": "prod" }));
    renamed.host = Some("other.example.com".to_string());

    let launch =
        launch_from_lookup("prod", Ok(Some(production))).expect("exact profile should load");
    assert_eq!(launch.connection.profile_id.as_deref(), Some("prod"));
    assert_eq!(
        launch_from_lookup("prod", Ok(Some(renamed))).unwrap_err(),
        SavedSshLaunchError::NotFound
    );
    assert_eq!(
        launch_from_lookup("missing", Ok(None)).unwrap_err(),
        SavedSshLaunchError::NotFound
    );
}

#[test]
fn non_ssh_and_unreadable_profiles_do_not_open_a_tab() {
    assert_eq!(
        launch_from_saved_profile(&profile(json!({ "connection_type": "terminal" }))).unwrap_err(),
        SavedSshLaunchError::NotSsh
    );
    assert_eq!(
        launch_from_lookup("prod", Err("profile data is corrupt".to_string())).unwrap_err(),
        SavedSshLaunchError::Unavailable("profile data is corrupt".to_string())
    );
}

#[test]
fn a_confirmed_launch_carries_connection_details_but_no_saved_secrets() {
    let launch = launch_from_saved_profile(&profile(json!({
        "auth_method": "key",
        "private_key_path": "/keys/id",
        "agent_forward": true
    })))
    .expect("launch");
    assert_eq!(launch.summary.id, "prod");
    assert_eq!(launch.connection.host.as_deref(), Some("example.com"));
    assert_eq!(
        launch.connection.private_key_path.as_deref(),
        Some("/keys/id")
    );
    assert!(launch.connection.agent_forward);
    let serialized = serde_json::to_string(&launch.saved_tab).expect("saved tab");
    assert!(!serialized.contains("stored-password"));
    assert!(!serialized.contains("stored-passphrase"));
}

#[test]
fn an_empty_endpoint_does_not_invent_a_host() {
    let summary = super::SavedSshProfileSummary {
        id: "blank".to_string(),
        name: "Blank".to_string(),
        username: None,
        host: None,
        port: None,
        group_path: None,
        auth_method: None,
        use_jump_host: None,
        jump_hosts: Vec::new(),
    };
    assert_eq!(summary.endpoint(), "not configured");
}

#[test]
fn summarizing_profiles_keeps_the_group_path_listing_filled_in() {
    let grouped = profile(json!({
        "id": "web",
        "name": "Web",
        "group_path": "Prod / Web"
    }));
    let plain = profile(json!({ "id": "plain", "name": "Plain" }));

    let summaries = summarize_profiles(&[grouped.clone(), plain]);

    assert_eq!(summaries[0].group_path.as_deref(), Some("Prod / Web"));
    assert_eq!(summaries[1].group_path, None);
    let grouped_json = serde_json::to_value(&summaries[0]).expect("grouped summary");
    assert_eq!(grouped_json["groupPath"], "Prod / Web");
    let plain_json = serde_json::to_value(&summaries[1]).expect("plain summary");
    assert!(plain_json.get("groupPath").is_none());

    let launch = launch_from_saved_profile(&grouped).expect("launch");
    assert_eq!(launch.summary.group_path.as_deref(), Some("Prod / Web"));
}

#[test]
fn summarizing_profiles_carries_the_auth_method_and_jump_route() {
    let through_jump = profile(json!({
        "auth_method": "key",
        "use_jump_host": true,
        "jump_hosts": [
            { "host": "bastion.example.com", "port": 22, "username": "ops" },
            { "host": "  ", "port": 22, "username": "ops" },
            { "host": "inner.example.com", "port": 2222, "username": "ops" }
        ]
    }));
    let direct = profile(json!({
        "id": "dev",
        "name": "Dev",
        "auth_method": "agent",
        "use_jump_host": false
    }));

    let summaries = summarize_profiles(&[through_jump, direct]);

    assert_eq!(summaries[0].auth_method.as_deref(), Some("key"));
    assert_eq!(summaries[0].use_jump_host, Some(true));
    assert_eq!(
        summaries[0].jump_hosts,
        ["bastion.example.com", "inner.example.com"]
    );
    assert_eq!(summaries[1].auth_method.as_deref(), Some("agent"));
    assert_eq!(summaries[1].use_jump_host, Some(false));
    assert!(summaries[1].jump_hosts.is_empty());

    let serialized = serde_json::to_value(&summaries[0]).expect("summary JSON");
    assert_eq!(serialized["authMethod"], "key");
    assert_eq!(serialized["useJumpHost"], true);
    assert_eq!(
        serialized["jumpHosts"],
        json!(["bastion.example.com", "inner.example.com"])
    );
    // Profiles without a route leave the jump fields out of the JSON entirely.
    let plain = serde_json::to_value(&summaries[1]).expect("summary JSON");
    assert!(plain.get("jumpHosts").is_none());
    assert!(!plain.to_string().contains("stored-passphrase"));
}

#[test]
fn browsing_projects_metadata_and_nested_group_paths_in_saved_order() {
    let database = Database::open_in_memory().expect("isolated database");
    database
        .write(|connection| {
            for group in [
                ProfileGroup {
                    id: "prod".to_string(),
                    name: "Prod".to_string(),
                    parent_id: None,
                },
                ProfileGroup {
                    id: "web".to_string(),
                    name: "Web".to_string(),
                    parent_id: Some("prod".to_string()),
                },
            ] {
                put_group(connection, &group)?;
            }
            let insert = |id: &str, position: i64, data: Value| -> Result<(), String> {
                connection
                    .execute(
                        "INSERT INTO profiles (id, position, data) VALUES (?1, ?2, ?3)",
                        params![id, position, data.to_string()],
                    )
                    .map_err(|error| error.to_string())?;
                Ok(())
            };
            insert(
                "later",
                2,
                json!({
                    "id": "later",
                    "name": "Later",
                    "group_id": "web",
                    "connection_type": "ssh",
                    "host": "later.example.com",
                    "port": 2200,
                    "username": "deploy",
                    "password": "stored-password"
                }),
            )?;
            insert(
                "first",
                0,
                json!({
                    "id": "first",
                    "name": "First",
                    "connection_type": "ssh"
                }),
            )?;
            insert(
                "local",
                1,
                json!({
                    "id": "local",
                    "name": "Local",
                    "connection_type": "terminal"
                }),
            )?;
            insert(
                "legacy",
                3,
                json!({
                    "id": "legacy",
                    "name": "Legacy",
                    "group": "prod",
                    "connection_type": "ssh"
                }),
            )?;
            insert(
                "unknown",
                4,
                json!({
                    "id": "unknown",
                    "name": "Unknown",
                    "connection_type": "future-connection"
                }),
            )?;

            let summaries = list_saved_ssh_profile_summaries(connection)?;

            assert_eq!(
                summaries
                    .iter()
                    .map(|entry| entry.id.as_str())
                    .collect::<Vec<_>>(),
                vec!["first", "later", "legacy"]
            );
            assert_eq!(summaries[0].endpoint(), "not configured");
            assert_eq!(summaries[0].group_path, None);
            assert_eq!(summaries[0].auth_method, None);
            assert_eq!(summaries[0].use_jump_host, None);
            assert!(summaries[0].jump_hosts.is_empty());
            assert_eq!(summaries[1].endpoint(), "deploy@later.example.com:2200");
            assert_eq!(summaries[1].group_path.as_deref(), Some("Prod / Web"));
            assert_eq!(summaries[2].group_path.as_deref(), Some("Prod"));
            let serialized = serde_json::to_string(&summaries).expect("summaries");
            assert!(!serialized.contains("stored-password"));
            Ok(())
        })
        .expect("projected summaries");
}

#[test]
fn sql_projection_reads_the_auth_method_and_jump_route_without_secrets() {
    let database = Database::open_in_memory().expect("isolated database");
    database
        .write(|connection| {
            let insert = |id: &str, position: i64, data: Value| -> Result<(), String> {
                connection
                    .execute(
                        "INSERT INTO profiles (id, position, data) VALUES (?1, ?2, ?3)",
                        params![id, position, data.to_string()],
                    )
                    .map_err(|error| error.to_string())?;
                Ok(())
            };
            insert(
                "through",
                0,
                json!({
                    "id": "through",
                    "name": "Through",
                    "connection_type": "ssh",
                    "host": "target.example.com",
                    "port": 22,
                    "username": "deploy",
                    "auth_method": "interactive",
                    "password": "stored-password",
                    "private_key_passphrase": "stored-passphrase",
                    "use_jump_host": true,
                    "jump_hosts": [
                        {
                            "host": "bastion.example.com",
                            "port": 22,
                            "username": "ops",
                            "auth_method": "password",
                            "password": "jump-secret"
                        },
                        { "host": "", "port": 22, "username": "ops" }
                    ]
                }),
            )?;
            insert(
                "direct",
                1,
                json!({
                    "id": "direct",
                    "name": "Direct",
                    "connection_type": "ssh",
                    "host": "direct.example.com",
                    "port": 22,
                    "username": "deploy",
                    "auth_method": "password",
                    "use_jump_host": false
                }),
            )?;
            // A damaged route must not hide the profile or fail the listing.
            insert(
                "damaged",
                2,
                json!({
                    "id": "damaged",
                    "name": "Damaged",
                    "connection_type": "ssh",
                    "host": "damaged.example.com",
                    "jump_hosts": "not a chain"
                }),
            )?;
            insert(
                "unset",
                3,
                json!({
                    "id": "unset",
                    "name": "Unset",
                    "connection_type": "ssh",
                    "host": "unset.example.com",
                    "jump_hosts": []
                }),
            )?;

            let summaries = list_saved_ssh_profile_summaries(connection)?;

            assert_eq!(
                summaries
                    .iter()
                    .map(|entry| entry.id.as_str())
                    .collect::<Vec<_>>(),
                vec!["through", "direct", "damaged", "unset"]
            );
            let through = &summaries[0];
            assert_eq!(through.auth_method.as_deref(), Some("interactive"));
            assert_eq!(through.use_jump_host, Some(true));
            assert_eq!(through.jump_hosts, ["bastion.example.com"]);
            assert_eq!(summaries[1].auth_method.as_deref(), Some("password"));
            assert_eq!(summaries[1].use_jump_host, Some(false));
            assert!(summaries[1].jump_hosts.is_empty());
            assert_eq!(summaries[2].auth_method, None);
            assert_eq!(summaries[2].use_jump_host, None);
            assert!(summaries[2].jump_hosts.is_empty());
            assert!(summaries[3].jump_hosts.is_empty());

            let serialized = serde_json::to_string(&summaries).expect("summaries");
            assert!(!serialized.contains("stored-password"));
            assert!(!serialized.contains("stored-passphrase"));
            assert!(!serialized.contains("jump-secret"));
            Ok(())
        })
        .expect("projected summaries");
}

#[test]
fn the_picker_only_uses_recognized_ssh_distros_even_with_damaged_records() {
    let database = Database::open_in_memory().expect("isolated database");
    database
        .write(|connection| {
            for (position, (kind, distro)) in (0_i64..).zip([
                ("ssh", json!("debian")),
                ("ssh", json!("unknown")),
                ("ssh", json!(42)),
                ("ssh", json!(null)),
                ("serial", json!("ubuntu")),
            ]) {
                let data = json!({
                    "connection_type": kind,
                    "distro": distro,
                    "tab_icon": {"icon": "distro:arch"},
                    "password": "stored-password"
                });
                connection
                    .execute(
                        "INSERT INTO profiles (id, position, data) VALUES (?1, ?2, ?3)",
                        params![position.to_string(), position, data.to_string()],
                    )
                    .map_err(|error| error.to_string())?;
            }
            let summaries = list_saved_profile_summaries(connection)?;
            assert_eq!(
                summaries.iter().map(|s| s.distro).collect::<Vec<_>>(),
                [Some(DistroId::Debian), None, None, None, None]
            );
            let serialized = serde_json::to_string(&summaries).expect("picker metadata");
            assert!(!serialized.contains("stored-password"));
            assert!(!serialized.contains("distro:arch"));
            Ok(())
        })
        .expect("projected summaries");
}

#[test]
fn browsing_projects_ssh_and_serial_profiles_in_saved_order() {
    let database = Database::open_in_memory().expect("isolated database");
    database
        .write(|connection| {
            let insert = |id: &str, position: i64, data: Value| -> Result<(), String> {
                connection
                    .execute(
                        "INSERT INTO profiles (id, position, data) VALUES (?1, ?2, ?3)",
                        params![id, position, data.to_string()],
                    )
                    .map_err(|error| error.to_string())?;
                Ok(())
            };
            insert(
                "serial",
                1,
                json!({
                    "id": "serial",
                    "name": "Console",
                    "connection_type": "serial",
                    "serial": {
                        "port": " /dev/ttyUSB0 ",
                        "baudRate": 9600,
                        "dataBits": 7,
                        "parity": "even",
                        "stopBits": 2
                    }
                }),
            )?;
            insert(
                "ssh",
                0,
                json!({
                    "id": "ssh",
                    "name": "Server",
                    "connection_type": "ssh",
                    "host": "server.example.com",
                    "port": 22,
                    "username": "deploy"
                }),
            )?;
            insert(
                "local",
                2,
                json!({
                    "id": "local",
                    "name": "Local",
                    "connection_type": "terminal"
                }),
            )?;
            insert(
                "defaults",
                3,
                json!({
                    "id": "defaults",
                    "name": "Defaults",
                    "connection_type": "serial"
                }),
            )?;

            let summaries = list_saved_profile_summaries(connection)?;

            assert_eq!(
                summaries
                    .iter()
                    .map(|entry| entry.id.as_str())
                    .collect::<Vec<_>>(),
                vec!["ssh", "serial", "local", "defaults"]
            );
            assert!(!summaries[0].is_serial());
            assert_eq!(summaries[0].connection_type, "ssh");
            assert_eq!(summaries[0].endpoint(), "deploy@server.example.com:22");
            assert!(summaries[0].serial_port.is_none());
            assert!(summaries[0].serial_summary.is_none());

            let serial = &summaries[1];
            assert!(serial.is_serial());
            assert_eq!(serial.serial_port.as_deref(), Some("/dev/ttyUSB0"));
            assert_eq!(serial.serial_summary.as_deref(), Some("9600 7E2"));
            assert_eq!(serial.endpoint(), "/dev/ttyUSB0");

            assert_eq!(summaries[3].serial_port, None);
            assert_eq!(summaries[3].serial_summary.as_deref(), Some("115200 8N1"));
            assert_eq!(summaries[3].endpoint(), "not configured");

            let serialized = serde_json::to_value(serial).expect("serial summary");
            assert_eq!(serialized["connectionType"], "serial");
            assert_eq!(serialized["serialPort"], "/dev/ttyUSB0");
            assert_eq!(serialized["serialSummary"], "9600 7E2");
            Ok(())
        })
        .expect("projected summaries");
}

#[test]
fn summarizing_saved_profiles_keeps_serial_and_local_profiles() {
    let serial = profile(json!({
        "id": "console",
        "name": "Console",
        "connection_type": "serial",
        "serial": { "port": "COM3" }
    }));
    let local = profile(json!({
        "id": "local",
        "name": "Local",
        "connection_type": "terminal"
    }));

    let summaries = summarize_saved_profiles(&[profile(json!({})), serial, local]);

    assert_eq!(summaries.len(), 3);
    assert!(summaries[2].is_local());
    assert_eq!(summaries[0].id, "prod");
    assert_eq!(summaries[0].connection_type, "ssh");
    assert_eq!(summaries[0].endpoint(), "deploy@example.com:2222");
    assert!(summaries[0].serial_port.is_none());
    assert!(summaries[0].serial_summary.is_none());
    assert_eq!(summaries[1].id, "console");
    assert!(summaries[1].is_serial());
    assert_eq!(summaries[1].serial_port.as_deref(), Some("COM3"));
    assert_eq!(summaries[1].serial_summary.as_deref(), Some("115200 8N1"));

    let serialized = serde_json::to_string(&summaries).expect("summaries");
    assert!(!serialized.contains("stored-password"));
    assert!(!serialized.contains("stored-passphrase"));
}

#[test]
fn a_serial_profile_launches_a_serial_tab_with_its_settings() {
    let profile = profile(json!({
        "id": "console",
        "name": "Console",
        "connection_type": "serial",
        "encoding": "gbk",
        "session_log": "always",
        "serial": { "port": "/dev/ttyUSB0", "baudRate": 9600 }
    }));

    let launch = launch_from_saved_connection_profile(&profile).expect("serial launch");

    assert_eq!(launch.connection.connection_type.as_deref(), Some("serial"));
    let serial = launch.connection.serial.expect("serial settings");
    assert_eq!(serial.port, "/dev/ttyUSB0");
    assert_eq!(serial.baud_rate, 9600);
    assert_eq!(launch.connection.encoding.as_deref(), Some("gbk"));
    assert_eq!(launch.connection.session_log.as_deref(), Some("always"));
    assert_eq!(launch.saved_tab.tab_type, TabType::Serial);
    assert_eq!(launch.summary.id, "console");
    assert!(launch.summary.is_serial());
    assert_eq!(launch.summary.serial_port.as_deref(), Some("/dev/ttyUSB0"));
    assert_eq!(launch.summary.serial_summary.as_deref(), Some("9600 8N1"));
    assert_eq!(launch.summary.endpoint(), "/dev/ttyUSB0");
    let serialized = serde_json::to_string(&launch.saved_tab).expect("saved tab");
    assert!(!serialized.contains("stored-password"));
}

#[test]
fn an_ssh_launch_still_builds_an_ssh_tab_through_the_connection_api() {
    let ssh = profile(json!({"distro": "ubuntu"}));
    let launch = launch_from_saved_profile(&ssh).expect("ssh launch");

    let converted = SavedProfileLaunch::from(launch);

    assert_eq!(converted.summary.distro, Some(DistroId::Ubuntu));
    assert_eq!(
        summarize_saved_profiles(&[ssh])[0].distro,
        converted.summary.distro
    );
    assert_eq!(converted.connection.connection_type.as_deref(), Some("ssh"));
    assert_eq!(converted.saved_tab.tab_type, TabType::Ssh);
    assert_eq!(converted.summary.connection_type, "ssh");
    assert_eq!(converted.summary.endpoint(), "deploy@example.com:2222");
    assert!(converted.summary.serial_port.is_none());
}

#[test]
fn other_connection_types_are_rejected_instead_of_guessed() {
    let local = profile(json!({ "connection_type": "terminal" }));
    let unknown = profile(json!({ "connection_type": "future-connection" }));

    let launch = launch_from_saved_connection_profile(&local).unwrap();
    assert!(launch.summary.is_local());
    assert_eq!(launch.connection.terminal_shell.as_deref(), Some("auto"));
    assert_eq!(
        launch_from_saved_connection_profile(&unknown).unwrap_err(),
        SavedProfileLaunchError::UnsupportedType
    );
}

#[test]
fn mcp_host_records_include_group_ids_but_no_saved_secrets() {
    let database = Database::open_in_memory().expect("isolated database");
    let records = database
        .write(|connection| {
            for item in [
                ProfileGroup {
                    id: "prod".to_string(),
                    name: "Prod".to_string(),
                    parent_id: None,
                },
                ProfileGroup {
                    id: "web".to_string(),
                    name: "Web".to_string(),
                    parent_id: Some("prod".to_string()),
                },
            ] {
                put_group(connection, &item)?;
            }
            connection
                .execute(
                    "INSERT INTO profiles (id, position, data) VALUES (?1, ?2, ?3)",
                    params![
                        "web-1",
                        0,
                        json!({
                            "id": "web-1",
                            "name": "Web 1",
                            "group_id": "web",
                            "connection_type": "ssh",
                            "host": "web.example.com",
                            "port": 22,
                            "username": "deploy",
                            "auth_method": "key",
                            "password": "stored-password",
                            "private_key_path": "/keys/prod",
                            "private_key_passphrase": "stored-passphrase",
                            "sudo_password": "stored-sudo-secret",
                            "jump_hosts": [{
                                "host": "bastion.example.com",
                                "port": 22,
                                "username": "ops",
                                "password": "jump-secret"
                            }]
                        })
                        .to_string()
                    ],
                )
                .map_err(|error| error.to_string())?;
            connection
                .execute(
                    "INSERT INTO profiles (id, position, data) VALUES (?1, ?2, ?3)",
                    params![
                        "plain",
                        1,
                        json!({
                            "id": "plain",
                            "name": "Plain",
                            "connection_type": "ssh",
                            "host": "plain.example.com"
                        })
                        .to_string()
                    ],
                )
                .map_err(|error| error.to_string())?;
            connection
                .execute(
                    "INSERT INTO profiles (id, position, data) VALUES (?1, ?2, ?3)",
                    params![
                        "local",
                        2,
                        json!({
                            "id": "local",
                            "name": "Local",
                            "connection_type": "terminal"
                        })
                        .to_string()
                    ],
                )
                .map_err(|error| error.to_string())?;
            list_mcp_host_records(connection)
        })
        .expect("list records");

    assert_eq!(records.len(), 2);
    assert_eq!(records[0].summary.id, "web-1");
    assert_eq!(records[0].summary.group_path.as_deref(), Some("Prod / Web"));
    assert_eq!(records[0].group_id.as_deref(), Some("web"));
    assert_eq!(records[1].summary.id, "plain");
    assert_eq!(records[1].group_id, None);

    let serialized = serde_json::to_string(&records).expect("serialize records");
    for secret in [
        "stored-password",
        "stored-passphrase",
        "stored-sudo-secret",
        "jump-secret",
        "/keys/prod",
    ] {
        assert!(
            !serialized.contains(secret),
            "leaked {secret}: {serialized}"
        );
    }
}
