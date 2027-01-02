use crate::command_library::{models::SavedCommand, repository::CommandRepository};
use crate::db::Database;
use crate::profiles::types::ProfileGroup;
use crate::session_restore::collapsed::{read_sets_from_db, write_sets_to_db};
use crate::ssh::secret_store::{
    crypto::SecretKey as DataKey, store::get_secret, store::put_secret,
};
use crate::ssh::store::KnownHostRecord;
use crate::sync::category_merge::{
    MergeInput, merge_all, merge_with_handoff, normalize_lenient, pinned_only_unpinned,
};
use crate::sync::collapsed_tabs::{
    COLLAPSED_TABS_PINNED, COLLAPSED_TABS_RECENT, CollapsedTabsSyncScope,
};
use crate::sync::snapshot::COMMANDS;
use crate::sync::snapshot::KNOWN_HOSTS;
use crate::sync::snapshot::PROFILE_GROUPS;
use crate::sync::snapshot::PROFILES;
use crate::sync::snapshot::PROXIES;
use crate::sync::snapshot::SECRETS;
use crate::sync::snapshot::SERIAL_SENDS;
use crate::sync::snapshot::THEMES;
use crate::sync::*;
use crate::workspace::collapsed_tabs::{CollapsedSet, parse_collapsed_sets};
use serde_json::{Value, json};

const CATEGORIES: [&str; 11] = [
    PROFILES,
    PROFILE_GROUPS,
    TUNNELS,
    PROXIES,
    SECRETS,
    COMMANDS,
    KNOWN_HOSTS,
    THEMES,
    SERIAL_SENDS,
    COLLAPSED_TABS_PINNED,
    COLLAPSED_TABS_RECENT,
];

/// The server's file: collections and revision history.
type Remote = Option<(Collections, Vec<String>)>;

/// One device: its database, data key and last synced base.
struct Device {
    database: Database,
    key: DataKey,
    base: Option<(Collections, Vec<String>)>,
    /// The categories merged when `base` was saved.
    applied: Option<Vec<String>>,
    /// The base when syncing through a real server.
    live_base: Option<state::SyncBase>,
    categories: Vec<&'static str>,
}

impl Device {
    fn new() -> Self {
        Self {
            database: Database::open_in_memory().unwrap(),
            key: DataKey::generate(),
            base: None,
            applied: None,
            live_base: None,
            categories: CATEGORIES.to_vec(),
        }
    }

    fn with_categories(mut self, categories: &[&'static str]) -> Self {
        self.categories = categories.to_vec();
        self
    }

    fn collect(&self) -> Collections {
        self.database
            .read(|connection| snapshot::collect(connection, &self.key, &self.categories))
            .unwrap()
    }

    /// The sync without the network: merge with `remote`, apply, upload.
    fn sync(&mut self, remote: &mut Remote) -> Vec<&'static str> {
        let (merged, history) = self.merge(remote.as_ref());
        let changed = self.apply(&merged);
        *remote = Some((merged.clone(), history.clone()));
        self.base = Some((merged, history));
        self.applied = Some(
            self.categories
                .iter()
                .map(|category| category.to_string())
                .collect(),
        );
        changed
    }

    /// Merges with `remote` and returns the result and its new history.
    fn merge(&self, remote: Option<&(Collections, Vec<String>)>) -> (Collections, Vec<String>) {
        let local = self.collect();
        let base_revision = self.base.as_ref().and_then(|(_, history)| history.last());
        let base = self
            .base
            .as_ref()
            .filter(|_| {
                descends_from(
                    remote.map(|(_, history)| history.as_slice()),
                    base_revision.map(String::as_str),
                )
            })
            .map(|(base, _)| normalize_lenient(base, &self.categories));
        let local_unpinned = self
            .database
            .read(|connection| pinned_only_unpinned(connection, &self.categories))
            .unwrap();
        let merged = merge_with_handoff(MergeInput {
            categories: &self.categories,
            base: base.as_ref(),
            local: &local,
            remote: remote.map(|(c, _)| c),
            applied: self.base.as_ref().map(|_| self.applied.as_deref()),
            local_unpinned: local_unpinned.as_ref(),
        })
        .unwrap();
        let mut history = remote
            .map(|(_, history)| history.clone())
            .unwrap_or_default();
        history.push(uuid::Uuid::new_v4().to_string());
        (merged, history)
    }

    /// A sync through a real server, as `sync` does it minus the app.
    async fn sync_live(&mut self, remote: &RemoteFile<'_>) -> Exchanged {
        let local = self.collect();
        let base_normalized = self
            .live_base
            .as_ref()
            .map(|base| normalize_lenient(&base.collections, &self.categories));
        let local_unpinned = self
            .database
            .read(|connection| pinned_only_unpinned(connection, &self.categories))
            .unwrap();
        let exchanged = exchange(
            remote,
            ExchangeInput {
                categories: &self.categories,
                local: &local,
                base: self.live_base.as_ref(),
                base_normalized: base_normalized.as_ref(),
                local_unpinned: local_unpinned.as_ref(),
            },
        )
        .await
        .unwrap();
        self.apply(&exchanged.agreed.collections);
        self.live_base = Some(state::SyncBase {
            collections: exchanged.agreed.collections.clone(),
            kdf: exchanged.agreed.kdf.clone(),
            history: exchanged.agreed.history.clone(),
            etag: exchanged.agreed.etag.clone(),
            applied: exchanged.agreed.applied.clone(),
        });
        exchanged
    }

    fn apply(&self, merged: &Collections) -> Vec<&'static str> {
        let local = self.collect();
        let mut changed = Vec::new();
        self.database
            .write(|transaction| {
                for &category in &self.categories {
                    let normalized = snapshot::normalize(category, &merged[category])?;
                    if !same_data(&local[category], &normalized) {
                        changed.push(category);
                        if !collapsed_tabs::is_collapsed_tabs_category(category) {
                            snapshot::apply_database(
                                transaction,
                                &self.key,
                                category,
                                &local[category],
                                &normalized,
                            )?;
                        }
                    }
                }
                if changed
                    .iter()
                    .any(|category| collapsed_tabs::is_collapsed_tabs_category(category))
                {
                    collapsed_tabs::apply(transaction, merged, &self.categories)?;
                }
                if changed
                    .iter()
                    .any(|category| [PROFILES, PROFILE_GROUPS].contains(category))
                {
                    crate::profiles::groups::repair(transaction)?;
                }
                Ok(())
            })
            .unwrap();
        changed
    }

    fn save_collapsed(&self, sets: &[CollapsedSet]) {
        self.database
            .write(|transaction| write_sets_to_db(transaction, sets))
            .unwrap();
    }

    fn collapsed(&self) -> Vec<CollapsedSet> {
        self.database.read(read_sets_from_db).unwrap()
    }

    fn save_profile(&self, id: &str, host: &str) {
        let profile = serde_json::from_value(json!({
            "id": id, "name": id, "connection_type": "ssh",
            "host": host, "port": 22, "username": "root",
            "auth_method": "password", "private_key_path": null
        }))
        .unwrap();
        self.database
            .write(|transaction| crate::profiles::storage::upsert_profile(transaction, &profile))
            .unwrap();
    }

    fn save_themes(&self, themes: &[Value]) {
        self.database
            .write(|transaction| crate::themes::replace_themes(transaction, themes))
            .unwrap();
    }

    fn themes(&self) -> Vec<Value> {
        self.database.read(crate::themes::list_themes).unwrap()
    }

    fn profile(&self, id: &str) -> Option<crate::profiles::types::SavedProfile> {
        self.database
            .read(|connection| crate::profiles::storage::get_profile(connection, id))
            .unwrap()
    }

    fn delete_profile(&self, id: &str) {
        self.database
            .write(|transaction| {
                crate::profiles::storage::delete_profiles(transaction, &[id.to_string()])
            })
            .unwrap();
    }

    fn save_secret(&self, key: &str, value: &str) {
        self.database
            .write(|transaction| put_secret(transaction, &self.key, key, value))
            .unwrap();
    }

    fn secret(&self, key: &str) -> Option<String> {
        self.database
            .read(|connection| get_secret(connection, &self.key, key))
            .unwrap()
            .map(|value| value.to_string())
    }
}

