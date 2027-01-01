//! Persistence, validation and connection-test rules for the SSH form.

use super::persist::{
    NormalizedDraft, build_profile, build_test_profile, draft_from_profile, load_profile,
};
use super::validation::{check_duplicate_name, ensure_unique_name};
use super::{
    AuthKind, DEFAULT_KEEPALIVE_COUNT_MAX, DEFAULT_KEEPALIVE_INTERVAL_SECS, DraftField,
    JumpHostDraft, JumpHostErrorField, ProfileDraft, ProfileKind, TERMINAL_ENCODINGS,
    ValidationError, validate_draft,
};
use rusqlite::Connection;
use serde_json::{Value, json};
use tterm_core::config::tab_icons::TabIconStyle;
use tterm_core::connections::quick_connect::{SshConfigHost, draft_profile_from_input};
use tterm_core::core::session::types::jump_host_identity_secret_key;
use tterm_core::core::session::types::sudo_secret_key;
use tterm_core::db::Database;
use tterm_core::profiles::groups::{
    create_group, group_paths, list_groups, move_group, resolve_path,
};
use tterm_core::profiles::storage::{encode_profile, get_profile, upsert_profile};
use tterm_core::profiles::types::{SavedJumpHost, SavedProfile};
use tterm_core::proxy::storage::{list_proxies, upsert_proxy};
use tterm_core::proxy::{ProxyChoice, ProxyKind, ProxyServer};
use tterm_core::serial::settings::default_serial_options;
use tterm_core::serial::{
    SerialFlowControl, SerialLineEnding, SerialOptions, SerialParity, SerialReceiveNewline,
    SerialUsbId,
};

fn profile_json(id: &str) -> Value {
    json!({
        "id": id,
        "name": "Prod database",
        "group_id": "ops",
        "connection_type": "ssh",
        "host": "db.internal",
        "port": 2222,
        "username": "deploy",
        "password": "stored-secret",
        "remember_password": true,
        "ignore_saved_password": false,
        "auth_method": "password",
        "agent_forward": true,
        "keepalive_interval_secs": 30,
        "keepalive_count_max": 5,
        "server_monitor_visible": true,
        "use_jump_host": true,
        "jump_hosts": [{
            "host": "bastion.internal",
            "port": 2200,
            "username": "ops",
            "auth_method": "password",
            "password": "jump-secret"
        }],
        "sudo_autofill": false,
        "sudo_password": "sudo-secret",
        "encoding": "gbk",
        "terminal_theme": "Solarized Dark",
        "login_script": "uptime",
        "ssh_shell_integration": true,
        "session_log": "always",
        "sftp_start_directory": "home",
        "highlight_set": "warnings",
        "proxy": { "mode": "server", "id": "proxy-1" },
        "tab_icon": { "icon": "distro:arch", "color": "#7aa2f7" },
        "distro": "debian"
    })
}

fn profile() -> SavedProfile {
    serde_json::from_value(profile_json("profile-1")).expect("password profile fixture")
}

fn key_profile() -> SavedProfile {
    let mut value = profile_json("key-profile");
    value["remember_password"] = json!(false);
    value["auth_method"] = json!("key");
    value["private_key_path"] = json!("/keys/id_ed25519");
    value["private_key_passphrase"] = json!("key-secret");
    value["certificate_path"] = json!("/keys/id_ed25519-cert.pub");
    serde_json::from_value(value).expect("key profile fixture")
}

fn base_draft(id: Option<&str>) -> ProfileDraft {
    ProfileDraft {
        id: id.map(str::to_string),
        name: "Prod database".to_string(),
        host: "db.internal".to_string(),
        port: "2222".to_string(),
        username: "deploy".to_string(),
        ..ProfileDraft::default()
    }
}

fn key_draft(id: Option<&str>) -> ProfileDraft {
    ProfileDraft {
        auth: AuthKind::Key,
        key_path: "/keys/id_ed25519".to_string(),
        ..base_draft(id)
    }
}

fn jump(host: &str, port: &str, username: &str) -> JumpHostDraft {
    JumpHostDraft {
        host: host.to_string(),
        port: port.to_string(),
        username: username.to_string(),
        ..JumpHostDraft::new_with_id()
    }
}

fn grouped_draft(group_path: &str) -> ProfileDraft {
    ProfileDraft {
        group_path: group_path.to_string(),
        group_changed: true,
        ..base_draft(None)
    }
}

fn load_draft(profile: &SavedProfile) -> ProfileDraft {
    draft_from_profile(profile, &[]).expect("editable profile")
}

fn load_draft_with(profile: &SavedProfile, keys: &[String]) -> ProfileDraft {
    draft_from_profile(profile, keys).expect("editable profile")
}

fn normalized(draft: ProfileDraft) -> NormalizedDraft {
    NormalizedDraft::parse(draft).expect("valid draft")
}

fn saved_profile(existing: Option<&SavedProfile>, draft: ProfileDraft) -> SavedProfile {
    build_profile(existing, normalized(draft)).expect("saved profile")
}

fn test_profile(draft: ProfileDraft) -> SavedProfile {
    build_test_profile(draft).expect("test profile")
}

fn save_error(existing: Option<&SavedProfile>, draft: ProfileDraft) -> String {
    build_profile(existing, normalized(draft)).expect_err("save must be rejected")
}

fn validation_error(draft: ProfileDraft) -> ValidationError {
    NormalizedDraft::parse(draft).expect_err("draft must be rejected")
}

fn with_database(test: impl FnOnce(&Connection) -> Result<(), String>) {
    let database = Database::open_in_memory().expect("open in-memory database");
    database
        .write(|connection| test(connection))
        .expect("database test");
}

/// Mirrors the group filing the core profile service performs on save: a path
/// is resolved in the same transaction that writes the profile.
fn write_profile(
    connection: &Connection,
    mut profile: SavedProfile,
) -> Result<SavedProfile, String> {
    if let Some(path) = profile.group_path.take() {
        profile.group_id = resolve_path(connection, &path)?;
    }
    upsert_profile(connection, &profile)?;
    Ok(profile)
}

fn uuid_like(id: &str) -> bool {
    let lengths = [8, 4, 4, 4, 12];
    let parts: Vec<&str> = id.split('-').collect();
    parts.len() == lengths.len()
        && parts
            .iter()
            .zip(lengths)
            .all(|(part, length)| part.len() == length)
        && id
            .chars()
            .all(|character| character.is_ascii_hexdigit() || character == '-')
}

type DraftChange = fn(&mut ProfileDraft);

fn jump_with(profile_id: &str, host: &str) -> SavedJumpHost {
    SavedJumpHost {
        host: host.to_string(),
        port: 22,
        username: "hop".to_string(),
        auth_method: "password".to_string(),
        private_key_path: None,
        private_key_passphrase: Some("hop-secret".to_string()),
        certificate_path: None,
        password: Some("hop-password".to_string()),
        profile_id: Some(profile_id.to_string()),
    }
}

#[test]
fn the_default_form_is_password_on_port_22() {
    let draft = ProfileDraft::default();
    assert_eq!(draft.id, None);
    assert_eq!(draft.port, "22");
    assert_eq!(draft.auth, AuthKind::Password);
    assert!(draft.name.is_empty());
    assert!(draft.host.is_empty());
    assert!(draft.username.is_empty());
    assert!(draft.key_path.is_empty());
    assert!(draft.key_passphrase.is_empty());
    assert!(draft.certificate_path.is_empty());
    assert!(draft.password.is_empty());
    assert!(!draft.remember_password);
    assert!(!draft.saved_password_available);
    assert!(!draft.ignore_saved_password);
    assert!(!draft.agent_forward);
    assert!(draft.sudo_autofill);
    assert!(draft.sudo_password.is_empty());
    assert!(!draft.clear_sudo_password);
    assert!(!draft.saved_sudo_password_available);
    assert!(!draft.use_jump_host);
    assert!(draft.jump_hosts.is_empty());
    assert_eq!(draft.proxy, ProxyChoice::Default);
    assert_eq!(draft.keepalive_interval_secs, "15");
    assert_eq!(draft.keepalive_count_max, "3");
    assert_eq!(draft.encoding, "utf-8");
    assert!(draft.terminal_theme.is_empty());
    assert_eq!(draft.highlight_set, "default");
    assert!(draft.login_script.is_empty());
    assert_eq!(draft.ssh_shell_integration, None);
    assert_eq!(draft.session_log, None);
    assert_eq!(draft.sftp_start_directory, None);
    assert_eq!(draft.tab_icon, None);
    assert!(draft.group_path.is_empty());
    assert!(!draft.group_changed);
}

#[test]
fn a_jump_host_defaults_to_port_22_and_a_fresh_row_id() {
    let first = JumpHostDraft::default();
    let second = JumpHostDraft::default();
    assert_eq!(first, second, "defaults must be deterministic");
    assert!(first.id.is_empty());
    assert_eq!(first.port, "22");
    assert_eq!(first.auth, AuthKind::Password);

    let one = JumpHostDraft::new_with_id();
    let two = JumpHostDraft::new_with_id();
    assert!(uuid_like(&one.id));
    assert!(uuid_like(&two.id));
    assert_ne!(one.id, two.id);
    assert_eq!(one.port, "22");
}

#[test]
fn a_new_profile_gets_a_real_id_and_never_a_saved_password() {
    let first = saved_profile(None, base_draft(None));
    let second = saved_profile(None, base_draft(None));
    assert!(uuid_like(&first.id));
    assert!(uuid_like(&second.id));
    assert_ne!(first.id, second.id);
    assert_eq!(first.connection_type, "ssh");
    assert_eq!(first.auth_method.as_deref(), Some("password"));
    assert_eq!(first.keepalive_interval_secs, 15);
    assert_eq!(first.keepalive_count_max, 3);
    assert_eq!(first.use_jump_host, Some(false));
    assert!(!first.remember_password);
    assert!(!first.ignore_saved_password);
    assert!(first.sudo_autofill);
    assert!(first.password.is_none());
    assert!(first.sudo_password.is_none());
    assert!(first.private_key_passphrase.is_none());
    assert!(first.group_id.is_none());
    assert!(first.group_path.is_none());
}

