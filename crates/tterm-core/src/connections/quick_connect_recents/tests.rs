use std::fs;
use std::path::PathBuf;

use serde_json::Value;

use super::{
    QUICK_CONNECT_RECENTS_FILE, QUICK_CONNECT_RECENTS_LIMIT, RecentQuickConnectJump,
    RecentQuickConnectTarget, add_recent_quick_connect_target, clear_at,
    clear_recent_quick_connect_targets_in_db, clear_with, forget_at, forget_with, load_at,
    load_recent_quick_connect_targets_from_db, record_at, record_recent_quick_connect_target_in_db,
    remove_recent_quick_connect_target, save_with,
};
use crate::connections::quick_connect::{JumpHostConnection, QuickConnection};
use crate::db::Database;
use crate::db::meta;
use crate::frontend_state::FRONTEND_RECENT_QUICK_CONNECTIONS_KEY;

/// A unique directory under the system temporary directory, removed on drop.
struct TestDirectory {
    path: PathBuf,
}

impl TestDirectory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "tterm-quick-connect-recents-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&path).expect("create the test directory");
        Self { path }
    }

    fn history(&self) -> PathBuf {
        self.path.join(QUICK_CONNECT_RECENTS_FILE)
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn target(username: &str, host: &str, port: u16, last_used_at: i64) -> RecentQuickConnectTarget {
    RecentQuickConnectTarget::new(username, host, port, last_used_at)
}

fn jump(username: &str, host: &str, port: u16) -> RecentQuickConnectJump {
    RecentQuickConnectJump {
        username: username.to_owned(),
        host: host.to_owned(),
        port,
    }
}

/// A target that reaches the endpoint through one jump host.
fn target_via_jump(
    username: &str,
    host: &str,
    port: u16,
    jump_host: &RecentQuickConnectJump,
    last_used_at: i64,
) -> RecentQuickConnectTarget {
    RecentQuickConnectTarget {
        jump_hosts: vec![jump_host.clone()],
        ..target(username, host, port, last_used_at)
    }
}

#[test]
fn stores_the_eight_newest_targets_after_a_restart() {
    let directory = TestDirectory::new();
    let path = directory.history();
    for index in 0..9 {
        record_at(
            &path,
            &target("root", &format!("db-{index}"), 22, i64::from(index)),
        )
        .expect("record the target");
    }

    let reloaded = load_at(&path).expect("read the history from disk");

    assert_eq!(reloaded.len(), QUICK_CONNECT_RECENTS_LIMIT);
    assert_eq!(reloaded[0].host, "db-8");
    assert_eq!(reloaded[7].host, "db-1");
    assert!(!reloaded.iter().any(|recent| recent.host == "db-0"));
}

#[test]
fn reusing_a_target_moves_it_to_the_front_without_a_duplicate() {
    let directory = TestDirectory::new();
    let path = directory.history();
    record_at(&path, &target("root", "db", 22, 1)).expect("record db");
    record_at(&path, &target("root", "web", 22, 2)).expect("record web");
    record_at(&path, &target("root", "cache", 22, 3)).expect("record cache");
    record_at(&path, &target("root", "db", 22, 100)).expect("record db again");

    let reloaded = load_at(&path).expect("read the history from disk");

    assert_eq!(reloaded.len(), 3);
    assert_eq!(reloaded[0].host, "db");
    assert_eq!(reloaded[0].last_used_at, 100);
    assert_eq!(reloaded[1].host, "cache");
    assert_eq!(reloaded[2].host, "web");
    assert_eq!(
        reloaded.iter().filter(|recent| recent.host == "db").count(),
        1
    );
}

#[test]
fn keeps_the_same_host_apart_by_user_and_port() {
    let directory = TestDirectory::new();
    let path = directory.history();
    record_at(&path, &target("root", "db", 22, 1)).expect("record root");
    record_at(&path, &target("deploy", "db", 22, 2)).expect("record deploy");
    record_at(&path, &target("root", "db", 2222, 3)).expect("record another port");
    record_at(&path, &target("root", "db", 22, 4)).expect("record root again");

    let reloaded = load_at(&path).expect("read the history from disk");

    assert_eq!(reloaded.len(), 3);
    assert_eq!(reloaded[0].last_used_at, 4);
    assert!(
        reloaded
            .iter()
            .any(|recent| recent.username == "deploy" && recent.host == "db" && recent.port == 22)
    );
    assert!(
        reloaded
            .iter()
            .any(|recent| recent.username == "root" && recent.host == "db" && recent.port == 2222)
    );
}

#[test]
fn writes_only_the_endpoint_jump_endpoints_and_time() {
    let directory = TestDirectory::new();
    let path = directory.history();
    let connection = QuickConnection {
        title: "root@db".to_owned(),
        username: "root".to_owned(),
        host: "db".to_owned(),
        port: 22,
        private_key_path: Some("~/.ssh/id_ed25519".to_owned()),
        agent_forward: Some(true),
        keepalive_interval_secs: Some(30),
        keepalive_count_max: Some(4),
        jump_hosts: Some(vec![JumpHostConnection {
            host: "bastion".to_owned(),
            port: 2200,
            username: "ops".to_owned(),
            auth_method: "key".to_owned(),
            private_key_path: Some("~/.ssh/bastion".to_owned()),
        }]),
    };
    let target = RecentQuickConnectTarget::from_connection(&connection, 7);
    record_at(&path, &target).expect("record the target");

    let raw = fs::read_to_string(&path).expect("read the history file");
    let stored: Value = serde_json::from_str(&raw).expect("parse the history file");
    let item = &stored[0];
    let mut keys: Vec<&str> = item
        .as_object()
        .expect("an entry object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        ["host", "jumpHosts", "lastUsedAt", "port", "username"]
    );
    let mut jump_keys: Vec<&str> = item["jumpHosts"][0]
        .as_object()
        .expect("a jump host object")
        .keys()
        .map(String::as_str)
        .collect();
    jump_keys.sort_unstable();
    assert_eq!(jump_keys, ["host", "port", "username"]);
    for forbidden in [
        "privateKey",
        "private_key",
        "authMethod",
        "password",
        "passphrase",
        "keepalive",
        "agentForward",
        "~/.ssh",
    ] {
        assert!(
            !raw.contains(forbidden),
            "{forbidden} reached {}",
            path.display()
        );
    }

    let reopened = target.connection();
    assert_eq!(reopened.private_key_path, None);
    assert_eq!(reopened.keepalive_interval_secs, None);
    let jump = &reopened.jump_hosts.expect("the jump host is kept")[0];
    assert_eq!(jump.auth_method, "auto");
    assert_eq!(jump.private_key_path, None);
}

#[test]
fn a_missing_history_is_an_empty_first_use() {
    let directory = TestDirectory::new();
    let path = directory.history();
    assert!(!path.exists());

    assert!(
        load_at(&path)
            .expect("a missing file reads as empty")
            .is_empty()
    );

    let stored = record_at(&path, &target("root", "db", 22, 1)).expect("record the first target");
    assert_eq!(stored.len(), 1);
    assert_eq!(load_at(&path).expect("read the history"), stored);
}

#[test]
fn a_failed_write_keeps_the_previous_history() {
    let directory = TestDirectory::new();
    let path = directory.history();
    record_at(&path, &target("root", "db", 22, 1)).expect("record the target");
    let before = fs::read(&path).expect("read the history file");

    let replacement = vec![target("root", "web", 22, 2)];
    let error = save_with(&path, &replacement, |_, _| {
        Err("the disk is full".to_owned())
    })
    .expect_err("the write fails");

    assert_eq!(error, "the disk is full");
    assert_eq!(fs::read(&path).expect("read the history file"), before);
    assert_eq!(
        load_at(&path).expect("read the previous history")[0].host,
        "db"
    );
}

/// Forgetting matches the endpoint and every jump endpoint, not the label or
/// the time, so a same-host sibling and a different jump route survive.
#[test]
fn forgetting_removes_only_the_same_endpoint_and_jump_identity() {
    let directory = TestDirectory::new();
    let path = directory.history();
    let bastion = jump("ops", "bastion", 2200);
    record_at(&path, &target("root", "db", 22, 1)).expect("record the first endpoint");
    record_at(&path, &target("deploy", "db", 22, 2)).expect("record another user");
    record_at(&path, &target("root", "db", 2222, 3)).expect("record another port");
    record_at(&path, &target_via_jump("root", "db", 22, &bastion, 4))
        .expect("record the jump route");

    let stored = forget_at(&path, &target("root", "db", 22, 99)).expect("forget the direct target");

    assert_eq!(stored.len(), 3);
    assert!(!stored.iter().any(|recent| {
        recent.jump_hosts.is_empty()
            && recent.username == "root"
            && recent.host == "db"
            && recent.port == 22
    }));
    assert_eq!(stored[0], target_via_jump("root", "db", 22, &bastion, 4));
    assert!(stored.iter().any(|recent| recent.username == "deploy"));
    assert!(
        stored
            .iter()
            .any(|recent| recent.username == "root" && recent.port == 2222)
    );
    assert_eq!(
        load_at(&path).expect("read the history from disk"),
        stored,
        "forgetting persists the remaining identity"
    );

    let remaining =
        forget_at(&path, &target("root", "db", 2222, 3)).expect("forget the other port");
    assert_eq!(remaining.len(), 2);
    assert!(remaining.iter().any(|recent| !recent.jump_hosts.is_empty()));
}

#[test]
fn clearing_removes_every_target_but_keeps_the_file() {
    let directory = TestDirectory::new();
    let path = directory.history();
    let bastion = jump("ops", "bastion", 2200);
    record_at(&path, &target("root", "db", 22, 1)).expect("record the first target");
    record_at(&path, &target_via_jump("deploy", "web", 2222, &bastion, 2))
        .expect("record the jump route");

    clear_at(&path).expect("clear the history");

    assert!(load_at(&path).expect("read the cleared history").is_empty());
    assert_eq!(
        fs::read(&path).expect("read the cleared file"),
        b"[]",
        "clearing leaves an empty JSON array"
    );
    record_at(&path, &target("root", "cache", 22, 3)).expect("record after clearing");
    assert_eq!(
        load_at(&path).expect("read the new history"),
        vec![target("root", "cache", 22, 3)]
    );
}

#[test]
fn a_failed_forget_keeps_the_previous_history() {
    let directory = TestDirectory::new();
    let path = directory.history();
    record_at(&path, &target("root", "db", 22, 1)).expect("record db");
    record_at(&path, &target("root", "web", 22, 2)).expect("record web");
    let before = fs::read(&path).expect("read the history file");

    let error = forget_with(&path, &target("root", "db", 22, 1), |_, _| {
        Err("the disk is full".to_owned())
    })
    .expect_err("the write fails");

    assert_eq!(error, "the disk is full");
    assert_eq!(fs::read(&path).expect("read the history file"), before);
    assert!(
        load_at(&path)
            .expect("read the previous history")
            .iter()
            .any(|recent| recent.host == "db")
    );
}

#[test]
fn a_failed_clear_keeps_the_previous_history() {
    let directory = TestDirectory::new();
    let path = directory.history();
    record_at(&path, &target("root", "db", 22, 1)).expect("record db");
    record_at(&path, &target("root", "web", 22, 2)).expect("record web");
    let before = fs::read(&path).expect("read the history file");

    let error =
        clear_with(&path, |_, _| Err("the disk is full".to_owned())).expect_err("the write fails");

    assert_eq!(error, "the disk is full");
    assert_eq!(fs::read(&path).expect("read the history file"), before);
    assert_eq!(load_at(&path).expect("read the previous history").len(), 2);
}

/// Recording and forgetting share one lock around their read-modify-write, so
/// neither can write back a list that predates the other's change.
#[test]
fn record_and_forget_serialize_on_the_one_history_file() {
    let directory = TestDirectory::new();
    let path = directory.history();
    record_at(&path, &target("root", "old", 22, 1)).expect("seed the history");
    let recorded = path.clone();
    let forgotten = path.clone();

    let record = std::thread::spawn(move || {
        for round in 0..20 {
            record_at(&recorded, &target("root", "new", 22, 100 + round))
                .expect("record the new target");
        }
    });
    let forget = std::thread::spawn(move || {
        for _ in 0..20 {
            forget_at(&forgotten, &target("root", "old", 22, 1)).expect("forget the old target");
        }
    });
    record.join().expect("the recording thread finishes");
    forget.join().expect("the forgetting thread finishes");

    let reloaded = load_at(&path).expect("read the history from disk");
    assert_eq!(reloaded.len(), 1, "no update is lost: {reloaded:?}");
    assert_eq!(reloaded[0].host, "new");
}

#[test]
fn removing_a_target_keeps_a_same_endpoint_sibling_without_a_jump() {
    let bastion = jump("ops", "bastion", 2200);
    let jumped = target_via_jump("root", "db", 22, &bastion, 1);
    let direct = target("root", "db", 22, 2);

    let without_direct =
        remove_recent_quick_connect_target(&[jumped.clone(), direct.clone()], &direct);

    assert_eq!(without_direct, vec![jumped]);
}

#[test]
fn moving_a_target_ahead_keeps_the_limit() {
    let recents: Vec<_> = (0..QUICK_CONNECT_RECENTS_LIMIT)
        .map(|index| target("root", &format!("db-{index}"), 22, index as i64))
        .collect();

    let next = add_recent_quick_connect_target(&recents, &target("root", "db-3", 22, 100));

    assert_eq!(next.len(), QUICK_CONNECT_RECENTS_LIMIT);
    assert_eq!(next[0].last_used_at, 100);
    assert_eq!(
        next.iter().filter(|recent| recent.host == "db-3").count(),
        1
    );
}

#[test]
fn a_rejected_target_does_not_evict_the_stored_history() {
    let directory = TestDirectory::new();
    let path = directory.history();
    for index in 0..QUICK_CONNECT_RECENTS_LIMIT {
        record_at(
            &path,
            &target("root", &format!("db-{index}"), 22, index as i64),
        )
        .expect("record a valid target");
    }
    let before = fs::read(&path).expect("read the history file");

    let error = record_at(&path, &target("", "db-new", 22, 100))
        .expect_err("an empty username is rejected");

    assert!(error.contains("the username is empty"), "{error}");
    assert_eq!(fs::read(&path).expect("read the history file"), before);
    let reloaded = load_at(&path).expect("read the history from disk");
    assert_eq!(reloaded.len(), QUICK_CONNECT_RECENTS_LIMIT);
    assert_eq!(reloaded[0].host, "db-7");
    assert_eq!(reloaded[7].host, "db-0");
}

#[test]
fn rejects_a_target_with_an_empty_host() {
    let directory = TestDirectory::new();
    let path = directory.history();
    record_at(&path, &target("root", "db", 22, 1)).expect("record a valid target");
    let before = fs::read(&path).expect("read the history file");

    let error =
        record_at(&path, &target("root", "", 22, 2)).expect_err("an empty host is rejected");

    assert!(error.contains("the host is empty"), "{error}");
    assert_eq!(fs::read(&path).expect("read the history file"), before);
    assert_eq!(
        load_at(&path).expect("read the history from disk"),
        vec![target("root", "db", 22, 1)]
    );
}

#[test]
fn rejects_a_target_with_port_zero() {
    let directory = TestDirectory::new();
    let path = directory.history();
    record_at(&path, &target("root", "db", 22, 1)).expect("record a valid target");
    let before = fs::read(&path).expect("read the history file");

    let error = record_at(&path, &target("root", "web", 0, 2)).expect_err("port 0 is rejected");

    assert!(error.contains("the port is 0"), "{error}");
    assert_eq!(fs::read(&path).expect("read the history file"), before);
    assert_eq!(
        load_at(&path).expect("read the history from disk"),
        vec![target("root", "db", 22, 1)]
    );
}

#[test]
fn rejects_a_jump_host_with_an_empty_host() {
    let directory = TestDirectory::new();
    let path = directory.history();
    record_at(&path, &target("root", "db", 22, 1)).expect("record a valid target");
    let before = fs::read(&path).expect("read the history file");

    let error = record_at(
        &path,
        &target_via_jump("root", "db", 22, &jump("ops", "", 2200), 2),
    )
    .expect_err("a jump host without a host is rejected");

    assert!(error.contains("jump host 1"), "{error}");
    assert!(error.contains("the host is empty"), "{error}");
    assert_eq!(fs::read(&path).expect("read the history file"), before);
    assert_eq!(
        load_at(&path).expect("read the history from disk"),
        vec![target("root", "db", 22, 1)]
    );
}

#[test]
fn rejects_a_jump_host_with_port_zero() {
    let directory = TestDirectory::new();
    let path = directory.history();
    record_at(&path, &target("root", "db", 22, 1)).expect("record a valid target");
    let before = fs::read(&path).expect("read the history file");

    let error = record_at(
        &path,
        &target_via_jump("root", "db", 22, &jump("ops", "bastion", 0), 2),
    )
    .expect_err("a jump host on port 0 is rejected");

    assert!(error.contains("jump host 1"), "{error}");
    assert!(error.contains("the port is 0"), "{error}");
    assert_eq!(fs::read(&path).expect("read the history file"), before);
    assert_eq!(
        load_at(&path).expect("read the history from disk"),
        vec![target("root", "db", 22, 1)]
    );
}

#[test]
fn an_invalid_first_target_does_not_create_the_history() {
    let directory = TestDirectory::new();
    let path = directory.history();
    assert!(!path.exists());

    for rejected in [target("root", "", 22, 1), target("root", "db", 0, 2)] {
        record_at(&path, &rejected).expect_err("the endpoint is not usable");
        assert!(!path.exists(), "{} created the history", rejected.label());
    }
}

#[test]
fn the_database_keeps_the_web_views_recent_quick_connection_shape() {
    let database = Database::open_in_memory().expect("open an in-memory database");
    let connection = QuickConnection {
        title: "root@db".to_owned(),
        username: "root".to_owned(),
        host: "db".to_owned(),
        port: 2222,
        private_key_path: Some("~/.ssh/id_ed25519".to_owned()),
        agent_forward: Some(true),
        keepalive_interval_secs: Some(30),
        keepalive_count_max: Some(4),
        jump_hosts: Some(vec![JumpHostConnection {
            host: "bastion".to_owned(),
            port: 2200,
            username: "ops".to_owned(),
            auth_method: "key".to_owned(),
            private_key_path: Some("~/.ssh/bastion".to_owned()),
        }]),
    };
    let target = RecentQuickConnectTarget::from_connection(&connection, 7);

    let stored = record_recent_quick_connect_target_in_db(&database, &target, None)
        .expect("record the target");
    assert_eq!(stored, vec![target.clone()]);

    let raw = database
        .read(|connection| meta::get_raw(connection, FRONTEND_RECENT_QUICK_CONNECTIONS_KEY))
        .expect("read the shared row")
        .expect("the shared row exists");
    let value: Value = serde_json::from_str(&raw).expect("parse the shared row");
    let item = &value[0];
    assert_eq!(item["title"], "root@db:2222");
    assert_eq!(item["lastUsedAt"], 7);
    let mut keys: Vec<&str> = item
        .as_object()
        .expect("an entry object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "host",
            "jumpHosts",
            "lastUsedAt",
            "port",
            "title",
            "username"
        ]
    );
    let jump = &item["jumpHosts"][0];
    let mut jump_keys: Vec<&str> = jump
        .as_object()
        .expect("a jump host object")
        .keys()
        .map(String::as_str)
        .collect();
    jump_keys.sort_unstable();
    assert_eq!(jump_keys, ["authMethod", "host", "port", "username"]);
    assert_eq!(jump["authMethod"], "auto");
    for forbidden in [
        "privateKey",
        "private_key",
        "password",
        "passphrase",
        "keepalive",
        "agentForward",
        "~/.ssh",
    ] {
        assert!(
            !raw.contains(forbidden),
            "{forbidden} reached the shared row"
        );
    }
    database
        .read(|connection| {
            assert!(!meta::contains(connection, "frontend.migrated")?);
            assert!(!meta::contains(
                connection,
                "frontend.synced.recent_quick_connections"
            )?);
            Ok(())
        })
        .expect("read the migration markers");

    assert_eq!(
        load_recent_quick_connect_targets_from_db(&database, None).expect("read the list back"),
        vec![target]
    );
}

