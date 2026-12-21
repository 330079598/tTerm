//! The startup checks that run around the shared database.
//!
//! They live beside `runtime` instead of inside `start` so the launch sequence
//! stays readable: the client lock keeps two clients from writing one database
//! at the same time, and the post-database check keeps a pre-GPUI recovery
//! point before the GPUI build writes anything.

use tterm_core::db::client_lock::{ClientKind, ClientLockGuard, acquire_client_lock};
use tterm_core::paths::AppPaths;
use tterm_core::ssh::secret_store::types::SecretStoreState;

use super::{StartupFailure, StartupFailureKind, record_startup_warning};

/// Takes the config directory's client lock for the GPUI build.
///
/// `single_instance` is false for the disposable `--exec` and `--ssh` runs,
/// which never open the shared database and must not keep the lock from the
/// running client. A lock that cannot even be attempted is a warning: the
/// database open still reports the damage if there is any.
///
/// This stays crate-visible so the startup error window's tests can exercise
/// the conflict without a second process.
pub(crate) fn acquire_gpui_client_lock(
    paths: &AppPaths,
    single_instance: bool,
    startup_warnings: &mut Vec<String>,
) -> Result<Option<ClientLockGuard>, StartupFailure> {
    if !single_instance {
        return Ok(None);
    }
    match acquire_client_lock(
        &paths.config_dir,
        ClientKind::Gpui,
        env!("CARGO_PKG_VERSION"),
    ) {
        Ok(Ok(guard)) => Ok(Some(guard)),
        Ok(Err(conflict)) => Err(StartupFailure::at_paths(
            StartupFailureKind::OtherClientRunning,
            conflict.summary(),
            paths,
        )),
        Err(error) => {
            record_startup_warning(startup_warnings, "Failed to acquire client lock", &error);
            Ok(None)
        }
    }
}

/// The checks that need an open database and an initialized secret store.
///
/// The recovery point is kept before the GPUI build writes anything, so a
/// first start can be undone; a failure to keep it is a warning because the
/// rest of the launch still works.
pub(super) fn run_post_db_startup_checks(
    secrets: &SecretStoreState,
    startup_warnings: &mut Vec<String>,
) {
    if let Err(error) = tterm_core::backup::automatic::ensure_pre_gpui_recovery_backup(
        env!("CARGO_PKG_VERSION"),
        secrets,
    ) {
        record_startup_warning(
            startup_warnings,
            "Failed to create pre-GPUI recovery backup",
            &error,
        );
    }
}