#[test]
fn a_draft_without_an_id_creates_a_new_profile_instead_of_reusing_one() {
    let existing = profile();
    let created = saved_profile(Some(&existing), base_draft(None));
    assert_ne!(created.id, existing.id);
    assert_eq!(created.name, existing.name);
    assert!(created.group_id.is_none());
    assert!(created.jump_hosts.is_empty());
}

#[test]
fn loading_reads_the_editable_fields_without_a_secret() {
    let mut value = profile_json("profile-1");
    value.as_object_mut().expect("object").remove("auth_method");
    value.as_object_mut().expect("object").remove("port");
    let profile: SavedProfile = serde_json::from_value(value).expect("profile");

    let draft = load_draft(&profile);

    assert_eq!(draft.id.as_deref(), Some("profile-1"));
    assert_eq!(draft.name, "Prod database");
    assert_eq!(draft.host, "db.internal");
    assert_eq!(draft.port, "22");
    assert_eq!(draft.username, "deploy");
    assert_eq!(draft.auth, AuthKind::Password);
    assert!(draft.key_path.is_empty());
    assert!(draft.key_passphrase.is_empty());
    assert!(draft.password.is_empty());
    assert!(draft.sudo_password.is_empty());
    assert_eq!(draft.keepalive_interval_secs, "30");
    assert_eq!(draft.keepalive_count_max, "5");
    assert_eq!(draft.encoding, "gbk");
    assert_eq!(draft.terminal_theme, "Solarized Dark");
    assert_eq!(draft.highlight_set, "warnings");
    assert_eq!(draft.login_script, "uptime");
    assert_eq!(draft.ssh_shell_integration, Some(true));
    assert_eq!(draft.session_log.as_deref(), Some("always"));
    assert_eq!(draft.sftp_start_directory.as_deref(), Some("home"));
    assert_eq!(
        draft.proxy,
        ProxyChoice::Server {
            id: "proxy-1".to_string()
        }
    );
    assert_eq!(
        draft
            .tab_icon
            .as_ref()
            .and_then(|icon| icon.icon.as_deref()),
        Some("distro:arch")
    );
    assert!(draft.remember_password, "the stored last choice is on");
    assert!(!draft.saved_password_available);
    assert!(!draft.saved_sudo_password_available);
    assert!(draft.use_jump_host);
    assert_eq!(draft.jump_hosts.len(), 1);
    assert_eq!(draft.jump_hosts[0].id, "jump-1");
    assert_eq!(draft.jump_hosts[0].host, "bastion.internal");
    assert_eq!(draft.jump_hosts[0].port, "2200");
    assert_eq!(draft.jump_hosts[0].auth, AuthKind::Password);
    assert!(draft.jump_hosts[0].password.is_empty());
    assert!(draft.jump_hosts[0].key_passphrase.is_empty());
}

#[test]
fn loading_supports_every_sign_in_method() {
    let cases = [
        ("password", AuthKind::Password),
        ("key", AuthKind::Key),
        ("agent", AuthKind::Agent),
        ("interactive", AuthKind::Interactive),
    ];
    for (method, auth) in cases {
        let mut value = profile_json("profile-1");
        value["auth_method"] = json!(method);
        if auth == AuthKind::Key {
            value["private_key_path"] = json!("/keys/id_ed25519");
            value["certificate_path"] = json!("/keys/id_ed25519-cert.pub");
        }
        let profile: SavedProfile = serde_json::from_value(value).expect("profile fixture");
        let draft = load_draft(&profile);
        assert_eq!(draft.auth, auth, "{method}");
        if auth == AuthKind::Key {
            assert_eq!(draft.key_path, "/keys/id_ed25519");
            assert_eq!(draft.certificate_path, "/keys/id_ed25519-cert.pub");
        } else {
            assert!(draft.key_path.is_empty(), "{method}");
            assert!(draft.certificate_path.is_empty(), "{method}");
        }
    }
}

#[test]
fn every_sign_in_method_round_trips_through_a_save() {
    let cases = [
        ("password", AuthKind::Password),
        ("key", AuthKind::Key),
        ("agent", AuthKind::Agent),
        ("interactive", AuthKind::Interactive),
    ];
    for (method, auth) in cases {
        let mut draft = base_draft(None);
        draft.auth = auth;
        if auth == AuthKind::Key {
            draft.key_path = "/keys/id_ed25519".to_string();
        }
        let saved = saved_profile(None, draft);
        assert_eq!(saved.auth_method.as_deref(), Some(method));
        assert_eq!(load_draft(&saved).auth, auth);
    }
}

#[test]
fn jump_host_auth_methods_load_with_a_password_fallback() {
    let methods = ["key", "agent", "interactive", "auto", ""];
    let mut profile = profile();
    profile.jump_hosts = methods
        .iter()
        .enumerate()
        .map(|(index, method)| SavedJumpHost {
            auth_method: method.to_string(),
            ..jump_with("", &format!("hop-{index}"))
        })
        .collect();

    let draft = load_draft(&profile);
    let auths: Vec<AuthKind> = draft.jump_hosts.iter().map(|hop| hop.auth).collect();
    assert_eq!(
        auths,
        vec![
            AuthKind::Key,
            AuthKind::Agent,
            AuthKind::Interactive,
            AuthKind::Password,
            AuthKind::Password,
        ]
    );
}

#[test]
fn a_password_profile_never_shows_a_hidden_key_path_or_certificate() {
    let mut value = profile_json("profile-1");
    value["private_key_path"] = json!("/keys/stale");
    value["certificate_path"] = json!("/keys/stale-cert.pub");
    let profile: SavedProfile = serde_json::from_value(value).expect("profile");
    let draft = load_draft(&profile);
    assert_eq!(draft.auth, AuthKind::Password);
    assert!(draft.key_path.is_empty());
    assert!(draft.certificate_path.is_empty());
}

#[test]
fn unsupported_authentication_is_rejected_instead_of_downgraded() {
    for method in ["auto", ""] {
        let mut value = profile_json("profile-1");
        value["auth_method"] = json!(method);
        let profile: SavedProfile = serde_json::from_value(value).expect("profile fixture");

        let load_error =
            draft_from_profile(&profile, &[]).expect_err("load must reject the method");
        assert!(load_error.contains("cannot edit"), "{method}: {load_error}");
        let error = save_error(Some(&profile), base_draft(Some("profile-1")));
        assert!(error.contains("cannot edit"), "{method}: {error}");
    }
}

#[test]
fn a_non_ssh_profile_is_not_overwritten_and_a_missing_id_is_not_resurrected() {
    let database = Database::open_in_memory().expect("open in-memory database");
    database
        .write(|connection| {
            let mut value = profile_json("local-1");
            value["connection_type"] = json!("terminal");
            let local: SavedProfile = serde_json::from_value(value).expect("local profile");
            upsert_profile(connection, &local)?;

            let error = save_error(Some(&local), base_draft(Some("local-1")));
            assert_eq!(error, super::ERR_NOT_EDITABLE);
            let stored = get_profile(connection, "local-1")?.expect("local profile");
            assert_eq!(stored.connection_type, "terminal");

            let error = save_error(None, base_draft(Some("missing")));
            assert!(error.contains("no longer exists"), "{error}");
            assert!(get_profile(connection, "missing")?.is_none());
            Ok(())
        })
        .expect("database checks");
}

#[test]
fn saving_a_remembered_password_writes_it_only_for_password_auth() {
    let mut remembered = base_draft(None);
    remembered.remember_password = true;
    remembered.password = "hunter2".to_string();
    let saved = saved_profile(None, remembered);
    assert_eq!(saved.password.as_deref(), Some("hunter2"));
    assert!(saved.remember_password);

    let mut not_remembered = base_draft(None);
    not_remembered.password = "hunter2".to_string();
    let saved = saved_profile(None, not_remembered);
    assert!(saved.password.is_none());
    assert!(!saved.remember_password);

    for auth in [AuthKind::Key, AuthKind::Agent, AuthKind::Interactive] {
        let mut value = base_draft(None);
        value.auth = auth;
        value.remember_password = true;
        value.password = "hunter2".to_string();
        if auth == AuthKind::Key {
            value.key_path = "/keys/id".to_string();
        }
        let saved = saved_profile(None, value);
        assert!(saved.password.is_none(), "{auth:?}");
        assert!(!saved.remember_password, "{auth:?}");
    }

    let mut empty_password = base_draft(None);
    empty_password.remember_password = true;
    let saved = saved_profile(None, empty_password);
    assert!(saved.password.is_none());
}

#[test]
fn loading_never_reads_a_password_back_and_reports_what_is_stored() {
    let profile = profile();
    assert_eq!(profile.password.as_deref(), Some("stored-secret"));

    let without = load_draft(&profile);
    assert!(without.password.is_empty());
    assert!(!without.saved_password_available);
    assert!(without.remember_password, "the stored last choice");

    let by_id = load_draft_with(&profile, std::slice::from_ref(&profile.id));
    assert!(by_id.saved_password_available);
    assert!(by_id.remember_password);
    assert!(by_id.password.is_empty());

    let by_name = load_draft_with(&profile, std::slice::from_ref(&profile.name));
    assert!(by_name.saved_password_available);

    let mut unremembered = profile.clone();
    unremembered.remember_password = false;
    let draft = load_draft_with(&unremembered, std::slice::from_ref(&profile.id));
    assert!(draft.remember_password, "a saved key turns remembering on");
    assert!(draft.saved_password_available);

    let key = key_profile();
    let draft = load_draft_with(&key, std::slice::from_ref(&key.id));
    assert_eq!(draft.auth, AuthKind::Key);
    assert!(!draft.remember_password);
    assert!(draft.saved_password_available);
}

#[test]
fn loading_reports_a_saved_sudo_password_without_reading_it() {
    let profile = profile();
    let draft = load_draft_with(&profile, &[sudo_secret_key(&profile.id)]);
    assert!(draft.saved_sudo_password_available);
    assert!(draft.sudo_password.is_empty());

    let other = load_draft_with(&profile, &["someone-else:sudo".to_string()]);
    assert!(!other.saved_sudo_password_available);
}