fn command(id: &str, text: &str) -> SavedCommand {
    serde_json::from_value(json!({
        "id": id, "name": id, "commandText": text, "description": "",
        "scopeType": "global", "scopeId": null, "shellType": "any", "platform": "any",
        "isFavorite": false, "confirmBeforeRun": false, "sortOrder": 0,
        "useCount": 0, "lastUsedAt": null, "createdAt": 1, "updatedAt": 1,
        "tags": ["ops"], "variables": []
    }))
    .unwrap()
}

#[test]
fn two_devices_converge_and_deletions_travel() {
    let mut remote = None;
    let (mut a, mut b) = (Device::new(), Device::new());
    a.save_profile("p1", "one.example");
    a.save_profile("p2", "two.example");
    a.save_secret("p1", "secret-1");
    a.save_secret("webdav:password", "never-synced");
    b.save_profile("p3", "three.example");

    assert!(a.sync(&mut remote).is_empty());
    assert_eq!(b.sync(&mut remote), [PROFILES, SECRETS]);
    assert_eq!(b.secret("p1").as_deref(), Some("secret-1"));
    assert_eq!(a.sync(&mut remote), [PROFILES]);
    assert!(a.profile("p3").is_some());
    assert_eq!(
        b.profile("p1").unwrap().host.as_deref(),
        Some("one.example")
    );
    assert!(b.secret("webdav:password").is_none());

    // A deletes a profile; B deletes nothing but receives the deletion.
    a.delete_profile("p2");
    a.sync(&mut remote);
    b.sync(&mut remote);
    assert!(b.profile("p2").is_none());
    assert!(b.profile("p1").is_some());

    // Both edit different fields of the same profile.
    let mut edited = b.profile("p1").unwrap();
    edited.port = Some(2222);
    b.database
        .write(|transaction| crate::profiles::storage::upsert_profile(transaction, &edited))
        .unwrap();
    a.save_profile("p1", "renamed.example");
    a.sync(&mut remote);
    b.sync(&mut remote);
    a.sync(&mut remote);
    for device in [&a, &b] {
        let profile = device.profile("p1").unwrap();
        assert_eq!(profile.host.as_deref(), Some("renamed.example"));
        assert_eq!(profile.port, Some(2222));
    }

    // Nothing left to do on either side.
    assert!(a.sync(&mut remote).is_empty());
    assert!(b.sync(&mut remote).is_empty());
    assert!(same_collections(&a.collect(), &b.collect()));
}

#[test]
fn themes_sync_with_their_order_edits_and_deletions() {
    let mut remote = None;
    let (mut a, mut b) = (Device::new(), Device::new());
    let dark = json!({"id": "custom-dark", "name": "Dark", "colors": {"bg": "#000"}});
    let light = json!({"id": "custom-light", "name": "Light", "colors": {"bg": "#fff"}});
    a.save_themes(&[dark.clone(), light.clone()]);
    assert_eq!(a.sync(&mut remote), Vec::<&str>::new());
    assert_eq!(b.sync(&mut remote), [THEMES]);
    assert_eq!(b.themes(), [dark.clone(), light.clone()]);

    // B renames one and reorders; A receives both.
    let renamed = json!({"id": "custom-light", "name": "Paper", "colors": {"bg": "#fff"}});
    b.save_themes(&[renamed.clone(), dark.clone()]);
    b.sync(&mut remote);
    assert_eq!(a.sync(&mut remote), [THEMES]);
    assert_eq!(a.themes(), [renamed.clone(), dark.clone()]);

    // A deletes one; B receives the deletion.
    a.save_themes(std::slice::from_ref(&renamed));
    a.sync(&mut remote);
    b.sync(&mut remote);
    assert_eq!(b.themes(), [renamed]);

    assert!(a.sync(&mut remote).is_empty());
    assert!(b.sync(&mut remote).is_empty());
}

#[test]
fn an_overwritten_upload_is_merged_back_instead_of_deleted() {
    let mut remote = None;
    let (mut a, mut b) = (Device::new(), Device::new());
    a.save_profile("p1", "one.example");
    a.sync(&mut remote);
    b.sync(&mut remote);

    // Both read the same file; A uploads first, then B uploads over it
    // (a server that ignores If-Match lets the stale upload through).
    let seen_by_b = remote.clone();
    a.save_profile("p2", "from-a.example");
    a.sync(&mut remote);
    b.save_profile("p3", "from-b.example");
    let (merged, history) = b.merge(seen_by_b.as_ref());
    b.apply(&merged);
    remote = Some((merged.clone(), history.clone()));
    b.base = Some((merged, history));

    // A's profile is missing from the file, but A must not take that as a deletion.
    a.sync(&mut remote);
    b.sync(&mut remote);
    for device in [&a, &b] {
        for id in ["p1", "p2", "p3"] {
            assert!(device.profile(id).is_some(), "{id} lost");
        }
    }

    // Deletions work again once the lineage is back.
    a.delete_profile("p1");
    a.sync(&mut remote);
    b.sync(&mut remote);
    assert!(b.profile("p1").is_none());
}

