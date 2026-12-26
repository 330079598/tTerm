//! Pure state, validation and isolated-storage tests for the security page.

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::TestAppContext;
use gpui_kit::prelude::*;
use tterm_core::i18n::keys;
use tterm_core::i18n::language::Language;
use tterm_core::paths::AppPaths;
use tterm_core::profiles::storage::upsert_profile;
use tterm_core::profiles::types::SavedProfile;
use tterm_core::ssh::key_vault::{VaultKeySummary, short_fingerprint};
use tterm_core::ssh::secret_store::saved::SavedSecretEntry;
use tterm_core::ssh::secret_store::types::{SecretBackendStatus, SecretStoreState};
use tterm_core::ssh::secret_store::verification::{VERIFICATION_REQUIRED, VerificationPurpose};
use tterm_core::ssh::store::KnownHostEntry;
use tterm_platform::verification::UserVerification;

use super::actions;
use super::saved_secrets_view::verification_method_key;
use super::state::{
    ImportKeyDraft, ImportKeySource, RenameKeyDraft, SecuritySettingState, UnlockPurpose,
    VaultAction, known_host_details, reveal_timer_is_current,
};
use super::validation::{
    ImportKeySubmission, ImportKeyValidationError, PasswordValidationError,
    RenameKeyValidationError, validate_new_password, validate_password_change,
    validate_unlock_password,
};

const STORAGE_ROOT_ENV: &str = "tterm_GPUI_SECURITY_SETTING_ROOT";

fn status(
    mode: &str,
    unlocked: bool,
    has_master_password: bool,
    migration_pending: bool,
) -> SecretBackendStatus {
    SecretBackendStatus {
        storage_mode: mode.to_string(),
        keyring_available: mode == "system",
        unlocked,
        has_master_password,
        persistence_available: unlocked && mode != "memory",
        migration_pending,
        verification_method: "none".to_string(),
        message: None,
    }
}

fn state_with(status: SecretBackendStatus) -> SecuritySettingState {
    SecuritySettingState {
        status,
        status_loaded: true,
        ..SecuritySettingState::default()
    }
}

fn host(
    id: i64,
    host: &str,
    port: u16,
    algorithm: &str,
    fingerprint: &str,
    profile: Option<&str>,
) -> KnownHostEntry {
    KnownHostEntry {
        id,
        profile_name: profile.map(str::to_string),
        is_jump_host: profile.is_none(),
        host: host.to_string(),
        port,
        algorithm: algorithm.to_string(),
        fingerprint: fingerprint.to_string(),
        trusted_at: 1_700_000_000_000,
    }
}

#[test]
fn unlock_purpose_follows_the_web_client_order() {
    let pending = state_with(status("system", false, true, true));
    assert_eq!(pending.unlock_purpose(), Some(UnlockPurpose::Migrate));
    assert!(!pending.system_unlock_failed());
    assert!(!pending.show_master_password_card());

    let mut first_password = state_with(status("password", false, false, false));
    assert_eq!(
        first_password.unlock_purpose(),
        Some(UnlockPurpose::SetPassword)
    );
    // Choosing the first password leaves the box asking for one, which the
    // web client also shows as the unlock form.
    first_password.choosing_password_mode = true;
    assert_eq!(first_password.unlock_purpose(), Some(UnlockPurpose::Unlock));

    let locked = state_with(status("password", false, true, false));
    assert_eq!(locked.unlock_purpose(), Some(UnlockPurpose::Unlock));
    assert!(!locked.system_unlock_failed());
    assert!(!locked.show_master_password_card());

    let unlocked = state_with(status("password", true, true, false));
    assert_eq!(unlocked.unlock_purpose(), None);
    assert!(unlocked.show_master_password_card());
    assert!(!unlocked.system_unlock_failed());

    let memory = state_with(status("memory", false, false, false));
    assert_eq!(memory.unlock_purpose(), None);
    assert!(!memory.system_unlock_failed());
    assert!(!memory.show_master_password_card());
    let memory_unlocked = state_with(status("memory", true, true, false));
    assert!(!memory_unlocked.show_master_password_card());

    let recovering = state_with(status("system", false, true, false));
    assert_eq!(recovering.unlock_purpose(), Some(UnlockPurpose::Recover));
    assert!(recovering.system_unlock_failed());

    let system_unlocked = state_with(status("system", true, true, false));
    assert_eq!(system_unlocked.unlock_purpose(), None);
    assert!(!system_unlocked.system_unlock_failed());
    assert!(system_unlocked.show_master_password_card());

    let mut choosing = system_unlocked;
    choosing.choosing_password_mode = true;
    assert!(!choosing.show_master_password_card());
}

#[test]
fn the_master_password_card_hides_while_a_password_mode_is_chosen() {
    let mut state = state_with(status("password", true, true, false));
    assert!(state.show_master_password_card());
    state.choosing_password_mode = true;
    assert!(!state.show_master_password_card());
}

#[test]
fn password_validation_requires_each_field_and_matching_values() {
    assert_eq!(
        validate_unlock_password(""),
        Err(PasswordValidationError::PasswordRequired)
    );
    assert_eq!(validate_unlock_password("master"), Ok(()));
    assert_eq!(
        validate_new_password("", "x"),
        Err(PasswordValidationError::NewRequired)
    );
    assert_eq!(
        validate_new_password("x", ""),
        Err(PasswordValidationError::ConfirmRequired)
    );
    assert_eq!(
        validate_new_password("x", "y"),
        Err(PasswordValidationError::Mismatch)
    );
    assert_eq!(validate_new_password("x", "x"), Ok(()));
    assert_eq!(
        validate_password_change("", "x", "x"),
        Err(PasswordValidationError::CurrentRequired)
    );
    assert_eq!(validate_password_change("old", "x", "x"), Ok(()));
    assert_eq!(
        validate_password_change("old", "x", "y"),
        Err(PasswordValidationError::Mismatch)
    );
}

#[test]
fn an_import_draft_needs_a_file_or_a_pasted_key_and_a_name_for_paste() {
    let mut draft = ImportKeyDraft::default();
    assert_eq!(
        draft.validate(),
        Err(ImportKeyValidationError::KeyFileRequired)
    );

    draft.private_key_path = " /home/user/.ssh/id_ed25519 ".to_string();
    draft.name = "Work".to_string();
    let submission = draft.build_submission().expect("a file import");
    match submission {
        ImportKeySubmission::File(input) => {
            assert_eq!(input.path, "/home/user/.ssh/id_ed25519");
            assert_eq!(input.name.as_deref(), Some("Work"));
        }
        ImportKeySubmission::Text(_) => panic!("a file draft cannot become text"),
    }

    let mut pasted = ImportKeyDraft {
        source: ImportKeySource::Paste,
        ..ImportKeyDraft::default()
    };
    assert_eq!(
        pasted.validate(),
        Err(ImportKeyValidationError::PrivateKeyRequired)
    );
    pasted.private_key_pem = "-----BEGIN OPENSSH PRIVATE KEY-----\n".to_string();
    assert_eq!(
        pasted.validate(),
        Err(ImportKeyValidationError::NameRequired)
    );
    pasted.name = "Pasted".to_string();
    let submission = pasted.build_submission().expect("a pasted import");
    match submission {
        ImportKeySubmission::Text(input) => {
            assert_eq!(input.name, "Pasted");
            assert_eq!(input.private_key, "-----BEGIN OPENSSH PRIVATE KEY-----");
        }
        ImportKeySubmission::File(_) => panic!("a paste draft cannot become a file"),
    }
}

#[test]
fn an_import_name_that_is_too_long_is_refused() {
    let mut draft = ImportKeyDraft {
        private_key_path: "key".to_string(),
        name: "x".repeat(101),
        ..ImportKeyDraft::default()
    };
    assert_eq!(draft.validate(), Err(ImportKeyValidationError::NameTooLong));
    draft.name = "x".repeat(100);
    assert_eq!(draft.validate(), Ok(()));
}

#[test]
fn remembering_a_passphrase_needs_one_and_a_certificate_is_optional() {
    let draft = ImportKeyDraft {
        private_key_path: "key".to_string(),
        passphrase: String::new(),
        remember_passphrase: true,
        certificate_path: "   ".to_string(),
        ..ImportKeyDraft::default()
    };
    let submission = draft.build_submission().expect("a file import");
    match submission {
        ImportKeySubmission::File(input) => {
            assert_eq!(input.passphrase, None);
            assert!(!input.remember_passphrase);
            assert_eq!(input.certificate_path, None);
        }
        ImportKeySubmission::Text(_) => panic!("a file draft cannot become text"),
    }
}

#[test]
fn rename_drafts_trim_the_name_and_keep_the_original() {
    let mut draft = RenameKeyDraft::for_key("k1".to_string(), "Old".to_string());
    assert_eq!(draft.checked_name(), Ok("Old".to_string()));
    draft.new_name = "  New  ".to_string();
    assert!(draft.changed());
    assert_eq!(draft.checked_name(), Ok("New".to_string()));
    draft.new_name = "   ".to_string();
    assert_eq!(
        draft.checked_name(),
        Err(RenameKeyValidationError::NameRequired)
    );
    draft.new_name = "x".repeat(101);
    assert_eq!(
        draft.checked_name(),
        Err(RenameKeyValidationError::NameTooLong)
    );
}

#[test]
fn known_hosts_filter_on_host_port_algorithm_and_fingerprint() {
    let state = SecuritySettingState {
        known_hosts: vec![
            host(
                1,
                "Example.com",
                22,
                "ssh-ed25519",
                "SHA256:AbCdEf",
                Some("Prod"),
            ),
            host(2, "10.0.0.4", 2222, "rsa-sha2-512", "SHA256:ZzYyXx", None),
        ],
        ..SecuritySettingState::default()
    };

    let ids = |query: &str| {
        let mut state = state.clone();
        state.known_hosts_query = query.to_string();
        state
            .filtered_known_hosts()
            .into_iter()
            .map(|entry| entry.id)
            .collect::<Vec<_>>()
    };

    assert_eq!(ids("  "), [1, 2]);
    assert_eq!(ids("EXAMPLE"), [1]);
    assert_eq!(ids("2222"), [2]);
    assert_eq!(ids("ed25519"), [1]);
    assert_eq!(ids("abcdef"), [1]);
    assert_eq!(ids("prod"), [1]);
    assert!(ids("missing").is_empty());
}

