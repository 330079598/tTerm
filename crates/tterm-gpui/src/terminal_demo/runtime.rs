//! The GPUI client's production core services and isolated development data.

use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::mpsc::{self, UnboundedReceiver};
use tterm_core::events::{AppEvent, EventSink};
use tterm_core::identity::AppIdentity;
use tterm_core::paths::AppPaths;
use tterm_core::services::AppServices;
use tterm_core::services::app::AppLevelServices;
use tterm_core::services::session::SessionServices;
use tterm_core::services::sftp::SftpServices;
use tterm_core::services::shared::SharedServices;
use tterm_platform::launch::LaunchRequest;
use tterm_platform::native::badge::NativeAppBadge;
use tterm_platform::native::drag::NativeFileDrag;
use tterm_platform::native::single_instance::{
    SecondInstanceMessage, SingleInstanceGuard, SingleInstanceOutcome, acquire_single_instance,
};
use tterm_platform::native::verification::NativeVerification;
use tterm_platform::open::OpenTargets;

#[cfg(any(test, not(debug_assertions)))]
use crate::check_instance::IDENTIFIER;
#[cfg(debug_assertions)]
use crate::check_instance::debug_identifier;
#[cfg(test)]
use crate::check_instance::isolated_paths;
use crate::check_instance::runtime_paths;
use crate::terminal_demo::window::native_bridge::{self, PlatformAdapters, ProductionBridge};

pub(super) mod exit;
mod platform;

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
    tterm_core::identity::install_app_version(env!("CARGO_PKG_VERSION"));
    #[cfg(debug_assertions)]
    let identifier = debug_identifier(std::env::var_os("TTERM_GPUI_CHECK_INSTANCE"))?;
    #[cfg(not(debug_assertions))]
    let identifier = IDENTIFIER.to_owned();
    let paths = match runtime_paths(&identifier) {
        Ok(paths) => Arc::new(paths),
        Err(message) => {
            return Ok(Startup::Failed(StartupFailure::without_paths(
                StartupFailureKind::ConfigDir,
                message,
            )));
        }
    };
    // Installed before anything can panic, so the report already names the log
    // folder the error window shows.
    tterm_core::crash_log::install_panic_hook(paths.log_dir.clone());
    let (instance, second_launch) = if single_instance {
        match acquire_single_instance(
            &identifier,
            &paths.cache_dir,
            launch_arguments(),
            launch_directory(),
        ) {
            Ok(SingleInstanceOutcome::Forwarded) => return Ok(Startup::Forwarded),
            Ok(SingleInstanceOutcome::Primary(mut guard)) => {
                let receiver = guard.take_receiver();
                (Some(guard), receiver)
            }
            Err(message) => {
                return Ok(Startup::Failed(StartupFailure::at_paths(
                    StartupFailureKind::SingleInstance,
                    message,
                    &paths,
                )));
            }
        }
    } else {
        (None, None)
    };
    if let Err(message) = tterm_core::config::paths::init_config_dir(&paths) {
        return Ok(Startup::Failed(StartupFailure::at_paths(
            StartupFailureKind::ConfigDir,
            message,
            &paths,
        )));
    }

    // The order below matches the Tauri client's setup hook: the maintenance
    // passes recoverable problems record a warning, and only a database that
    // cannot open stops the launch.
    let mut startup_warnings = Vec::new();
    if let Err(error) = tterm_core::updater::cleanup_stale_pending_update_files(paths.as_ref()) {
        record_startup_warning(
            &mut startup_warnings,
            "Failed to clean stale update cache files",
            &error,
        );
    }
    if let Err(error) = tterm_core::backup::remote::clear_downloads() {
        record_startup_warning(
            &mut startup_warnings,
            "Failed to clear WebDAV downloads",
            &error,
        );
    }
    if let Err(message) = tterm_core::db::init() {
        return Ok(Startup::Failed(StartupFailure::at_paths(
            StartupFailureKind::Database,
            message,
            &paths,
        )));
    }
    if let Err(error) = tterm_core::migrate::migrate_legacy_config_files(&paths.data_dir) {
        record_startup_warning(
            &mut startup_warnings,
            "Failed to migrate legacy config files",
            &error,
        );
    }
    if let Err(error) = tterm_core::db::legacy_import::import_legacy_json_files() {
        record_startup_warning(
            &mut startup_warnings,
            "Failed to import JSON data into the database",
            &error,
        );
    }
    if let Err(error) = tterm_core::db::legacy_import::import_settings_files() {
        record_startup_warning(
            &mut startup_warnings,
            "Failed to move settings files into the database",
            &error,
        );
    }

    let identity = Arc::new(AppIdentity {
        identifier,
        name: "tTerm GPUI Dev".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
    });
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(tterm_core::core::runtime::tokio_worker_threads())
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            return Ok(Startup::Failed(StartupFailure::at_paths(
                StartupFailureKind::Runtime,
                format!("Failed to start the background runtime: {error}"),
                &paths,
            )));
        }
    };

    let (sender, event_rx) = mpsc::unbounded_channel();
    let events: Arc<dyn EventSink> = Arc::new(GpuiEventSink { sender });
    let (adapters, bridge) = native_bridge::production_platform();
    let secrets = tterm_core::ssh::secret_store::types::SecretStoreState::new();
    let services = build_services(
        Arc::clone(&paths),
        Arc::clone(&identity),
        events,
        runtime.handle().clone(),
        Some(adapters),
        secrets.clone(),
        ServiceOverrides::default(),
    );
    secrets.initialize(identity.as_ref(), &paths.data_dir);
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
    })))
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
        version: env!("CARGO_PKG_VERSION").to_string(),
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
    }
}

#[cfg(test)]
mod tests {
    use super::{IDENTIFIER, StartupFailure, StartupFailureKind, record_startup_warning};
    use tterm_core::paths::AppPaths;

    #[test]
    fn development_data_has_its_own_application_identifier() {
        assert_eq!(IDENTIFIER, "com.stone.tTerm.gpui-dev");
        assert_ne!(IDENTIFIER, "com.stone.tTerm");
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
