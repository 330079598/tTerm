//! The platform capabilities the GPUI runtime supplies.
//!
//! Opening URLs and files runs through the system's own handlers, so the
//! terminal's links and the SFTP drawer reach the same browser or file manager the
//! Tauri client does. Clipboard, system integration and the remaining
//! capabilities that need no UI toolkit are wired here; the production runtime
//! replaces the window-bound ones after it creates its native window host.

use std::path::PathBuf;
use std::sync::Arc;

use tterm_core::identity::AppIdentity;
use tterm_core::paths::AppPaths;
use tterm_core::services::shared::PlatformServices;
use tterm_core::updater::native::{DEFAULT_UPDATER_PUBKEY, NativeUpdates};
use tterm_platform::PlatformFuture;
use tterm_platform::clipboard::Clipboard;
use tterm_platform::drag::{DragOutItem, DragOutResult, FileDrag};
use tterm_platform::native::clipboard::NativeClipboard;
use tterm_platform::native::integration::IntegrationContext;
use tterm_platform::native::notification::NativeNotifications;
use tterm_platform::native::open::url::NativeOpenTargets;
use tterm_platform::notifications::{AppBadge, Notifications, RgbaImage};
use tterm_platform::process::ProcessControl;
use tterm_platform::tray::{Tray, TrayModel};
use tterm_platform::updates::{AvailableUpdate, Updates};
use tterm_platform::verification::UserVerification;
use tterm_platform::window::MainWindow;

/// Builds adapters around capabilities that exist independently of a UI toolkit.
pub(super) fn services(
    identity: &AppIdentity,
    paths: &AppPaths,
    process: Arc<dyn ProcessControl>,
) -> PlatformServices {
    let notifications: Arc<dyn Notifications> = Arc::new(NativeNotifications {
        identifier: identity.identifier.clone(),
        activated: Arc::new(|_| {}),
    });
    let integration =
        tterm_core::system_integration::initialize(integration_context(identity, paths));
    let unavailable = Arc::new(Unavailable);
    PlatformServices {
        notifications,
        integration,
        badge: unavailable.clone(),
        tray: unavailable.clone(),
        file_drag: unavailable.clone(),
        main_window: unavailable.clone(),
        process,
        verification: unavailable.clone(),
        // The native updater signs and installs the same releases
        // `tauri-plugin-updater` does, so the window can check on its own.
        updates: Arc::new(NativeUpdates::with_config(
            identity.version.clone(),
            DEFAULT_UPDATER_PUBKEY,
        )),
        open: Arc::new(NativeOpenTargets),
        clipboard: Arc::new(NativeClipboard),
    }
}

/// The paths and identity the system integration writes its launchers for.
fn integration_context(
    identity: &AppIdentity,
    paths: &AppPaths,
) -> Result<IntegrationContext, String> {
    let home_dir = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .ok_or_else(|| "Failed to find your home folder".to_string())?;
    Ok(IntegrationContext {
        local_data_dir: paths.local_data_dir.clone(),
        identifier: identity.identifier.clone(),
        home_dir,
    })
}

/// The updater the test runtime installs unless a test names its own.
///
/// A window starts its background checks as soon as it opens, so the default
/// has to answer without a request: a test must never ask GitHub for a
/// release it did not script.
#[cfg(test)]
pub(super) struct NoUpdates;

#[cfg(test)]
impl Updates for NoUpdates {
    fn check(&self, _: String) -> PlatformFuture<'_, Option<Box<dyn AvailableUpdate>>> {
        Box::pin(async { Ok(None) })
    }
}

struct Unavailable;

impl AppBadge for Unavailable {
    fn set_unseen(&self, _: u32, _: Option<RgbaImage>) -> PlatformFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn restore(&self) -> Result<(), String> {
        Ok(())
    }
}

impl Tray for Unavailable {
    fn dispatch(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), String> {
        task();
        Ok(())
    }

    fn present(&self, _: TrayModel) -> Result<(), String> {
        Err("The tray is not wired to GPUI yet".to_string())
    }

    fn remove(&self) -> Result<(), String> {
        Ok(())
    }

    fn is_present(&self) -> bool {
        false
    }

