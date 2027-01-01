//! Window tests for the startup vault gate.
//!
//! Each test opens the real window over an isolated runtime and a saved
//! workspace, then answers the vault check with a spy instead of the machine's
//! credential store. The auto tunnels are replaced with a counter, so a test
//! proves the holds without touching the tunnel service.

use std::rc::Rc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{App, AppContext as _, Context, Entity, TestAppContext, VisualTestContext};
use tterm_core::i18n::keys;
use tterm_core::i18n::language::Language;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::profiles::storage::upsert_profile;
use tterm_core::profiles::types::SavedProfile;
use tterm_core::session_restore::workspace::{WorkspaceLoad, WorkspaceSnapshot};
use tterm_core::ssh::secret_store::types::SecretBackendStatus;
use tterm_core::workspace::tab::{ConnectionType, Tab, TabConnection, TabType, TerminalShellType};
use tterm_core::workspace::tab_groups::{PaneNode, SplitOrientation, pane_leaf};
use tterm_core::workspace::tab_groups_persistence::RestoredTabGroup;

use super::super::super::session::session_workspace;
use super::super::super::{Prototype, PrototypeStartup};
use crate::app::binding::SessionManager;
use crate::app::command::CommandSpec;
use crate::app::keymap::{KeymapRouter, encoder_config};
use crate::app::runtime::{GpuiRuntime, test_runtime};
use crate::app_window::logical_bounds::LogicalBounds;
use crate::app_window::state::{SaveQueue, SavedWindowState, WindowGeometry};
use crate::app_window::theme;
use crate::config_state::ConfigState;
use crate::locale::{Locale, LocaleGlobal};
use crate::startup_unlock::{StartupVault, StartupVaultFuture};

/// The status of a locked vault in password mode with a master password.
fn locked_status() -> SecretBackendStatus {
    SecretBackendStatus {
        storage_mode: "password".to_string(),
        keyring_available: true,
        unlocked: false,
        has_master_password: true,
        persistence_available: false,
        migration_pending: false,
        verification_method: "none".to_string(),
        message: None,
    }
}

/// A vault that answers the status check and every unlock with what the test
/// configured, recording the passwords it was asked to unlock.
#[derive(Default)]
struct SpyVault {
    status: Mutex<Option<Result<SecretBackendStatus, String>>>,
    unlock: Mutex<Option<Result<SecretBackendStatus, String>>>,
    passwords: Mutex<Vec<String>>,
}

impl SpyVault {
    fn with(
        status: Result<SecretBackendStatus, String>,
        unlock: Result<SecretBackendStatus, String>,
    ) -> Arc<Self> {
        Arc::new(SpyVault {
            status: Mutex::new(Some(status)),
            unlock: Mutex::new(Some(unlock)),
            ..SpyVault::default()
        })
    }

    fn answering(status: Result<SecretBackendStatus, String>) -> Arc<Self> {
        Self::with(status.clone(), status)
    }

    fn passwords(&self) -> Vec<String> {
        self.passwords
            .lock()
            .map(|passwords| passwords.clone())
            .unwrap_or_default()
    }
}

impl StartupVault for SpyVault {
    fn status(&self) -> StartupVaultFuture {
        let answer = self.status.lock().ok().and_then(|mut answer| answer.take());
        Box::pin(async move {
            answer.unwrap_or_else(|| Err("the test vault had no status left".to_string()))
        })
    }

    fn unlock(&self, password: String) -> StartupVaultFuture {
        if let Ok(mut passwords) = self.passwords.lock() {
            passwords.push(password);
        }
        let answer = self.unlock.lock().ok().and_then(|mut answer| answer.take());
        Box::pin(async move {
            answer.unwrap_or_else(|| Err("the test vault had no unlock left".to_string()))
        })
    }
}

/// The window, its runtime and the gates a test inspects.
struct Harness<'a> {
    _runtime: GpuiRuntime,
    root: Entity<Prototype>,
    visual: &'a mut VisualTestContext,
    tunnels: Arc<AtomicUsize>,
}

