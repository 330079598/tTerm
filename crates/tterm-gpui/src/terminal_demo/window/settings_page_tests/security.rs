//! The security settings page over live services.
//!
//! The vault, the key table and the trusted-host table live in process-wide
//! core storage, so every scenario that writes one runs in a child process
//! with its own isolated root. The page also reads the credential store, so
//! the harness hands it a state whose availability is fixed instead of letting
//! the page probe the machine's real one.

use std::path::{Path, PathBuf};

use super::*;
use crate::security_setting::SecuritySetting;
use crate::security_setting::state::SecuritySettingState;
use crate::security_setting::{
    CONFIRM_ACCEPT_ID, IMPORT_NAME_ID, IMPORT_PATH_ID, IMPORT_SUBMIT_ID, KNOWN_HOST_DELETE_PREFIX,
    KNOWN_HOSTS_SEARCH_ID, LOCK_BUTTON_ID, PAGE_ID, RENAME_NAME_ID, RENAME_SUBMIT_ID,
    SSH_KEY_DELETE_PREFIX, SSH_KEY_RENAME_PREFIX, SSH_KEY_ROW_PREFIX, SSH_KEYS_IMPORT_ID,
    STARTUP_PROMPT_CARD_ID, STARTUP_PROMPT_SWITCH_ID, UNLOCK_PASSWORD_ID, UNLOCK_SUBMIT_ID,
    VAULT_ERROR_ID,
};
use russh::keys::PrivateKey;
use russh::keys::ssh_key::{Algorithm, LineEnding};
use tterm_core::paths::AppPaths;
use tterm_core::ssh::store::{KnownHostRecord, list_known_host_entries, save_known_host_entry};

/// The root the child process of one isolated scenario owns.
const STORAGE_ROOT_ENV: &str = "TTERM_GPUI_SECURITY_PAGE_ROOT";