#[test]
fn the_ignore_saved_password_flag_follows_the_tauri_rule() {
    let mut use_saved = base_draft(None);
    use_saved.saved_password_available = true;
    use_saved.remember_password = false;
    assert!(saved_profile(None, use_saved).ignore_saved_password);

    let mut remember = base_draft(None);
    remember.saved_password_available = true;
    remember.remember_password = true;
    assert!(!saved_profile(None, remember).ignore_saved_password);

    let mut typed = base_draft(None);
    typed.saved_password_available = true;
    typed.remember_password = false;
    typed.password = "new-secret".to_string();
    assert!(!saved_profile(None, typed).ignore_saved_password);

    let mut explicit = base_draft(None);
    explicit.ignore_saved_password = true;
    assert!(saved_profile(None, explicit).ignore_saved_password);

    let mut key = key_draft(None);
    key.saved_password_available = true;
    assert!(!saved_profile(None, key).ignore_saved_password);
}

#[test]
fn the_test_profile_ignores_the_saved_password_by_the_same_rule() {
    let mut draft = base_draft(None);
    draft.saved_password_available = true;
    draft.remember_password = false;
    assert!(test_profile(draft.clone()).ignore_saved_password);

    let mut explicit = draft.clone();
    explicit.ignore_saved_password = true;
    explicit.remember_password = true;
    assert!(test_profile(explicit).ignore_saved_password);

    let mut typed = draft;
    typed.password = "typed-secret".to_string();
    assert!(!test_profile(typed).ignore_saved_password);
}

#[test]
fn changing_the_endpoint_turns_off_the_stored_credentials() {
    // A hop that logs in as a saved connection has no password of its own, so
    // only the target's credentials are at stake here.
    let mut existing = profile();
    existing.jump_hosts = vec![jump_with("saved-hop", "bastion.internal")];
    let changes: [(&str, DraftChange); 3] = [
        ("host", |draft| draft.host = "other.internal".to_string()),
        ("port", |draft| draft.port = "2200".to_string()),
        ("username", |draft| draft.username = "release".to_string()),
    ];
    for (field, change) in changes {
        let mut edited = load_draft(&existing);
        change(&mut edited);
        let saved = saved_profile(Some(&existing), edited);

        assert!(!saved.remember_password, "{field}");
        assert!(saved.ignore_saved_password, "{field}");
        assert!(saved.clear_sudo_password, "{field}");
        assert!(saved.password.is_none(), "{field}");
        assert!(saved.sudo_password.is_none(), "{field}");
        assert_eq!(saved.group_id.as_deref(), Some("ops"), "{field}");
        assert_eq!(saved.jump_hosts.len(), 1, "{field}");
    }
}

#[test]
fn changing_the_endpoint_keeps_a_manual_hop_password() {
    let existing = profile();
    let mut edited = load_draft(&existing);
    edited.host = "other.internal".to_string();
    let mut hop = edited.jump_hosts[0].clone();
    hop.password = "next-hop".to_string();
    edited.jump_hosts = vec![hop];

    let saved = saved_profile(Some(&existing), edited);

    assert!(
        saved.remember_password,
        "the hop still needs a remembered password"
    );
    assert!(
        saved.password.is_none(),
        "the old endpoint's password must not move to the new one"
    );
    assert!(saved.ignore_saved_password);
    assert_eq!(saved.jump_hosts[0].password.as_deref(), Some("next-hop"));
}

#[test]
fn a_key_profile_remembers_a_manual_password_hop() {
    let mut existing = key_profile();
    existing.remember_password = false;
    existing.jump_hosts = Vec::new();

    let mut draft = load_draft(&existing);
    assert_eq!(draft.auth, AuthKind::Key);
    assert!(!draft.remember_password);
    draft.remember_password = true;
    draft.use_jump_host = true;
    let mut hop = jump("bastion.internal", "22", "hop");
    hop.password = "hop-secret".to_string();
    draft.jump_hosts = vec![hop];

    let saved = saved_profile(Some(&existing), draft);

    assert!(
        saved.remember_password,
        "the hop's password needs remembering under a key login"
    );
    assert_eq!(saved.jump_hosts[0].password.as_deref(), Some("hop-secret"));
    assert!(
        saved.password.is_none(),
        "a key login stores no login password"
    );
}

#[test]
fn loading_reports_a_saved_jump_host_password() {
    let mut profile = key_profile();
    profile.name = "Bastion profile".to_string();
    profile.remember_password = false;
    profile.jump_hosts = vec![SavedJumpHost {
        profile_id: None,
        ..jump_with("", "bastion.internal")
    }];

    let by_id = jump_host_identity_secret_key(
        Some(profile.id.as_str()),
        profile.name.as_str(),
        "bastion.internal",
        22,
        "hop",
    );
    let draft = load_draft_with(&profile, std::slice::from_ref(&by_id));
    assert!(draft.jump_hosts[0].saved_password_available);
    assert!(
        draft.remember_password,
        "a saved hop password must stay used under a key login"
    );
    assert!(draft.jump_hosts[0].password.is_empty());

    // Older saves keyed the hop by the profile name; loading still finds it.
    let by_name =
        jump_host_identity_secret_key(None, profile.name.as_str(), "bastion.internal", 22, "hop");
    let legacy = load_draft_with(&profile, std::slice::from_ref(&by_name));
    assert!(legacy.jump_hosts[0].saved_password_available);
    assert!(legacy.remember_password);

    let unrelated = load_draft_with(
        &profile,
        &["someone-else:jump:bastion.internal:22:hop".to_string()],
    );
    assert!(!unrelated.jump_hosts[0].saved_password_available);
    assert!(!unrelated.remember_password);

    // A hop that logs in as a saved connection keeps no password of its own.
    let mut referenced = profile.clone();
    referenced.jump_hosts = vec![SavedJumpHost {
        profile_id: Some("saved-hop".to_string()),
        ..jump_with("saved-hop", "bastion.internal")
    }];
    let draft = load_draft_with(&referenced, std::slice::from_ref(&by_id));
    assert!(!draft.jump_hosts[0].saved_password_available);
}

#[test]
fn changing_the_endpoint_with_a_new_password_still_remembers_it() {
    let existing = profile();
    let mut edited = load_draft(&existing);
    edited.host = "other.internal".to_string();
    edited.password = "new-secret".to_string();
    edited.remember_password = true;
    edited.sudo_autofill = true;
    edited.sudo_password = "new-sudo".to_string();

    let saved = saved_profile(Some(&existing), edited);

    assert!(saved.remember_password);
    assert_eq!(saved.password.as_deref(), Some("new-secret"));
    assert!(!saved.clear_sudo_password);
    assert_eq!(saved.sudo_password.as_deref(), Some("new-sudo"));
}

#[test]
fn renaming_alone_keeps_the_stored_credential_settings() {
    let mut existing = profile();
    existing.ignore_saved_password = true;
    let mut edited = load_draft(&existing);
    edited.name = "Renamed database".to_string();
    let saved = saved_profile(Some(&existing), edited);
    assert!(saved.remember_password);
    assert!(saved.ignore_saved_password);
    assert!(!saved.clear_sudo_password);
}

#[test]
fn the_certificate_is_stored_only_with_a_key_and_when_non_empty() {
    let existing = key_profile();
    let draft = load_draft(&existing);
    let saved = saved_profile(Some(&existing), draft.clone());
    assert_eq!(saved.auth_method.as_deref(), Some("key"));
    assert_eq!(saved.private_key_path.as_deref(), Some("/keys/id_ed25519"));
    assert_eq!(
        saved.certificate_path.as_deref(),
        Some("/keys/id_ed25519-cert.pub")
    );

    let mut cleared = draft.clone();
    cleared.certificate_path.clear();
    assert!(
        saved_profile(Some(&existing), cleared)
            .certificate_path
            .is_none()
    );

    let mut password = draft;
    password.auth = AuthKind::Password;
    password.certificate_path = "/keys/stale-cert.pub".to_string();
    let saved = saved_profile(Some(&existing), password);
    assert_eq!(saved.auth_method.as_deref(), Some("password"));
    assert!(saved.private_key_path.is_none());
    assert!(saved.certificate_path.is_none());
    assert!(!saved.remember_password);
}

#[test]
fn a_multiline_certificate_is_rejected_only_for_key_auth() {
    let mut key = key_draft(None);
    key.certificate_path = "/keys/cert\nother".to_string();
    let error = validation_error(key);
    assert_eq!(error.field, DraftField::CertificatePath);
    assert!(error.message.contains("one line"));

    let mut password = base_draft(None);
    password.certificate_path = "/keys/cert\nother".to_string();
    assert!(NormalizedDraft::parse(password).is_ok());
}

#[test]
fn agent_forward_round_trips() {
    let existing = profile();
    let mut draft = load_draft(&existing);
    assert!(draft.agent_forward);
    draft.agent_forward = false;
    assert!(!saved_profile(Some(&existing), draft.clone()).agent_forward);

    draft.agent_forward = true;
    assert!(saved_profile(Some(&existing), draft).agent_forward);
}

#[test]
fn key_passphrases_reach_the_test_profile_but_never_the_stored_one() {
    let mut draft = key_draft(None);
    draft.key_passphrase = "secret-prefix".to_string();
    let test = test_profile(draft.clone());
    assert_eq!(
        test.private_key_passphrase.as_deref(),
        Some("secret-prefix")
    );

    let saved = saved_profile(None, draft);
    assert!(saved.private_key_passphrase.is_none());
}