impl Drop for Harness<'_> {
    fn drop(&mut self) {
        let visual = &mut *self.visual;
        let handle = gpui_kit::VisualContext::window_handle(visual);
        let _ = gpui_kit::AppContext::update_window(visual, handle, |_, window, _| {
            window.remove_window();
        });
    }
}

impl<'a> Harness<'a> {
    fn new(cx: &'a mut TestAppContext, vault: Arc<SpyVault>, profile_id: &str) -> Self {
        Self::with_layout(cx, vault, profile_id, true, "active")
    }

    fn with_layout(
        cx: &'a mut TestAppContext,
        vault: Arc<SpyVault>,
        profile_id: &str,
        split: bool,
        mode: &str,
    ) -> Self {
        seed_ssh_profile(profile_id);
        let mut runtime = test_runtime();
        let events = std::mem::replace(
            &mut runtime.events,
            tokio::sync::mpsc::unbounded_channel().1,
        );
        let handle = runtime._runtime.handle();
        let mut workspace = session_workspace::test_startup(handle);
        workspace.load = WorkspaceLoad::Readable {
            snapshot: {
                let mut snapshot = workspace_fixture(profile_id);
                if !split {
                    snapshot.groups.clear();
                }
                snapshot
            },
            can_save: true,
        };
        workspace.restore = true;
        // The production launch defers restored SSH tabs; the gate is what
        // these tests prove.
        workspace.defer_ssh = true;
        let geometry_queue = SaveQueue::start(handle, Arc::new(|_| Ok(())));
        cx.executor().allow_parking();
        cx.update(|cx| {
            gpui_kit::init(cx);
            tterm_terminal_view::view::bind_keys(cx);
        });
        let tunnels = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&tunnels);
        let spy = Arc::clone(&vault) as Arc<dyn StartupVault>;
        let (root, visual) = cx.add_window_view(|_, cx| {
            let mut prototype = make_window(&runtime, events, workspace, geometry_queue, mode, cx);
            prototype.ui.startup_unlock.vault = Arc::clone(&spy);
            prototype
                .ui
                .startup_unlock
                .dialog
                .update(cx, |dialog, cx| dialog.set_vault(Arc::clone(&spy), cx));
            prototype.ui.startup_unlock.start_tunnels = Arc::new(move |_| {
                counted.fetch_add(1, Ordering::SeqCst);
            });
            prototype
        });
        Self {
            _runtime: runtime,
            root,
            visual,
            tunnels,
        }
    }

    /// Asks the vault, as the production launch does after the first frame.
    fn begin(&mut self) {
        let root = self.root.clone();
        self.visual.update(|window, cx| {
            root.update(cx, |prototype, cx| {
                prototype.begin_startup_vault_check(window, cx)
            });
        });
        self.wait_until(|prototype, cx| prompt_is_open(prototype, cx) || resolved(prototype));
        self.run();
    }

    fn run(&mut self) {
        self.visual.run_until_parked();
        self.visual.update(|window, cx| window.render_frame(cx));
    }

    fn wait_until(&mut self, mut condition: impl FnMut(&Prototype, &App) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if self.query(&mut condition) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for the startup gate"
            );
            self.visual.run_until_parked();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Reads the window through a closure, so the query never borrows the
    /// harness while the test context is updating it.
    fn query<T>(&mut self, read: impl FnOnce(&Prototype, &App) -> T) -> T {
        let root = self.root.clone();
        self.visual.update(move |_, cx| read(root.read(cx), cx))
    }

    fn tunnels_started(&self) -> usize {
        self.tunnels.load(Ordering::SeqCst)
    }
}

/// Whether the startup prompt is on screen.
fn prompt_is_open(prototype: &Prototype, cx: &App) -> bool {
    prototype.ui.startup_unlock.dialog.read(cx).is_open()
}

/// The internal ids of the tabs, in strip order.
fn tab_order(prototype: &Prototype) -> Vec<usize> {
    prototype.tabs.ordered().map(|(id, _)| id).collect()
}