#[test]
fn known_host_selection_toggles_and_selecting_all_clears_when_complete() {
    let mut state = SecuritySettingState {
        known_hosts: vec![
            host(1, "a.example", 22, "ssh-ed25519", "SHA256:a", Some("One")),
            host(2, "b.example", 22, "ssh-ed25519", "SHA256:b", Some("Two")),
            host(3, "c.example", 22, "ssh-ed25519", "SHA256:c", Some("Three")),
        ],
        known_hosts_query: "example".to_string(),
        ..SecuritySettingState::default()
    };

    state.toggle_known_host_selection(1);
    assert_eq!(state.selected_known_host_ids, [1]);
    state.toggle_known_host_selection(2);
    assert_eq!(state.selected_known_host_ids, [1, 2]);
    state.toggle_known_host_selection(1);
    assert_eq!(state.selected_known_host_ids, [2]);

    state.select_all_filtered_known_hosts();
    assert_eq!(state.selected_known_host_ids, [2, 1, 3]);
    state.select_all_filtered_known_hosts();
    assert!(state.selected_known_host_ids.is_empty());

    state.selected_known_host_ids = vec![1, 3];
    state.known_hosts.retain(|entry| entry.id != 3);
    state.prune_known_host_selection();
    assert_eq!(state.selected_known_host_ids, [1]);
}

#[test]
fn saved_secrets_filter_on_label_profile_kind_and_key() {
    let state = SecuritySettingState {
        saved_secrets: vec![
            SavedSecretEntry {
                key: "alpha-key".to_string(),
                profile_id: "profile-alpha".to_string(),
                profile_name: "Prod SSH".to_string(),
                label: "Deploy password".to_string(),
                kind: "ssh".to_string(),
            },
            SavedSecretEntry {
                key: "beta-key".to_string(),
                profile_id: "profile-beta".to_string(),
                profile_name: "Staging Box".to_string(),
                label: "Sudo password".to_string(),
                kind: "sudo".to_string(),
            },
            SavedSecretEntry {
                key: "gamma-key".to_string(),
                profile_id: "profile-gamma".to_string(),
                profile_name: "Jump Bastion".to_string(),
                label: "Jump identity".to_string(),
                kind: "jump-host".to_string(),
            },
        ],
        ..SecuritySettingState::default()
    };

    let keys = |query: &str| {
        let mut state = state.clone();
        state.saved_secrets_query = query.to_string();
        state
            .filtered_saved_secrets()
            .into_iter()
            .map(|entry| entry.key.clone())
            .collect::<Vec<_>>()
    };

    assert_eq!(keys("  "), ["alpha-key", "beta-key", "gamma-key"]);
    assert_eq!(keys("DEPLOY"), ["alpha-key"]);
    assert_eq!(keys("staging"), ["beta-key"]);
    assert_eq!(keys("jump-host"), ["gamma-key"]);
    assert_eq!(keys("alpha-key"), ["alpha-key"]);
    assert!(keys("missing").is_empty());
}

#[test]
fn saved_secret_selection_toggles_and_selecting_all_clears_when_complete() {
    let mut state = SecuritySettingState {
        saved_secrets: vec![
            saved_secret("k1", "Prod one", "ssh"),
            saved_secret("k2", "Prod two", "ssh"),
            saved_secret("k3", "Staging one", "ssh"),
        ],
        saved_secrets_query: "prod".to_string(),
        ..SecuritySettingState::default()
    };

    state.toggle_saved_secret_selection("k3");
    assert_eq!(state.selected_saved_secret_keys, ["k3"]);
    state.toggle_saved_secret_selection("k1");
    state.toggle_saved_secret_selection("k1");
    assert_eq!(state.selected_saved_secret_keys, ["k3"]);
    state.toggle_saved_secret_selection("k1");
    assert_eq!(state.selected_saved_secret_keys, ["k3", "k1"]);
    assert!(!state.all_filtered_saved_secrets_selected());

    state.select_all_filtered_saved_secrets();
    assert_eq!(state.selected_saved_secret_keys, ["k3", "k1", "k2"]);
    assert!(state.all_filtered_saved_secrets_selected());
    state.select_all_filtered_saved_secrets();
    assert_eq!(state.selected_saved_secret_keys, ["k3"]);
    assert!(!state.all_filtered_saved_secrets_selected());

    state.selected_saved_secret_keys = vec!["k1".to_string(), "k3".to_string()];
    state.saved_secrets.retain(|entry| entry.key != "k3");
    state.prune_saved_secret_selection();
    assert_eq!(state.selected_saved_secret_keys, ["k1"]);
}

#[test]
fn vault_keys_filter_on_name_algorithm_fingerprint_and_connections() {
    let mut first = vault_key("k1", "Work Key");
    first.algorithm = "ssh-ed25519".to_string();
    first.fingerprint = "SHA256:AbCdEf1234567890XYZ".to_string();
    first.used_by = vec!["Prod Web".to_string()];
    let mut second = vault_key("k2", "Personal Key");
    second.algorithm = "ssh-rsa".to_string();
    second.fingerprint = "SHA256:ZzYyXx0123456789ABC".to_string();
    second.used_by = vec!["Home Box".to_string()];
    let short = short_fingerprint(&first.fingerprint);
    let state = SecuritySettingState {
        vault_keys: vec![first, second],
        ..SecuritySettingState::default()
    };

    let ids = |query: &str| {
        let mut state = state.clone();
        state.vault_keys_query = query.to_string();
        state
            .filtered_vault_keys()
            .into_iter()
            .map(|key| key.id.clone())
            .collect::<Vec<_>>()
    };

    assert_eq!(ids("  "), ["k1", "k2"]);
    assert_eq!(ids("WORK"), ["k1"]);
    assert_eq!(ids("ed25519"), ["k1"]);
    assert_eq!(ids("abcdef1234567890xyz"), ["k1"]);
    assert_eq!(ids(&short.to_lowercase()), ["k1"]);
    assert_eq!(ids("prod web"), ["k1"]);
    assert_eq!(ids("home box"), ["k2"]);
    assert!(ids("missing").is_empty());
}

#[test]
fn vault_key_selection_toggles_and_selecting_all_clears_when_complete() {
    let mut state = SecuritySettingState {
        vault_keys: vec![
            vault_key("k1", "Prod one"),
            vault_key("k2", "Prod two"),
            vault_key("k3", "Staging one"),
        ],
        vault_keys_query: "prod".to_string(),
        ..SecuritySettingState::default()
    };

    state.toggle_vault_key_selection("k3");
    assert_eq!(state.selected_vault_key_ids, ["k3"]);
    state.toggle_vault_key_selection("k1");
    state.toggle_vault_key_selection("k1");
    assert_eq!(state.selected_vault_key_ids, ["k3"]);
    state.toggle_vault_key_selection("k1");
    assert_eq!(state.selected_vault_key_ids, ["k3", "k1"]);
    assert!(!state.all_filtered_vault_keys_selected());

    state.select_all_filtered_vault_keys();
    assert_eq!(state.selected_vault_key_ids, ["k3", "k1", "k2"]);
    assert!(state.all_filtered_vault_keys_selected());
    state.select_all_filtered_vault_keys();
    assert_eq!(state.selected_vault_key_ids, ["k3"]);
    assert!(!state.all_filtered_vault_keys_selected());

    state.selected_vault_key_ids = vec!["k1".to_string(), "k3".to_string()];
    state.vault_keys.retain(|key| key.id != "k3");
    state.prune_vault_key_selection();
    assert_eq!(state.selected_vault_key_ids, ["k1"]);
}

#[test]
fn clearing_sensitive_fields_drops_reveals_and_drafts_but_keeps_the_list() {
    let mut state = state_with(status("password", true, true, false));
    state.revealed_secret_key = Some("k".to_string());
    state.revealed_password = Some("secret".to_string());
    state.reveal_error = Some("old error".to_string());
    state.import_key = Some(ImportKeyDraft::default());
    state.rename_key = Some(RenameKeyDraft::for_key(
        "id".to_string(),
        "Name".to_string(),
    ));
    state.saved_secrets = Vec::new();

    state.clear_sensitive_fields();

    assert_eq!(state.revealed_secret_key, None);
    assert_eq!(state.revealed_password, None);
    assert_eq!(state.reveal_error, None);
    assert_eq!(state.import_key, None);
    assert_eq!(state.rename_key, None);
    assert_eq!(state.verification, None);
}

/// Core storage is process-global, so the database scenarios run in a child
/// process with their own config root, as the workspace startup tests do. The
/// parent returns `None` once the child passed and cleans the root up.
fn isolated_storage_root(test: &str) -> Option<PathBuf> {
    let Some(root) = std::env::var_os(STORAGE_ROOT_ENV) else {
        let directory = tempfile::tempdir().expect("a temporary storage root");
        let root = directory.path().join("storage");
        let name = child_test_name(test);
        let result =
            std::process::Command::new(std::env::current_exe().expect("the test binary path"))
                .args(["--exact", &name, "--nocapture"])
                .env(STORAGE_ROOT_ENV, &root)
                .output()
                .expect("run the isolated security settings test");
        let stdout = String::from_utf8_lossy(&result.stdout);
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            result.status.success() && stdout.contains("1 passed"),
            "{name}\n{stdout}\n{stderr}"
        );
        return None;
    };
    Some(PathBuf::from(root))
}

fn child_test_name(test: &str) -> String {
    let module = module_path!();
    let path = module
        .split_once("::")
        .map_or(module, |(_, without_crate)| without_crate);
    format!("{path}::{test}")
}

fn open_isolated_storage(root: &std::path::Path) {
    let paths = AppPaths {
        config_dir: root.join("config"),
        data_dir: root.join("data"),
        local_data_dir: root.join("local-data"),
        cache_dir: root.join("cache"),
        log_dir: root.join("logs"),
        download_dir: None,
        temp_dir: root.join("temp"),
    };
    tterm_core::config::paths::init_config_dir(&paths)
        .expect("initialize the isolated config directory");
    tterm_core::db::init().expect("open the isolated database");
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("test runtime")
}

#[test]
fn saving_the_startup_prompt_round_trips_in_the_config_file() {
    let Some(root) =
        isolated_storage_root("saving_the_startup_prompt_round_trips_in_the_config_file")
    else {
        return;
    };
    open_isolated_storage(&root);

    let mut config = tterm_core::config::load_config_file().expect("load the config");
    config.font_size = 21;
    tterm_core::config::save_config_file(&config).expect("save the config");
    tterm_core::config::security_file::save_prompt_unlock_vault_on_startup(true)
        .expect("enable the startup prompt");

    let reloaded = tterm_core::config::load_config_file().expect("reload the config");
    assert!(reloaded.prompt_unlock_vault_on_startup);
    assert_eq!(reloaded.font_size, 21);

    tterm_core::config::security_file::save_prompt_unlock_vault_on_startup(false)
        .expect("disable the startup prompt");
    assert!(
        !tterm_core::config::load_config_file()
            .expect("reload the config")
            .prompt_unlock_vault_on_startup
    );
}