#[test]
fn sync_settings_default_and_validate_intervals() {
    let settings: SyncSettings = serde_json::from_str(r#"{"enabled": true}"#).unwrap();
    assert_eq!(
        (settings.push_interval_secs, settings.pull_interval_mins),
        (30, 5)
    );
    assert!(settings.validate().is_ok());
    let odd = SyncSettings {
        push_interval_secs: 1,
        ..SyncSettings::default()
    };
    assert!(odd.validate().is_err());
    let odd = SyncSettings {
        pull_interval_mins: 0,
        ..SyncSettings::default()
    };
    assert!(odd.validate().is_err());
}

#[test]
fn lineage_decides_whether_the_base_applies() {
    let history = ["r1".to_string(), "r2".to_string()];
    assert!(descends_from(Some(&history), Some("r1")));
    assert!(descends_from(Some(&history), Some("r2")));
    assert!(!descends_from(Some(&history), Some("r0")));
    assert!(!descends_from(Some(&history), None));
    assert!(descends_from(None, None));
}

#[test]
fn passwords_sync_and_follow_their_profile() {
    let mut remote = None;
    let (mut a, mut b) = (Device::new(), Device::new());
    a.save_profile("p1", "one.example");
    a.save_secret("p1", "first");
    a.save_secret("p1:sudo", "sudo-pass");
    a.sync(&mut remote);
    b.sync(&mut remote);
    assert_eq!(b.secret("p1").as_deref(), Some("first"));
    assert_eq!(b.secret("p1:sudo").as_deref(), Some("sudo-pass"));

    b.save_secret("p1", "second");
    b.sync(&mut remote);
    a.sync(&mut remote);
    assert_eq!(a.secret("p1").as_deref(), Some("second"));

    // Deleting the profile deletes its passwords everywhere.
    a.delete_profile("p1");
    a.sync(&mut remote);
    b.sync(&mut remote);
    assert!(b.profile("p1").is_none());
    assert!(b.secret("p1").is_none());
    assert!(b.secret("p1:sudo").is_none());
}

#[test]
fn commands_sync_but_usage_counts_stay_per_device() {
    let mut remote = None;
    let (mut a, mut b) = (Device::new(), Device::new());
    CommandRepository::new(&a.database)
        .save(&command("c1", "uptime"))
        .unwrap();
    a.sync(&mut remote);
    b.sync(&mut remote);
    let command_b = |device: &Device| {
        CommandRepository::new(&device.database)
            .get("c1")
            .unwrap()
            .unwrap()
    };
    assert_eq!(command_b(&b).tags, ["ops"]);

    // Using a command changes nothing to sync.
    CommandRepository::new(&b.database)
        .record_use("c1", 99)
        .unwrap();
    assert!(b.sync(&mut remote).is_empty());

    let mut edited = command("c1", "uptime -p");
    edited.updated_at = 2;
    CommandRepository::new(&a.database).save(&edited).unwrap();
    a.sync(&mut remote);
    b.sync(&mut remote);
    let synced = command_b(&b);
    assert_eq!(synced.command_text, "uptime -p");
    assert_eq!(synced.use_count, 1);
    assert_eq!(synced.last_used_at, Some(99));
}

#[test]
fn groups_tunnels_and_known_hosts_sync() {
    let mut remote = None;
    let (mut a, mut b) = (Device::new(), Device::new());
    let rule: crate::tunnel::types::TunnelRule = serde_json::from_value(json!({
        "id": "t1", "name": "db", "profileId": "p1", "kind": "local",
        "bindHost": "127.0.0.1", "bindPort": 8080, "destHost": "db", "destPort": 5432
    }))
    .unwrap();
    a.database
        .write(|transaction| {
            crate::profiles::groups::replace_groups(
                transaction,
                &[ProfileGroup {
                    id: "g1".to_string(),
                    name: "Empty group".to_string(),
                    parent_id: None,
                }],
            )?;
            crate::tunnel::storage::replace_tunnels(transaction, &[rule])?;
            crate::ssh::store::merge_known_host(
                transaction,
                &KnownHostRecord {
                    profile_id: Some("p1".to_string()),
                    profile_name: "p1".to_string(),
                    host: "one.example".to_string(),
                    port: 22,
                    algorithm: "ssh-ed25519".to_string(),
                    fingerprint: "SHA256:abc".to_string(),
                    trusted_at: 5,
                },
            )
        })
        .unwrap();
    a.sync(&mut remote);
    assert_eq!(b.sync(&mut remote), [PROFILE_GROUPS, TUNNELS, KNOWN_HOSTS]);
    b.database
        .read(|connection| {
            assert_eq!(
                crate::profiles::groups::list_groups(connection)?
                    .into_iter()
                    .map(|group| group.name)
                    .collect::<Vec<_>>(),
                ["Empty group"]
            );
            assert_eq!(
                crate::tunnel::storage::list_tunnel_rules(connection)?[0].dest_port,
                5432
            );
            assert_eq!(
                crate::ssh::store::list_known_hosts(connection)?.entries[0].fingerprint,
                "SHA256:abc"
            );
            Ok(())
        })
        .unwrap();
    assert!(b.sync(&mut remote).is_empty());
}

#[test]
fn proxies_and_their_passwords_sync_in_order() {
    let mut remote = None;
    let (mut a, mut b) = (Device::new(), Device::new());
    let server = |id: &str, name: &str| crate::proxy::ProxyServer {
        id: id.to_string(),
        name: name.to_string(),
        kind: crate::proxy::ProxyKind::Http,
        host: "proxy.corp".to_string(),
        port: 8080,
        username: Some("me".to_string()),
        command: None,
    };
    a.database
        .write(|transaction| {
            crate::proxy::storage::replace_proxies(
                transaction,
                &[server("p2", "Second"), server("p1", "First")],
            )
        })
        .unwrap();
    a.save_secret(&crate::proxy::proxy_secret_key("p1"), "pw");
    a.sync(&mut remote);
    assert_eq!(b.sync(&mut remote), [PROXIES, SECRETS]);
    let names = |device: &Device| -> Vec<String> {
        device
            .database
            .read(crate::proxy::storage::list_proxies)
            .unwrap()
            .into_iter()
            .map(|server| server.name)
            .collect()
    };
    assert_eq!(names(&b), ["Second", "First"]);
    assert_eq!(
        b.secret(&crate::proxy::proxy_secret_key("p1")).as_deref(),
        Some("pw")
    );

    a.database
        .write(|transaction| crate::proxy::storage::delete_proxy(transaction, "p2"))
        .unwrap();
    a.sync(&mut remote);
    assert_eq!(b.sync(&mut remote), [PROXIES]);
    assert_eq!(names(&b), ["First"]);
}

impl Device {
    fn send(&self, key: &str, text: &str, sent_at: i64) {
        self.database
            .write(|transaction| {
                crate::serial::history::store::record(
                    transaction,
                    key,
                    crate::serial::history::SerialSendMode::Text,
                    text,
                    sent_at,
                )
            })
            .unwrap();
    }

    fn sends(&self, key: &str) -> Vec<(String, i64)> {
        self.database
            .read(|connection| crate::serial::history::store::list(connection, key))
            .unwrap()
            .into_iter()
            .map(|send| (send.text, send.sent_at))
            .collect()
    }
}

#[test]
fn serial_sends_sync_as_one_history_and_clearing_travels() {
    let mut remote = None;
    let (mut a, mut b) = (Device::new(), Device::new());
    a.send("profile:board", "AT", 1);
    a.send("profile:board", "AT+RST", 2);
    a.sync(&mut remote);
    assert_eq!(b.sync(&mut remote), [SERIAL_SENDS]);
    assert_eq!(
        b.sends("profile:board"),
        [("AT+RST".to_string(), 2), ("AT".to_string(), 1)]
    );

    // Both send AT again; the one record keeps the later time.
    a.send("profile:board", "AT", 5);
    b.send("profile:board", "AT", 4);
    a.sync(&mut remote);
    b.sync(&mut remote);
    a.sync(&mut remote);
    let expected = [("AT".to_string(), 5), ("AT+RST".to_string(), 2)];
    assert_eq!(a.sends("profile:board"), expected);
    assert_eq!(b.sends("profile:board"), expected);

    // B clears the history; A loses it too.
    b.database
        .write(|transaction| crate::serial::history::store::clear(transaction, "profile:board"))
        .unwrap();
    b.sync(&mut remote);
    a.sync(&mut remote);
    assert!(a.sends("profile:board").is_empty());
    assert!(a.sync(&mut remote).is_empty());
}

#[test]
fn categories_this_device_skips_are_carried_over() {
    let mut remote = Some(Collections::from([(
        "themes".to_string(),
        crate::sync::merge::Collection::from([(
            "t".to_string(),
            crate::sync::merge::SyncRecord::new(json!({"id": "t"}), None),
        )]),
    )]));
    let local = Collections::from([(PROFILES.to_string(), crate::sync::merge::Collection::new())]);
    let merged = merge_all(&[PROFILES], None, &local, remote.as_ref());
    assert_eq!(merged["themes"], remote.as_ref().unwrap()["themes"]);
    assert!(merged[PROFILES].is_empty());

    // A remote file without a category never deletes local records.
    let local = Collections::from([(
        PROFILES.to_string(),
        crate::sync::merge::Collection::from([(
            "p".to_string(),
            crate::sync::merge::SyncRecord::new(json!({"a": 1}), None),
        )]),
    )]);
    let base = local.clone();
    remote.as_mut().unwrap().remove(PROFILES);
    let merged = merge_all(&[PROFILES], Some(&base), &local, remote.as_ref());
    assert_eq!(merged[PROFILES], local[PROFILES]);
}

#[test]
fn fields_from_a_newer_version_survive_an_older_device() {
    let mut remote = None;
    let (mut a, mut b) = (Device::new(), Device::new());
    a.save_profile("p1", "one.example");
    a.sync(&mut remote);
    // A newer tTerm adds a field B does not know.
    remote
        .as_mut()
        .unwrap()
        .0
        .get_mut(PROFILES)
        .unwrap()
        .get_mut("p1")
        .unwrap()
        .data["futureField"] = json!("keep me");
    b.sync(&mut remote);
    // B edits the profile; the unknown field must stay in the remote file.
    let mut edited = b.profile("p1").unwrap();
    edited.port = Some(2200);
    b.database
        .write(|transaction| crate::profiles::storage::upsert_profile(transaction, &edited))
        .unwrap();
    b.sync(&mut remote);
    let record = &remote.as_ref().unwrap().0[PROFILES]["p1"].data;
    assert_eq!(record["futureField"], "keep me");
    assert_eq!(record["port"], 2200);
    assert!(b.sync(&mut remote).is_empty());
}

/// Two devices syncing through a real server:
/// `TTERM_WEBDAV_URL=... TTERM_WEBDAV_USER=... TTERM_WEBDAV_PASSWORD=... cargo test live_devices -- --ignored`
#[tokio::test]
#[ignore]
async fn live_devices_sync_through_a_server() {
    let env = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
    let client = WebDavClient::new(
        &env("TTERM_WEBDAV_URL"),
        &env("TTERM_WEBDAV_USER"),
        zeroize::Zeroizing::new(env("TTERM_WEBDAV_PASSWORD")),
        "tTerm-test",
    )
    .unwrap();
    let directory = vec![format!("tterm-sync-{}", std::process::id())];
    client.ensure_directory(&directory).await.unwrap();
    let remote = |device| RemoteFile {
        client: &client,
        directory: &directory,
        password: "sync-password",
        device,
        app_version: "test",
    };
    let (mut a, mut b) = (Device::new(), Device::new());

    a.save_profile("p1", "one.example");
    a.save_profile("p2", "two.example");
    a.save_secret("p1", "secret-1");
    b.save_profile("p3", "three.example");
    let first = a.sync_live(&remote("a")).await;
    assert!(first.uploaded && first.union);
    let joined = b.sync_live(&remote("b")).await;
    assert!(
        joined.uploaded && joined.union,
        "B adds p3 on its first sync"
    );
    a.sync_live(&remote("a")).await;
    for device in [&a, &b] {
        for id in ["p1", "p2", "p3"] {
            assert!(device.profile(id).is_some(), "{id} missing");
        }
    }
    assert_eq!(b.secret("p1").as_deref(), Some("secret-1"));

    // Nothing changed: no upload, and the file is not downloaded again
    // when the server honors If-None-Match.
    let idle = b.sync_live(&remote("b")).await;
    assert!(!idle.uploaded && !idle.union);

    // A deletes, B edits another field of a profile both have.
    a.delete_profile("p2");
    let mut edited = b.profile("p1").unwrap();
    edited.port = Some(2222);
    b.database
        .write(|transaction| crate::profiles::storage::upsert_profile(transaction, &edited))
        .unwrap();
    a.sync_live(&remote("a")).await;
    let merged = b.sync_live(&remote("b")).await;
    assert!(merged.uploaded && !merged.union);
    a.sync_live(&remote("a")).await;
    for device in [&a, &b] {
        assert!(device.profile("p2").is_none(), "deletion travels");
        assert_eq!(device.profile("p1").unwrap().port, Some(2222));
    }
    assert!(same_collections(&a.collect(), &b.collect()));

    // A device that forgot its base merges without deleting anything.
    b.save_profile("p9", "local-only.example");
    b.live_base = None;
    let rejoined = b.sync_live(&remote("b")).await;
    assert!(rejoined.union);
    a.sync_live(&remote("a")).await;
    assert!(a.profile("p9").is_some());
    assert!(b.profile("p3").is_some());

    client.delete_directory(&directory).await.unwrap();
}

/// Both devices change and sync at the same moment, repeatedly; whatever
/// the server does with If-Match, nothing may be lost.
#[tokio::test]
#[ignore]
async fn live_devices_syncing_at_once_lose_nothing() {
    let env = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
    let client = WebDavClient::new(
        &env("TTERM_WEBDAV_URL"),
        &env("TTERM_WEBDAV_USER"),
        zeroize::Zeroizing::new(env("TTERM_WEBDAV_PASSWORD")),
        "tTerm-test",
    )
    .unwrap();
    let directory = vec![format!("tterm-race-{}", std::process::id())];
    client.ensure_directory(&directory).await.unwrap();
    let remote = |device| RemoteFile {
        client: &client,
        directory: &directory,
        password: "sync-password",
        device,
        app_version: "test",
    };
    let (mut a, mut b) = (Device::new(), Device::new());
    a.sync_live(&remote("a")).await;
    b.sync_live(&remote("b")).await;
    for round in 0..6 {
        a.save_profile(&format!("a{round}"), "a.example");
        b.save_profile(&format!("b{round}"), "b.example");
        let (ra, rb) = (remote("a"), remote("b"));
        tokio::join!(a.sync_live(&ra), b.sync_live(&rb));
    }
    for _ in 0..2 {
        a.sync_live(&remote("a")).await;
        b.sync_live(&remote("b")).await;
    }
    for device in [&a, &b] {
        for round in 0..6 {
            for id in [format!("a{round}"), format!("b{round}")] {
                assert!(device.profile(&id).is_some(), "{id} lost");
            }
        }
    }
    assert!(same_collections(&a.collect(), &b.collect()));
    client.delete_directory(&directory).await.unwrap();
}

fn collapsed_set(
    id: &str,
    pinned: bool,
    collapsed_at: i64,
    content_key: &str,
    cwd: &str,
) -> CollapsedSet {
    let value = json!({
        "id": id,
        "collapsedAt": collapsed_at,
        "pinned": pinned,
        "groups": [{
            "id": format!("group-{id}"),
            "tabs": [{
                "type": "terminal",
                "title": id,
                "connection": {
                    "type": "terminal",
                    "cwd": cwd,
                    "password": "secret",
                    "agentResume": { "sessionId": "agent-session" }
                }
            }],
            "contentKeys": [content_key],
            "shape": { "type": "pane" },
            "activeIndex": 0
        }]
    });
    parse_collapsed_sets(&json!([value]))
        .into_iter()
        .next()
        .expect("a valid collapsed set")
}

fn mixed_collapsed_set(
    id: &str,
    pinned: bool,
    collapsed_at: i64,
    groups: &[(&str, bool, &str)],
) -> CollapsedSet {
    let groups = groups
        .iter()
        .map(|(group_id, group_pinned, cwd)| {
            json!({
                "id": group_id,
                "pinned": group_pinned,
                "tabs": [{
                    "type": "terminal",
                    "title": group_id,
                    "connection": { "type": "terminal", "cwd": cwd }
                }],
                "contentKeys": [format!("key-{group_id}")],
                "shape": { "type": "pane" },
                "activeIndex": 0
            })
        })
        .collect::<Vec<_>>();
    let value = json!({
        "id": id,
        "collapsedAt": collapsed_at,
        "pinned": pinned,
        "groups": groups,
    });
    parse_collapsed_sets(&json!([value]))
        .into_iter()
        .next()
        .expect("a valid mixed collapsed set")
}

#[test]
fn pinned_scope_syncs_individually_pinned_groups_without_local_unpinned_siblings() {
    let mut remote = None;
    let scope = [COLLAPSED_TABS_PINNED];
    let mut a = Device::new().with_categories(&scope);
    let mut b = Device::new().with_categories(&scope);
    a.save_collapsed(&[mixed_collapsed_set(
        "mixed",
        false,
        10,
        &[
            ("pinned-group", true, "/work/pin"),
            ("a-sibling", false, "/work/a-sibling"),
        ],
    )]);
    b.save_collapsed(&[mixed_collapsed_set(
        "mixed",
        false,
        5,
        &[("b-sibling", false, "/work/b-sibling")],
    )]);

    a.sync(&mut remote);
    let remote_pinned = &remote.as_ref().unwrap().0[COLLAPSED_TABS_PINNED]["mixed"];
    let groups = remote_pinned.data["groups"]
        .as_array()
        .expect("groups array");
    assert_eq!(groups.len(), 1, "only the pinned group is synced");
    assert_eq!(groups[0]["id"], "pinned-group");
    assert_eq!(groups[0]["pinned"], true);
    assert!(
        !remote_pinned
            .data
            .as_object()
            .unwrap()
            .contains_key("pinned"),
        "an unpinned set keeps its pinned flag clear"
    );

    assert_eq!(b.sync(&mut remote), [COLLAPSED_TABS_PINNED]);
    let b_sets = b.collapsed();
    assert_eq!(b_sets.len(), 1, "both slices merge into one set");
    let merged = &b_sets[0];
    assert_eq!(merged.id, "mixed");
    assert!(!merged.pinned);
    assert_eq!(merged.groups.len(), 2);
    let local_sibling = merged
        .groups
        .iter()
        .find(|group| group.id == "b-sibling")
        .expect("the local unpinned sibling stays");
    assert!(!local_sibling.pinned);
    assert_eq!(
        local_sibling.content_keys,
        [Some("key-b-sibling".to_string())],
        "the local sibling keeps its content key"
    );
    let pinned_group = merged
        .groups
        .iter()
        .find(|group| group.id == "pinned-group")
        .expect("the synced pinned group arrived");
    assert!(pinned_group.pinned);
    assert_eq!(pinned_group.content_keys, [None]);

    let a_sets = a.collapsed();
    assert_eq!(a_sets.len(), 1);
    assert_eq!(
        a_sets[0].groups.len(),
        2,
        "A keeps its own unpinned sibling"
    );
    assert!(a_sets[0].groups.iter().any(|group| group.id == "a-sibling"
        && !group.pinned
        && group.content_keys == [Some("key-a-sibling".to_string())]));
    assert!(
        a_sets[0]
            .groups
            .iter()
            .any(|group| group.id == "pinned-group" && group.pinned)
    );
}

#[test]
fn all_scope_syncs_and_merges_mixed_sets_cleanly() {
    let mut remote = None;
    let scope = [COLLAPSED_TABS_PINNED, COLLAPSED_TABS_RECENT];
    let mut a = Device::new().with_categories(&scope);
    let mut b = Device::new().with_categories(&scope);
    a.save_collapsed(&[mixed_collapsed_set(
        "mixed",
        false,
        10,
        &[
            ("pinned-group", true, "/work/pin"),
            ("unpinned-group", false, "/work/unpinned"),
        ],
    )]);
    a.sync(&mut remote);

    let remote_collections = &remote.as_ref().unwrap().0;
    let pinned_record = &remote_collections[COLLAPSED_TABS_PINNED]["mixed"];
    assert_eq!(pinned_record.data["groups"].as_array().unwrap().len(), 1);
    assert_eq!(pinned_record.data["groups"][0]["id"], "pinned-group");
    assert_eq!(pinned_record.data["groups"][0]["pinned"], true);
    assert!(
        !pinned_record
            .data
            .as_object()
            .unwrap()
            .contains_key("pinned")
    );
    let recent_record = &remote_collections[COLLAPSED_TABS_RECENT]["mixed"];
    assert_eq!(recent_record.data["groups"].as_array().unwrap().len(), 1);
    assert_eq!(recent_record.data["groups"][0]["id"], "unpinned-group");
    assert!(
        !recent_record.data["groups"][0]
            .as_object()
            .unwrap()
            .contains_key("pinned")
    );

    assert_eq!(
        b.sync(&mut remote),
        [COLLAPSED_TABS_PINNED, COLLAPSED_TABS_RECENT]
    );
    let b_sets = b.collapsed();
    assert_eq!(b_sets.len(), 1, "the two collections merge into one set");
    let merged = &b_sets[0];
    assert_eq!(merged.id, "mixed");
    assert!(!merged.pinned);
    assert_eq!(merged.groups.len(), 2);
    assert!(
        merged
            .groups
            .iter()
            .any(|group| group.id == "pinned-group" && group.pinned)
    );
    assert!(
        merged
            .groups
            .iter()
            .any(|group| group.id == "unpinned-group" && !group.pinned)
    );
    assert!(b.sync(&mut remote).is_empty());
}

#[test]
fn sync_selection_enables_collapsed_sets_by_scope() {
    let mut selection = snapshot::SyncSelection::default();
    assert!(!selection.collapsed_tabs);
    assert_eq!(
        selection.collapsed_tabs_scope,
        CollapsedTabsSyncScope::Pinned
    );
    assert!(!selection.categories(true).contains(&COLLAPSED_TABS_PINNED));
    selection.collapsed_tabs = true;
    let categories = selection.categories(true);
    assert!(categories.contains(&COLLAPSED_TABS_PINNED));
    assert!(!categories.contains(&COLLAPSED_TABS_RECENT));
    selection.collapsed_tabs_scope = CollapsedTabsSyncScope::All;
    let categories = selection.categories(true);
    assert!(categories.contains(&COLLAPSED_TABS_PINNED));
    assert!(categories.contains(&COLLAPSED_TABS_RECENT));
    let value = serde_json::to_value(selection).unwrap();
    assert_eq!(value["collapsedTabs"], json!(true));
    assert_eq!(value["collapsedTabsScope"], json!("all"));
}

#[test]
fn collapsed_collect_strips_local_fields_and_normalizes_home() {
    let device = Device::new().with_categories(&[COLLAPSED_TABS_PINNED]);
    let Some(home) = collapsed_tabs::current_home_dir() else {
        return;
    };
    let trimmed = home.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return;
    }
    let cwd = format!("{trimmed}/Code/tTerm");
    device.save_collapsed(&[collapsed_set("p", true, 7, "local-key", &cwd)]);
    let collections = device.collect();
    let record = &collections[COLLAPSED_TABS_PINNED]["p"];
    let data = &record.data;
    assert_eq!(data["groups"][0]["contentKeys"], json!([null]));
    assert_eq!(
        data["groups"][0]["tabs"][0]["connection"]["cwd"],
        json!("~/Code/tTerm")
    );
    assert!(
        data["groups"][0]["tabs"][0]["connection"]
            .get("agentResume")
            .is_none()
    );
    assert!(
        data["groups"][0]["tabs"][0]["connection"]
            .get("password")
            .is_none()
    );
    assert!(data.get("updatedAt").is_none());
    assert_eq!(record.updated_at, Some(7));
}