/// The card order the split layout keeps.
fn card_order(prototype: &Prototype) -> Vec<usize> {
    prototype.splits.tab_order()
}

fn has_binding(prototype: &Prototype, tab: usize) -> bool {
    prototype
        .tabs
        .get(tab)
        .is_some_and(|tab| tab.binding.is_some())
}

fn deferred(prototype: &Prototype) -> usize {
    prototype.ui.startup_unlock.deferred_ssh.len()
}

fn resolved(prototype: &Prototype) -> bool {
    prototype.ui.startup_unlock.resolved
}

/// The titles of the toasts on screen, newest first.
fn toast_titles(prototype: &Prototype, cx: &App) -> Vec<String> {
    prototype
        .ui
        .toast_center
        .read(cx)
        .titles()
        .iter()
        .map(|title| title.to_string())
        .collect()
}

/// A scratch profile id, so a test never collides with another test's rows in
/// the shared in-process database.
fn scratch_id(prefix: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!(
        "{prefix}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// Opens a process-wide config directory and database for the restored
/// profile, once.
///
/// The database and the config directory are process globals, so another test
/// may already own them; this one then seeds into that storage, which is all
/// the restored tab needs.
fn ensure_storage() {
    static STORAGE: OnceLock<Result<(), String>> = OnceLock::new();
    let initialized = STORAGE.get_or_init(|| {
        if tterm_core::config::paths::get_config_path().is_ok() {
            return tterm_core::db::init().map(|_| ());
        }
        let target = std::env::var_os("CARGO_TARGET_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("..")
                    .join("..")
                    .join("target")
            });
        let target = if target.is_absolute() {
            target
        } else {
            std::env::current_dir()
                .map_err(|error| format!("Failed to resolve the test data directory: {error}"))?
                .join(target)
        };
        let root = target.join(format!("gpui-startup-unlock-{}", std::process::id()));
        let paths = tterm_core::paths::AppPaths {
            config_dir: root.join("config"),
            data_dir: root.join("data"),
            local_data_dir: root.join("local-data"),
            cache_dir: root.join("cache"),
            log_dir: root.join("logs"),
            download_dir: None,
            temp_dir: root.join("temp"),
        };
        // A parallel test may win the race for the process-wide config
        // directory, so the result is ignored and the initialization is
        // checked instead.
        let _ = tterm_core::config::paths::init_config_dir(&paths);
        tterm_core::config::paths::get_config_path()?;
        tterm_core::db::init().map(|_| ())
    });
    if let Err(error) = initialized {
        panic!("open the storage the restored SSH profile needs: {error}");
    }
}

/// Writes the saved SSH profile a restored SSH tab selects by id.
fn seed_ssh_profile(profile_id: &str) {
    ensure_storage();
    let profile: SavedProfile = serde_json::from_value(serde_json::json!({
        "id": profile_id,
        "name": "Production",
        "connection_type": "ssh",
        "host": "prod.example",
        "port": 22,
        "username": "deploy",
        "auth_method": "password",
        "private_key_path": null,
    }))
    .expect("the profile fixture deserializes");
    tterm_core::db::write(move |connection| upsert_profile(connection, &profile))
        .expect("seed the saved SSH profile");
}

fn local_shell_tab(id: &str) -> Tab {
    let mut connection = TabConnection::default();
    connection.set_connection_type(Some(ConnectionType::Terminal));
    connection.set_terminal_shell(Some(TerminalShellType::Auto));
    let mut tab = Tab::new(id, "", TabType::Terminal);
    tab.set_connection(Some(connection));
    tab
}

fn ssh_tab(id: &str, profile_id: &str) -> Tab {
    let mut connection = TabConnection::default();
    connection.set_connection_type(Some(ConnectionType::Ssh));
    connection.set_profile_id(Some(profile_id.to_string()));
    connection.set_profile_name(Some("Production".to_string()));
    connection.set_host(Some("prod.example".to_string()));
    connection.set_port(Some(22));
    connection.set_username(Some("deploy".to_string()));
    let mut tab = Tab::new(id, "Production", TabType::Ssh);
    tab.set_connection(Some(connection));
    tab
}

/// A local shell beside an SSH tab, split across one card.
fn workspace_fixture(profile_id: &str) -> WorkspaceSnapshot {
    WorkspaceSnapshot {
        tabs: vec![local_shell_tab("tab-1"), ssh_tab("tab-2", profile_id)],
        active_tab_id: Some("tab-1".to_string()),
        groups: vec![RestoredTabGroup {
            root: PaneNode::Split {
                orientation: SplitOrientation::Horizontal,
                children: vec![pane_leaf("tab-1"), pane_leaf("tab-2")],
                sizes: vec![0.5, 0.5],
            },
            active_tab_id: "tab-2".to_string(),
            zoomed_tab_id: None,
        }],
    }
}

fn make_window(
    runtime: &GpuiRuntime,
    events: tokio::sync::mpsc::UnboundedReceiver<tterm_core::events::AppEvent>,
    workspace: session_workspace::StartupWorkspace,
    geometry_queue: SaveQueue,
    mode: &str,
    cx: &mut Context<Prototype>,
) -> Prototype {
    let config = tterm_core::config::AppConfig {
        // Password mode asks at startup only when the saved setting says so,
        // which is the configuration these tests exercise.
        prompt_unlock_vault_on_startup: true,
        startup_session_restore_mode: mode.into(),
        ..tterm_core::config::AppConfig::default()
    };
    let keymap = Rc::new(KeymapRouter::new(&config.keymap, cfg!(target_os = "macos")));
    let locale = cx.new(|_| Locale::new(Language::En));
    LocaleGlobal::set(cx, locale.clone());
    let handle = runtime._runtime.handle();
    let geometry = cx.new(|_| {
        WindowGeometry::new(
            Some(SavedWindowState {
                bounds: LogicalBounds {
                    x: 40.0,
                    y: 40.0,
                    width: 1024.0,
                    height: 720.0,
                },
                maximized: false,
            }),
            Default::default(),
            geometry_queue,
        )
    });
    let config = cx.new(|_| ConfigState::new(config, handle));
    Prototype::new(
        cx,
        PrototypeStartup {
            command: CommandSpec::Shell,
            workspace,
            sessions: Rc::new(SessionManager::new(
                runtime.services.clone(),
                Default::default(),
            )),
            events,
            keyboard: encoder_config(cfg!(target_os = "macos"), false),
            keymap,
            locale,
            config,
            theme: theme::default_theme(),
        },
        geometry,
    )
}

/// The chord that opens a new tab on this platform, so a test proves the
/// prompt holds workspace shortcuts too.
fn new_tab_chord() -> &'static str {
    if cfg!(target_os = "macos") {
        "cmd-t"
    } else {
        "ctrl-shift-t"
    }
}

