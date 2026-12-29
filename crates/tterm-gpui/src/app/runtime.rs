//! The GPUI client's production core services and isolated development data.

use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::mpsc::{self, UnboundedReceiver};
use tterm_core::db::client_lock::ClientLockGuard;
use tterm_core::events::{AppEvent, EventSink};
use tterm_core::identity::AppIdentity;
use tterm_core::paths::AppPaths;
use tterm_core::services::AppServices;
use tterm_core::services::app::AppLevelServices;
use tterm_core::services::session::SessionServices;
use tterm_core::services::sftp::SftpServices;
use tterm_core::services::shared::SharedServices;
use tterm_core::ssh::secret_store::types::SecretStoreState;
use tterm_platform::launch::LaunchRequest;
use tterm_platform::native::badge::NativeAppBadge;
use tterm_platform::native::drag::NativeFileDrag;
use tterm_platform::native::single_instance::{
    SecondInstanceMessage, SingleInstanceGuard, SingleInstanceOutcome, acquire_single_instance,
};
use tterm_platform::native::verification::NativeVerification;
use tterm_platform::open::OpenTargets;

use crate::app::window::lifecycle::native_bridge::{self, PlatformAdapters, ProductionBridge};
#[cfg(any(test, not(debug_assertions)))]
use crate::check_instance::IDENTIFIER;
#[cfg(debug_assertions)]
use crate::check_instance::debug_identifier;
#[cfg(test)]
use crate::check_instance::isolated_paths;
use crate::check_instance::runtime_paths;
use crate::check_instance::{APP_NAME, APP_VERSION};

pub(super) mod exit;
mod platform;
pub(super) mod startup_checks;

/// Services and the runtime that keeps their background work alive.
pub(crate) struct GpuiRuntime {
    pub services: Arc<AppServices>,
    pub events: UnboundedReceiver<AppEvent>,
    /// The native tray and window queues, owned by the application thread.
    pub(super) bridge: Option<ProductionBridge>,
    /// Non-fatal problems startup recovered from, shown in the window's
    /// warning banner so the user can act on them.
    pub(super) startup_warnings: Vec<String>,
    pub(super) _runtime: tokio::runtime::Runtime,
    /// The single-instance lock and listener, kept for the whole process.
    pub(super) _instance: Option<SingleInstanceGuard>,
    /// The config directory's client lock, held for the whole process so the
    /// Tauri build cannot open the same database.
    pub(super) _client_lock: Option<ClientLockGuard>,
}

/// Whether this process owns the application or handed its launch to the owner.
pub(super) enum Startup {
    Forwarded,
    Ready(Box<GpuiRuntime>),
    /// Startup could not continue; the entry point shows the error window and
    /// exits instead of running the workspace.
    Failed(StartupFailure),
}

/// The startup step that could not be completed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StartupFailureKind {
    /// The configuration directory could not be resolved, created or read.
    ConfigDir,
    /// The database could not be opened, possibly because it is damaged.
    Database,
    /// The background runtime or the services built on it could not start.
    Runtime,
    /// Another copy already owns the application and the lock could not be
    /// taken or reached.
    SingleInstance,
    /// Another client, such as the Tauri version, holds the config
    /// directory's lock and has to be closed before this version can start.
    OtherClientRunning,
}

/// A startup failure, with the folders the error window offers to open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct StartupFailure {
    pub(super) kind: StartupFailureKind,
    pub(super) message: String,
    pub(super) data_dir: Option<PathBuf>,
    pub(super) log_dir: Option<PathBuf>,
}

impl StartupFailure {
    /// A failure before the paths resolved, which therefore has nothing to
    /// show or open.
    fn without_paths(kind: StartupFailureKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            data_dir: None,
            log_dir: None,
        }
    }

    /// A failure after the paths resolved, so the window can show them.
    fn at_paths(kind: StartupFailureKind, message: impl Into<String>, paths: &AppPaths) -> Self {
        Self {
            kind,
            message: message.into(),
            data_dir: Some(paths.data_dir.clone()),
            log_dir: Some(paths.log_dir.clone()),
        }
    }

    /// A failure the startup sequence did not expect, reported as a runtime
    /// failure whose window only offers a retry.
    pub(super) fn unexpected(message: impl Into<String>) -> Self {
        Self::without_paths(StartupFailureKind::Runtime, message)
    }
}

/// Receives events raised by any core service.
pub(super) struct GpuiEventSink {
    sender: mpsc::UnboundedSender<AppEvent>,
}