#[test]
fn the_sudo_password_is_kept_only_while_autofill_is_on_and_not_cleared() {
    let mut draft = base_draft(None);
    draft.sudo_password = "sudo-secret".to_string();
    assert_eq!(
        saved_profile(None, draft.clone()).sudo_password.as_deref(),
        Some("sudo-secret")
    );

    let mut off = draft.clone();
    off.sudo_autofill = false;
    assert!(saved_profile(None, off).sudo_password.is_none());

    let mut cleared = draft.clone();
    cleared.clear_sudo_password = true;
    let saved = saved_profile(None, cleared);
    assert!(saved.sudo_password.is_none());
    assert!(saved.clear_sudo_password);

    let mut empty = draft;
    empty.sudo_password.clear();
    let saved = saved_profile(None, empty);
    assert!(saved.sudo_password.is_none());
    assert!(!saved.clear_sudo_password);
}

#[test]
fn build_test_profile_carries_typed_secrets_without_remembering_them() {
    let mut password = base_draft(None);
    password.password = "hunter2".to_string();
    password.remember_password = false;
    let test = test_profile(password);
    assert_eq!(test.password.as_deref(), Some("hunter2"));
    assert!(!test.remember_password);

    let mut key = key_draft(Some("key-1"));
    key.key_passphrase = "prefix".to_string();
    key.certificate_path = "/keys/cert.pub".to_string();
    let test = test_profile(key);
    assert_eq!(test.id, "key-1");
    assert_eq!(test.auth_method.as_deref(), Some("key"));
    assert_eq!(test.private_key_path.as_deref(), Some("/keys/id_ed25519"));
    assert_eq!(test.private_key_passphrase.as_deref(), Some("prefix"));
    assert_eq!(test.certificate_path.as_deref(), Some("/keys/cert.pub"));

    for auth in [AuthKind::Agent, AuthKind::Interactive] {
        let mut value = base_draft(None);
        value.auth = auth;
        value.password = "typed".to_string();
        let test = test_profile(value);
        assert_eq!(test.auth_method.as_deref(), Some(auth.as_str()));
        assert!(test.password.is_none(), "{auth:?}");
    }

    let new = test_profile(base_draft(None));
    assert!(uuid_like(&new.id));
}

#[test]
fn jump_hosts_load_with_stable_ids_and_without_secrets() {
    let mut profile = profile();
    profile.jump_hosts = vec![
        jump_with("profile-2", "bastion.internal"),
        SavedJumpHost {
            auth_method: "key".to_string(),
            private_key_path: Some("/keys/hop".to_string()),
            certificate_path: Some("/keys/hop-cert.pub".to_string()),
            ..jump_with("profile-3", "inner.internal")
        },
    ];

    let draft = load_draft(&profile);

    assert!(draft.use_jump_host);
    assert_eq!(draft.jump_hosts.len(), 2);
    assert_eq!(draft.jump_hosts[0].id, "jump-1");
    assert_eq!(draft.jump_hosts[0].profile_id, "profile-2");
    assert!(draft.jump_hosts[0].password.is_empty());
    assert!(draft.jump_hosts[0].key_passphrase.is_empty());
    assert_eq!(draft.jump_hosts[1].id, "jump-2");
    assert_eq!(draft.jump_hosts[1].auth, AuthKind::Key);
    assert_eq!(draft.jump_hosts[1].key_path, "/keys/hop");
    assert_eq!(draft.jump_hosts[1].certificate_path, "/keys/hop-cert.pub");
    assert!(draft.jump_hosts[1].password.is_empty());
    assert!(draft.jump_hosts[1].key_passphrase.is_empty());
}

#[test]
fn an_enabled_chain_needs_at_least_one_hop() {
    let mut draft = base_draft(None);
    draft.use_jump_host = true;
    assert!(draft.jump_hosts.is_empty());
    let error = validation_error(draft);
    assert_eq!(error.field, DraftField::JumpHosts);
    assert!(error.message.contains("At least one jump host"));
}

#[test]
fn a_manual_hop_validates_host_user_port_and_key_fields() {
    let mut missing_host = base_draft(None);
    missing_host.use_jump_host = true;
    missing_host.jump_hosts = vec![jump("   ", "22", "hop")];
    let error = validation_error(missing_host);
    assert_eq!(
        error.field,
        DraftField::JumpHost {
            index: 0,
            field: JumpHostErrorField::Host
        }
    );

    let mut missing_user = base_draft(None);
    missing_user.use_jump_host = true;
    missing_user.jump_hosts = vec![jump("bastion.internal", "22", "  ")];
    let error = validation_error(missing_user);
    assert_eq!(
        error.field,
        DraftField::JumpHost {
            index: 0,
            field: JumpHostErrorField::Username
        }
    );

    let mut bad_port = base_draft(None);
    bad_port.use_jump_host = true;
    bad_port.jump_hosts = vec![jump("bastion.internal", "70000", "hop")];
    let error = validation_error(bad_port);
    assert_eq!(
        error.field,
        DraftField::JumpHost {
            index: 0,
            field: JumpHostErrorField::Port
        }
    );

    let mut key_without_path = base_draft(None);
    key_without_path.use_jump_host = true;
    let mut hop = jump("bastion.internal", "22", "hop");
    hop.auth = AuthKind::Key;
    key_without_path.jump_hosts = vec![hop];
    let error = validation_error(key_without_path);
    assert_eq!(
        error.field,
        DraftField::JumpHost {
            index: 0,
            field: JumpHostErrorField::KeyPath
        }
    );

    let mut bad_certificate = base_draft(None);
    bad_certificate.use_jump_host = true;
    let mut hop = jump("bastion.internal", "22", "hop");
    hop.auth = AuthKind::Key;
    hop.key_path = "/keys/hop".to_string();
    hop.certificate_path = "/keys/cert\nother".to_string();
    bad_certificate.jump_hosts = vec![hop];
    let error = validation_error(bad_certificate);
    assert_eq!(
        error.field,
        DraftField::JumpHost {
            index: 0,
            field: JumpHostErrorField::CertificatePath
        }
    );
}

#[test]
fn a_hop_that_names_a_saved_profile_skips_the_manual_rules() {
    let mut draft = base_draft(None);
    draft.use_jump_host = true;
    let mut hop = jump("   ", "not-a-port", "  ");
    hop.profile_id = "saved-hop".to_string();
    draft.jump_hosts = vec![hop];

    assert!(validate_draft(&draft).is_ok());
    assert!(NormalizedDraft::parse(draft).is_ok());
}

#[test]
fn a_hop_cannot_reference_the_connection_being_edited() {
    let mut draft = base_draft(Some("profile-1"));
    draft.use_jump_host = true;
    let mut hop = jump("bastion.internal", "22", "hop");
    hop.profile_id = "  profile-1  ".to_string();
    draft.jump_hosts = vec![hop];

    let error = validation_error(draft);
    assert_eq!(
        error.field,
        DraftField::JumpHost {
            index: 0,
            field: JumpHostErrorField::ProfileId
        }
    );
}

#[test]
fn a_disabled_chain_is_not_validated() {
    let mut draft = base_draft(None);
    draft.use_jump_host = false;
    let mut hop = jump("   ", "bad", "  ");
    hop.auth = AuthKind::Key;
    draft.jump_hosts = vec![hop];

    assert!(validate_draft(&draft).is_ok());
}

#[test]
fn saving_keeps_a_disabled_chain_and_a_test_leaves_it_out() {
    let mut draft = base_draft(None);
    draft.use_jump_host = false;
    let mut hop = jump("  bastion.internal  ", "not-a-port", "  hop  ");
    hop.auth = AuthKind::Key;
    hop.key_path = "  /keys/hop  ".to_string();
    hop.certificate_path = "  /keys/cert.pub  ".to_string();
    draft.jump_hosts = vec![hop];

    let saved = saved_profile(None, draft.clone());
    assert_eq!(saved.use_jump_host, Some(false));
    assert_eq!(saved.jump_hosts.len(), 1);
    assert_eq!(saved.jump_hosts[0].host, "bastion.internal");
    assert_eq!(saved.jump_hosts[0].port, 22);
    assert_eq!(saved.jump_hosts[0].username, "hop");
    assert_eq!(
        saved.jump_hosts[0].private_key_path.as_deref(),
        Some("/keys/hop")
    );
    assert_eq!(
        saved.jump_hosts[0].certificate_path.as_deref(),
        Some("/keys/cert.pub")
    );

    let test = test_profile(draft);
    assert_eq!(test.use_jump_host, Some(false));
    assert!(test.jump_hosts.is_empty());
}

#[test]
fn a_bracketed_ipv6_hop_is_stored_without_brackets() {
    let mut draft = base_draft(None);
    draft.use_jump_host = true;
    draft.jump_hosts = vec![jump(" [::1] ", "22", "hop")];

    let saved = saved_profile(None, draft.clone());
    assert_eq!(saved.jump_hosts[0].host, "::1");

    let test = test_profile(draft);
    assert_eq!(test.jump_hosts[0].host, "::1");
}

#[test]
fn a_saved_chain_keeps_hop_passwords_only_while_remembered() {
    let mut remembered = base_draft(None);
    remembered.use_jump_host = true;
    remembered.remember_password = true;
    let mut manual = jump("bastion.internal", "22", "hop");
    manual.password = "jump-secret".to_string();
    let mut referenced = jump("inner.internal", "22", "hop");
    referenced.profile_id = "saved-hop".to_string();
    referenced.password = "jump-secret".to_string();
    remembered.jump_hosts = vec![manual, referenced];

    let saved = saved_profile(None, remembered);
    assert_eq!(saved.use_jump_host, Some(true));
    assert_eq!(saved.jump_hosts[0].password.as_deref(), Some("jump-secret"));
    assert!(saved.jump_hosts[1].password.is_none());
    assert!(saved.jump_hosts[1].profile_id.is_some());

    let mut forgotten = base_draft(None);
    forgotten.use_jump_host = true;
    forgotten.remember_password = false;
    let mut manual = jump("bastion.internal", "22", "hop");
    manual.password = "jump-secret".to_string();
    forgotten.jump_hosts = vec![manual];
    assert!(
        saved_profile(None, forgotten).jump_hosts[0]
            .password
            .is_none()
    );
}