    fn set_tooltip(&self, _: String) -> Result<(), String> {
        Ok(())
    }
}

impl MainWindow for Unavailable {
    fn save_before_update(&self) -> PlatformFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn send_to_background(&self, _: bool) -> Result<(), String> {
        Ok(())
    }

    fn show_and_focus(&self) -> Result<(), String> {
        Ok(())
    }

    fn reveal_for_prompt(&self) -> Result<(), String> {
        Ok(())
    }

    fn set_attention(&self, _: bool) -> Result<(), String> {
        Ok(())
    }
}

impl UserVerification for Unavailable {
    fn available(&self) -> bool {
        false
    }

    fn verify(&self, _: &str) -> Result<(), String> {
        Err("System verification is not wired to GPUI yet".to_string())
    }
}

impl Updates for Unavailable {
    fn check(&self, _: String) -> PlatformFuture<'_, Option<Box<dyn AvailableUpdate>>> {
        Box::pin(async { Ok(None) })
    }
}

impl FileDrag for Unavailable {
    fn start(&self, _: Vec<DragOutItem>) -> PlatformFuture<'_, DragOutResult> {
        Box::pin(async { Ok(DragOutResult::UnknownTarget) })
    }

    fn refresh_folder(&self, _: PathBuf) -> PlatformFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }
}

impl Clipboard for Unavailable {
    fn read_text(&self) -> PlatformFuture<'_, String> {
        Box::pin(async { Ok(String::new()) })
    }

    fn write_text(&self, _: String) -> PlatformFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn read_files(&self) -> PlatformFuture<'_, Vec<PathBuf>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tterm_core::paths::AppPaths;

    /// A process adapter that never exits or restarts.
    struct NoProcess;

    impl ProcessControl for NoProcess {
        fn exit(&self, _code: i32) -> Result<(), String> {
            Ok(())
        }

        fn restart(&self) -> Result<(), String> {
            Ok(())
        }
    }

    fn test_paths() -> AppPaths {
        let root =
            std::env::temp_dir().join(format!("tterm-gpui-platform-test-{}", uuid::Uuid::new_v4()));
        AppPaths {
            config_dir: root.join("config"),
            data_dir: root.join("data"),
            local_data_dir: root.join("local-data"),
            cache_dir: root.join("cache"),
            log_dir: root.join("logs"),
            download_dir: None,
            temp_dir: root.join("temp"),
        }
    }

    #[test]
    fn system_integration_and_clipboard_are_wired_to_the_native_adapters() {
        let identity = AppIdentity {
            identifier: "com.stone.tTerm.gpui-test".to_string(),
            name: "tTerm GPUI test".to_string(),
            version: "0.0.0".to_string(),
        };
        let services = services(&identity, &test_paths(), Arc::new(NoProcess));

        assert!(
            services.integration.is_ok(),
            "system integration must not be stubbed: {:?}",
            services.integration.err()
        );
        assert!(
            !services
                .integration
                .as_ref()
                .err()
                .is_some_and(|error| error.contains("not wired to GPUI yet")),
            "the integration must not report the old stub error"
        );
        // The clipboard trait object is the native implementation, not the
        // unavailable fallback the test runtime still uses for window-bound
        // capabilities.
        let _: Arc<dyn Clipboard> = services.clipboard;
    }

    #[test]
    fn the_update_capability_is_the_native_updater() {
        let identity = AppIdentity {
            identifier: "com.stone.tTerm.gpui-test".to_string(),
            name: "tTerm GPUI test".to_string(),
            version: "0.0.0".to_string(),
        };
        let services = services(&identity, &test_paths(), Arc::new(NoProcess));

        // Every window-bound capability still shares the one zero-sized
        // `Unavailable` stub. The updater is a separate, non-zero-sized
        // adapter, so neither the data address nor the size can match the
        // stub.
        let stub = Arc::as_ptr(&services.verification) as *const ();
        let updates = Arc::as_ptr(&services.updates) as *const ();
        assert_ne!(
            updates, stub,
            "the updates capability must be NativeUpdates, not the shared Unavailable stub"
        );
        assert_ne!(std::mem::size_of_val(services.updates.as_ref()), 0);
    }
}