impl EventSink for GpuiEventSink {
    fn emit(&self, event: AppEvent) -> Result<(), String> {
        self.sender
            .send(event)
            .map_err(|_| "The GPUI event loop has closed".to_string())
    }
}

/// Initializes the same service graph as Tauri, with GPUI-native adapters.
///
/// A disposable `--exec` or `--ssh` run passes `false`, because forwarding it
/// to an instance that opens neither would lose the request. Every ordinary
/// launch claims the identifier before the database or migrations are touched.
pub(super) fn start(single_instance: bool) -> Result<Startup, String> {
    tterm_core::identity::install_app_version(APP_VERSION);
    let identifier = launch_identifier()?;
    let paths = match resolve_paths(&identifier) {
        Ok(paths) => paths,
        Err(failure) => return Ok(Startup::Failed(failure)),
    };
    let (instance, second_launch) = match claim_identifier(&identifier, &paths, single_instance) {
        Ok(InstanceClaim::Forwarded) => return Ok(Startup::Forwarded),
        Ok(InstanceClaim::Claimed {
            guard,
            second_launch,
        }) => (guard, second_launch),
        Err(failure) => return Ok(Startup::Failed(failure)),
    };
    if let Err(message) = tterm_core::config::paths::init_config_dir(&paths) {
        return Ok(Startup::Failed(StartupFailure::at_paths(
            StartupFailureKind::ConfigDir,
            message,
            &paths,
        )));
    }
    let mut startup_warnings = Vec::new();
    // The lock follows the config directory and precedes the database, so the
    // two clients can never open one database at the same time.
    let client_lock = match startup_checks::acquire_gpui_client_lock(
        &paths,
        single_instance,
        &mut startup_warnings,
    ) {
        Ok(lock) => lock,
        Err(failure) => return Ok(Startup::Failed(failure)),
    };
    // The order below matches the Tauri client's setup hook: the maintenance
    // passes recoverable problems record a warning, and only a database that
    // cannot open stops the launch.
    recover_before_database(&paths, &mut startup_warnings);
    if let Err(message) = tterm_core::db::init() {
        return Ok(Startup::Failed(StartupFailure::at_paths(
            StartupFailureKind::Database,
            message,
            &paths,
        )));
    }
    import_legacy_data(&paths, &mut startup_warnings);

    let identity = Arc::new(AppIdentity {
        identifier,
        name: APP_NAME.to_string(),
        version: APP_VERSION.to_string(),
    });
    let runtime = match background_runtime(&paths) {
        Ok(runtime) => runtime,
        Err(failure) => return Ok(Startup::Failed(failure)),
    };
    #[cfg(not(test))]
    spawn_bridge_shim_refresh(&runtime);

    let (sender, event_rx) = mpsc::unbounded_channel();
    let events: Arc<dyn EventSink> = Arc::new(GpuiEventSink { sender });
    let secrets = SecretStoreState::new();
    let (services, bridge) = production_services(&paths, &identity, events, &runtime, &secrets);
    secrets.initialize(identity.as_ref(), &paths.data_dir);
    // The database is open and the secret store is ready, so the one-time
    // recovery point and the transition warning can run.
    startup_checks::run_post_db_startup_checks(&secrets, &mut startup_warnings);
    if let Err(error) = tterm_core::migrate::remove_retired_files(&paths.data_dir) {
        record_startup_warning(
            &mut startup_warnings,
            "Failed to remove retired files",
            &error,
        );
    }
    tterm_core::sftp::internal::api::external::clean_up_on_start(paths.as_ref(), runtime.handle());
    tterm_core::notification::init(services.shared.platform.notifications.as_ref());
    if let Some(receiver) = second_launch {
        spawn_second_instance(receiver, Arc::clone(&services));
    }

    Ok(Startup::Ready(Box::new(GpuiRuntime {
        services,
        events: event_rx,
        bridge: Some(bridge),
        startup_warnings,
        _runtime: runtime,
        _instance: instance,
        _client_lock: client_lock,
    })))
}

/// The application identifier this launch uses.
///
/// Debug builds read `TTERM_GPUI_CHECK_INSTANCE`, so a numbered test instance
/// never shares the installed application's single-instance lock.
#[cfg(debug_assertions)]
fn launch_identifier() -> Result<String, String> {
    debug_identifier(std::env::var_os("TTERM_GPUI_CHECK_INSTANCE"))
}