#[test]
fn pinned_scope_syncs_only_pinned_sets() {
    let mut remote = None;
    let scope = [COLLAPSED_TABS_PINNED];
    let mut a = Device::new().with_categories(&scope);
    let mut b = Device::new().with_categories(&scope);
    a.save_collapsed(&[
        collapsed_set("pinned", true, 10, "a-pin-key", "/work/pinned"),
        collapsed_set("recent", false, 20, "a-recent-key", "/work/recent"),
    ]);
    b.save_collapsed(&[collapsed_set("b-recent", false, 30, "b-key", "/work/b")]);
    a.sync(&mut remote);
    assert_eq!(b.sync(&mut remote), [COLLAPSED_TABS_PINNED]);
    let b_sets = b.collapsed();
    assert!(b_sets.iter().any(|set| set.id == "pinned" && set.pinned));
    assert!(!b_sets.iter().any(|set| set.id == "recent"));
    assert!(b_sets.iter().any(
        |set| set.id == "b-recent" && set.groups[0].content_keys == [Some("b-key".to_string())]
    ));
    let a_recent = a
        .collapsed()
        .into_iter()
        .find(|set| set.id == "recent")
        .expect("A keeps its own unpinned set");
    assert_eq!(
        a_recent.groups[0].content_keys,
        [Some("a-recent-key".to_string())]
    );
    let remote_collections = &remote.as_ref().unwrap().0;
    assert!(
        !remote_collections
            .get(COLLAPSED_TABS_RECENT)
            .is_some_and(|collection| collection.contains_key("recent"))
    );
    assert!(
        remote_collections
            .get(COLLAPSED_TABS_PINNED)
            .is_some_and(|collection| collection.contains_key("pinned"))
    );
}