/// The scenarios take turns, so the suite never runs several extra windows and
/// their terminals beside the timing-sensitive tests that share this binary.
static CHILD_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Core storage is process-global, so a scenario that writes it runs in a child
/// process with its own root. The parent returns `None` once the child passed
/// and cleans the root up; the child returns the root it must open.
fn isolated_root(test: &str) -> Option<PathBuf> {
    let Some(root) = std::env::var_os(STORAGE_ROOT_ENV) else {
        let _turn = CHILD_TESTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let directory = tempfile::tempdir().expect("a temporary storage root");
        let root = directory.path().join("security");
        let name = child_test_name(test);
        let result =
            std::process::Command::new(std::env::current_exe().expect("the test binary path"))
                .args(["--exact", &name, "--nocapture"])
                .env(STORAGE_ROOT_ENV, &root)
                .output()
                .expect("run the isolated security page test");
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

/// Opens the config directory and the database below `root`.
fn open_isolated_storage(root: &Path) {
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

/// A harness whose saved passwords never probe the machine's credential store.
fn security_harness<'a>(cx: &'a mut TestAppContext) -> Harness<'a> {
    let local_shells: LocalShellsWriter = Arc::new(|saved| {
        Ok(SavedLocalShells {
            local_shells: vec![saved],
            default_shell: DefaultShellSettings::default(),
        })
    });
    let harness = harness_with_secrets(
        cx,
        AppConfig::default(),
        HarnessWriters {
            scrollback: Arc::new(|_| Ok(())),
            writes: Arc::new(Mutex::new(Vec::new())),
            local_shells,
            local_shell_writes: Arc::new(Mutex::new(Vec::new())),
            font: None,
            page: None,
            theme: None,
        },
        Some(SecretStoreState::with_keyring_available(false)),
    );
    // The whole security page has to fit, so the key vault and known-host
    // controls are inside the window a click can reach.
    harness
        .visual
        .simulate_resize(gpui_kit::size(gpui_kit::px(1000.0), gpui_kit::px(1400.0)));
    harness
}

/// Saves the startup prompt through the isolated config file, so the scenario
/// checks the round trip a real window performs.
fn use_prompt_unlock_file_writer(harness: &mut Harness<'_>) {
    let config = harness.config.clone();
    harness.visual.update(|_, cx| {
        config.update(cx, |state, _| {
            state.set_prompt_unlock_vault_writer(Arc::new(
                tterm_core::config::security_file::save_prompt_unlock_vault_on_startup,
            ));
        });
    });
}

fn security_of(harness: &mut Harness<'_>) -> Entity<SecuritySetting> {
    let root = harness.root.clone();
    harness
        .visual
        .update(|_, cx| root.read(cx).ui.settings_page.read(cx).security().cloned())
        .expect("the security page is available with services")
}

/// Opens settings, switches to the security tab and waits for the first load.
fn open_security_page(harness: &mut Harness<'_>) -> Entity<SecuritySetting> {
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    click(harness.visual, settings_page::SETTINGS_TAB_SECURITY_ID);
    let page = security_of(harness);
    wait_for(harness, &page, "the security status to load", |state| {
        state.status_loaded
    });
    page
}

/// Waits for the page's state to satisfy `ready`, rendering each frame.
fn wait_for(
    harness: &mut Harness<'_>,
    page: &Entity<SecuritySetting>,
    what: &str,
    mut ready: impl FnMut(&SecuritySettingState) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        harness.visual.run_until_parked();
        let done = harness.visual.update(|window, cx| {
            window.render_frame(cx);
            ready(page.read(cx).state())
        });
        if done {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Clicks a field, selects what it holds and types `text` over it.
fn fill(harness: &mut Harness<'_>, field_id: &'static str, text: &str) {
    click(harness.visual, field_id);
    replace_focused_text(harness, text);
}

/// Migrates the fresh isolated vault into password mode, which sets the first
/// master password and leaves it unlocked.
fn unlock_fresh_vault(harness: &mut Harness<'_>, page: &Entity<SecuritySetting>) {
    fill(harness, UNLOCK_PASSWORD_ID, "first");
    click(harness.visual, UNLOCK_SUBMIT_ID);
    wait_for(harness, page, "the fresh vault to migrate", |state| {
        state.status_loaded && !state.status.migration_pending && state.status.unlocked
    });
}

fn generated_private_key() -> String {
    let key =
        PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).expect("generate a test key");
    key.to_openssh(LineEnding::LF)
        .expect("encode the test key")
        .to_string()
}

/// Whether an element was laid out, for the dynamic row and dialog ids.
fn bound(visual: &mut VisualTestContext, id: &str) -> bool {
    let id: &'static str = Box::leak(id.to_string().into_boxed_str());
    visual.debug_bounds(id).is_some()
}

fn seed_known_host(host: &str, port: u16, fingerprint: &str) {
    save_known_host_entry(KnownHostRecord {
        profile_id: None,
        profile_name: "Work".to_string(),
        host: host.to_string(),
        port,
        algorithm: "ssh-ed25519".to_string(),
        fingerprint: fingerprint.to_string(),
        trusted_at: 1_700_000_000_000,
    })
    .expect("seed a trusted host key");
}

fn known_host_ids() -> Vec<i64> {
    tterm_core::db::read(list_known_host_entries)
        .expect("read the trusted host keys")
        .into_iter()
        .map(|entry| entry.id)
        .collect()
}

#[gpui_kit::test]
fn the_security_tab_opens_from_the_sidebar_and_from_search(cx: &mut TestAppContext) {
    super::super::saved_connections_tests::ensure_storage();
    let mut harness = security_harness(cx);
    let root = harness.root.clone();
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    assert!(
        harness
            .visual
            .debug_bounds(settings_page::SETTINGS_TAB_SECURITY_ID)
            .is_some(),
        "the data group should list security"
    );
    let migration = page_bounds(
        harness.visual,
        settings_page::SETTINGS_TAB_DATA_MIGRATION_ID,
    );
    let security = page_bounds(harness.visual, settings_page::SETTINGS_TAB_SECURITY_ID);
    assert!(
        security.origin.y > migration.origin.y,
        "security follows data migration in the data group"
    );

    click(harness.visual, settings_page::SETTINGS_TAB_SECURITY_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(PAGE_ID).is_some());
    harness.visual.update(|_, cx| {
        assert_eq!(
            root.read(cx).ui.settings_page.read(cx).active_tab(),
            SettingsTab::Security
        );
    });

    click(harness.visual, settings_page::SETTINGS_SEARCH_FIELD_ID);
    type_search(&mut harness, "known hosts");
    press(harness.visual, "enter");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert_eq!(page.search_query(), "");
        assert_eq!(page.active_tab(), SettingsTab::Security);
    });

    click(harness.visual, settings_page::SETTINGS_SEARCH_FIELD_ID);
    type_search(&mut harness, "master password");
    press(harness.visual, "enter");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert_eq!(page.search_query(), "");
        assert_eq!(page.active_tab(), SettingsTab::Security);
    });
    assert!(harness.visual.debug_bounds(PAGE_ID).is_some());

    press(harness.visual, "escape");
    harness.visual.update(|_, cx| {
        assert!(!root.read(cx).settings_is_open());
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn the_password_mode_flow_saves_the_startup_prompt_then_locks_and_unlocks(cx: &mut TestAppContext) {
    let Some(root) =
        isolated_root("the_password_mode_flow_saves_the_startup_prompt_then_locks_and_unlocks")
    else {
        return;
    };
    open_isolated_storage(&root);
    let mut harness = security_harness(cx);
    use_prompt_unlock_file_writer(&mut harness);
    let page = open_security_page(&mut harness);

    unlock_fresh_vault(&mut harness, &page);
    harness.visual.update(|window, cx| window.render_frame(cx));
    harness.visual.update(|_, cx| {
        let state = page.read(cx).state();
        assert_eq!(state.status.storage_mode, "password");
        assert!(state.status.has_master_password, "the migration keeps it");
        assert!(state.status.persistence_available);
    });
    assert!(
        harness
            .visual
            .debug_bounds(STARTUP_PROMPT_CARD_ID)
            .is_some(),
        "the startup prompt card belongs to an unlocked password-mode vault"
    );

    click(harness.visual, STARTUP_PROMPT_SWITCH_ID);
    wait_for(&mut harness, &page, "the startup prompt save", |state| {
        state.prompt_unlock_on_startup
    });
    wait_until("the startup prompt to reach the config file", || {
        harness.visual.run_until_parked();
        tterm_core::config::load_config_file()
            .is_ok_and(|config| config.prompt_unlock_vault_on_startup)
    });

    click(harness.visual, LOCK_BUTTON_ID);
    wait_for(&mut harness, &page, "the vault to lock", |state| {
        !state.status.unlocked
    });

    fill(&mut harness, UNLOCK_PASSWORD_ID, "wrong");
    click(harness.visual, UNLOCK_SUBMIT_ID);
    wait_for(
        &mut harness,
        &page,
        "the wrong password to be refused",
        |state| state.error.is_some(),
    );
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness.visual.debug_bounds(VAULT_ERROR_ID).is_some(),
        "the refused password should be explained"
    );
    harness.visual.update(|_, cx| {
        assert!(!page.read(cx).state().status.unlocked);
    });

    fill(&mut harness, UNLOCK_PASSWORD_ID, "first");
    click(harness.visual, UNLOCK_SUBMIT_ID);
    wait_for(
        &mut harness,
        &page,
        "the right password to unlock",
        |state| state.status.unlocked && state.error.is_none(),
    );
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn the_key_vault_imports_renames_and_deletes_a_key(cx: &mut TestAppContext) {
    let Some(root) = isolated_root("the_key_vault_imports_renames_and_deletes_a_key") else {
        return;
    };
    open_isolated_storage(&root);
    let directory = tempfile::tempdir().expect("a temporary key directory");
    let key_path = directory.path().join("id_ed25519");
    std::fs::write(&key_path, generated_private_key()).expect("write the test key");
    let path = key_path.to_string_lossy().into_owned();
    let mut harness = security_harness(cx);
    let page = open_security_page(&mut harness);
    unlock_fresh_vault(&mut harness, &page);

    click(harness.visual, SSH_KEYS_IMPORT_ID);
    wait_for(&mut harness, &page, "the import dialog", |state| {
        state.import_key.is_some()
    });
    fill(&mut harness, IMPORT_PATH_ID, &path);
    fill(&mut harness, IMPORT_NAME_ID, "work-key");
    click(harness.visual, IMPORT_SUBMIT_ID);
    wait_for(&mut harness, &page, "the imported key", |state| {
        state.import_key.is_none() && state.vault_keys.len() == 1
    });
    let key = harness
        .visual
        .update(|_, cx| page.read(cx).state().vault_keys[0].clone());
    assert_eq!(key.name, "work-key");
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        bound(harness.visual, &format!("{SSH_KEY_ROW_PREFIX}{}", key.id)),
        "the imported key should be listed"
    );

    click_id(
        harness.visual,
        &format!("{SSH_KEY_RENAME_PREFIX}{}", key.id),
    );
    wait_for(&mut harness, &page, "the rename dialog", |state| {
        state.rename_key.is_some()
    });
    fill(&mut harness, RENAME_NAME_ID, "renamed-key");
    click(harness.visual, RENAME_SUBMIT_ID);
    wait_for(&mut harness, &page, "the renamed key", |state| {
        state.rename_key.is_none() && state.vault_keys.iter().any(|key| key.name == "renamed-key")
    });

    click_id(
        harness.visual,
        &format!("{SSH_KEY_DELETE_PREFIX}{}", key.id),
    );
    wait_for(&mut harness, &page, "the delete confirmation", |state| {
        state.confirm.is_some()
    });
    click(harness.visual, CONFIRM_ACCEPT_ID);
    wait_for(&mut harness, &page, "the deleted key", |state| {
        state.confirm.is_none() && state.vault_keys.is_empty()
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(!bound(
        harness.visual,
        &format!("{SSH_KEY_ROW_PREFIX}{}", key.id)
    ));
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn the_trusted_hosts_filter_and_delete_a_host_key(cx: &mut TestAppContext) {
    let Some(root) = isolated_root("the_trusted_hosts_filter_and_delete_a_host_key") else {
        return;
    };
    open_isolated_storage(&root);
    seed_known_host("example.com", 22, "SHA256:one");
    seed_known_host("db.example.com", 2222, "SHA256:two");
    let mut harness = security_harness(cx);
    let page = open_security_page(&mut harness);
    wait_for(&mut harness, &page, "the trusted host keys", |state| {
        state.known_hosts.len() == 2
    });

    fill(&mut harness, KNOWN_HOSTS_SEARCH_ID, "db.example");
    harness.visual.update(|window, cx| window.render_frame(cx));
    let visible = harness.visual.update(|_, cx| {
        page.read(cx)
            .state()
            .filtered_known_hosts()
            .into_iter()
            .map(|entry| entry.id)
            .collect::<Vec<_>>()
    });
    assert_eq!(visible.len(), 1, "the search should keep one host");
    let deleting = visible[0];

    click_id(
        harness.visual,
        &format!("{KNOWN_HOST_DELETE_PREFIX}{deleting}"),
    );
    wait_for(&mut harness, &page, "the delete confirmation", |state| {
        state.confirm.is_some()
    });
    click(harness.visual, CONFIRM_ACCEPT_ID);
    wait_for(&mut harness, &page, "the deleted host key", |state| {
        state.confirm.is_none() && state.known_hosts.len() == 1
    });
    let remaining = harness.visual.update(|_, cx| {
        page.read(cx)
            .state()
            .known_hosts
            .iter()
            .map(|entry| entry.id)
            .collect::<Vec<_>>()
    });
    assert_eq!(known_host_ids(), remaining);
    assert!(!remaining.contains(&deleting), "the database lost it");
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn escape_dismisses_a_security_dialog_before_the_page(cx: &mut TestAppContext) {
    let Some(root) = isolated_root("escape_dismisses_a_security_dialog_before_the_page") else {
        return;
    };
    open_isolated_storage(&root);
    let mut harness = security_harness(cx);
    let page = open_security_page(&mut harness);
    unlock_fresh_vault(&mut harness, &page);

    click(harness.visual, SSH_KEYS_IMPORT_ID);
    wait_for(&mut harness, &page, "the import dialog", |state| {
        state.import_key.is_some()
    });
    press(harness.visual, "escape");
    wait_for(&mut harness, &page, "the import dialog to close", |state| {
        state.import_key.is_none()
    });
    harness.visual.update(|_, cx| {
        assert!(
            harness.root.read(cx).settings_is_open(),
            "Escape dismisses the dialog, not the page"
        );
    });
    assert!(
        harness.visual.debug_bounds(PAGE_ID).is_some(),
        "the security page stays laid out"
    );

    press(harness.visual, "escape");
    harness.visual.update(|_, cx| {
        assert!(
            !harness.root.read(cx).settings_is_open(),
            "the second Escape leaves the settings page"
        );
    });
    harness.visual.update(|window, _| window.remove_window());
}
