//! The GPUI client's production core services and isolated development data.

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
use tterm_platform::open::OpenTargets;

#[cfg(any(test, not(debug_assertions)))]
use crate::check_instance::IDENTIFIER;
#[cfg(debug_assertions)]
use crate::check_instance::debug_identifier;
#[cfg(test)]
use crate::check_instance::isolated_paths;
use crate::check_instance::runtime_paths;
use crate::terminal_demo::window::native_bridge::{self, PlatformAdapters, ProductionBridge};

mod exit;
mod platform;

/// Services and the runtime that keeps their background work alive.
pub(super) struct GpuiRuntime {
    pub services: Arc<AppServices>,
    pub events: UnboundedReceiver<AppEvent>,
    /// The native tray and window queues, owned by the application thread.
    pub(super) bridge: Option<ProductionBridge>,
    pub(super) _runtime: tokio::runtime::Runtime,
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
pub(super) fn start() -> Result<GpuiRuntime, String> {
    tterm_core::identity::install_app_version(env!("CARGO_PKG_VERSION"));
    #[cfg(debug_assertions)]
    let identifier = debug_identifier(std::env::var_os("TTERM_GPUI_CHECK_INSTANCE"))?;
    #[cfg(not(debug_assertions))]
    let identifier = IDENTIFIER.to_owned();
    let paths = Arc::new(runtime_paths(&identifier)?);
    tterm_core::config::paths::init_config_dir(&paths)?;
    tterm_core::db::init()?;

    let identity = Arc::new(AppIdentity {
        identifier,
        name: "tTerm GPUI Dev".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
    });
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(tterm_core::core::runtime::tokio_worker_threads())
        .enable_all()
        .build()
        .map_err(|error| format!("Failed to start the background runtime: {error}"))?;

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
        None,
        secrets.clone(),
    );
    secrets.initialize(identity.as_ref(), &paths.data_dir);

    Ok(GpuiRuntime {
        services,
        events: event_rx,
        bridge: Some(bridge),
        _runtime: runtime,
    })
}

fn build_services(
    paths: Arc<AppPaths>,
    identity: Arc<AppIdentity>,
    events: Arc<dyn EventSink>,
    runtime: tokio::runtime::Handle,
    adapters: Option<PlatformAdapters>,
    open: Option<Arc<dyn OpenTargets>>,
    secrets: tterm_core::ssh::secret_store::types::SecretStoreState,
) -> Arc<AppServices> {
    let prompts = Arc::new(tterm_core::prompts::PromptBroker::new(Arc::clone(&events)));
    tterm_core::ssh::key_vault::install(secrets.clone());
    let process = Arc::new(exit::GpuiProcess::new(Arc::clone(&events)));
    let mut platform = platform::services(identity.as_ref(), process);
    if let Some(adapters) = adapters {
        platform.tray = adapters.tray;
        platform.main_window = adapters.main_window;
    }
    if let Some(open) = open {
        platform.open = open;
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
pub(super) fn test_runtime() -> GpuiRuntime {
    test_runtime_with_secrets(tterm_core::ssh::secret_store::types::SecretStoreState::new())
}

/// A test runtime whose saved passwords use the given state, so a test can fix
/// the credential store's availability instead of letting the page probe the
/// machine's real one.
#[cfg(test)]
pub(super) fn test_runtime_with_secrets(
    secrets: tterm_core::ssh::secret_store::types::SecretStoreState,
) -> GpuiRuntime {
    build_test_runtime(secrets, None)
}

/// A test runtime whose platform URL handler is supplied by the test, so a
/// link test can record what a pane opens instead of launching a browser.
#[cfg(test)]
pub(super) fn test_runtime_with_open(open: Arc<dyn OpenTargets>) -> GpuiRuntime {
    build_test_runtime(
        tterm_core::ssh::secret_store::types::SecretStoreState::new(),
        Some(open),
    )
}

#[cfg(test)]
fn build_test_runtime(
    secrets: tterm_core::ssh::secret_store::types::SecretStoreState,
    open: Option<Arc<dyn OpenTargets>>,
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
    let services = build_services(
        paths,
        identity,
        sink,
        runtime.handle().clone(),
        None,
        open,
        secrets,
    );
    GpuiRuntime {
        services,
        events,
        bridge: None,
        _runtime: runtime,
    }
}

#[cfg(test)]
mod tests {
    use super::IDENTIFIER;

    #[test]
    fn development_data_has_its_own_application_identifier() {
        assert_eq!(IDENTIFIER, "com.stone.tTerm.gpui-dev");
        assert_ne!(IDENTIFIER, "com.stone.tTerm");
    }
}