#[test]
fn reading_the_database_accepts_web_view_entries_without_their_extra_fields() {
    let database = Database::open_in_memory().expect("open an in-memory database");
    let authored = serde_json::json!([
        {
            "title": "root@db",
            "username": "root",
            "host": "db",
            "port": 22,
            "privateKeyPath": "~/.ssh/id_ed25519",
            "agentForward": true,
            "keepaliveIntervalSecs": 30,
            "keepaliveCountMax": 4,
            "jumpHosts": [{
                "host": "bastion",
                "port": 2200,
                "username": "ops",
                "authMethod": "key",
                "privateKeyPath": "~/.ssh/bastion"
            }],
            "lastUsedAt": 7
        },
        {"title": "bad", "username": "", "host": "bad", "port": 22, "lastUsedAt": 1},
        {"username": "root", "host": "web", "port": 22, "lastUsedAt": 3}
    ]);
    database
        .write(|connection| meta::set(connection, FRONTEND_RECENT_QUICK_CONNECTIONS_KEY, &authored))
        .expect("store the WebView's list");

    let loaded = load_recent_quick_connect_targets_from_db(&database, None)
        .expect("read the WebView's list");
    let bastion = jump("ops", "bastion", 2200);
    assert_eq!(
        loaded,
        vec![
            target_via_jump("root", "db", 22, &bastion, 7),
            target("root", "web", 22, 3),
        ],
        "the unusable entry is dropped and the extra fields are ignored"
    );

    let jump_host = &loaded[0]
        .connection()
        .jump_hosts
        .expect("the jump host is kept")[0];
    assert_eq!(jump_host.auth_method, "auto");
    assert_eq!(jump_host.private_key_path, None);
}