/// The application identifier this launch uses. A release build has no
/// override, so it always names the installed application.
#[cfg(not(debug_assertions))]
fn launch_identifier() -> Result<String, String> {
    Ok(IDENTIFIER.to_owned())
}

/// Resolves the folders this launch uses and installs the panic hook, which
/// runs before anything else can panic so the report already names the log
/// folder the error window shows.
fn resolve_paths(identifier: &str) -> Result<Arc<AppPaths>, StartupFailure> {
    let paths = Arc::new(runtime_paths(identifier).map_err(|message| {
        StartupFailure::without_paths(StartupFailureKind::ConfigDir, message)
    })?);
    tterm_core::crash_log::install_panic_hook(paths.log_dir.clone());
    Ok(paths)
}

/// What the single-instance handshake decided for this launch.
enum InstanceClaim {
    /// A running copy owns the identifier; this launch's request went to it.
    Forwarded,
    /// This launch owns the identifier and keeps the guard for its lifetime.
    Claimed {
        guard: Option<SingleInstanceGuard>,
        second_launch: Option<UnboundedReceiver<SecondInstanceMessage>>,
    },
}

/// Claims the identifier for an ordinary launch, or forwards the request to
/// the copy that already owns it.
fn claim_identifier(
    identifier: &str,
    paths: &AppPaths,
    single_instance: bool,
) -> Result<InstanceClaim, StartupFailure> {
    if !single_instance {
        return Ok(InstanceClaim::Claimed {
            guard: None,
            second_launch: None,
        });
    }
    match acquire_single_instance(
        identifier,
        &paths.cache_dir,
        launch_arguments(),
        launch_directory(),
    ) {
        Ok(SingleInstanceOutcome::Forwarded) => Ok(InstanceClaim::Forwarded),
        Ok(SingleInstanceOutcome::Primary(mut guard)) => {
            let second_launch = guard.take_receiver();
            Ok(InstanceClaim::Claimed {
                guard: Some(guard),
                second_launch,
            })
        }
        Err(message) => Err(StartupFailure::at_paths(
            StartupFailureKind::SingleInstance,
            message,
            paths,
        )),
    }
}

/// Runs the maintenance passes that only touch files, recording every problem
/// they recover from.
fn recover_before_database(paths: &AppPaths, startup_warnings: &mut Vec<String>) {
    if let Err(error) = tterm_core::updater::cleanup_stale_pending_update_files(paths) {
        record_startup_warning(
            startup_warnings,
            "Failed to clean stale update cache files",
            &error,
        );
    }
    if let Err(error) = tterm_core::backup::remote::clear_downloads() {
        record_startup_warning(startup_warnings, "Failed to clear WebDAV downloads", &error);
    }
}

/// Moves the files and settings an older version kept outside the database
/// into it, so every later pass reads one source.
fn import_legacy_data(paths: &AppPaths, startup_warnings: &mut Vec<String>) {
    if let Err(error) = tterm_core::migrate::migrate_legacy_config_files(&paths.data_dir) {
        record_startup_warning(
            startup_warnings,
            "Failed to migrate legacy config files",
            &error,
        );
    }
    if let Err(error) = tterm_core::db::legacy_import::import_legacy_json_files() {
        record_startup_warning(
            startup_warnings,
            "Failed to import JSON data into the database",
            &error,
        );
    }
    if let Err(error) = tterm_core::db::legacy_import::import_settings_files() {
        record_startup_warning(
            startup_warnings,
            "Failed to move settings files into the database",
            &error,
        );
    }
}

/// Refreshes the stable MCP bridge off the UI thread when the app starts, so
/// clients already pointing at it keep working after the application moves.
#[cfg(not(test))]
fn spawn_bridge_shim_refresh(runtime: &tokio::runtime::Runtime) {
    runtime.spawn(async move {
        let result =
            tterm_platform::native::run_blocking(tterm_core::mcp::setup::refresh_bridge_shim).await;
        if let Err(error) = result {
            eprintln!("tterm-gpui: Failed to refresh the MCP bridge shim: {error}");
        }
    });
}

/// The multi-threaded runtime every service and the window's background work
/// run on.
fn background_runtime(paths: &AppPaths) -> Result<tokio::runtime::Runtime, StartupFailure> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(tterm_core::core::runtime::tokio_worker_threads())
        .enable_all()
        .build()
        .map_err(|error| {
            StartupFailure::at_paths(
                StartupFailureKind::Runtime,
                format!("Failed to start the background runtime: {error}"),
                paths,
            )
        })
}