#[test]
fn listing_and_deleting_known_hosts_round_trips() {
    let Some(root) = isolated_storage_root("listing_and_deleting_known_hosts_round_trips") else {
        return;
    };
    open_isolated_storage(&root);
    let runtime = runtime();

    for (host, port, fingerprint) in [
        ("example.com", 22, "SHA256:one"),
        ("db.example.com", 2222, "SHA256:two"),
    ] {
        tterm_core::ssh::store::save_known_host_entry(tterm_core::ssh::store::KnownHostRecord {
            profile_id: None,
            profile_name: "Work".to_string(),
            host: host.to_string(),
            port,
            algorithm: "ssh-ed25519".to_string(),
            fingerprint: fingerprint.to_string(),
            trusted_at: 1,
        })
        .expect("save a known host");
    }

    let entries = runtime
        .block_on(actions::list_known_hosts())
        .expect("list the known hosts");
    assert_eq!(entries.len(), 2);
    let first = entries[0].id;

    let deleted = runtime
        .block_on(actions::delete_known_hosts(vec![first]))
        .expect("delete the known host");
    assert_eq!(deleted, 1);

    let left = runtime
        .block_on(actions::list_known_hosts())
        .expect("list the remaining known hosts");
    assert_eq!(left.len(), 1);
    assert_ne!(left[0].id, first);
}

struct NoVerifier;

impl UserVerification for NoVerifier {
    fn available(&self) -> bool {
        false
    }

    fn verify(&self, _message: &str) -> Result<(), String> {
        Err("Verification is not available in tests.".to_string())
    }
}

fn seed_profile(id: &str, name: &str) {
    let profile: SavedProfile = serde_json::from_value(serde_json::json!({
        "id": id,
        "name": name,
        "connection_type": "ssh",
        "host": "127.0.0.1",
        "port": 22,
        "username": "user",
        "auth_method": "password",
    }))
    .expect("a seeded profile");
    tterm_core::db::write(|transaction| upsert_profile(transaction, &profile))
        .expect("store the seeded profile");
}

#[test]
fn the_saved_password_and_master_password_flows_round_trip() {
    let Some(root) =
        isolated_storage_root("the_saved_password_and_master_password_flows_round_trip")
    else {
        return;
    };
    open_isolated_storage(&root);
    let runtime = runtime();
    let secrets = SecretStoreState::with_keyring_available(false);
    let data_dir = root.join("data");

    let initial = secrets.get_status().expect("the fresh status");
    assert!(initial.migration_pending);
    assert_eq!(initial.storage_mode, "system");

    let unlocked = runtime
        .block_on(actions::unlock_vault(
            secrets.clone(),
            data_dir.clone(),
            "first".to_string(),
        ))
        .expect("set the first master password");
    assert!(unlocked.unlocked);
    assert!(unlocked.has_master_password);
    assert_eq!(unlocked.storage_mode, "password");
    assert!(!unlocked.migration_pending);

    let locked = runtime
        .block_on(actions::lock_vault(secrets.clone()))
        .expect("lock the vault");
    assert!(!locked.unlocked);

    let reopened = runtime
        .block_on(actions::unlock_vault(
            secrets.clone(),
            data_dir.clone(),
            "first".to_string(),
        ))
        .expect("unlock with the master password");
    assert!(reopened.unlocked);

    seed_profile("profile-1", "Work");
    secrets
        .save_password("profile-1", "hunter2")
        .expect("save a password");
    let entries = runtime
        .block_on(actions::list_saved_secrets(secrets.clone()))
        .expect("list the saved passwords");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].key, "profile-1");
    assert_eq!(entries[0].profile_name, "Work");
    assert_eq!(entries[0].kind, "ssh");

    let required = runtime
        .block_on(actions::reveal_saved_secret(
            secrets.clone(),
            "profile-1".to_string(),
        ))
        .expect_err("a reveal needs verification");
    assert!(required.starts_with(VERIFICATION_REQUIRED));

    runtime
        .block_on(actions::verify_user(
            secrets.clone(),
            Arc::new(NoVerifier),
            VerificationPurpose::Reveal,
            Some("first".to_string()),
        ))
        .expect("verify with the master password");
    let shown = runtime
        .block_on(actions::reveal_saved_secret(
            secrets.clone(),
            "profile-1".to_string(),
        ))
        .expect("reveal the saved password");
    assert_eq!(shown, "hunter2");

    let changed = runtime
        .block_on(actions::change_vault_password(
            secrets.clone(),
            "first".to_string(),
            "second".to_string(),
        ))
        .expect("change the master password");
    assert!(changed.unlocked);
    runtime
        .block_on(actions::lock_vault(secrets.clone()))
        .expect("lock the vault again");
    assert_eq!(
        runtime
            .block_on(actions::unlock_vault(
                secrets.clone(),
                data_dir.clone(),
                "first".to_string(),
            ))
            .expect_err("the old password no longer works"),
        "Incorrect master password."
    );
    assert!(
        runtime
            .block_on(actions::unlock_vault(
                secrets.clone(),
                data_dir.clone(),
                "second".to_string(),
            ))
            .expect("unlock with the new password")
            .unlocked
    );

    assert_eq!(
        runtime
            .block_on(actions::remove_master_password(secrets.clone()))
            .expect_err("password mode needs its master password"),
        "The master password is required in this storage mode."
    );

    assert!(
        runtime
            .block_on(actions::delete_saved_secret(
                secrets.clone(),
                "profile-1".to_string(),
            ))
            .expect("delete the saved password")
    );
    assert!(
        secrets
            .get_password("profile-1")
            .expect("read the deleted password")
            .is_none()
    );
}

#[gpui_kit::test]
async fn saving_the_startup_prompt_publishes_it_only_after_the_write(cx: &mut TestAppContext) {
    let runtime = runtime();
    let writes = Arc::new(std::sync::Mutex::new(Vec::new()));
    let recorded = Arc::clone(&writes);
    let writer: crate::config_state::PromptUnlockVaultWriter = Arc::new(move |enabled| {
        recorded
            .lock()
            .expect("startup prompt writes")
            .push(enabled);
        Ok(())
    });
    let state = cx.update(|cx| {
        cx.new(|_| {
            crate::config_state::ConfigState::with_prompt_unlock_vault_writer(
                tterm_core::config::AppConfig::default(),
                runtime.handle(),
                writer,
            )
        })
    });
    cx.executor().allow_parking();

    let result = cx
        .update(|cx| actions::save_prompt_unlock_on_startup(&state, true, cx))
        .await;

    assert_eq!(result, Ok(()));
    assert_eq!(*writes.lock().expect("startup prompt writes"), [true]);
    assert!(cx.read(|app| state.read(app).prompt_unlock_vault_on_startup()));
}

#[test]
fn a_busy_action_blocks_a_second_one_until_it_finishes() {
    let mut state = state_with(status("password", true, true, false));
    assert!(!state.busy());
    state.busy_action = Some(VaultAction::Idle);
    assert!(!state.busy());
    state.busy_action = Some(VaultAction::Unlock);
    assert!(state.busy());
    assert!(state.submitting());
}

#[test]
fn known_host_details_leave_out_a_missing_connection_name() {
    assert_eq!(
        known_host_details(Some("Work"), "ssh-ed25519", "trusted 2026-01-01"),
        "Work · ssh-ed25519 · trusted 2026-01-01"
    );
    // A jump host is trusted per endpoint, so its line starts with the
    // algorithm instead of an empty part that prints a leading separator.
    assert_eq!(
        known_host_details(None, "ssh-ed25519", "trusted 2026-01-01"),
        "ssh-ed25519 · trusted 2026-01-01"
    );
    assert_eq!(
        known_host_details(Some(""), "ed25519", "trusted"),
        "ed25519 · trusted"
    );
}

#[test]
fn known_hosts_filter_matches_a_connection_name_alone() {
    let mut state = SecuritySettingState {
        known_hosts: vec![
            host(
                1,
                "example.com",
                22,
                "ssh-ed25519",
                "SHA256:AbCdEf",
                Some("Prod"),
            ),
            host(2, "10.0.0.4", 2222, "rsa-sha2-512", "SHA256:ZzYyXx", None),
        ],
        known_hosts_query: "prod".to_string(),
        ..SecuritySettingState::default()
    };

    assert_eq!(
        state
            .filtered_known_hosts()
            .into_iter()
            .map(|entry| entry.id)
            .collect::<Vec<_>>(),
        [1]
    );
    state.known_hosts_query = "work".to_string();
    assert!(
        state.filtered_known_hosts().is_empty(),
        "the jump host has no connection name to match"
    );
}

#[test]
fn a_reveal_timer_is_stale_after_a_newer_reveal_a_lock_or_a_close() {
    assert!(reveal_timer_is_current(true, 3, 3, 5, 5));
    assert!(!reveal_timer_is_current(false, 3, 3, 5, 5));
    assert!(!reveal_timer_is_current(true, 4, 3, 5, 5));
    assert!(!reveal_timer_is_current(true, 3, 3, 6, 5));
}

#[test]
fn the_verification_method_line_follows_the_device() {
    assert_eq!(
        verification_method_key("masterPassword"),
        keys::security::VERIFY_METHOD_MASTER_PASSWORD
    );
    assert_eq!(
        verification_method_key("none"),
        keys::security::VERIFY_METHOD_NONE
    );
    let system = if cfg!(target_os = "macos") {
        keys::security::VERIFY_METHOD_SYSTEM_MAC
    } else {
        keys::security::VERIFY_METHOD_SYSTEM
    };
    assert_eq!(verification_method_key("system"), system);
}

mod support;

use gpui_kit::Entity;
use gpui_kit::test::TestWindowExt as _;