fn english(key: TranslationKey) -> String {
    Locale::new(Language::En)
        .text(key)
        .expect("the English catalogue holds every security key")
}

#[gpui_kit::test]
fn a_locked_vault_holds_the_restored_ssh_tabs_and_the_auto_tunnels(cx: &mut TestAppContext) {
    let profile = scratch_id("startup-unlock-locked");
    let vault = SpyVault::answering(Ok(locked_status()));
    let mut harness = Harness::new(cx, Arc::clone(&vault), &profile);
    harness.begin();

    assert!(
        harness.query(prompt_is_open),
        "the locked vault opens the startup prompt"
    );
    harness.query(|prototype, _| {
        assert_eq!(deferred(prototype), 1, "only the SSH tab waits");
        assert!(
            has_binding(prototype, 1),
            "the local shell started immediately"
        );
        assert!(
            !has_binding(prototype, 2),
            "the restored SSH tab is still a placeholder"
        );
        assert!(!resolved(prototype), "the gate is still shut");
    });
    assert_eq!(harness.tunnels_started(), 0, "no tunnel started yet");
    assert!(vault.passwords().is_empty(), "no password was sent");
}

#[gpui_kit::test]
fn keys_never_reach_the_terminal_or_the_workspace_while_the_prompt_is_open(
    cx: &mut TestAppContext,
) {
    let profile = scratch_id("startup-unlock-keys");
    let vault = SpyVault::answering(Ok(locked_status()));
    let mut harness = Harness::new(cx, Arc::clone(&vault), &profile);
    harness.begin();

    harness.visual.simulate_input("abc");
    harness.visual.simulate_keystrokes(new_tab_chord());
    harness.run();

    harness.query(|prototype, cx| {
        let dialog = prototype.ui.startup_unlock.dialog.read(cx);
        assert_eq!(
            dialog.password(cx),
            "abc",
            "typing reaches the password field"
        );
        assert_eq!(
            prototype.tabs.len(),
            2,
            "the new-tab shortcut did not reach the workspace"
        );
        assert!(dialog.is_open(), "the prompt is still waiting");
    });

    // Escape belongs to the prompt: it dismisses the question rather than a
    // tab, and the gate then opens.
    harness.visual.simulate_keystrokes("escape");
    harness.wait_until(|prototype, _| resolved(prototype));
    harness.query(|prototype, cx| {
        assert!(!prompt_is_open(prototype, cx));
        assert_eq!(prototype.tabs.len(), 2, "no tab was opened or closed");
    });
}