#[test]
fn a_test_chain_keeps_the_typed_hop_secrets() {
    let draft = ProfileDraft {
        use_jump_host: true,
        jump_hosts: vec![
            JumpHostDraft {
                password: "jump-secret".to_string(),
                ..jump("bastion.internal", "22", "hop")
            },
            JumpHostDraft {
                auth: AuthKind::Key,
                key_path: "/keys/hop".to_string(),
                key_passphrase: "hop-prefix".to_string(),
                certificate_path: "/keys/hop-cert.pub".to_string(),
                ..jump("inner.internal", "2222", "hop")
            },
        ],
        ..base_draft(None)
    };

    let test = test_profile(draft);
    assert_eq!(test.jump_hosts.len(), 2);
    assert_eq!(test.jump_hosts[0].password.as_deref(), Some("jump-secret"));
    assert_eq!(test.jump_hosts[1].port, 2222);
    assert_eq!(
        test.jump_hosts[1].private_key_passphrase.as_deref(),
        Some("hop-prefix")
    );
    assert_eq!(
        test.jump_hosts[1].certificate_path.as_deref(),
        Some("/keys/hop-cert.pub")
    );
    assert!(test.jump_hosts[1].password.is_none());
}

#[test]
fn proxy_choice_round_trips_through_load_save_and_test() {
    let profile = profile();
    let mut draft = load_draft(&profile);
    assert_eq!(
        draft.proxy,
        ProxyChoice::Server {
            id: "proxy-1".to_string()
        }
    );

    let chosen = ProxyChoice::Direct;
    draft.proxy = chosen.clone();
    assert_eq!(saved_profile(Some(&profile), draft.clone()).proxy, chosen);
    assert_eq!(test_profile(draft).proxy, chosen);

    let mut default = load_draft(&profile);
    default.proxy = ProxyChoice::Default;
    assert_eq!(
        saved_profile(Some(&profile), default.clone()).proxy,
        ProxyChoice::Default
    );
    assert_eq!(test_profile(default).proxy, ProxyChoice::Default);
}

#[test]
fn saved_proxies_are_read_for_the_picker() {
    with_database(|connection| {
        let server = ProxyServer {
            id: "proxy-1".to_string(),
            name: "Office".to_string(),
            kind: ProxyKind::Http,
            host: "proxy.internal".to_string(),
            port: 8080,
            username: None,
            command: None,
        };
        upsert_proxy(connection, &server)?;
        let proxies = list_proxies(connection)?;
        assert_eq!(proxies.len(), 1);
        assert_eq!(proxies[0], server);
        Ok(())
    });
}

#[test]
fn keepalive_fields_fall_back_and_clamp() {
    let intervals = [
        ("", 15_u32),
        ("abc", 15),
        ("0", 15),
        ("-3", 15),
        ("NaN", 15),
        ("inf", 15),
        ("3", 5),
        ("4.4", 5),
        ("5", 5),
        ("30", 30),
        ("3600", 3600),
        ("999999", 3600),
        ("42.6", 43),
    ];
    for (raw, expected) in intervals {
        let mut draft = base_draft(None);
        draft.keepalive_interval_secs = raw.to_string();
        assert_eq!(normalized(draft).keepalive_interval_secs, expected, "{raw}");
    }

    let counts = [
        ("", 3_u32),
        ("abc", 3),
        ("0", 3),
        ("-1", 3),
        ("0.4", 1),
        ("1", 1),
        ("3.6", 4),
        ("100", 100),
        ("200", 100),
    ];
    for (raw, expected) in counts {
        let mut draft = base_draft(None);
        draft.keepalive_count_max = raw.to_string();
        assert_eq!(normalized(draft).keepalive_count_max, expected, "{raw}");
    }
}

#[test]
fn every_offered_encoding_is_normalized_and_utf8_is_omitted() {
    assert_eq!(TERMINAL_ENCODINGS.len(), 10);
    for encoding in TERMINAL_ENCODINGS {
        let mut profile = profile();
        profile.encoding = Some(format!("  {}  ", encoding.to_ascii_uppercase()));
        let draft = load_draft(&profile);
        assert_eq!(draft.encoding, encoding);

        let mut draft = draft;
        draft.name = "Encoded".to_string();
        let saved = saved_profile(Some(&profile), draft.clone());
        if encoding == "utf-8" {
            assert!(saved.encoding.is_none(), "{encoding}");
        } else {
            assert_eq!(saved.encoding.as_deref(), Some(encoding), "{encoding}");
        }
    }

    for value in [None, Some(""), Some("  "), Some("latin-1"), Some("UTF-16")] {
        let mut profile = profile();
        profile.encoding = value.map(str::to_string);
        assert_eq!(load_draft(&profile).encoding, "utf-8", "{value:?}");
    }
}

#[test]
fn the_terminal_theme_and_highlight_set_are_omitted_when_unset() {
    let mut profile = profile();
    profile.terminal_theme = Some("  Solarized  ".to_string());
    profile.highlight_set = Some("  warnings  ".to_string());
    let draft = load_draft(&profile);
    assert_eq!(draft.terminal_theme, "  Solarized  ");
    assert_eq!(draft.highlight_set, "warnings");

    let saved = saved_profile(Some(&profile), draft);
    assert_eq!(saved.terminal_theme.as_deref(), Some("Solarized"));
    assert_eq!(saved.highlight_set.as_deref(), Some("warnings"));

    let mut blank = base_draft(None);
    blank.terminal_theme = "   ".to_string();
    blank.highlight_set = "default".to_string();
    let saved = saved_profile(None, blank);
    assert!(saved.terminal_theme.is_none());
    assert!(saved.highlight_set.is_none());

    let mut off = base_draft(None);
    off.highlight_set = "  off  ".to_string();
    assert_eq!(
        saved_profile(None, off).highlight_set.as_deref(),
        Some("off")
    );

    let mut stored_default = profile;
    stored_default.highlight_set = None;
    assert_eq!(load_draft(&stored_default).highlight_set, "default");
    stored_default.highlight_set = Some("   ".to_string());
    assert_eq!(load_draft(&stored_default).highlight_set, "default");
}

#[test]
fn the_login_script_is_kept_verbatim_and_blank_clears_it() {
    let script = "  cd /srv\n  uptime  ";
    let mut draft = base_draft(None);
    draft.login_script = script.to_string();
    assert_eq!(
        saved_profile(None, draft.clone()).login_script.as_deref(),
        Some(script)
    );

    let mut blank = draft.clone();
    blank.login_script = "   ".to_string();
    assert!(saved_profile(None, blank).login_script.is_none());

    let mut profile = profile();
    profile.login_script = Some(script.to_string());
    assert_eq!(load_draft(&profile).login_script, script);
}

#[test]
fn session_options_round_trip_and_unknown_values_follow_the_defaults() {
    let mut draft = base_draft(None);
    draft.ssh_shell_integration = Some(true);
    draft.session_log = Some("  ALWAYS ".to_string());
    draft.sftp_start_directory = Some(" HOME ".to_string());
    let saved = saved_profile(None, draft);
    assert_eq!(saved.ssh_shell_integration, Some(true));
    assert_eq!(saved.session_log.as_deref(), Some("always"));
    assert_eq!(saved.sftp_start_directory.as_deref(), Some("home"));

    let mut off = ProfileDraft {
        ssh_shell_integration: Some(false),
        session_log: Some("Never".to_string()),
        sftp_start_directory: Some("terminal".to_string()),
        ..base_draft(None)
    };
    off.name = "Off".to_string();
    let saved = saved_profile(None, off);
    assert_eq!(saved.ssh_shell_integration, Some(false));
    assert_eq!(saved.session_log.as_deref(), Some("never"));
    assert_eq!(saved.sftp_start_directory.as_deref(), Some("terminal"));

    let mut unknown = base_draft(None);
    unknown.session_log = Some("sometimes".to_string());
    unknown.sftp_start_directory = Some("elsewhere".to_string());
    let saved = saved_profile(None, unknown);
    assert!(saved.session_log.is_none());
    assert!(saved.sftp_start_directory.is_none());

    let mut profile = profile();
    profile.session_log = Some(" SOMETIMES ".to_string());
    profile.sftp_start_directory = Some(" Elsewhere ".to_string());
    let loaded = load_draft(&profile);
    assert_eq!(loaded.session_log, None);
    assert_eq!(loaded.sftp_start_directory, None);
    assert_eq!(loaded.ssh_shell_integration, Some(true));
}

#[test]
fn the_tab_icon_round_trips_as_is() {
    let style = TabIconStyle {
        icon: Some("distro:ubuntu".to_string()),
        color: Some("#e95420".to_string()),
    };
    let mut draft = base_draft(None);
    draft.tab_icon = Some(style.clone());
    assert_eq!(saved_profile(None, draft).tab_icon, Some(style.clone()));

    let mut profile = profile();
    profile.tab_icon = Some(style.clone());
    assert_eq!(load_draft(&profile).tab_icon, Some(style));
}

#[test]
fn the_form_is_trimmed_and_an_empty_name_falls_back_to_the_endpoint() {
    let mut edited = base_draft(None);
    edited.name = "  Lab  ".to_string();
    edited.host = "  [::1]  ".to_string();
    edited.port = " 2222 ".to_string();
    edited.username = " deploy ".to_string();
    edited.auth = AuthKind::Key;
    edited.key_path = "  /keys/id_ed25519  ".to_string();
    let saved = saved_profile(None, edited);
    assert_eq!(saved.name, "Lab");
    assert_eq!(saved.host.as_deref(), Some("::1"));
    assert_eq!(saved.port, Some(2222));
    assert_eq!(saved.username.as_deref(), Some("deploy"));
    assert_eq!(saved.private_key_path.as_deref(), Some("/keys/id_ed25519"));

    let mut blank_name = base_draft(None);
    blank_name.name = "   ".to_string();
    blank_name.host = " lab.internal ".to_string();
    blank_name.username = " root ".to_string();
    let saved = saved_profile(None, blank_name);
    assert_eq!(saved.name, "root@lab.internal");
}

