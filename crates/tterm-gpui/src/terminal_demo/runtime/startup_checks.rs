//! The startup checks that run around the shared database.
//!
//! They live beside `runtime` instead of inside `start` so the launch sequence
//! stays readable: the client lock keeps the Tauri and the GPUI build from
//! writing one database at the same time, and the post-database checks keep a
//! recovery point and report frontend state the transition release has not
//! handed over yet.

use tterm_core::db::client_lock::{ClientKind, ClientLockGuard, acquire_client_lock};
use tterm_core::i18n::catalogue::Catalogue;
use tterm_core::i18n::keys;
use tterm_core::i18n::language::Language;
use tterm_core::i18n::translate::TranslationRequest;
use tterm_core::paths::AppPaths;
use tterm_core::ssh::secret_store::types::SecretStoreState;

use super::{StartupFailure, StartupFailureKind, record_startup_warning};

/// The `app_meta` key that records the user dismissed the transition warning.
///
/// It is a row of the shared database, so acknowledging the notice once keeps
/// it away from later starts in either client.
pub(crate) const TRANSITION_NOTICE_DISMISSED_KEY: &str = "gpui.transition_notice_dismissed";

/// The English text of the transition warning, copied from
/// `src/i18n/locales/en.json` for the case where the catalogue cannot load.
const TRANSITION_SKIPPED_WARNING_FALLBACK: &str = "Some UI preferences stored in browser localStorage from a pre-transition Tauri version have not been migrated yet. You can run the transition Tauri release once to carry them over, or continue with defaults for those preferences.";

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

/// Reports the frontend state an earlier Tauri version left in localStorage
/// when nobody handed it over yet.
///
/// Only a database that already holds user data can have such values waiting:
/// a fresh install has nothing to migrate, and an install whose marker exists
/// was already handled by the transition release. The dismissed marker keeps
/// the warning from returning once the user acknowledged it.
pub(crate) fn check_transition_migration_warning(
    connection: &rusqlite::Connection,
    language: Language,
) -> Result<Option<String>, String> {
    if !tterm_core::frontend_state::has_legacy_user_data(connection)? {
        return Ok(None);
    }
    if tterm_core::frontend_state::is_migrated(connection)? {
        return Ok(None);
    }
    if tterm_core::db::meta::contains(connection, TRANSITION_NOTICE_DISMISSED_KEY)? {
        return Ok(None);
    }
    Ok(Some(transition_skipped_warning_text(language)))
}

/// The transition warning in `language`, or its English text when the
/// embedded catalogue could not be built.
fn transition_skipped_warning_text(language: Language) -> String {
    match Catalogue::embedded() {
        Ok(catalogue) => catalogue
            .translate(
                language,
                TranslationRequest::new(keys::startup::TRANSITION_SKIPPED_WARNING),
            )
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate the transition warning: {error}");
                TRANSITION_SKIPPED_WARNING_FALLBACK.to_string()
            }),
        Err(error) => {
            eprintln!("tterm-gpui: failed to load the transition warning translations: {error}");
            TRANSITION_SKIPPED_WARNING_FALLBACK.to_string()
        }
    }
}

/// The checks that need an open database and an initialized secret store.
///
/// The recovery point is kept before the GPUI build writes anything, so a
/// first start can be undone; a failure to keep it is a warning because the
/// rest of the launch still works. The transition warning follows the saved
/// interface language, and its failure is a warning for the same reason.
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
    let language = tterm_core::config::load_config_file()
        .ok()
        .map_or_else(Language::system, |config| {
            Language::from_locale(&config.language)
        });
    match tterm_core::db::read(|connection| {
        check_transition_migration_warning(connection, language)
    }) {
        Ok(Some(warning)) => {
            eprintln!("tterm-gpui: {warning}");
            startup_warnings.push(warning);
        }
        Ok(None) => {}
        Err(error) => record_startup_warning(
            startup_warnings,
            "Failed to check frontend state migration status",
            &error,
        ),
    }
}