use super::state::{PendingVerifiedAction, SecurityConfirmKind, VerificationPromptState};
use super::{
    CHOOSE_PASSWORD_CARD_ID, CHOOSE_PASSWORD_SUBMIT_ID, CONFIRM_CANCEL_ID, CONFIRM_DIALOG_ID,
    IMPORT_DIALOG_ID, IMPORT_NAME_ID, IMPORT_PATH_ID, KEYRING_ALERT_ID, KNOWN_HOST_TOGGLE_PREFIX,
    KNOWN_HOSTS_CARD_ID, KNOWN_HOSTS_SEARCH_CLEAR_ID, KNOWN_HOSTS_SEARCH_ID,
    KNOWN_HOSTS_SELECT_ALL_ID, LOCK_CARD_ID, MASTER_PASSWORD_CARD_ID, MODE_MEMORY_ID,
    MODE_PASSWORD_ID, MODE_SYSTEM_ID, PAGE_ID, RENAME_DIALOG_ID, RENAME_NAME_ID,
    SAVED_SECRET_COPY_PREFIX, SAVED_SECRET_REVEAL_PREFIX, SAVED_SECRET_ROW_PREFIX,
    SAVED_SECRET_TOGGLE_PREFIX, SAVED_SECRETS_CARD_ID, SAVED_SECRETS_DELETE_SELECTED_ID,
    SAVED_SECRETS_NO_MATCHES_ID, SAVED_SECRETS_SEARCH_CLEAR_ID, SAVED_SECRETS_SEARCH_ID,
    SECURITY_NOTICE_DISMISS_ID, SECURITY_NOTICE_ID, SSH_KEY_ROW_PREFIX, SSH_KEY_TOGGLE_PREFIX,
    SSH_KEYS_CARD_ID, SSH_KEYS_DELETE_SELECTED_ID, SSH_KEYS_NO_MATCHES_ID,
    SSH_KEYS_SEARCH_CLEAR_ID, SSH_KEYS_SEARCH_ID, SSH_KEYS_SELECT_ALL_ID, STARTUP_PROMPT_CARD_ID,
    STORAGE_SECTION_ID, SYSTEM_UNLOCK_CARD_ID, SYSTEM_UNLOCK_RESET_ID, SYSTEM_UNLOCK_RETRY_ID,
    UNLOCK_CARD_ID, UNLOCK_CONFIRM_PASSWORD_ID, UNLOCK_NEW_PASSWORD_ID, UNLOCK_PASSWORD_ID,
    UNLOCK_SUBMIT_ID, VERIFY_DIALOG_ID, VERIFY_PASSWORD_ID,
};

/// A page drawn from `state`, then checked for the selectors it should show.
fn drawn(
    cx: &mut TestAppContext,
    state: SecuritySettingState,
) -> (
    support::Fixture,
    Entity<super::SecuritySetting>,
    &mut gpui_kit::VisualTestContext,
) {
    let (fixture, page) = support::page(cx);
    let probe = page.clone();
    let (_, visual) = cx.add_window_view(move |_, _| support::Probe { page: probe });
    let opening = page.clone();
    visual.update(|window, cx| support::open(&opening, state, window, cx));
    visual.update(|window, cx| window.draw(cx).clear(cx));
    (fixture, page, visual)
}

/// Asserts each selector was laid out.
fn assert_drawn(visual: &mut gpui_kit::VisualTestContext, ids: &[&str]) {
    for id in ids {
        let id: &'static str = Box::leak(id.to_string().into_boxed_str());
        assert!(visual.debug_bounds(id).is_some(), "{id} should be laid out");
    }
}

/// Whether an element with `id` was laid out in the last frame.
fn is_drawn(visual: &mut gpui_kit::VisualTestContext, id: &str) -> bool {
    let id: &'static str = Box::leak(id.to_string().into_boxed_str());
    visual.debug_bounds(id).is_some()
}

/// Clicks an observed element by its id.
fn click_id(visual: &mut gpui_kit::VisualTestContext, id: &str) {
    visual.update(|window, cx| window.click(id.to_owned(), cx));
}