#[test]
fn a_legacy_history_file_is_read_until_the_first_database_write() {
    let directory = TestDirectory::new();
    let path = directory.history();
    record_at(&path, &target("root", "legacy", 22, 1)).expect("seed the history file");
    let database = Database::open_in_memory().expect("open an in-memory database");

    assert_eq!(
        load_recent_quick_connect_targets_from_db(&database, Some(&path))
            .expect("read the fallback file"),
        vec![target("root", "legacy", 22, 1)]
    );

    let stored = record_recent_quick_connect_target_in_db(
        &database,
        &target("root", "db", 22, 2),
        Some(&path),
    )
    .expect("record into the database");
    assert_eq!(
        stored,
        vec![target("root", "db", 22, 2), target("root", "legacy", 22, 1)],
        "recording keeps the entry the file supplied"
    );

    let raw = database
        .read(|connection| meta::get_raw(connection, FRONTEND_RECENT_QUICK_CONNECTIONS_KEY))
        .expect("read the shared row")
        .expect("recording writes the shared row");
    assert!(raw.contains("\"legacy\""), "{raw}");
    assert!(raw.contains("\"db\""), "{raw}");

    assert_eq!(
        load_recent_quick_connect_targets_from_db(&database, Some(&path))
            .expect("read the shared row"),
        stored,
        "the shared row wins over the file it replaced"
    );
}

#[test]
fn clearing_the_database_stores_an_empty_list_and_does_not_fall_back() {
    let directory = TestDirectory::new();
    let path = directory.history();
    record_at(&path, &target("root", "legacy", 22, 1)).expect("seed the history file");
    let database = Database::open_in_memory().expect("open an in-memory database");
    record_recent_quick_connect_target_in_db(&database, &target("root", "db", 22, 2), Some(&path))
        .expect("record into the database");

    clear_recent_quick_connect_targets_in_db(&database, Some(&path)).expect("clear the list");

    let raw = database
        .read(|connection| meta::get_raw(connection, FRONTEND_RECENT_QUICK_CONNECTIONS_KEY))
        .expect("read the shared row")
        .expect("clearing keeps the row");
    assert_eq!(raw, "[]", "clearing writes the empty array");
    assert!(
        load_recent_quick_connect_targets_from_db(&database, Some(&path))
            .expect("read the cleared list")
            .is_empty(),
        "the legacy file must not come back after a clear"
    );
}