#[gpui_kit::test]
fn unlocking_announces_it_and_activates_the_waiting_tabs_in_place(cx: &mut TestAppContext) {
    let profile = scratch_id("startup-unlock-unlocked");
    let vault = SpyVault::with(Ok(locked_status()), Ok(locked_status()));
    let mut harness = Harness::new(cx, Arc::clone(&vault), &profile);
    harness.begin();
    let order = harness.query(|prototype, _| tab_order(prototype));
    let cards = harness.query(|prototype, _| card_order(prototype));

    harness.visual.simulate_input("hunter2");
    harness.visual.simulate_keystrokes("enter");
    harness.wait_until(|prototype, _| resolved(prototype));

    assert_eq!(vault.passwords(), vec!["hunter2".to_string()]);
    harness.query(|prototype, cx| {
        assert!(!prompt_is_open(prototype, cx), "the prompt closed");
        assert_eq!(deferred(prototype), 0, "no tab waits any more");
        assert!(
            has_binding(prototype, 2),
            "the SSH tab opened in its own place"
        );
        assert_eq!(tab_order(prototype), order, "the strip order is unchanged");
        assert_eq!(
            card_order(prototype),
            cards,
            "the split layout is unchanged"
        );
        assert!(
            prototype.splits.is_split(prototype.tabs.active_id()),
            "the restored split is still a split"
        );
        assert_eq!(
            toast_titles(prototype, cx),
            vec![english(keys::security::UNLOCKED)],
            "the unlock is announced"
        );
    });
    assert_eq!(harness.tunnels_started(), 1, "the auto tunnels started");
}

#[gpui_kit::test]
fn skipping_activates_the_waiting_tabs_and_starts_the_auto_tunnels(cx: &mut TestAppContext) {
    let profile = scratch_id("startup-unlock-skip");
    let vault = SpyVault::answering(Ok(locked_status()));
    let mut harness = Harness::new(cx, Arc::clone(&vault), &profile);
    harness.begin();
    let order = harness.query(|prototype, _| tab_order(prototype));
    let cards = harness.query(|prototype, _| card_order(prototype));

    harness.visual.simulate_keystrokes("escape");
    harness.wait_until(|prototype, _| resolved(prototype));

    harness.query(|prototype, cx| {
        assert!(!prompt_is_open(prototype, cx));
        assert_eq!(tab_order(prototype), order);
        assert_eq!(card_order(prototype), cards);
        assert!(has_binding(prototype, 2));
        assert!(
            toast_titles(prototype, cx).is_empty(),
            "skipping announces nothing"
        );
        assert!(
            prototype.ui.startup_unlock.dismissed,
            "the dismissal is remembered"
        );
    });
    assert_eq!(harness.tunnels_started(), 1);
    assert!(vault.passwords().is_empty(), "no password was sent");
}