/// Waits for an action on the page to report back, rendering frames.
fn wait_for_state(
    visual: &mut gpui_kit::VisualTestContext,
    page: &Entity<super::SecuritySetting>,
    what: &str,
    mut ready: impl FnMut(&SecuritySettingState) -> bool,
) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        visual.run_until_parked();
        let done = visual.update(|window, cx| {
            window.render_frame(cx);
            ready(page.read(cx).state())
        });
        if done {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// A page drawn over an isolated database and config directory, so its core
/// actions can succeed. Each test using it runs in a child process.
fn isolated_page_drawn(
    cx: &mut TestAppContext,
    state: SecuritySettingState,
) -> (
    support::Fixture,
    Entity<super::SecuritySetting>,
    &mut gpui_kit::VisualTestContext,
) {
    let (fixture, page) = support::page(cx);
    let root = fixture
        .services
        .shared
        .paths
        .config_dir
        .parent()
        .expect("the fixture's storage root")
        .to_path_buf();
    open_isolated_storage(&root);
    let probe = page.clone();
    let (_, visual) = cx.add_window_view(move |_, _| support::Probe { page: probe });
    let opening = page.clone();
    visual.update(|window, cx| support::open(&opening, state, window, cx));
    (fixture, page, visual)
}

fn saved_secret(key: &str, label: &str, kind: &str) -> SavedSecretEntry {
    SavedSecretEntry {
        key: key.to_string(),
        profile_id: format!("profile-{key}"),
        profile_name: "Work".to_string(),
        label: label.to_string(),
        kind: kind.to_string(),
    }
}

fn vault_key(id: &str, name: &str) -> VaultKeySummary {
    VaultKeySummary {
        id: id.to_string(),
        name: name.to_string(),
        algorithm: "ssh-ed25519".to_string(),
        fingerprint: "SHA256:abcdefghijklmnopqrstuvwxyz0123456789".to_string(),
        public_key: "ssh-ed25519 AAAA".to_string(),
        encrypted: true,
        passphrase_saved: true,
        has_certificate: true,
        certificate_valid_before: Some(1_800_000_000),
        created_at: 1_700_000_000_000,
        used_by: vec!["Work".to_string()],
    }
}

fn listed_state() -> SecuritySettingState {
    SecuritySettingState {
        saved_secrets: vec![saved_secret("profile-1", "Work password", "ssh")],
        vault_keys: vec![vault_key("key-1", "work-key")],
        known_hosts: vec![host(
            1,
            "example.com",
            22,
            "ssh-ed25519",
            "SHA256:one",
            Some("Work"),
        )],
        revealed_secret_key: Some("profile-1".to_string()),
        revealed_password: Some("hunter2".to_string()),
        ..state_with(status("password", true, true, false))
    }
}

#[gpui_kit::test]
fn the_unloaded_page_renders_the_storage_mode_and_every_card(cx: &mut TestAppContext) {
    let (_fixture, _page, visual) = drawn(cx, SecuritySettingState::default());

    assert_drawn(
        visual,
        &[
            PAGE_ID,
            STORAGE_SECTION_ID,
            KEYRING_ALERT_ID,
            MODE_SYSTEM_ID,
            MODE_PASSWORD_ID,
            MODE_MEMORY_ID,
            SAVED_SECRETS_CARD_ID,
            SSH_KEYS_CARD_ID,
            KNOWN_HOSTS_CARD_ID,
        ],
    );
    for absent in [
        LOCK_CARD_ID,
        MASTER_PASSWORD_CARD_ID,
        STARTUP_PROMPT_CARD_ID,
        UNLOCK_CARD_ID,
    ] {
        assert!(
            visual.debug_bounds(absent).is_none(),
            "{absent} should stay hidden before the status loads"
        );
    }
}

#[gpui_kit::test]
fn a_loaded_password_mode_page_shows_the_lists_and_the_master_password_cards(
    cx: &mut TestAppContext,
) {
    let (_fixture, _page, visual) = drawn(cx, listed_state());

    assert_drawn(
        visual,
        &[
            PAGE_ID,
            LOCK_CARD_ID,
            MASTER_PASSWORD_CARD_ID,
            STARTUP_PROMPT_CARD_ID,
            SAVED_SECRETS_CARD_ID,
            &format!("{SAVED_SECRET_ROW_PREFIX}profile-1"),
            &format!("{SAVED_SECRET_REVEAL_PREFIX}profile-1"),
            &format!("{SAVED_SECRET_COPY_PREFIX}profile-1"),
            SSH_KEYS_CARD_ID,
            &format!("{SSH_KEY_ROW_PREFIX}key-1"),
            KNOWN_HOSTS_CARD_ID,
            &format!("{KNOWN_HOST_TOGGLE_PREFIX}1"),
        ],
    );
}

#[gpui_kit::test]
fn a_locked_password_mode_shows_the_unlock_form(cx: &mut TestAppContext) {
    let (_fixture, page, visual) = drawn(cx, state_with(status("password", false, true, false)));

    assert_drawn(
        visual,
        &[UNLOCK_CARD_ID, UNLOCK_PASSWORD_ID, UNLOCK_SUBMIT_ID],
    );
    let unlock_purpose = visual.update(|_, cx| page.read(cx).unlock_purpose());
    assert_eq!(unlock_purpose, Some(UnlockPurpose::Unlock));
}

#[gpui_kit::test]
fn choosing_the_first_master_password_shows_its_card(cx: &mut TestAppContext) {
    let state = SecuritySettingState {
        choosing_password_mode: true,
        ..state_with(status("password", false, false, false))
    };
    let (_fixture, _page, visual) = drawn(cx, state);

    assert_drawn(
        visual,
        &[CHOOSE_PASSWORD_CARD_ID, CHOOSE_PASSWORD_SUBMIT_ID],
    );
}

#[gpui_kit::test]
fn the_failed_automatic_unlock_offers_a_retry_and_a_reset(cx: &mut TestAppContext) {
    let (_fixture, _page, visual) = drawn(cx, state_with(status("system", false, true, false)));

    assert_drawn(
        visual,
        &[
            SYSTEM_UNLOCK_CARD_ID,
            SYSTEM_UNLOCK_RETRY_ID,
            SYSTEM_UNLOCK_RESET_ID,
        ],
    );
}

#[gpui_kit::test]
fn the_confirmation_dialog_renders_and_its_cancel_dismisses_it(cx: &mut TestAppContext) {
    let state = SecuritySettingState {
        confirm: Some(SecurityConfirmKind::DeleteSavedSecret {
            key: "profile-1".to_string(),
            label: "Work password".to_string(),
        }),
        ..listed_state()
    };
    let (_fixture, page, visual) = drawn(cx, state);

    assert_drawn(visual, &[CONFIRM_DIALOG_ID, CONFIRM_CANCEL_ID]);
    support::click(visual, CONFIRM_CANCEL_ID);
    assert_eq!(
        visual.update(|_, cx| page.read(cx).state.confirm.clone()),
        None
    );
}

#[gpui_kit::test]
fn the_import_and_rename_dialogs_render_their_fields(cx: &mut TestAppContext) {
    let importing = SecuritySettingState {
        import_key: Some(ImportKeyDraft::default()),
        ..listed_state()
    };
    let (_fixture, page, visual) = drawn(cx, importing);
    assert_drawn(visual, &[IMPORT_DIALOG_ID, IMPORT_PATH_ID, IMPORT_NAME_ID]);
    visual.update(|_, cx| {
        page.update(cx, |page, cx| {
            page.state.import_key = None;
            page.state.rename_key = Some(RenameKeyDraft::for_key(
                "key-1".to_string(),
                "work-key".to_string(),
            ));
            cx.notify();
        });
    });
    visual.update(|window, cx| window.draw(cx).clear(cx));
    assert_drawn(visual, &[RENAME_DIALOG_ID, RENAME_NAME_ID]);
}

#[gpui_kit::test]
fn the_verification_dialog_renders_the_master_password_field(cx: &mut TestAppContext) {
    let state = SecuritySettingState {
        verification: Some(VerificationPromptState {
            purpose: VerificationPurpose::Reveal,
            pending_action: PendingVerifiedAction::RevealSecret("profile-1".to_string()),
            password: String::new(),
            error: None,
            submitting: false,
        }),
        ..listed_state()
    };
    let (_fixture, _page, visual) = drawn(cx, state);

    assert_drawn(visual, &[VERIFY_DIALOG_ID, VERIFY_PASSWORD_ID]);
}

#[gpui_kit::test]
fn closing_the_page_drops_its_inputs_and_every_dialog(cx: &mut TestAppContext) {
    let state = SecuritySettingState {
        confirm: Some(SecurityConfirmKind::ResetSavedPasswords),
        ..listed_state()
    };
    let (_fixture, page, visual) = drawn(cx, state);
    assert!(visual.update(|_, cx| page.read(cx).dialog_open()));

    let closed =
        visual.update(|window, cx| page.update(cx, |page, cx| page.close_page(window, cx)));
    assert!(closed, "an idle page closes");
    visual.update(|_, cx| {
        let page = page.read(cx);
        assert!(!page.dialog_open());
        assert!(
            page.inputs.is_none(),
            "the inputs, and their passwords, are gone"
        );
        assert_eq!(page.state, SecuritySettingState::default());
    });
}

#[gpui_kit::test]
fn escape_dismisses_an_open_dialog_once_and_reports_it_was_used(cx: &mut TestAppContext) {
    let state = SecuritySettingState {
        confirm: Some(SecurityConfirmKind::RemoveRecoveryPassword),
        ..listed_state()
    };
    let (_fixture, page, visual) = drawn(cx, state);

    let dismissed =
        visual.update(|window, cx| page.update(cx, |page, cx| page.dismiss_dialog(window, cx)));
    assert!(dismissed);
    assert!(!visual.update(|_, cx| page.read(cx).dialog_open()));
    let again =
        visual.update(|window, cx| page.update(cx, |page, cx| page.dismiss_dialog(window, cx)));
    assert!(!again, "Escape is reported only while a dialog is open");
}

#[gpui_kit::test]
fn the_search_field_matches_the_action_button_height(cx: &mut TestAppContext) {
    let state = SecuritySettingState {
        known_hosts: vec![host(
            1,
            "example.com",
            22,
            "ssh-ed25519",
            "SHA256:one",
            Some("Work"),
        )],
        ..state_with(status("password", true, true, false))
    };
    let (_fixture, _page, visual) = drawn(cx, state);

    let field_selector = format!("{KNOWN_HOSTS_SEARCH_ID}-field");
    let field_selector: &'static str = Box::leak(field_selector.into_boxed_str());
    let field = visual
        .debug_bounds(field_selector)
        .expect("the known hosts search field");
    let button = visual
        .debug_bounds(KNOWN_HOSTS_SELECT_ALL_ID)
        .expect("the select all action button");
    let field_height = f32::from(field.size.height);
    let button_height = f32::from(button.size.height);
    assert!(
        (field_height - 32.0).abs() <= 0.5,
        "the search field is 32 px tall, found {field_height}"
    );
    assert!(
        (field_height - button_height).abs() <= 0.5,
        "the search field height {field_height} matches the action button {button_height}"
    );
}

#[gpui_kit::test]
fn each_search_clear_button_empties_its_query(cx: &mut TestAppContext) {
    let mut work = saved_secret("profile-1", "Work password", "ssh");
    work.profile_name = "Prod SSH".to_string();
    let mut work_key = vault_key("key-1", "work-key");
    work_key.used_by = vec!["Work".to_string()];
    let state = SecuritySettingState {
        known_hosts: vec![
            host(
                1,
                "example.com",
                22,
                "ssh-ed25519",
                "SHA256:one",
                Some("Work"),
            ),
            host(2, "10.0.0.4", 2222, "rsa-sha2-512", "SHA256:two", None),
        ],
        saved_secrets: vec![work],
        vault_keys: vec![work_key],
        ..state_with(status("password", true, true, false))
    };
    let (_fixture, page, visual) = drawn(cx, state);
    visual.simulate_resize(gpui_kit::size(gpui_kit::px(1000.0), gpui_kit::px(4000.0)));
    visual.update(|window, cx| window.render_frame(cx));

    type SearchPicker =
        fn(&super::inputs::SecurityInputs) -> &Entity<gpui_kit::component::input::InputState>;
    let cases: [(&str, &str, &str, SearchPicker); 3] = [
        (
            super::KNOWN_HOSTS_SEARCH_ID,
            KNOWN_HOSTS_SEARCH_CLEAR_ID,
            "2222",
            |inputs| &inputs.known_hosts_query,
        ),
        (
            SAVED_SECRETS_SEARCH_ID,
            SAVED_SECRETS_SEARCH_CLEAR_ID,
            "work",
            |inputs| &inputs.saved_secrets_query,
        ),
        (
            SSH_KEYS_SEARCH_ID,
            SSH_KEYS_SEARCH_CLEAR_ID,
            "work",
            |inputs| &inputs.vault_keys_query,
        ),
    ];
    for (id, clear_id, query, pick) in cases {
        support::click(visual, id);
        visual.update(|window, cx| {
            let input = page.read(cx).input(pick).expect("the search field exists");
            input.update(cx, |input, cx| input.focus(window, cx));
        });
        visual.simulate_input(query);
        visual.update(|window, cx| window.render_frame(cx));
        assert_drawn(visual, &[clear_id]);
        support::click(visual, clear_id);
        visual.update(|window, cx| window.render_frame(cx));
        let value = visual.update(|_, cx| page.read(cx).input_text(cx, pick));
        assert!(value.is_empty(), "{id} clear empties the input");
        assert!(
            !is_drawn(visual, clear_id),
            "{clear_id} hides after clearing"
        );
    }
    let state = visual.update(|_, cx| page.read(cx).state.clone());
    assert_eq!(state.known_hosts_query, "");
    assert_eq!(state.saved_secrets_query, "");
    assert_eq!(state.vault_keys_query, "");
}

#[gpui_kit::test]
fn typing_in_the_search_filters_the_trusted_hosts(cx: &mut TestAppContext) {
    let state = SecuritySettingState {
        known_hosts: vec![
            host(
                1,
                "example.com",
                22,
                "ssh-ed25519",
                "SHA256:one",
                Some("Work"),
            ),
            host(2, "10.0.0.4", 2222, "rsa-sha2-512", "SHA256:two", None),
        ],
        ..state_with(status("password", true, true, false))
    };
    let (_fixture, page, visual) = drawn(cx, state);

    support::click(visual, super::KNOWN_HOSTS_SEARCH_ID);
    visual.update(|window, cx| {
        let input = page
            .read(cx)
            .input(|inputs| &inputs.known_hosts_query)
            .expect("the search field exists");
        input.update(cx, |input, cx| input.focus(window, cx));
    });
    visual.simulate_input("2222");
    visual.update(|window, cx| window.render_frame(cx));

    let (query, shown) = visual.update(|_, cx| {
        let page = page.read(cx);
        let shown = page
            .state
            .filtered_known_hosts()
            .into_iter()
            .map(|entry| entry.id)
            .collect::<Vec<_>>();
        (page.state.known_hosts_query.clone(), shown)
    });
    assert_eq!(query, "2222");
    assert_eq!(shown, [2]);
}

#[gpui_kit::test]
fn typing_in_the_saved_secrets_search_filters_rows_and_shows_no_matches(cx: &mut TestAppContext) {
    let mut work = saved_secret("profile-1", "Work password", "ssh");
    work.profile_name = "Prod SSH".to_string();
    let mut home = saved_secret("profile-2", "Home password", "sudo");
    home.profile_name = "Staging Box".to_string();
    let state = SecuritySettingState {
        saved_secrets: vec![work, home],
        ..state_with(status("password", true, true, false))
    };
    let (_fixture, page, visual) = drawn(cx, state);

    assert_drawn(
        visual,
        &[
            &format!("{SAVED_SECRET_ROW_PREFIX}profile-1"),
            &format!("{SAVED_SECRET_ROW_PREFIX}profile-2"),
        ],
    );
    support::click(visual, SAVED_SECRETS_SEARCH_ID);
    visual.update(|window, cx| {
        let input = page
            .read(cx)
            .input(|inputs| &inputs.saved_secrets_query)
            .expect("the search field exists");
        input.update(cx, |input, cx| input.focus(window, cx));
    });
    visual.simulate_input("work");
    visual.update(|window, cx| window.render_frame(cx));

    let query = visual.update(|_, cx| page.read(cx).state.saved_secrets_query.clone());
    assert_eq!(query, "work");
    assert!(
        is_drawn(visual, &format!("{SAVED_SECRET_ROW_PREFIX}profile-1")),
        "the matching saved password stays visible"
    );
    assert!(
        !is_drawn(visual, &format!("{SAVED_SECRET_ROW_PREFIX}profile-2")),
        "the other saved password is filtered out"
    );

    click_id(visual, &format!("{SAVED_SECRET_TOGGLE_PREFIX}profile-1"));
    assert_eq!(
        visual.update(|_, cx| page.read(cx).state.selected_saved_secret_keys.clone()),
        ["profile-1"]
    );
    assert_drawn(visual, &[SAVED_SECRETS_DELETE_SELECTED_ID]);

    support::click(visual, SAVED_SECRETS_SEARCH_ID);
    visual.update(|window, cx| {
        let input = page
            .read(cx)
            .input(|inputs| &inputs.saved_secrets_query)
            .expect("the search field exists");
        input.update(cx, |input, cx| input.focus(window, cx));
    });
    visual.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    });
    visual.simulate_input("missing");
    visual.update(|window, cx| window.render_frame(cx));

    assert_drawn(visual, &[SAVED_SECRETS_NO_MATCHES_ID]);
    assert!(!is_drawn(
        visual,
        &format!("{SAVED_SECRET_ROW_PREFIX}profile-1")
    ));
}