/// Builds the service graph with the production platform adapters, together
/// with the bridge the application thread owns.
fn production_services(
    paths: &Arc<AppPaths>,
    identity: &Arc<AppIdentity>,
    events: Arc<dyn EventSink>,
    runtime: &tokio::runtime::Runtime,
    secrets: &SecretStoreState,
) -> (Arc<AppServices>, ProductionBridge) {
    let (adapters, bridge) = native_bridge::production_platform();
    let services = build_services(
        Arc::clone(paths),
        Arc::clone(identity),
        events,
        runtime.handle().clone(),
        Some(adapters),
        secrets.clone(),
        ServiceOverrides::default(),
    );
    (services, bridge)
}

/// Records a non-fatal startup problem in the log and in the window's warning
/// banner, so a failure that did not stop the launch is still visible.
pub(super) fn record_startup_warning(warnings: &mut Vec<String>, what: &str, error: &str) {
    eprintln!("tterm-gpui: {what}: {error}");
    warnings.push(format!("{what}: {error}"));
}

/// The command line forwarded to the running instance, program first.
fn launch_arguments() -> Vec<String> {
    std::env::args_os()
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect()
}

/// The directory a second launch resolves its relative folders against.
fn launch_directory() -> String {
    std::env::current_dir()
        .map(|directory| directory.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Forwards every later launch into the core's launch-dir queue and shows the
/// window that owns it.
fn spawn_second_instance(
    mut receiver: UnboundedReceiver<SecondInstanceMessage>,
    services: Arc<AppServices>,
) {
    let runtime = services.shared.runtime.clone();
    runtime.spawn(async move {
        while let Some(message) = receiver.recv().await {
            tterm_core::launch::receive(
                LaunchRequest {
                    args: message.args,
                    cwd: message.cwd.into(),
                },
                |args, cwd| {
                    tterm_core::launch_dir::open_from_second_launch(
                        &services.app.launch_dirs,
                        services.shared.events.as_ref(),
                        args,
                        cwd,
                    );
                },
            );
            tterm_core::background::show_main_window(
                services.shared.platform.main_window.as_ref(),
                services.shared.platform.badge.as_ref(),
            );
        }
    });
}

fn build_services(
    paths: Arc<AppPaths>,
    identity: Arc<AppIdentity>,
    events: Arc<dyn EventSink>,
    runtime: tokio::runtime::Handle,
    adapters: Option<PlatformAdapters>,
    secrets: tterm_core::ssh::secret_store::types::SecretStoreState,
    overrides: ServiceOverrides,
) -> Arc<AppServices> {
    let prompts = Arc::new(tterm_core::prompts::PromptBroker::new(Arc::clone(&events)));
    tterm_core::ssh::key_vault::install(secrets.clone());
    let process = Arc::new(exit::GpuiProcess::new(Arc::clone(&events)));
    let mut platform = platform::services(identity.as_ref(), &paths, process);
    if let Some(adapters) = adapters {
        platform.tray = adapters.tray;
        platform.main_window = adapters.main_window;
        let window_host = adapters.window_host;
        platform.verification = Arc::new(NativeVerification::new(Arc::clone(&window_host)));
        platform.file_drag = Arc::new(NativeFileDrag(Arc::clone(&window_host)));
        platform.badge = Arc::new(NativeAppBadge::new(
            identity.name.clone(),
            Some(Arc::clone(&window_host)),
        ));
        platform.notifications = tterm_core::notification::create(
            identity.identifier.clone(),
            Arc::clone(&platform.main_window),
            Arc::clone(&platform.badge),
            Arc::clone(&events),
        );
    }
    if let Some(open) = overrides.open {
        platform.open = open;
    }
    if let Some(updates) = overrides.updates {
        platform.updates = updates;
    }

    let services = Arc::new(AppServices {
        shared: SharedServices {
            paths: Arc::clone(&paths),
            identity: Arc::clone(&identity),
            events,
            prompts,
            secrets: secrets.clone(),
            runtime,
            platform,
        },
        session: SessionServices {
            ptys: Default::default(),
            zmodem: Default::default(),
            zmodem_armed_send: Default::default(),
            zmodem_manual_detect: Default::default(),
            monitors: Default::default(),
            monitor_prompts: Arc::new(
                tterm_core::monitor::prompts::PendingMonitorPrompts::default(),
            ),
        },
        sftp: SftpServices {
            pool: Default::default(),
            transfer_cancel: Default::default(),
            external_edit: Arc::new(
                tterm_core::sftp::internal::api::external::ExternalEditState::default(),
            ),
        },
        app: AppLevelServices {
            tunnels: Arc::new(tterm_core::tunnel::manager::TunnelManager::default()),
            session_log: Arc::new(tterm_core::session_log::SessionLogState::default()),
            close_behavior: Arc::new(tterm_core::background::CloseBehaviorState::default()),
            quit: Arc::new(tterm_core::background::quit::QuitState::default()),
            exit_guard: Arc::new(tterm_core::background::exit_guard::ExitGuardState::default()),
            launch_dirs: Arc::new(tterm_core::launch_dir::LaunchDirs::default()),
            tray: Arc::new(tterm_core::background::tray::TrayState::default()),
            pending_updates: Arc::new(tterm_core::updater::PendingUpdateDownloads::default()),
        },
    });
    // The window's close gate waits for the final save, so the core's own
    // wait would only delay the exit request and emit a second WillQuit.
    services.app.quit.set_save_before_quit(false);
    services.validate_wiring();
    services
}

#[cfg(test)]
pub(crate) fn test_runtime() -> GpuiRuntime {
    test_runtime_with_secrets(tterm_core::ssh::secret_store::types::SecretStoreState::new())
}

/// What a caller replaces in the platform services the runtime builds.
///
/// Everything else keeps the adapter from
/// [`platform::services`], so a test only names the capability it observes.
#[derive(Default)]
struct ServiceOverrides {
    /// The handler links and files open through.
    open: Option<Arc<dyn OpenTargets>>,
    /// The updater a window checks and installs through.
    updates: Option<Arc<dyn tterm_platform::updates::Updates>>,
}

/// A test runtime whose saved passwords use the given state, so a test can fix
/// the credential store's availability instead of letting the page probe the
/// machine's real one.
#[cfg(test)]
pub(crate) fn test_runtime_with_secrets(
    secrets: tterm_core::ssh::secret_store::types::SecretStoreState,
) -> GpuiRuntime {
    build_test_runtime(secrets, ServiceOverrides::default())
}

/// A test runtime whose platform URL handler is supplied by the test, so a
/// link test can record what a pane opens instead of launching a browser.
#[cfg(test)]
pub(super) fn test_runtime_with_open(open: Arc<dyn OpenTargets>) -> GpuiRuntime {
    build_test_runtime(
        tterm_core::ssh::secret_store::types::SecretStoreState::new(),
        ServiceOverrides {
            open: Some(open),
            ..ServiceOverrides::default()
        },
    )
}

/// A test runtime whose updater is supplied by the test, so the update window
/// tests drive their own releases instead of asking GitHub.
#[cfg(test)]
pub(super) fn test_runtime_with_updates(
    updates: Arc<dyn tterm_platform::updates::Updates>,
) -> GpuiRuntime {
    build_test_runtime(
        tterm_core::ssh::secret_store::types::SecretStoreState::new(),
        ServiceOverrides {
            updates: Some(updates),
            ..ServiceOverrides::default()
        },
    )
}

#[cfg(test)]
fn build_test_runtime(
    secrets: tterm_core::ssh::secret_store::types::SecretStoreState,
    overrides: ServiceOverrides,
) -> GpuiRuntime {
    use std::sync::atomic::{AtomicU32, Ordering};

    static NEXT_TEST_DATA: AtomicU32 = AtomicU32::new(1);

    let root = std::env::temp_dir().join(format!(
        "tterm-gpui-test-{}-{}",
        std::process::id(),
        NEXT_TEST_DATA.fetch_add(1, Ordering::Relaxed)
    ));
    let paths = Arc::new(isolated_paths(root));
    let identity = Arc::new(AppIdentity {
        identifier: IDENTIFIER.to_string(),
        name: "tTerm GPUI test".to_string(),
        version: APP_VERSION.to_string(),
    });
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("build GPUI test runtime");
    let (sender, events) = mpsc::unbounded_channel();
    let sink: Arc<dyn EventSink> = Arc::new(GpuiEventSink { sender });
    let ServiceOverrides { open, updates } = overrides;
    let services = build_services(
        paths,
        identity,
        sink,
        runtime.handle().clone(),
        None,
        secrets,
        ServiceOverrides {
            open,
            // A test that does not name an updater must not reach the
            // network when a window starts its background checks.
            updates: Some(updates.unwrap_or_else(|| {
                Arc::new(platform::NoUpdates) as Arc<dyn tterm_platform::updates::Updates>
            })),
        },
    );
    GpuiRuntime {
        services,
        events,
        bridge: None,
        startup_warnings: Vec::new(),
        _runtime: runtime,
        _instance: None,
        _client_lock: None,
    }
}

#[cfg(test)]
mod tests {
    use super::{IDENTIFIER, StartupFailure, StartupFailureKind, record_startup_warning};
    use crate::check_instance::{APP_CHANNEL, APP_NAME, APP_VERSION};
    use tterm_core::paths::AppPaths;

    #[test]
    fn development_data_has_its_own_application_identifier() {
        #[cfg(debug_assertions)]
        {
            if APP_CHANNEL == "gpui-dev" {
                assert_eq!(IDENTIFIER, "com.stone.tTerm.gpui-dev");
                assert_ne!(IDENTIFIER, "com.stone.tTerm");
                assert_eq!(APP_NAME, "tTerm GPUI Dev");
            }
        }
        #[cfg(not(debug_assertions))]
        {
            match APP_CHANNEL {
                "production" => {
                    assert_eq!(IDENTIFIER, "com.stone.tTerm");
                    assert_eq!(APP_NAME, "tTerm");
                }
                "gpui-dev" => {
                    assert_eq!(IDENTIFIER, "com.stone.tTerm.gpui-dev");
                    assert_eq!(APP_NAME, "tTerm GPUI Dev");
                }
                other => panic!("unexpected application channel: {other}"),
            }
        }
    }

    #[test]
    fn app_version_is_the_package_version_when_not_overridden() {
        assert!(!APP_VERSION.is_empty());
        assert_ne!(APP_VERSION, "0.1.0");
        match std::env::var("TTERM_APP_VERSION") {
            Ok(override_value) if !override_value.trim().is_empty() => {
                assert_eq!(APP_VERSION, override_value.trim());
            }
            _ => assert_eq!(APP_VERSION, env!("CARGO_PKG_VERSION")),
        }
    }

    fn paths() -> AppPaths {
        AppPaths {
            config_dir: "/tmp/tterm/config".into(),
            data_dir: "/tmp/tterm/data".into(),
            local_data_dir: "/tmp/tterm/local".into(),
            cache_dir: "/tmp/tterm/cache".into(),
            log_dir: "/tmp/tterm/logs".into(),
            download_dir: None,
            temp_dir: "/tmp/tterm/temp".into(),
        }
    }

    #[test]
    fn a_failure_before_the_paths_resolve_offers_no_folder() {
        let failure = StartupFailure::without_paths(
            StartupFailureKind::ConfigDir,
            "Failed to resolve the application directories",
        );

        assert_eq!(failure.kind, StartupFailureKind::ConfigDir);
        assert_eq!(failure.data_dir, None);
        assert_eq!(failure.log_dir, None);
    }

    #[test]
    fn a_database_failure_names_the_data_and_log_folders() {
        let paths = paths();
        let failure = StartupFailure::at_paths(
            StartupFailureKind::Database,
            "The database is damaged",
            &paths,
        );

        assert_eq!(failure.kind, StartupFailureKind::Database);
        assert_eq!(failure.message, "The database is damaged");
        assert_eq!(failure.data_dir.as_deref(), Some(paths.data_dir.as_path()));
        assert_eq!(failure.log_dir.as_deref(), Some(paths.log_dir.as_path()));
    }

    #[test]
    fn an_unexpected_error_is_a_runtime_failure_without_folders() {
        let failure = StartupFailure::unexpected("something else broke");

        assert_eq!(failure.kind, StartupFailureKind::Runtime);
        assert_eq!(failure.message, "something else broke");
        assert_eq!(failure.data_dir, None);
    }

    #[test]
    fn a_recoverable_problem_is_collected_once_with_its_reason() {
        let mut warnings = Vec::new();

        record_startup_warning(
            &mut warnings,
            "Failed to clear WebDAV downloads",
            "disk full",
        );
        record_startup_warning(&mut warnings, "Failed to remove retired files", "denied");

        assert_eq!(
            warnings,
            vec![
                "Failed to clear WebDAV downloads: disk full".to_string(),
                "Failed to remove retired files: denied".to_string(),
            ]
        );
    }
}
