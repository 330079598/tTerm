//! Tauri's startup adapter for the legacy data migration.
//!
//! The migration itself lives in [`tterm_core::migrate`]; this module only supplies
//! the data directory resolved from the running app.

/// Migrates the data older versions kept outside the app directories.
pub fn migrate_legacy_config_files(app: &tauri::AppHandle) -> Result<(), String> {
    tterm_core::migrate::migrate_legacy_config_files(&crate::app_paths::get(app)?.data_dir)
}

/// Removes the retired file copies once their data has been in the database
/// long enough.
pub fn remove_retired_files(app: &tauri::AppHandle) -> Result<(), String> {
    tterm_core::migrate::remove_retired_files(&crate::app_paths::get(app)?.data_dir)
}