#[gpui_kit::test]
fn typing_in_the_ssh_keys_search_filters_rows_and_shows_no_matches(cx: &mut TestAppContext) {
    let mut work = vault_key("key-1", "work-key");
    work.used_by = vec!["Work".to_string()];
    let mut home = vault_key("key-2", "home-key");
    home.used_by = vec!["Home".to_string()];
    let state = SecuritySettingState {
        vault_keys: vec![work, home],
        ..state_with(status("password", true, true, false))
    };
    let (_fixture, page, visual) = drawn(cx, state);
    visual.simulate_resize(gpui_kit::size(gpui_kit::px(1000.0), gpui_kit::px(1400.0)));
    visual.update(|window, cx| window.render_frame(cx));

    support::click(visual, SSH_KEYS_SEARCH_ID);
    visual.update(|window, cx| {
        let input = page
            .read(cx)
            .input(|inputs| &inputs.vault_keys_query)
            .expect("the search field exists");
        input.update(cx, |input, cx| input.focus(window, cx));
    });
    visual.simulate_input("work");
    visual.update(|window, cx| window.render_frame(cx));

    let query = visual.update(|_, cx| page.read(cx).state.vault_keys_query.clone());
    assert_eq!(query, "work");
    assert!(
        is_drawn(visual, &format!("{SSH_KEY_ROW_PREFIX}key-1")),
        "the matching key stays visible"
    );
    assert!(
        !is_drawn(visual, &format!("{SSH_KEY_ROW_PREFIX}key-2")),
        "the other key is filtered out"
    );

    click_id(visual, &format!("{SSH_KEY_TOGGLE_PREFIX}key-1"));
    assert_eq!(
        visual.update(|_, cx| page.read(cx).state.selected_vault_key_ids.clone()),
        ["key-1"]
    );
    assert_drawn(visual, &[SSH_KEYS_DELETE_SELECTED_ID]);

    support::click(visual, SSH_KEYS_SEARCH_ID);
    visual.update(|window, cx| {
        let input = page
            .read(cx)
            .input(|inputs| &inputs.vault_keys_query)
            .expect("the search field exists");
        input.update(cx, |input, cx| input.focus(window, cx));
    });
    visual.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    });
    visual.simulate_input("missing");
    visual.update(|window, cx| window.render_frame(cx));

    assert_drawn(visual, &[SSH_KEYS_NO_MATCHES_ID]);
    assert!(!is_drawn(visual, &format!("{SSH_KEY_ROW_PREFIX}key-1")));

    for (mode, unlocked) in [("password", false), ("memory", true)] {
        visual.update(|_, cx| {
            page.update(cx, |page, cx| {
                page.state.status = status(mode, unlocked, true, false);
                page.state.vault_keys_query.clear();
                cx.notify();
            });
        });
        visual.update(|window, cx| window.render_frame(cx));
        assert!(
            !is_drawn(visual, SSH_KEYS_SEARCH_ID),
            "the search toolbar is hidden in {mode} mode when unlocked is {unlocked}"
        );
        assert!(!is_drawn(visual, SSH_KEYS_SELECT_ALL_ID));
    }
}

#[gpui_kit::test]
fn submitting_an_empty_import_dialog_reports_the_missing_file(cx: &mut TestAppContext) {
    let state = SecuritySettingState {
        import_key: Some(ImportKeyDraft::default()),
        ..listed_state()
    };
    let (_fixture, page, visual) = drawn(cx, state);

    visual.update(|_, cx| page.update(cx, |page, cx| page.submit_typed_import(cx)));

    let error = visual.update(|_, cx| {
        page.read(cx)
            .state
            .import_key
            .clone()
            .and_then(|draft| draft.error)
    });
    assert_eq!(error.as_deref(), Some("Choose a private key file."));
}

#[gpui_kit::test]
fn a_master_password_verification_opens_the_prompt_for_each_pending_action(
    cx: &mut TestAppContext,
) {
    let (_fixture, page) = support::page(cx);
    let mut state = state_with(status("password", true, true, false));
    state.status.verification_method = "masterPassword".to_string();
    page.update(cx, |page, _| page.state = state);

    let cases = [
        (
            PendingVerifiedAction::RevealSecret("profile-1".to_string()),
            VerificationPurpose::Reveal,
        ),
        (
            PendingVerifiedAction::RemoveRecoveryPassword,
            VerificationPurpose::Sensitive,
        ),
        (
            PendingVerifiedAction::ExportVaultKey {
                id: "key-1".to_string(),
                path: "/tmp/id_ed25519".to_string(),
                has_certificate: true,
            },
            VerificationPurpose::Sensitive,
        ),
    ];
    for (action, purpose) in cases {
        let handled = page.update(cx, |page, cx| {
            page.state.verification = None;
            page.handle_verification_required(
                &format!("{VERIFICATION_REQUIRED}masterPassword"),
                action.clone(),
                cx,
            )
        });
        assert!(handled);
        let (verification, confirm) = cx.read(|app| {
            let page = page.read(app);
            (page.state.verification.clone(), page.state.confirm.clone())
        });
        let prompt = verification.expect("the master password prompt opens");
        assert_eq!(prompt.purpose, purpose);
        assert_eq!(prompt.pending_action, action);
        assert_eq!(confirm, None, "no confirmation dialog is opened first");
    }
}

#[gpui_kit::test]
fn a_system_verification_runs_without_opening_the_password_prompt(cx: &mut TestAppContext) {
    let (_fixture, page) = support::page(cx);
    let mut state = state_with(status("system", true, true, false));
    state.status.verification_method = "system".to_string();
    page.update(cx, |page, _| page.state = state);

    let handled = page.update(cx, |page, cx| {
        page.handle_verification_required(
            &format!("{VERIFICATION_REQUIRED}system"),
            PendingVerifiedAction::RemoveRecoveryPassword,
            cx,
        )
    });
    assert!(handled);
    let (verification, busy) = cx.read(|app| {
        let page = page.read(app);
        (page.state.verification.clone(), page.state.busy_action)
    });
    assert_eq!(
        verification, None,
        "Touch ID and Windows Hello never open the master password dialog"
    );
    assert_eq!(busy, Some(VaultAction::VerifyUser));
}

#[gpui_kit::test]
fn an_ordinary_error_does_not_start_verification(cx: &mut TestAppContext) {
    let (_fixture, page) = support::page(cx);
    page.update(cx, |page, _| {
        page.state = state_with(status("password", true, true, false));
    });

    let handled = page.update(cx, |page, cx| {
        page.handle_verification_required(
            "The key file is damaged.",
            PendingVerifiedAction::RemoveRecoveryPassword,
            cx,
        )
    });
    assert!(!handled);
    assert!(cx.read(|app| page.read(app).state.verification.is_none()));
}

#[gpui_kit::test]
fn the_delete_key_question_names_the_connections_that_use_it(cx: &mut TestAppContext) {
    let (_fixture, page) = support::page(cx);
    let mut used = listed_state();
    used.confirm = Some(SecurityConfirmKind::DeleteVaultKey {
        id: "key-1".to_string(),
        name: "work-key".to_string(),
        used_by: vec!["Work".to_string(), "Laptop".to_string()],
    });
    page.update(cx, |page, _| page.state = used);
    let (title, description) = page.update(cx, |page, cx| super::dialogs::confirm_text(page, cx));
    assert_eq!(title, "Delete this key?");
    assert!(description.contains("work-key"));
    assert!(
        description.contains("Work, Laptop"),
        "the warning names every connection that would lose the key: {description}"
    );

    let mut unused = listed_state();
    unused.confirm = Some(SecurityConfirmKind::DeleteVaultKey {
        id: "key-1".to_string(),
        name: "work-key".to_string(),
        used_by: Vec::new(),
    });
    page.update(cx, |page, _| page.state = unused);
    let (_, description) = page.update(cx, |page, cx| super::dialogs::confirm_text(page, cx));
    assert!(description.contains("work-key"));
    assert!(
        !description.contains("is used by"),
        "a key no connection uses gets the plain question: {description}"
    );
}

#[gpui_kit::test]
fn delete_selected_saved_secrets_confirm_text_names_one_or_counts_many(cx: &mut TestAppContext) {
    let (_fixture, page) = support::page(cx);
    let mut state = listed_state();
    state.saved_secrets = vec![
        saved_secret("key-1", "Work password", "ssh"),
        saved_secret("key-2", "Home password", "sudo"),
    ];
    state.confirm = Some(SecurityConfirmKind::DeleteSavedSecrets {
        keys: vec!["key-1".to_string()],
    });
    page.update(cx, |page, _| page.state = state.clone());
    let (title, description) = page.update(cx, |page, cx| super::dialogs::confirm_text(page, cx));
    assert_eq!(title, "Delete saved password");
    assert_eq!(description, "Delete the saved password for Work password?");

    state.confirm = Some(SecurityConfirmKind::DeleteSavedSecrets {
        keys: vec!["key-1".to_string(), "key-2".to_string()],
    });
    page.update(cx, |page, _| page.state = state);
    let (title, description) = page.update(cx, |page, cx| super::dialogs::confirm_text(page, cx));
    assert_eq!(title, "Delete selected passwords?");
    assert_eq!(description, "Delete 2 selected saved passwords?");

    let title = page.update(cx, |page, cx| {
        page.locale
            .update(cx, |locale, cx| locale.set_language(Language::Zh, cx));
        super::dialogs::confirm_text(page, cx).0
    });
    assert_eq!(title, "删除所选密码？");
}

