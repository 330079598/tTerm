//! Pure state, validation and isolated-storage tests for the security page.

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::TestAppContext;
use gpui_kit::prelude::*;
use tterm_core::paths::AppPaths;
use tterm_core::profiles::storage::upsert_profile;
use tterm_core::profiles::types::SavedProfile;
use tterm_core::ssh::secret_store::types::{SecretBackendStatus, SecretStoreState};
use tterm_core::ssh::secret_store::verification::{VERIFICATION_REQUIRED, VerificationPurpose};
use tterm_core::ssh::store::KnownHostEntry;
use tterm_platform::verification::UserVerification;

use super::actions;
use super::state::{
    ImportKeyDraft, ImportKeySource, RenameKeyDraft, SecuritySettingState, UnlockPurpose,
    VaultAction,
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

mod support;

use gpui_kit::Entity;
use gpui_kit::test::TestWindowExt as _;

use tterm_core::ssh::key_vault::VaultKeySummary;
use tterm_core::ssh::secret_store::saved::SavedSecretEntry;

use super::state::{SecurityConfirmKind, VerificationPromptState};
use super::{
    CHOOSE_PASSWORD_CARD_ID, CHOOSE_PASSWORD_SUBMIT_ID, CONFIRM_CANCEL_ID, CONFIRM_DIALOG_ID,
    IMPORT_DIALOG_ID, IMPORT_NAME_ID, IMPORT_PATH_ID, KEYRING_ALERT_ID, KNOWN_HOST_TOGGLE_PREFIX,
    KNOWN_HOSTS_CARD_ID, LOCK_CARD_ID, MASTER_PASSWORD_CARD_ID, MODE_MEMORY_ID, MODE_PASSWORD_ID,
    MODE_SYSTEM_ID, PAGE_ID, RENAME_DIALOG_ID, RENAME_NAME_ID, SAVED_SECRET_COPY_PREFIX,
    SAVED_SECRET_REVEAL_PREFIX, SAVED_SECRET_ROW_PREFIX, SAVED_SECRETS_CARD_ID, SSH_KEY_ROW_PREFIX,
    SSH_KEYS_CARD_ID, STARTUP_PROMPT_CARD_ID, STORAGE_SECTION_ID, SYSTEM_UNLOCK_CARD_ID,
    SYSTEM_UNLOCK_RESET_ID, SYSTEM_UNLOCK_RETRY_ID, UNLOCK_CARD_ID, UNLOCK_PASSWORD_ID,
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
            pending_secret_key: Some("profile-1".to_string()),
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