#[test]
fn hosts_users_ports_and_key_paths_are_validated_with_actionable_errors() {
    let mut empty_host = base_draft(None);
    empty_host.host = "   ".to_string();
    let error = validation_error(empty_host);
    assert_eq!(error.field, DraftField::Host);
    assert!(error.message.contains("host name"));

    let mut spaced_host = base_draft(None);
    spaced_host.host = "two words".to_string();
    assert!(validation_error(spaced_host).message.contains("spaces"));

    let mut user_in_host = base_draft(None);
    user_in_host.host = "root@db.internal".to_string();
    assert!(
        validation_error(user_in_host)
            .message
            .contains("without a user name")
    );

    let mut port_in_host = base_draft(None);
    port_in_host.host = "[::1]:22".to_string();
    assert!(validation_error(port_in_host).message.contains("host name"));

    let mut empty_user = base_draft(None);
    empty_user.username = "  ".to_string();
    let error = validation_error(empty_user);
    assert_eq!(error.field, DraftField::Username);
    assert!(error.message.contains("user name"));

    let mut spaced_user = base_draft(None);
    spaced_user.username = "two words".to_string();
    assert!(validation_error(spaced_user).message.contains("spaces"));

    for port in ["", "0", "65536", "abc", "-1"] {
        let mut bad_port = base_draft(None);
        bad_port.port = port.to_string();
        let error = validation_error(bad_port);
        assert_eq!(error.field, DraftField::Port, "{port}");
        assert!(error.message.contains("port"), "{port}");
    }

    let mut missing_key = key_draft(None);
    missing_key.key_path = "   ".to_string();
    let error = validation_error(missing_key);
    assert_eq!(error.field, DraftField::KeyPath);
    assert!(error.message.contains("private key"));

    let mut multiline_key = key_draft(None);
    multiline_key.key_path = "/keys/id\nother".to_string();
    assert!(validation_error(multiline_key).message.contains("one line"));
}

#[test]
fn validate_draft_reports_the_same_structured_error() {
    let mut draft = base_draft(None);
    draft.port = "0".to_string();
    let error = validate_draft(&draft).expect_err("invalid port");
    assert_eq!(error.field, DraftField::Port);
    assert_eq!(String::from(error.clone()), error.message);
    assert_eq!(error.to_string(), error.message);
}

#[test]
fn a_duplicate_name_in_the_root_group_is_rejected() {
    with_database(|connection| {
        let mut existing = profile();
        existing.id = "first".to_string();
        existing.name = "Prod".to_string();
        existing.group_id = None;
        upsert_profile(connection, &existing)?;

        let mut draft = base_draft(None);
        draft.name = "Prod".to_string();
        let error = ensure_unique_name(connection, None, &normalized(draft)).expect_err("taken");
        assert!(error.contains("already exists"), "{error}");

        let mut other = base_draft(None);
        other.name = "Staging".to_string();
        assert!(ensure_unique_name(connection, None, &normalized(other)).is_ok());
        Ok(())
    });
}

#[test]
fn a_duplicate_name_is_compared_within_the_normalized_group_path() {
    with_database(|connection| {
        let prod = create_group(connection, "Prod", None)?;
        let web = create_group(connection, "Web", Some(&prod.id))?;
        let mut existing = profile();
        existing.id = "first".to_string();
        existing.name = "Prod".to_string();
        existing.group_id = Some(web.id.clone());
        upsert_profile(connection, &existing)?;

        let mut nested = grouped_draft(" Prod /Web/ ");
        nested.name = "Prod".to_string();
        let error = ensure_unique_name(connection, None, &normalized(nested)).expect_err("taken");
        assert!(error.contains("already exists"), "{error}");

        let mut root = grouped_draft("");
        root.name = "Prod".to_string();
        assert!(ensure_unique_name(connection, None, &normalized(root)).is_ok());
        Ok(())
    });
}

#[test]
fn a_duplicate_name_may_be_reused_in_another_group() {
    with_database(|connection| {
        let prod = create_group(connection, "Prod", None)?;
        let dev = create_group(connection, "Dev", None)?;
        let mut existing = profile();
        existing.id = "first".to_string();
        existing.name = "Prod".to_string();
        existing.group_id = Some(prod.id);
        upsert_profile(connection, &existing)?;

        let mut draft = grouped_draft("Dev");
        draft.name = "Prod".to_string();
        assert!(ensure_unique_name(connection, None, &normalized(draft)).is_ok());
        assert!(
            group_paths(&list_groups(connection)?)
                .values()
                .any(|path| path == "Dev")
        );
        assert!(dev.parent_id.is_none());
        Ok(())
    });
}

#[test]
fn editing_a_profile_keeps_its_own_name() {
    with_database(|connection| {
        let mut existing = profile();
        existing.id = "first".to_string();
        existing.name = "Prod".to_string();
        existing.group_id = None;
        upsert_profile(connection, &existing)?;

        let mut draft = base_draft(Some("first"));
        draft.name = "Prod".to_string();
        assert!(
            ensure_unique_name(connection, Some(&existing), &normalized(draft.clone())).is_ok()
        );

        let mut renamed = draft;
        renamed.name = "Renamed".to_string();
        assert!(ensure_unique_name(connection, Some(&existing), &normalized(renamed)).is_ok());
        Ok(())
    });
}

#[test]
fn an_unchanged_group_is_checked_where_the_group_moved_to() {
    with_database(|connection| {
        let prod = create_group(connection, "Prod", None)?;
        let web = create_group(connection, "Web", Some(&prod.id))?;
        let staging = create_group(connection, "Staging", None)?;
        let mut existing = profile();
        existing.id = "first".to_string();
        existing.name = "Prod".to_string();
        existing.group_id = Some(web.id.clone());
        upsert_profile(connection, &existing)?;

        let mut duplicate = profile();
        duplicate.id = "second".to_string();
        duplicate.name = "Prod".to_string();
        duplicate.group_id = Some(web.id.clone());
        upsert_profile(connection, &duplicate)?;

        // The dialog was opened while the group was under Prod.
        let mut draft = base_draft(Some("first"));
        draft.name = "Prod".to_string();
        draft.group_path = "Prod / Web".to_string();
        draft.group_changed = false;

        // Another window moves the group; the unchanged draft follows it.
        move_group(connection, &web.id, Some(&staging.id))?;
        let error =
            ensure_unique_name(connection, Some(&existing), &normalized(draft)).expect_err("taken");
        assert!(error.contains("already exists"), "{error}");
        Ok(())
    });
}

#[test]
fn the_duplicate_helper_compares_canonical_group_paths() {
    let groups = vec![
        tterm_core::profiles::types::ProfileGroup {
            id: "prod".to_string(),
            name: "Prod".to_string(),
            parent_id: None,
        },
        tterm_core::profiles::types::ProfileGroup {
            id: "web".to_string(),
            name: "Web".to_string(),
            parent_id: Some("prod".to_string()),
        },
    ];
    let mut other = profile();
    other.id = "other".to_string();
    other.name = "Prod".to_string();
    other.group_id = Some("web".to_string());

    assert!(check_duplicate_name(None, "Prod", "Prod / Web", &[other.clone()], &groups).is_err());
    assert!(check_duplicate_name(None, "Prod", "Prod", &[other.clone()], &groups).is_ok());
    assert!(check_duplicate_name(Some("other"), "Prod", "Prod / Web", &[other], &groups).is_ok());
}

#[test]
fn editing_keeps_the_settings_the_form_does_not_show() {
    let existing = profile();
    let mut edited = load_draft(&existing);
    edited.name = "Renamed database".to_string();

    let saved = saved_profile(Some(&existing), edited);

    assert_eq!(saved.id, existing.id);
    assert_eq!(saved.name, "Renamed database");
    assert_eq!(saved.group_id.as_deref(), Some("ops"));
    assert!(saved.agent_forward);
    assert_eq!(saved.keepalive_interval_secs, 30);
    assert_eq!(saved.keepalive_count_max, 5);
    assert!(saved.server_monitor_visible);
    assert_eq!(saved.use_jump_host, Some(true));
    assert_eq!(saved.jump_hosts.len(), 1);
    assert!(!saved.sudo_autofill);
    assert_eq!(saved.encoding.as_deref(), Some("gbk"));
    assert_eq!(saved.terminal_theme.as_deref(), Some("Solarized Dark"));
    assert_eq!(saved.login_script.as_deref(), Some("uptime"));
    assert_eq!(saved.ssh_shell_integration, Some(true));
    assert_eq!(saved.session_log.as_deref(), Some("always"));
    assert_eq!(saved.sftp_start_directory.as_deref(), Some("home"));
    assert_eq!(saved.highlight_set.as_deref(), Some("warnings"));
    assert_eq!(
        saved.proxy,
        ProxyChoice::Server {
            id: "proxy-1".to_string()
        }
    );
    assert_eq!(
        saved
            .tab_icon
            .as_ref()
            .and_then(|icon| icon.icon.as_deref()),
        Some("distro:arch")
    );
    assert_eq!(saved.distro.as_deref(), Some("debian"));
    assert!(saved.remember_password);
    assert!(!saved.ignore_saved_password);
    assert!(!saved.clear_sudo_password);
    assert!(saved.password.is_none());
    assert!(saved.sudo_password.is_none());
    assert!(saved.private_key_passphrase.is_none());
}

#[test]
fn an_edit_round_trips_through_a_disposable_database_without_a_secret() {
    let database = Database::open_in_memory().expect("open in-memory database");
    database
        .write(|connection| {
            let existing = profile();
            upsert_profile(connection, &existing)?;

            let mut edited = load_draft(&existing);
            edited.username = "release".to_string();
            edited.password = "hunter2".to_string();
            edited.sudo_password = "sudo-secret".to_string();
            let saved = saved_profile(Some(&existing), edited);
            upsert_profile(connection, &saved)?;

            let stored = get_profile(connection, &saved.id)?.expect("saved profile");
            assert_eq!(stored.id, existing.id);
            assert_eq!(stored.username.as_deref(), Some("release"));
            assert_eq!(stored.group_id.as_deref(), Some("ops"));
            assert_eq!(stored.jump_hosts.len(), 1);
            assert_eq!(stored.encoding.as_deref(), Some("gbk"));
            assert_eq!(stored.session_log.as_deref(), Some("always"));
            assert!(stored.password.is_none(), "the save did not remember");
            assert!(stored.sudo_password.is_none(), "autofill was off");
            let encoded = encode_profile(&stored)?;
            for secret in ["hunter2", "sudo-secret", "stored-secret", "jump-secret"] {
                assert!(!encoded.contains(secret), "{secret} leaked");
            }
            Ok(())
        })
        .expect("database round trip");
}