#[gpui_kit::test]
fn delete_selected_vault_keys_confirm_text_warns_when_any_key_is_used(cx: &mut TestAppContext) {
    let (_fixture, page) = support::page(cx);
    let mut state = listed_state();
    let mut used = vault_key("key-1", "work-key");
    used.used_by = vec!["Work".to_string(), "Laptop".to_string()];
    let mut unused = vault_key("key-2", "laptop-key");
    unused.used_by.clear();
    state.vault_keys = vec![used, unused];

    state.confirm = Some(SecurityConfirmKind::DeleteVaultKeys {
        ids: vec!["key-1".to_string(), "key-2".to_string()],
        used_by: Vec::new(),
    });
    page.update(cx, |page, _| page.state = state.clone());
    let (title, description) = page.update(cx, |page, cx| super::dialogs::confirm_text(page, cx));
    assert_eq!(title, "Delete selected keys?");
    assert!(description.contains("2 selected keys"));
    assert!(!description.contains("used by"));

    state.confirm = Some(SecurityConfirmKind::DeleteVaultKeys {
        ids: vec!["key-1".to_string(), "key-2".to_string()],
        used_by: vec!["Work".to_string(), "Laptop".to_string()],
    });
    page.update(cx, |page, _| page.state = state.clone());
    let (_, description) = page.update(cx, |page, cx| super::dialogs::confirm_text(page, cx));
    assert!(description.contains("2 selected keys"));
    assert!(description.contains("Work, Laptop"));

    state.confirm = Some(SecurityConfirmKind::DeleteVaultKeys {
        ids: vec!["key-1".to_string()],
        used_by: vec!["Work".to_string(), "Laptop".to_string()],
    });
    page.update(cx, |page, _| page.state = state);
    let (title, description) = page.update(cx, |page, cx| super::dialogs::confirm_text(page, cx));
    assert_eq!(title, "Delete this key?");
    assert!(description.contains("work-key"));
    assert!(description.contains("Work, Laptop"));
}

#[gpui_kit::test]
fn choosing_a_storage_mode_switches_without_a_confirmation(cx: &mut TestAppContext) {
    let (_fixture, page, visual) = drawn(cx, listed_state());

    visual.update(|_, cx| {
        page.update(cx, |page, cx| page.request_storage_mode("memory", cx));
    });

    let (confirm, busy) = visual.update(|_, cx| {
        let page = page.read(cx);
        (page.state.confirm.clone(), page.state.busy_action)
    });
    assert_eq!(confirm, None, "the reference tab does not ask again");
    assert_eq!(busy, Some(VaultAction::ModeChange));
}

#[gpui_kit::test]
fn setting_the_first_master_password_checks_both_fields_before_unlocking(cx: &mut TestAppContext) {
    let (_fixture, page, visual) = drawn(cx, state_with(status("password", false, false, false)));

    assert_drawn(
        visual,
        &[
            UNLOCK_CARD_ID,
            UNLOCK_NEW_PASSWORD_ID,
            UNLOCK_CONFIRM_PASSWORD_ID,
        ],
    );
    assert!(
        visual.debug_bounds(UNLOCK_PASSWORD_ID).is_none(),
        "the first password is typed twice, not once"
    );

    visual.update(|window, cx| {
        page.update(cx, |page, cx| {
            page.set_input(
                |inputs| &inputs.unlock_new_password,
                "one".to_string(),
                window,
                cx,
            );
            page.set_input(
                |inputs| &inputs.unlock_confirm_password,
                "two".to_string(),
                window,
                cx,
            );
            page.submit_unlock(window, cx);
        });
    });
    let (error, busy) = visual.update(|_, cx| {
        let page = page.read(cx);
        (page.state.error.clone(), page.state.busy_action)
    });
    assert_eq!(error.as_deref(), Some("New passwords do not match"));
    assert_eq!(busy, None, "a mismatch never reaches the vault");
}

#[gpui_kit::test]
fn the_success_banner_reports_an_action_and_can_be_dismissed(cx: &mut TestAppContext) {
    let (_fixture, page, visual) = drawn(cx, listed_state());

    visual.update(|_, cx| {
        page.update(cx, |page, cx| {
            let description = page.text(cx, keys::security::UNLOCKED_DESCRIPTION);
            page.show_notice(keys::security::UNLOCKED, Some(description), cx);
        });
    });
    visual.update(|window, cx| window.render_frame(cx));
    assert_drawn(visual, &[SECURITY_NOTICE_ID, SECURITY_NOTICE_DISMISS_ID]);
    let notice = visual.update(|_, cx| page.read(cx).state.notice.clone());
    let notice = notice.expect("the banner is published");
    assert_eq!(notice.title, "Saved passwords unlocked");
    assert_eq!(
        notice.description.as_deref(),
        Some("Saved passwords can be used now.")
    );

    support::click(visual, SECURITY_NOTICE_DISMISS_ID);
    assert!(visual.update(|_, cx| page.read(cx).state.notice.is_none()));

    visual.update(|_, cx| {
        page.update(cx, |page, cx| {
            let description = page.text(cx, keys::security::LOCKED_DESCRIPTION);
            page.show_notice(keys::security::LOCKED, Some(description), cx);
            page.lock(cx);
        });
    });
    assert!(
        visual.update(|_, cx| page.read(cx).state.notice.is_none()),
        "starting the next action clears the old banner"
    );
}

#[gpui_kit::test]
fn a_revealed_password_hides_itself_and_an_older_timer_cannot_hide_a_newer_one(
    cx: &mut TestAppContext,
) {
    let (_fixture, page, visual) = drawn(cx, listed_state());
    let short = std::time::Duration::from_millis(100);
    let long = std::time::Duration::from_millis(600);

    visual.update(|_, cx| {
        page.update(cx, |page, cx| {
            page.set_reveal_timeout(short);
            page.start_reveal_timer(cx);
        });
    });
    // A newer reveal replaces the shown password and starts its own timer.
    visual.update(|_, cx| {
        page.update(cx, |page, cx| {
            page.hide_revealed_secret(cx);
            page.state.revealed_secret_key = Some("profile-1".to_string());
            page.state.revealed_password = Some("second".to_string());
            page.set_reveal_timeout(long);
            page.start_reveal_timer(cx);
        });
    });

    visual
        .executor()
        .advance_clock(short + std::time::Duration::from_millis(50));
    while visual.executor().tick() {}
    assert_eq!(
        visual.update(|_, cx| page.read(cx).state.revealed_password.clone()),
        Some("second".to_string()),
        "the timer of the replaced reveal must not hide the newer one"
    );

    visual.executor().advance_clock(long);
    while visual.executor().tick() {}
    let (key, password) = visual.update(|_, cx| {
        let page = page.read(cx);
        (
            page.state.revealed_secret_key.clone(),
            page.state.revealed_password.clone(),
        )
    });
    assert_eq!(key, None);
    assert_eq!(password, None);
}

#[gpui_kit::test]
fn a_submitted_password_leaves_its_field_on_the_next_render(cx: &mut TestAppContext) {
    let (_fixture, page, visual) = drawn(cx, listed_state());

    visual.update(|window, cx| {
        page.update(cx, |page, cx| {
            page.set_input(
                |inputs| &inputs.current_password,
                "old-secret".to_string(),
                window,
                cx,
            );
            page.clear_password_inputs_pending = true;
        });
    });
    visual.update(|window, cx| window.render_frame(cx));

    let (text, pending) = visual.update(|_, cx| {
        let page = page.read(cx);
        (
            page.input_text(cx, |inputs| &inputs.current_password),
            page.clear_password_inputs_pending,
        )
    });
    assert!(text.is_empty(), "the submitted password is gone");
    assert!(!pending, "the request is spent after the render");
}