#[test]
fn all_scope_syncs_both_sections_and_preserves_local_content_keys() {
    let mut remote = None;
    let scope = [COLLAPSED_TABS_PINNED, COLLAPSED_TABS_RECENT];
    let mut a = Device::new().with_categories(&scope);
    let mut b = Device::new().with_categories(&scope);
    a.save_collapsed(&[
        collapsed_set("pinned", true, 10, "a-pin-key", "/work/pinned"),
        collapsed_set("recent", false, 20, "a-recent-key", "/work/recent"),
    ]);
    b.save_collapsed(&[collapsed_set(
        "recent",
        false,
        5,
        "b-local-key",
        "/work/recent",
    )]);
    a.sync(&mut remote);
    assert_eq!(
        b.sync(&mut remote),
        [COLLAPSED_TABS_PINNED, COLLAPSED_TABS_RECENT]
    );
    let remote_recent = &remote.as_ref().unwrap().0[COLLAPSED_TABS_RECENT]["recent"];
    let group = &remote_recent.data["groups"][0];
    assert_eq!(group["contentKeys"], json!([null]));
    let connection = &group["tabs"][0]["connection"];
    assert!(connection.get("agentResume").is_none());
    assert!(connection.get("password").is_none());
    assert_eq!(connection["cwd"], json!("/work/recent"));
    assert!(remote_recent.data.get("updatedAt").is_none());
    assert_eq!(remote_recent.updated_at, Some(20));
    let b_sets = b.collapsed();
    let b_recent = b_sets
        .iter()
        .find(|set| set.id == "recent")
        .expect("the unpinned set");
    assert!(!b_recent.pinned);
    assert_eq!(b_recent.collapsed_at, 20);
    assert_eq!(
        b_recent.groups[0].content_keys,
        [Some("b-local-key".to_string())]
    );
    let b_pinned = b_sets
        .iter()
        .find(|set| set.id == "pinned")
        .expect("the pinned set");
    assert!(b_pinned.pinned);
    assert_eq!(b_pinned.groups[0].content_keys, [None]);
}