#[test]
fn a_remembered_password_is_stored_without_being_read_back() {
    with_database(|connection| {
        let mut edited = base_draft(None);
        edited.password = "hunter2".to_string();
        edited.remember_password = true;
        let saved = saved_profile(None, edited);
        assert_eq!(saved.password.as_deref(), Some("hunter2"));
        upsert_profile(connection, &saved)?;

        // The profile row is written without the password, as the vault holds it.
        let stored = get_profile(connection, &saved.id)?.expect("saved profile");
        assert!(stored.password.is_none());
        assert!(!encode_profile(&stored)?.contains("hunter2"));

        let draft = load_draft_with(&stored, std::slice::from_ref(&stored.id));
        assert!(draft.saved_password_available);
        assert!(draft.password.is_empty());
        Ok(())
    });
}

#[test]
fn no_form_value_can_write_a_password_into_the_profile() {
    let mut existing = profile();
    existing.password = Some("hunter2".to_string());
    existing.sudo_password = Some("sudo-secret".to_string());
    existing.private_key_passphrase = Some("key-secret".to_string());
    let saved = saved_profile(Some(&existing), load_draft(&existing));

    assert!(saved.password.is_none());
    assert!(saved.sudo_password.is_none());
    assert!(saved.private_key_passphrase.is_none());
    let value = serde_json::to_value(&saved).expect("serialize profile");
    for key in ["password", "sudo_password", "private_key_passphrase"] {
        assert!(value.get(key).is_none(), "{key}");
    }
    let encoded = encode_profile(&saved).expect("encode profile");
    assert!(!encoded.contains("hunter2"));
    assert!(!encoded.contains("sudo-secret"));
    assert!(!encoded.contains("key-secret"));
}

#[test]
fn an_unchanged_group_keeps_the_stored_group_id_for_the_service_to_leave_alone() {
    let existing = profile();
    let saved = saved_profile(Some(&existing), load_draft(&existing));
    assert!(saved.group_path.is_none());
    assert_eq!(saved.group_id.as_deref(), Some("ops"));
}

#[test]
fn a_new_profile_is_filed_in_a_nested_group_created_from_the_path() {
    with_database(|connection| {
        let saved = write_profile(
            connection,
            saved_profile(None, grouped_draft(" Prod / Web / API ")),
        )?;
        let group_id = saved.group_id.clone().expect("group id");
        let groups = list_groups(connection)?;
        let paths = group_paths(&groups);
        assert_eq!(paths[&group_id], "Prod / Web / API");
        assert_eq!(groups.len(), 3);
        assert_eq!(
            get_profile(connection, &saved.id)?
                .expect("profile")
                .group_id
                .as_deref(),
            Some(group_id.as_str())
        );
        Ok(())
    });
}

#[test]
fn equivalent_paths_reuse_the_groups_they_name() {
    with_database(|connection| {
        let prod = create_group(connection, "Prod", None)?;
        let nested = create_group(connection, "Web", Some(&prod.id))?;
        // A group with the same name elsewhere must not be reused.
        create_group(connection, "Web", None)?;

        let first = write_profile(connection, saved_profile(None, grouped_draft("Prod / Web")))?;
        assert_eq!(first.group_id.as_deref(), Some(nested.id.as_str()));
        let second = write_profile(
            connection,
            saved_profile(None, grouped_draft(" Prod /Web/ ")),
        )?;
        assert_eq!(second.group_id, first.group_id);
        assert_eq!(list_groups(connection)?.len(), 3);
        Ok(())
    });
}

#[test]
fn an_unchanged_group_survives_the_group_moving_while_the_form_is_open() {
    with_database(|connection| {
        let prod = create_group(connection, "Prod", None)?;
        let web = create_group(connection, "Web", Some(&prod.id))?;
        let staging = create_group(connection, "Staging", None)?;
        let mut existing = profile();
        existing.group_id = Some(web.id.clone());
        upsert_profile(connection, &existing)?;
        let mut sibling = profile();
        sibling.id = "profile-2".to_string();
        sibling.name = "Sibling".to_string();
        sibling.group_id = Some(web.id.clone());
        upsert_profile(connection, &sibling)?;

        let loaded = load_profile(connection, &existing.id)?;
        assert_eq!(loaded.group_path.as_deref(), Some("Prod / Web"));
        let mut draft = draft_from_profile(&loaded, &[])?;
        draft.name = "Renamed database".to_string();

        // Another window moves the group between the load and the save. The
        // save reads the profile as it is now, as the service does.
        move_group(connection, &web.id, Some(&staging.id))?;
        let current = get_profile(connection, &existing.id)?.expect("current");
        let saved = write_profile(connection, saved_profile(Some(&current), draft))?;

        assert_eq!(saved.id, existing.id);
        assert_eq!(saved.group_id.as_deref(), Some(web.id.as_str()));
        assert_eq!(saved.name, "Renamed database");
        assert!(saved.agent_forward);
        assert_eq!(saved.keepalive_interval_secs, 30);
        assert_eq!(saved.jump_hosts.len(), 1);
        assert!(saved.remember_password);
        assert!(!saved.ignore_saved_password);
        assert_eq!(list_groups(connection)?.len(), 3, "no group is recreated");
        assert_eq!(
            get_profile(connection, "profile-2")?
                .expect("sibling")
                .group_id
                .as_deref(),
            Some(web.id.as_str())
        );
        assert_eq!(
            load_profile(connection, &existing.id)?
                .group_path
                .as_deref(),
            Some("Staging / Web")
        );
        Ok(())
    });
}

#[test]
fn an_unedited_profile_keeps_a_group_changed_by_another_window() {
    with_database(|connection| {
        let prod = create_group(connection, "Prod", None)?;
        let web = create_group(connection, "Web", Some(&prod.id))?;
        let dev = create_group(connection, "Dev", None)?;
        let api = create_group(connection, "API", Some(&dev.id))?;
        let mut existing = profile();
        existing.group_id = Some(web.id.clone());
        upsert_profile(connection, &existing)?;

        let mut draft = draft_from_profile(&load_profile(connection, &existing.id)?, &[])?;
        draft.name = "Renamed database".to_string();

        // Another window files the profile in a different group while the
        // form is open; the untouched group field must not undo that.
        let mut moved = existing.clone();
        moved.group_id = Some(api.id.clone());
        upsert_profile(connection, &moved)?;
        let current = get_profile(connection, &existing.id)?.expect("current");
        let saved = write_profile(connection, saved_profile(Some(&current), draft))?;

        assert_eq!(saved.id, existing.id);
        assert_eq!(saved.group_id.as_deref(), Some(api.id.as_str()));
        assert_eq!(saved.name, "Renamed database");
        assert_eq!(list_groups(connection)?.len(), 4);
        assert_eq!(
            load_profile(connection, &existing.id)?
                .group_path
                .as_deref(),
            Some("Dev / API")
        );
        Ok(())
    });
}

#[test]
fn changing_the_group_path_moves_only_that_profile_and_keeps_its_settings() {
    with_database(|connection| {
        let prod = create_group(connection, "Prod", None)?;
        let web = create_group(connection, "Web", Some(&prod.id))?;
        let mut existing = profile();
        existing.group_id = Some(web.id.clone());
        upsert_profile(connection, &existing)?;
        let mut sibling = profile();
        sibling.id = "profile-2".to_string();
        sibling.group_id = Some(web.id.clone());
        upsert_profile(connection, &sibling)?;

        let mut draft = draft_from_profile(&load_profile(connection, &existing.id)?, &[])?;
        draft.group_path = " Dev / API ".to_string();
        draft.group_changed = true;
        let saved = write_profile(connection, saved_profile(Some(&existing), draft))?;

        assert_eq!(saved.id, existing.id);
        assert_ne!(saved.group_id, Some(web.id.clone()));
        assert!(saved.agent_forward);
        assert_eq!(saved.keepalive_interval_secs, 30);
        assert_eq!(saved.jump_hosts.len(), 1);
        assert!(saved.remember_password);
        assert!(!saved.ignore_saved_password);
        assert_eq!(
            load_profile(connection, &existing.id)?
                .group_path
                .as_deref(),
            Some("Dev / API")
        );
        assert_eq!(
            get_profile(connection, "profile-2")?
                .expect("sibling")
                .group_id
                .as_deref(),
            Some(web.id.as_str())
        );
        assert_eq!(list_groups(connection)?.len(), 4);
        Ok(())
    });
}

#[test]
fn a_cleared_group_path_ungroups_only_that_profile() {
    with_database(|connection| {
        let prod = create_group(connection, "Prod", None)?;
        let web = create_group(connection, "Web", Some(&prod.id))?;
        let mut existing = profile();
        existing.group_id = Some(web.id.clone());
        upsert_profile(connection, &existing)?;
        let mut sibling = profile();
        sibling.id = "profile-2".to_string();
        sibling.group_id = Some(web.id.clone());
        upsert_profile(connection, &sibling)?;

        let mut draft = draft_from_profile(&load_profile(connection, &existing.id)?, &[])?;
        draft.group_path.clear();
        draft.group_changed = true;
        let saved = write_profile(connection, saved_profile(Some(&existing), draft))?;

        assert_eq!(saved.id, existing.id);
        assert_eq!(saved.group_id, None);
        assert!(saved.remember_password);
        assert!(!saved.ignore_saved_password);
        assert_eq!(list_groups(connection)?.len(), 2);
        assert_eq!(
            get_profile(connection, "profile-2")?
                .expect("sibling")
                .group_id
                .as_deref(),
            Some(web.id.as_str())
        );
        Ok(())
    });
}

