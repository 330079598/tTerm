//! The Tauri commands for syncing data between devices.

use serde_json::Value;
use tterm_core::sync::SyncOutcome;
use tterm_core::sync::SyncSettings;
use tterm_core::sync::SyncStatus;

#[tauri::command]
pub async fn get_sync_status() -> Result<SyncStatus, String> {
    tterm_core::sync::service::get_sync_status().await
}

#[tauri::command]
pub async fn save_sync_settings(settings: SyncSettings) -> Result<SyncStatus, String> {
    tterm_core::sync::service::save_sync_settings(settings).await
}

/// Forgets what was last synced, so the next sync merges like a first one:
/// both sides' data is kept and nothing is deleted.
#[tauri::command]
pub async fn reset_sync() -> Result<SyncStatus, String> {
    tterm_core::sync::service::reset_sync().await
}

/// Syncs when this device has changes, or always when `check_remote` is set.
/// `frontend_state` is kept for older callers; a recovery backup reads the
/// frontend state from the database.
#[tauri::command]
pub async fn run_sync(
    frontend_state: Option<Value>,
    check_remote: bool,
    services: tauri::State<'_, std::sync::Arc<tterm_core::services::AppServices>>,
) -> Result<SyncOutcome, String> {
    let _legacy_frontend_state = frontend_state;
    let app_version = services.shared.identity.version.clone();
    tterm_core::sync::service::run_sync(
        app_version,
        check_remote,
        &services.shared.secrets,
        &services.app.tunnels,
    )
    .await
}