#[test]
fn newer_unpinned_slice_wins_when_both_collections_have_the_same_id() {
    let all = [COLLAPSED_TABS_PINNED, COLLAPSED_TABS_RECENT];
    let pinned = Device::new().with_categories(&all);
    let recent = Device::new().with_categories(&all);
    pinned.save_collapsed(&[collapsed_set("race", true, 1, "pin-key", "/work/race")]);
    recent.save_collapsed(&[collapsed_set("race", false, 99, "recent-key", "/work/race")]);
    let collections = Collections::from([
        (
            COLLAPSED_TABS_PINNED.to_string(),
            pinned.collect()[COLLAPSED_TABS_PINNED].clone(),
        ),
        (
            COLLAPSED_TABS_RECENT.to_string(),
            recent.collect()[COLLAPSED_TABS_RECENT].clone(),
        ),
    ]);
    let target = Device::new().with_categories(&all);
    let sets = target
        .database
        .write(|transaction| collapsed_tabs::apply(transaction, &collections, &all))
        .unwrap();
    assert_eq!(sets.len(), 1);
    assert_eq!(sets[0].id, "race");
    assert!(!sets[0].pinned);
    assert_eq!(sets[0].collapsed_at, 99);
    assert_eq!(sets[0].groups[0].content_keys, [None]);
    assert!(!target.collapsed()[0].pinned);
}

#[test]
fn switching_back_to_pinned_keeps_the_other_devices_unpinned_sets() {
    let mut remote = None;
    let all = [COLLAPSED_TABS_PINNED, COLLAPSED_TABS_RECENT];
    let mut a = Device::new().with_categories(&all);
    let mut b = Device::new().with_categories(&all);
    a.save_collapsed(&[
        collapsed_set("pinned", true, 10, "a-pin", "/work/pin"),
        collapsed_set("recent", false, 20, "a-recent", "/work/recent"),
    ]);
    a.sync(&mut remote);
    b.sync(&mut remote);
    assert!(remote.as_ref().unwrap().0[COLLAPSED_TABS_RECENT].contains_key("recent"));

    a.categories = vec![COLLAPSED_TABS_PINNED];
    assert!(a.sync(&mut remote).is_empty());
    assert!(remote.as_ref().unwrap().0[COLLAPSED_TABS_RECENT].contains_key("recent"));

    let mut b_sets = b.collapsed();
    b_sets.push(collapsed_set("b-recent", false, 30, "b-key", "/work/b"));
    b.save_collapsed(&b_sets);
    b.sync(&mut remote);
    let b_unpinned = b
        .collapsed()
        .into_iter()
        .filter(|set| !set.pinned)
        .map(|set| set.id)
        .collect::<Vec<_>>();
    assert!(b_unpinned.contains(&"recent".to_string()));
    assert!(b_unpinned.contains(&"b-recent".to_string()));
    let remote_recent = &remote.as_ref().unwrap().0[COLLAPSED_TABS_RECENT];
    assert!(remote_recent.contains_key("recent"));
    assert!(remote_recent.contains_key("b-recent"));

    assert!(a.collapsed().iter().any(|set| set.id == "recent"));
    a.sync(&mut remote);
    assert!(remote.as_ref().unwrap().0[COLLAPSED_TABS_RECENT].contains_key("recent"));
}

fn set_of(device: &Device, id: &str) -> CollapsedSet {
    device
        .collapsed()
        .into_iter()
        .find(|set| set.id == id)
        .unwrap_or_else(|| panic!("collapsed set {id} is missing"))
}

fn replace_set(device: &Device, next: CollapsedSet) {
    let sets = device
        .collapsed()
        .into_iter()
        .map(|set| if set.id == next.id { next.clone() } else { set })
        .collect::<Vec<_>>();
    device.save_collapsed(&sets);
}

#[test]
fn unpinning_under_pinned_scope_keeps_the_set_on_other_devices() {
    let mut remote = None;
    let pinned = [COLLAPSED_TABS_PINNED];
    let all = [COLLAPSED_TABS_PINNED, COLLAPSED_TABS_RECENT];
    let mut a = Device::new().with_categories(&pinned);
    let mut b = Device::new().with_categories(&pinned);
    let mut c = Device::new().with_categories(&all);
    a.save_collapsed(&[collapsed_set("s", true, 10, "a-key", "/work/s")]);
    a.sync(&mut remote);
    b.sync(&mut remote);
    c.sync(&mut remote);

    let mut unpinned = set_of(&a, "s");
    unpinned.pinned = false;
    unpinned.updated_at = Some(20);
    replace_set(&a, unpinned);
    a.sync(&mut remote);
    b.sync(&mut remote);
    c.sync(&mut remote);

    for device in [&a, &b, &c] {
        let set = set_of(device, "s");
        assert!(!set.pinned, "the set stays, unpinned");
    }
    assert_eq!(set_of(&b, "s").groups[0].content_keys, [None]);

    // Deleting a pinned set still deletes it everywhere.
    let mut pinned_again = set_of(&a, "s");
    pinned_again.pinned = true;
    pinned_again.updated_at = Some(30);
    replace_set(&a, pinned_again);
    a.sync(&mut remote);
    b.sync(&mut remote);
    assert!(set_of(&b, "s").pinned);
    a.save_collapsed(&[]);
    a.sync(&mut remote);
    b.sync(&mut remote);
    assert!(b.collapsed().is_empty());
}