#[test]
fn loading_preloads_the_full_nested_group_path_without_a_secret() {
    with_database(|connection| {
        let prod = create_group(connection, "Prod", None)?;
        let web = create_group(connection, "Web", Some(&prod.id))?;
        let api = create_group(connection, "API", Some(&web.id))?;
        let mut existing = profile();
        existing.group_id = Some(api.id);
        existing.password = Some("hunter2".to_string());
        existing.private_key_passphrase = Some("key-secret".to_string());
        upsert_profile(connection, &existing)?;

        let loaded = load_profile(connection, &existing.id)?;
        assert_eq!(loaded.group_path.as_deref(), Some("Prod / Web / API"));
        assert!(loaded.password.is_none());
        assert!(loaded.private_key_passphrase.is_none());

        let draft = draft_from_profile(&loaded, &[])?;
        assert_eq!(draft.group_path, "Prod / Web / API");
        assert!(!draft.group_changed);
        Ok(())
    });
}

#[test]
fn the_launcher_draft_prefills_only_the_safe_address_fields() {
    let profile =
        draft_profile_from_input("tester@db.internal:2222", &[]).expect("a typed endpoint");

    let draft = super::draft_from_quick_profile(profile);

    assert_eq!(draft.id, None, "the form must only ever create a profile");
    assert_eq!(draft.name, "tester@db.internal:2222");
    assert_eq!(draft.host, "db.internal");
    assert_eq!(draft.port, "2222");
    assert_eq!(draft.username, "tester");
    assert_eq!(draft.auth, AuthKind::Password);
    assert!(draft.key_path.is_empty());
    assert!(draft.group_path.is_empty());
    assert!(!draft.group_changed);
    assert!(!draft.remember_password);
    assert_eq!(draft.proxy, ProxyChoice::Default);
}

#[test]
fn the_launcher_draft_reads_an_alias_like_the_quick_row_does() {
    let host = SshConfigHost {
        host_pattern: "prod".to_string(),
        name: "Production".to_string(),
        host: Some("prod.internal".to_string()),
        port: 2200,
        username: Some("alice".to_string()),
        private_key_path: None,
        agent_forward: false,
        keepalive_interval_secs: 15,
        keepalive_count_max: 3,
        jump_hosts: Vec::new(),
        skipped: false,
    };
    let profile = draft_profile_from_input("prod", &[host]).expect("a config alias");

    let draft = super::draft_from_quick_profile(profile);

    assert_eq!(draft.name, "alice@Production");
    assert_eq!(draft.host, "prod.internal");
    assert_eq!(draft.port, "2200");
    assert_eq!(draft.username, "alice");
}

#[test]
fn text_that_is_not_a_connection_has_no_launcher_draft() {
    assert!(draft_profile_from_input("prod db", &[]).is_none());
    assert!(draft_profile_from_input("", &[]).is_none());
}

fn serial_draft(id: Option<&str>) -> ProfileDraft {
    ProfileDraft {
        id: id.map(str::to_string),
        kind: ProfileKind::Serial,
        name: "Console".to_string(),
        serial: SerialOptions {
            port: " /dev/ttyUSB0 ".to_string(),
            ..default_serial_options()
        },
        ..ProfileDraft::default()
    }
}

/// A serial draft with every option the form can change set away from its
/// default, so a round trip can prove each one survives.
fn rich_serial_draft() -> ProfileDraft {
    ProfileDraft {
        name: "Console".to_string(),
        serial: SerialOptions {
            port: "/dev/ttyUSB0".to_string(),
            baud_rate: 921_600,
            data_bits: 7,
            parity: SerialParity::Even,
            stop_bits: 2,
            flow_control: SerialFlowControl::Hardware,
            line_ending: SerialLineEnding::Crlf,
            receive_newline: SerialReceiveNewline::Lf,
            local_echo: true,
            timestamps: true,
            hex_view: true,
            usb: Some(SerialUsbId {
                vid: 0x1a86,
                pid: 0x7523,
                serial_number: Some("A1".to_string()),
            }),
        },
        encoding: "gbk".to_string(),
        terminal_theme: "ocean".to_string(),
        highlight_set: "warnings".to_string(),
        session_log: Some("always".to_string()),
        group_path: "Field / Boards".to_string(),
        group_changed: true,
        ..serial_draft(None)
    }
}

#[test]
fn a_serial_draft_needs_a_port_a_baud_rate_and_valid_framing() {
    let mut missing_port = serial_draft(None);
    missing_port.serial.port = "   ".to_string();
    assert_eq!(validation_error(missing_port).field, DraftField::SerialPort);

    let mut no_baud = serial_draft(None);
    no_baud.serial.baud_rate = 0;
    assert_eq!(validation_error(no_baud).field, DraftField::SerialBaudRate);

    let mut bad_bits = serial_draft(None);
    bad_bits.serial.data_bits = 9;
    assert_eq!(validation_error(bad_bits).field, DraftField::SerialDataBits);

    let mut bad_stop = serial_draft(None);
    bad_stop.serial.stop_bits = 3;
    assert_eq!(validation_error(bad_stop).field, DraftField::SerialStopBits);
}

#[test]
fn a_serial_draft_needs_no_host_user_port_or_key() {
    let draft = serial_draft(None);
    assert!(draft.host.is_empty());
    assert!(draft.username.is_empty());
    assert!(draft.key_path.is_empty());
    assert!(validate_draft(&draft).is_ok());

    let mut blank_name = serial_draft(None);
    blank_name.name = "   ".to_string();
    let saved = saved_profile(None, blank_name);
    assert_eq!(saved.name, "/dev/ttyUSB0");
}

#[test]
fn a_serial_profile_round_trips_with_its_device_and_display_choices() {
    let draft = rich_serial_draft();
    let expected = draft.serial.clone();
    let saved = saved_profile(None, draft);
    assert_eq!(saved.connection_type, "serial");
    assert!(saved.host.is_none());
    assert!(saved.port.is_none());
    assert!(saved.username.is_none());
    assert!(saved.auth_method.is_none());
    assert!(saved.private_key_path.is_none());
    assert!(saved.certificate_path.is_none());
    assert!(saved.jump_hosts.is_empty());
    assert_eq!(saved.use_jump_host, Some(false));
    assert!(!saved.remember_password);
    assert_eq!(
        saved.keepalive_interval_secs,
        DEFAULT_KEEPALIVE_INTERVAL_SECS
    );
    assert_eq!(saved.keepalive_count_max, DEFAULT_KEEPALIVE_COUNT_MAX);
    assert_eq!(saved.serial.as_ref(), Some(&expected));

    let loaded = load_draft(&saved);
    assert_eq!(loaded.kind, ProfileKind::Serial);
    assert_eq!(loaded.name, "Console");
    assert_eq!(loaded.serial, expected);
    assert_eq!(loaded.encoding, "gbk");
    assert_eq!(loaded.terminal_theme, "ocean");
    assert_eq!(loaded.highlight_set, "warnings");
    assert_eq!(loaded.session_log.as_deref(), Some("always"));
    assert_eq!(loaded.group_path, "Field / Boards");
    assert!(loaded.host.is_empty());
    assert!(loaded.username.is_empty());
    assert!(loaded.password.is_empty());
}

#[test]
fn a_serial_profile_survives_the_database_as_serial() {
    let expected = rich_serial_draft().serial;
    with_database(|connection| {
        let saved = write_profile(connection, saved_profile(None, rich_serial_draft()))?;
        let stored = load_profile(connection, &saved.id)?;
        assert_eq!(stored.connection_type, "serial");
        assert!(stored.host.is_none());
        let loaded = load_draft(&stored);
        assert_eq!(loaded.kind, ProfileKind::Serial);
        assert_eq!(loaded.serial, expected);
        Ok(())
    });
}

#[test]
fn a_serial_draft_does_not_overwrite_an_ssh_profile() {
    let existing = profile();
    let error = save_error(Some(&existing), serial_draft(Some("profile-1")));
    assert_eq!(error, super::ERR_NOT_EDITABLE);
    assert_eq!(existing.connection_type, "ssh");
}

#[test]
fn plain_network_profiles_round_trip_without_inheriting_ssh_secrets() {
    use tterm_core::profiles::launch::launch_from_saved_connection_profile;
    for kind in [ProfileKind::Telnet, ProfileKind::RawTcp] {
        let mut draft = ProfileDraft {
            kind,
            host: " device.test ".into(),
            port: "".into(),
            password: "do-not-use".into(),
            username: "root".into(),
            remember_password: true,
            login_script: "secret".into(),
            ..Default::default()
        };
        assert!(NormalizedDraft::parse(draft.clone()).is_err());
        draft.port = "2323".into();
        let profile = build_profile(None, NormalizedDraft::parse(draft).unwrap()).unwrap();
        assert!(
            profile.username.is_none()
                && profile.password.is_none()
                && profile.login_script.is_none()
        );
        assert!(profile.serial.is_none() && !profile.remember_password);
        let loaded = draft_from_profile(&profile, &[]).unwrap();
        assert_eq!(
            (loaded.kind, loaded.host.as_str(), loaded.port.as_str()),
            (kind, "device.test", "2323")
        );
        let launch = launch_from_saved_connection_profile(&profile).unwrap();
        assert_eq!(
            launch.connection.connection_type.as_deref(),
            Some(kind.as_str())
        );
        assert_eq!(launch.connection.port, Some(2323));
        let json = serde_json::to_string(&launch.saved_tab).unwrap();
        assert!(!json.contains("secret") && !json.contains("do-not-use"));
        let saved = serde_json::from_str(&json).unwrap();
        let restored = crate::app::window::session::session_workspace::launch::launch_for_tab(
            &saved,
            &Default::default(),
        );
        assert!(!restored.may_resume_agent() && !restored.is_ssh());
        let options = restored.connection_options().unwrap();
        assert_eq!(options.connection_type.as_deref(), Some(kind.as_str()));
        assert_eq!(options.host.as_deref(), Some("device.test"));
        assert_eq!(options.port, Some(2323));
    }
}