#[gpui_kit::test]
fn a_reveal_that_fails_while_locked_says_to_unlock_first(cx: &mut TestAppContext) {
    let state = SecuritySettingState {
        saved_secrets: vec![saved_secret("profile-1", "Work password", "ssh")],
        ..state_with(status("password", false, true, false))
    };
    let (_fixture, page, visual) = drawn(cx, state);

    visual.update(|_, cx| {
        page.update(cx, |page, cx| {
            page.toggle_reveal(saved_secret("profile-1", "Work password", "ssh"), cx);
        });
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let error = loop {
        visual.run_until_parked();
        let error = visual.update(|_, cx| page.read(cx).state().reveal_error.clone());
        if let Some(error) = error {
            break error;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the reveal reports back"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    assert_eq!(
        error,
        "Unable to show the saved password. Unlock saved passwords first."
    );
}

#[test]
fn the_verification_dialog_explains_what_the_grant_is_for() {
    assert_eq!(
        super::verification_dialog::description_key(VerificationPurpose::Reveal),
        keys::security::VERIFY_REVEAL_DESCRIPTION
    );
    assert_eq!(
        super::verification_dialog::description_key(VerificationPurpose::Sensitive),
        keys::USER_VERIFICATION_SENSITIVE_DESC
    );
}

#[gpui_kit::test]
fn hiding_locking_resetting_and_closing_bump_the_reveal_generation(cx: &mut TestAppContext) {
    let (_fixture, page, visual) = drawn(cx, listed_state());
    let mut generation = visual.update(|_, cx| page.read(cx).reveal_generation);

    visual.update(|_, cx| page.update(cx, |page, cx| page.hide_revealed_secret(cx)));
    let hidden = visual.update(|_, cx| page.read(cx).reveal_generation);
    assert!(hidden > generation, "hiding a password retires its timer");
    generation = hidden;

    visual.update(|_, cx| {
        page.update(cx, |page, cx| {
            // The lock above is still reporting back; an idle page is what a
            // person clicks in next.
            page.state.busy_action = None;
            page.lock(cx);
        });
    });
    let locked = visual.update(|_, cx| page.read(cx).reveal_generation);
    assert!(locked > generation, "locking retires the reveal timer");
    generation = locked;

    visual.update(|_, cx| {
        page.update(cx, |page, cx| {
            page.state.busy_action = None;
            page.reset_saved_passwords(cx);
        });
    });
    let reset = visual.update(|_, cx| page.read(cx).reveal_generation);
    assert!(reset > generation, "resetting retires the reveal timer");
    generation = reset;

    visual.update(|window, cx| {
        page.update(cx, |page, cx| {
            page.state.busy_action = None;
            page.close_page(window, cx);
        });
    });
    let closed = visual.update(|_, cx| page.read(cx).reveal_generation);
    assert!(
        closed > generation,
        "closing the page retires the reveal timer"
    );
}

#[gpui_kit::test]
fn deleting_another_password_keeps_the_reveal_timer(cx: &mut TestAppContext) {
    let Some(_root) = isolated_storage_root("deleting_another_password_keeps_the_reveal_timer")
    else {
        return;
    };
    let state = state_with(status("password", true, true, false));
    let (fixture, page, visual) = isolated_page_drawn(cx, state);
    let secrets = fixture.services.shared.secrets.clone();
    let data_dir = fixture.services.shared.paths.data_dir.clone();
    runtime()
        .block_on(actions::unlock_vault(
            secrets.clone(),
            data_dir,
            "first".to_string(),
        ))
        .expect("unlock the isolated vault");
    seed_profile("profile-1", "Work");
    seed_profile("profile-2", "Home");
    secrets
        .save_password("profile-1", "hunter2")
        .expect("save the first password");
    secrets
        .save_password("profile-2", "swordfish")
        .expect("save the second password");
    visual.update(|_, cx| page.update(cx, |page, cx| page.reload(cx)));
    wait_for_state(visual, &page, "the saved passwords", |state| {
        state.saved_secrets.len() == 2 && state.busy_action.is_none()
    });
    let before = visual.update(|_, cx| {
        page.update(cx, |page, cx| {
            page.state.revealed_secret_key = Some("profile-1".to_string());
            page.state.revealed_password = Some("hunter2".to_string());
            cx.notify();
            page.reveal_generation
        })
    });

    let unrelated = visual.update(|_, cx| {
        page.read(cx)
            .state
            .saved_secrets
            .iter()
            .find(|entry| entry.key == "profile-2")
            .cloned()
            .expect("the second saved password")
    });
    visual.update(|_, cx| {
        page.update(cx, |page, cx| {
            page.request_delete_secret(unrelated, cx);
            page.confirm(cx);
        });
    });
    wait_for_state(visual, &page, "the unrelated delete", |state| {
        state.busy_action.is_none() && state.saved_secrets.len() == 1
    });
    let (generation, key, password) = visual.update(|_, cx| {
        let page = page.read(cx);
        (
            page.reveal_generation,
            page.state.revealed_secret_key.clone(),
            page.state.revealed_password.clone(),
        )
    });
    assert_eq!(
        generation, before,
        "deleting another saved password must not retire the revealed timer"
    );
    assert_eq!(key.as_deref(), Some("profile-1"));
    assert_eq!(password.as_deref(), Some("hunter2"));

    visual.update(|_, cx| {
        page.update(cx, |page, cx| {
            page.request_delete_secret(saved_secret("profile-1", "Work password", "ssh"), cx);
            page.confirm(cx);
        });
    });
    wait_for_state(visual, &page, "the revealed password delete", |state| {
        state.busy_action.is_none() && state.saved_secrets.is_empty()
    });
    let (generation, key, password) = visual.update(|_, cx| {
        let page = page.read(cx);
        (
            page.reveal_generation,
            page.state.revealed_secret_key.clone(),
            page.state.revealed_password.clone(),
        )
    });
    assert!(
        generation > before,
        "deleting the revealed password retires its timer once it succeeds"
    );
    assert_eq!(key, None);
    assert_eq!(password, None);
}

#[gpui_kit::test]
fn a_failed_delete_keeps_the_revealed_password_and_its_timer(cx: &mut TestAppContext) {
    let mut state = listed_state();
    state.revealed_secret_key = Some(" ".to_string());
    state.revealed_password = Some("secret".to_string());
    let (_fixture, page, visual) = drawn(cx, state);
    let before = visual.update(|_, cx| page.read(cx).reveal_generation);

    visual.update(|_, cx| {
        page.update(cx, |page, cx| {
            page.request_delete_secret(saved_secret(" ", "Blank", "ssh"), cx);
            page.confirm(cx);
        });
    });
    wait_for_state(visual, &page, "the failed delete", |state| {
        state.busy_action.is_none()
    });
    let (generation, key, password, error) = visual.update(|_, cx| {
        let page = page.read(cx);
        (
            page.reveal_generation,
            page.state.revealed_secret_key.clone(),
            page.state.revealed_password.clone(),
            page.state.error.clone(),
        )
    });
    assert_eq!(
        generation, before,
        "a delete that failed must not retire the revealed timer"
    );
    assert_eq!(key.as_deref(), Some(" "));
    assert_eq!(password.as_deref(), Some("secret"));
    assert_eq!(error.as_deref(), Some("Secret key is required"));
}

#[gpui_kit::test]
fn deleting_keys_holds_the_page_busy_until_the_delete_reports_back(cx: &mut TestAppContext) {
    let mut state = listed_state();
    state.vault_keys = vec![
        vault_key("key-1", "work-key"),
        vault_key("key-2", "spare-key"),
    ];
    let (_fixture, page, visual) = drawn(cx, state);

    visual.update(|_, cx| {
        page.update(cx, |page, cx| {
            page.request_delete_key(vault_key("key-1", "work-key"), cx);
            page.confirm(cx);
        });
    });
    let (confirm, action, busy, submitting, can_close) = visual.update(|_, cx| {
        let page = page.read(cx);
        (
            page.state.confirm.clone(),
            page.state.busy_action,
            page.state.busy(),
            page.state.submitting(),
            page.can_close(),
        )
    });
    assert_eq!(confirm, None, "confirming dismisses the dialog at once");
    assert_eq!(action, Some(VaultAction::DeleteKey));
    assert!(busy);
    assert!(submitting);
    assert!(!can_close, "the page cannot close during a key delete");
    wait_for_state(visual, &page, "the key delete to finish", |state| {
        state.busy_action.is_none()
    });
    assert!(
        visual.update(|_, cx| !page.read(cx).state.submitting()),
        "the busy guard is released when the delete reports back"
    );

    visual.update(|_, cx| {
        page.update(cx, |page, cx| {
            page.state.confirm = Some(SecurityConfirmKind::DeleteVaultKeys {
                ids: vec!["key-1".to_string(), "key-2".to_string()],
                used_by: Vec::new(),
            });
            page.confirm(cx);
        });
    });
    let (action, busy, can_close) = visual.update(|_, cx| {
        let page = page.read(cx);
        (page.state.busy_action, page.state.busy(), page.can_close())
    });
    assert_eq!(action, Some(VaultAction::DeleteKey));
    assert!(busy);
    assert!(!can_close);
    wait_for_state(visual, &page, "the bulk key delete to finish", |state| {
        state.busy_action.is_none()
    });
    assert!(visual.update(|_, cx| !page.read(cx).state.submitting()));
}

#[gpui_kit::test]
fn localized_saved_password_kind_search_matches_the_type_label(cx: &mut TestAppContext) {
    let mut jump = saved_secret("jump-key", "Deploy password", "jump-host");
    jump.profile_name = "Work".to_string();
    let mut other = saved_secret("ssh-key", "Other password", "ssh");
    other.profile_name = "Home".to_string();
    let mut state = state_with(status("password", true, true, false));
    state.saved_secrets = vec![jump, other];
    state.saved_secrets_query = "Jump host".to_string();
    let (_fixture, page, visual) = drawn(cx, state);
    visual.update(|window, cx| window.render_frame(cx));
    assert!(
        is_drawn(visual, &format!("{SAVED_SECRET_ROW_PREFIX}jump-key")),
        "the English type label finds the jump-host password"
    );
    assert!(!is_drawn(
        visual,
        &format!("{SAVED_SECRET_ROW_PREFIX}ssh-key")
    ));
    visual.update(|_, cx| {
        page.update(cx, |page, cx| page.select_all_filtered_saved_secrets(cx));
    });
    assert_eq!(
        visual.update(|_, cx| page.read(cx).state.selected_saved_secret_keys.clone()),
        ["jump-key"]
    );

    visual.update(|_, cx| {
        page.update(cx, |page, cx| {
            page.locale
                .update(cx, |locale, cx| locale.set_language(Language::Zh, cx));
            page.state.selected_saved_secret_keys.clear();
            page.state.saved_secrets_query = "跳板机".to_string();
            cx.notify();
        });
    });
    visual.update(|window, cx| window.render_frame(cx));
    assert!(
        is_drawn(visual, &format!("{SAVED_SECRET_ROW_PREFIX}jump-key")),
        "the Chinese type label finds the jump-host password"
    );
    assert!(!is_drawn(
        visual,
        &format!("{SAVED_SECRET_ROW_PREFIX}ssh-key")
    ));
    visual.update(|_, cx| {
        page.update(cx, |page, cx| page.select_all_filtered_saved_secrets(cx));
    });
    assert_eq!(
        visual.update(|_, cx| page.read(cx).state.selected_saved_secret_keys.clone()),
        ["jump-key"]
    );
}

#[gpui_kit::test]
fn switching_to_memory_mode_clears_the_vault_keys_and_selection(cx: &mut TestAppContext) {
    let Some(_root) =
        isolated_storage_root("switching_to_memory_mode_clears_the_vault_keys_and_selection")
    else {
        return;
    };
    let mut state = state_with(status("password", true, true, false));
    state.saved_secrets = vec![saved_secret("stale", "Stale password", "ssh")];
    let (fixture, page, visual) = isolated_page_drawn(cx, state);
    let secrets = fixture.services.shared.secrets.clone();
    let data_dir = fixture.services.shared.paths.data_dir.clone();
    runtime()
        .block_on(actions::unlock_vault(
            secrets,
            data_dir,
            "first".to_string(),
        ))
        .expect("unlock the isolated vault");

    visual.update(|_, cx| {
        page.update(cx, |page, cx| {
            page.state.vault_keys = vec![
                vault_key("key-1", "work-key"),
                vault_key("key-2", "spare-key"),
            ];
            page.state.selected_vault_key_ids = vec!["key-1".to_string(), "key-2".to_string()];
            page.request_storage_mode("memory", cx);
        });
    });
    wait_for_state(visual, &page, "the memory mode", |state| {
        state.busy_action.is_none()
            && state.status.storage_mode == "memory"
            && state.vault_keys.is_empty()
            && state.saved_secrets.is_empty()
    });
    let (keys, selected, error) = visual.update(|_, cx| {
        let page = page.read(cx);
        (
            page.state.vault_keys.clone(),
            page.state.selected_vault_key_ids.clone(),
            page.state.vault_keys_error.clone(),
        )
    });
    assert!(keys.is_empty());
    assert!(selected.is_empty());
    assert_eq!(error, None);

    visual.update(|_, cx| {
        page.update(cx, |page, cx| {
            page.state.status_loaded = false;
            page.state.vault_keys = vec![vault_key("key-3", "stale-key")];
            page.state.selected_vault_key_ids = vec!["key-3".to_string()];
            page.load(cx);
        });
    });
    wait_for_state(visual, &page, "the memory reload", |state| {
        state.status_loaded && state.status.storage_mode == "memory" && state.busy_action.is_none()
    });
    let (keys, selected, error) = visual.update(|_, cx| {
        let page = page.read(cx);
        (
            page.state.vault_keys.clone(),
            page.state.selected_vault_key_ids.clone(),
            page.state.vault_keys_error.clone(),
        )
    });
    assert!(keys.is_empty());
    assert!(selected.is_empty());
    assert_eq!(error, None);
}