#[test]
fn enabling_collapsed_sync_later_keeps_other_devices_sets() {
    let mut remote = None;
    let pinned = [COLLAPSED_TABS_PINNED];
    let all = [COLLAPSED_TABS_PINNED, COLLAPSED_TABS_RECENT];
    let mut a = Device::new().with_categories(&all);
    let mut b = Device::new().with_categories(&pinned);
    let mut c = Device::new().with_categories(&[PROFILES]);
    a.save_collapsed(&[
        collapsed_set("p", true, 10, "p-key", "/work/p"),
        collapsed_set("r", false, 20, "r-key", "/work/r"),
    ]);
    a.sync(&mut remote);
    b.sync(&mut remote);
    c.sync(&mut remote);

    b.categories = all.to_vec();
    b.sync(&mut remote);
    c.categories = all.to_vec();
    c.sync(&mut remote);
    a.sync(&mut remote);

    for device in [&a, &b, &c] {
        assert!(set_of(device, "p").pinned);
        assert!(!set_of(device, "r").pinned);
    }
}

#[test]
fn pinning_a_whole_set_elsewhere_keeps_unsynced_sibling_groups() {
    let mut remote = None;
    let pinned = [COLLAPSED_TABS_PINNED];
    let mut a = Device::new().with_categories(&pinned);
    let mut b = Device::new().with_categories(&pinned);
    a.save_collapsed(&[mixed_collapsed_set(
        "mixed",
        false,
        10,
        &[("one", true, "/work/one"), ("two", false, "/work/two")],
    )]);
    a.sync(&mut remote);
    b.sync(&mut remote);
    assert_eq!(set_of(&b, "mixed").groups.len(), 1);

    let mut whole = set_of(&b, "mixed");
    whole.pinned = true;
    whole.groups[0].pinned = false;
    whole.updated_at = Some(20);
    replace_set(&b, whole);
    b.sync(&mut remote);
    a.sync(&mut remote);

    let set = set_of(&a, "mixed");
    assert!(set.pinned);
    let ids = set
        .groups
        .iter()
        .map(|group| group.id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(ids, ["one", "two"]);
    assert_eq!(set.groups[1].content_keys, [Some("key-two".to_string())]);
}

#[test]
fn sync_keeps_local_agent_resume_state() {
    let mut remote = None;
    let all = [COLLAPSED_TABS_PINNED, COLLAPSED_TABS_RECENT];
    let mut a = Device::new().with_categories(&all);
    let mut b = Device::new().with_categories(&all);
    a.save_collapsed(&[collapsed_set("s", true, 10, "a-key", "/work/s")]);
    a.sync(&mut remote);
    b.sync(&mut remote);

    let mut renamed = set_of(&b, "s");
    renamed.name = Some("Renamed".to_string());
    renamed.updated_at = Some(20);
    replace_set(&b, renamed);
    b.sync(&mut remote);
    assert_eq!(a.sync(&mut remote), [COLLAPSED_TABS_PINNED]);

    let set = set_of(&a, "s");
    assert_eq!(set.name.as_deref(), Some("Renamed"));
    let connection = set.groups[0].tabs[0]
        .connection()
        .expect("the tab keeps its connection");
    assert_eq!(
        connection.get("agentResume"),
        Some(&json!({ "sessionId": "agent-session" }))
    );
    assert_eq!(set.groups[0].content_keys, [Some("a-key".to_string())]);
}

#[test]
fn mixed_set_keeps_its_order_and_a_cleared_name() {
    let mut remote = None;
    let all = [COLLAPSED_TABS_PINNED, COLLAPSED_TABS_RECENT];
    let mut a = Device::new().with_categories(&all);
    let mut b = Device::new().with_categories(&all);
    let mut set = mixed_collapsed_set(
        "mixed",
        false,
        10,
        &[
            ("first", false, "/work/first"),
            ("second", true, "/work/second"),
            ("third", false, "/work/third"),
        ],
    );
    set.name = Some("Old".to_string());
    a.save_collapsed(&[set]);
    a.sync(&mut remote);
    b.sync(&mut remote);

    let ids = |device: &Device| {
        set_of(device, "mixed")
            .groups
            .iter()
            .map(|group| group.id.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&b), ["first", "second", "third"]);

    let mut cleared = set_of(&b, "mixed");
    cleared.name = None;
    cleared.updated_at = Some(20);
    replace_set(&b, cleared);
    b.sync(&mut remote);
    a.sync(&mut remote);
    for device in [&a, &b] {
        assert_eq!(set_of(device, "mixed").name, None);
        assert_eq!(ids(device), ["first", "second", "third"]);
    }
    assert!(a.sync(&mut remote).is_empty());
}

#[test]
fn a_newer_unpin_beats_a_concurrent_edit_of_the_pinned_set() {
    let mut remote = None;
    let all = [COLLAPSED_TABS_PINNED, COLLAPSED_TABS_RECENT];
    let mut a = Device::new().with_categories(&all);
    let mut b = Device::new().with_categories(&all);
    a.save_collapsed(&[collapsed_set("s", true, 10, "a-key", "/work/s")]);
    a.sync(&mut remote);
    b.sync(&mut remote);

    let mut edited = set_of(&b, "s");
    edited.name = Some("Edited".to_string());
    edited.updated_at = Some(15);
    replace_set(&b, edited);
    b.sync(&mut remote);

    let mut unpinned = set_of(&a, "s");
    unpinned.pinned = false;
    unpinned.updated_at = Some(20);
    replace_set(&a, unpinned);
    a.sync(&mut remote);
    b.sync(&mut remote);
    a.sync(&mut remote);

    for device in [&a, &b] {
        assert!(!set_of(device, "s").pinned);
    }
}

#[test]
fn triggers_record_when_rows_change() {
    let device = Device::new();
    device.save_profile("p1", "one.example");
    let updated_at = |device: &Device| -> Option<i64> {
        device
            .database
            .read(|connection| {
                connection
                    .query_row(
                        "SELECT updated_at FROM profiles WHERE id = 'p1'",
                        [],
                        |row| row.get(0),
                    )
                    .map_err(|error| error.to_string())
            })
            .unwrap()
    };
    let first = updated_at(&device).expect("stamped on insert");
    device
        .database
        .write(|transaction| {
            transaction
                .execute("UPDATE profiles SET updated_at = 1 WHERE id = 'p1'", [])
                .map_err(|error| error.to_string())
        })
        .unwrap();
    device.save_profile("p1", "one.example");
    assert_eq!(
        updated_at(&device),
        Some(1),
        "an unchanged save keeps the time"
    );
    device.save_profile("p1", "two.example");
    assert!(updated_at(&device).unwrap() >= first);
}

impl Device {
    /// Runs a change to the groups and profiles on this device.
    fn edit<T>(&self, change: impl FnOnce(&rusqlite::Connection) -> Result<T, String>) -> T {
        self.database
            .write(|transaction| change(transaction))
            .unwrap()
    }

    /// Each group's path, by id.
    fn group_paths(&self) -> std::collections::HashMap<String, String> {
        self.database
            .read(|connection| {
                Ok(crate::profiles::groups::group_paths(
                    &crate::profiles::groups::list_groups(connection)?,
                ))
            })
            .unwrap()
    }
}

#[test]
fn nested_groups_sync_and_merge_a_rename_with_a_move() {
    use crate::profiles::groups::create_group;
    use crate::profiles::groups::move_group;
    use crate::profiles::groups::rename_group;
    let mut remote = None;
    let (mut a, mut b) = (Device::new(), Device::new());
    let (prod, web, dev) = a.edit(|connection| {
        let prod = create_group(connection, "prod", None)?;
        let web = create_group(connection, "web", Some(&prod.id))?;
        let dev = create_group(connection, "dev", None)?;
        Ok((prod.id, web.id, dev.id))
    });
    a.save_profile("p1", "one.example");
    a.edit(|connection| {
        crate::profiles::storage::move_profiles(connection, &["p1"], Some(&web), None)
    });
    a.sync(&mut remote);
    assert_eq!(b.sync(&mut remote), [PROFILES, PROFILE_GROUPS]);
    assert_eq!(b.group_paths()[&web], "prod / web");
    assert_eq!(b.profile("p1").unwrap().group_id, Some(web.clone()));

    a.edit(|connection| rename_group(connection, &prod, "production"));
    b.edit(|connection| move_group(connection, &web, Some(&dev)));
    a.sync(&mut remote);
    b.sync(&mut remote);
    a.sync(&mut remote);
    for device in [&a, &b] {
        let paths = device.group_paths();
        assert_eq!(paths[&prod], "production");
        assert_eq!(paths[&web], "dev / web");
    }
    assert!(a.sync(&mut remote).is_empty());
    assert!(b.sync(&mut remote).is_empty());
}

#[test]
fn groups_moved_into_each_other_on_two_devices_settle_on_one_tree() {
    use crate::profiles::groups::create_group;
    use crate::profiles::groups::move_group;
    let mut remote = None;
    let (mut a, mut b) = (Device::new(), Device::new());
    let (x, y) = a.edit(|connection| {
        Ok((
            create_group(connection, "x", None)?.id,
            create_group(connection, "y", None)?.id,
        ))
    });
    a.sync(&mut remote);
    b.sync(&mut remote);

    a.edit(|connection| move_group(connection, &x, Some(&y)));
    b.edit(|connection| move_group(connection, &y, Some(&x)));
    for _ in 0..2 {
        a.sync(&mut remote);
        b.sync(&mut remote);
    }
    // The loop is cut at the group with the smaller id.
    let (top, nested) = if x < y { ("x", &y) } else { ("y", &x) };
    for device in [&a, &b] {
        assert_eq!(device.group_paths()[nested].split(" / ").next(), Some(top));
    }
    assert!(a.sync(&mut remote).is_empty());
    assert!(b.sync(&mut remote).is_empty());
}

#[test]
fn a_sync_file_from_before_groups_had_ids_files_profiles_by_group_name() {
    let collections = Collections::from([
        (
            PROFILE_GROUPS.to_string(),
            crate::sync::merge::Collection::from([(
                "ops".to_string(),
                crate::sync::merge::SyncRecord::new(json!(true), None),
            )]),
        ),
        (
            PROFILES.to_string(),
            crate::sync::merge::Collection::from([(
                "p1".to_string(),
                crate::sync::merge::SyncRecord::new(
                    json!({
                        "id": "p1", "name": "p1", "group": "ops", "connection_type": "ssh",
                        "host": "one.example", "_position": 0
                    }),
                    Some(1),
                ),
            )]),
        ),
    ]);
    let mut remote = Some((collections, vec!["older".to_string()]));
    let mut b = Device::new();
    b.sync(&mut remote);
    assert_eq!(b.group_paths()["ops"], "ops");
    assert_eq!(b.profile("p1").unwrap().group_id.as_deref(), Some("ops"));
    assert!(b.sync(&mut remote).is_empty());
}

#[test]
fn monitor_recording_sync_merges_per_server_and_resets_to_inheritance_without_samples() {
    use crate::monitor::archive::transfer::Settings;
    use crate::sync::snapshot::{MONITOR_RECORDING, SyncSelection};
    let mut selection = SyncSelection::default();
    assert!(selection.categories(false).contains(&MONITOR_RECORDING));
    selection.settings = false;
    assert!(!selection.categories(true).contains(&MONITOR_RECORDING));
    let mut a = Device::new().with_categories(&[MONITOR_RECORDING]);
    let mut b = Device::new().with_categories(&[MONITOR_RECORDING]);
    let mut remote = None;
    let first = "a".repeat(64);
    let second = "b".repeat(64);
    a.database
        .write(|tx| {
            tx.execute("UPDATE monitor_defaults SET mode=2,days=1,seconds=60", [])
                .unwrap();
            tx.execute("INSERT INTO monitor_preferences VALUES (?1,0,30)", [&first])
                .unwrap();
            tx.execute(
                "INSERT INTO monitor_history VALUES (?1,60,60,100,X'AA')",
                [&first],
            )
            .unwrap();
            Ok(())
        })
        .unwrap();
    b.database
        .write(|tx| {
            tx.execute(
                "INSERT INTO monitor_preferences VALUES (?1,1,NULL)",
                [&second],
            )
            .unwrap();
            tx.execute(
                "INSERT INTO monitor_history VALUES (?1,60,60,100,X'BB')",
                [&first],
            )
            .unwrap();
            Ok(())
        })
        .unwrap();
    a.sync(&mut remote);
    assert_eq!(b.sync(&mut remote), vec![MONITOR_RECORDING]);
    a.sync(&mut remote);
    let rows = &remote.as_ref().unwrap().0[MONITOR_RECORDING];
    assert_eq!(rows.len(), 3);
    assert_eq!(
        rows["defaults"].data,
        json!({"mode":"continuous","days":1,"seconds":60})
    );
    assert_eq!(rows[&first].data, json!({"mode":"live","days":30}));
    assert_eq!(rows[&second].data, json!({"mode":"foreground"}));
    assert_eq!(
        a.database.read(Settings::read).unwrap(),
        b.database.read(Settings::read).unwrap()
    );
    a.database
        .write(|tx| {
            tx.execute(
                "UPDATE monitor_preferences SET mode=NULL WHERE server=?1",
                [&first],
            )
            .unwrap();
            Ok(())
        })
        .unwrap();
    b.database
        .write(|tx| {
            tx.execute("DELETE FROM monitor_preferences WHERE server=?1", [&second])
                .unwrap();
            Ok(())
        })
        .unwrap();
    b.sync(&mut remote);
    a.sync(&mut remote);
    b.sync(&mut remote);
    let mut merged = b.database.read(Settings::read).unwrap();
    assert_eq!(merged.servers.len(), 1);
    assert_eq!(merged.servers[&first].mode, None);
    assert_eq!(merged.servers[&first].days, Some(30));
    merged.servers.clear();
    merged.defaults = Default::default();
    b.database.write(|tx| merged.apply(tx, false)).unwrap();
    b.sync(&mut remote);
    a.sync(&mut remote);
    assert!(a.sync(&mut remote).is_empty());
    assert_eq!(
        a.database.read(Settings::read).unwrap(),
        Settings::default()
    );
    for (device, byte) in [(&a, 0xaa), (&b, 0xbb)] {
        device
            .database
            .read(|db| {
                let samples: Vec<Vec<u8>> = db
                    .prepare("SELECT metrics FROM monitor_history")
                    .unwrap()
                    .query_map([], |r| r.get(0))
                    .unwrap()
                    .collect::<Result<_, _>>()
                    .unwrap();
                assert_eq!(samples, vec![vec![byte]]);
                Ok(())
            })
            .unwrap();
    }
}

#[test]
fn monitor_recording_sync_rejects_invalid_or_stale_updates() {
    use crate::sync::merge::{Collection, SyncRecord};
    let db = Database::open_in_memory().unwrap();
    let id = "a".repeat(64);
    for (key, value) in [
        (
            "defaults".into(),
            json!({"mode":"continuous","days":1,"seconds":2}),
        ),
        ("host".into(), json!({"mode":"live"})),
        (id.clone(), json!({"days":8})),
        (id.clone(), json!({"mode":"live","metrics":"sample"})),
    ] {
        let rows = Collection::from([(key, SyncRecord::new(value, None))]);
        assert!(monitor::normalize(&rows).is_err());
    }
    let local = db.read(monitor::collect).unwrap();
    db.write(|tx| {
        tx.execute("INSERT INTO monitor_preferences VALUES (?1,1,NULL)", [&id])
            .unwrap();
        Ok(())
    })
    .unwrap();
    assert!(
        db.write(|tx| monitor::apply(tx, &local, &Collection::new()))
            .is_err()
    );
    assert!(db.read(monitor::collect).unwrap().contains_key(&id));
}