#[gpui_kit::test]
fn a_status_that_needs_no_prompt_opens_the_gate_at_once(cx: &mut TestAppContext) {
    let profile = scratch_id("startup-unlock-open");
    let mut unlocked = locked_status();
    unlocked.unlocked = true;
    let vault = SpyVault::answering(Ok(unlocked));
    let mut harness = Harness::new(cx, Arc::clone(&vault), &profile);
    let order = harness.query(|prototype, _| tab_order(prototype));

    harness.begin();
    harness.wait_until(|prototype, _| resolved(prototype));

    harness.query(|prototype, cx| {
        assert!(!prompt_is_open(prototype, cx), "no prompt is shown");
        assert_eq!(deferred(prototype), 0);
        assert!(has_binding(prototype, 2), "the SSH tab opened");
        assert_eq!(tab_order(prototype), order);
    });
    assert_eq!(harness.tunnels_started(), 1);
}

#[gpui_kit::test]
fn an_unreadable_status_logs_and_opens_the_gate(cx: &mut TestAppContext) {
    let profile = scratch_id("startup-unlock-unreadable");
    let vault = SpyVault::answering(Err("the database is locked".to_string()));
    let mut harness = Harness::new(cx, Arc::clone(&vault), &profile);

    harness.begin();
    harness.wait_until(|prototype, _| resolved(prototype));

    harness.query(|prototype, cx| {
        assert!(!prompt_is_open(prototype, cx));
        assert!(has_binding(prototype, 2));
    });
    assert_eq!(harness.tunnels_started(), 1);
}

/// The prompt reports what it did, which is what the window announces.
#[gpui_kit::test]
fn the_window_announces_a_finished_migration(cx: &mut TestAppContext) {
    let profile = scratch_id("startup-unlock-migration");
    let mut pending = locked_status();
    pending.migration_pending = true;
    let vault = SpyVault::with(Ok(pending.clone()), Ok(pending));
    let mut harness = Harness::new(cx, Arc::clone(&vault), &profile);
    harness.begin();

    harness.visual.simulate_input("old-vault-password");
    harness.visual.simulate_keystrokes("enter");
    harness.wait_until(|prototype, _| resolved(prototype));

    harness.query(|prototype, cx| {
        assert_eq!(
            toast_titles(prototype, cx),
            vec![english(keys::security::MIGRATED)],
            "a migration is announced as one"
        );
        assert!(has_binding(prototype, 2));
    });
    assert_eq!(harness.tunnels_started(), 1);
}

fn hidden_tab_policy(cx: &mut TestAppContext, mode: &str) {
    let id = scratch_id("hidden");
    let mut status = locked_status();
    status.unlocked = true;
    let mut harness = Harness::with_layout(cx, SpyVault::answering(Ok(status)), &id, false, mode);
    harness.begin();
    harness.wait_until(|p, _| resolved(p));
    harness.query(|p, _| {
        assert_eq!(p.visible_ids(), vec![1]);
        assert_eq!(has_binding(p, 2), mode == "all");
    });
    let root = harness.root.clone();
    harness
        .visual
        .update(|window, cx| root.update(cx, |p, cx| p.select_tab(2, window, cx)));
    harness.query(|p, _| {
        assert!(has_binding(p, 2));
        assert!(p.ui.startup_unlock.deferred_ssh.is_empty());
    });
}

#[gpui_kit::test]
fn hidden_tab_waits_until_selected(cx: &mut TestAppContext) {
    hidden_tab_policy(cx, "active");
}

#[gpui_kit::test]
fn all_mode_starts_hidden_ssh(cx: &mut TestAppContext) {
    hidden_tab_policy(cx, "all");
}
