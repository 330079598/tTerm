//! The Tauri commands for the user data the web view kept in localStorage;
//! the rows themselves live in [`tterm_core::frontend_state`].

use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

#[tauri::command]
pub async fn write_frontend_state(key: String, value: Value) -> Result<(), String> {
    tterm_core::frontend_state::write_frontend_state_service(key, value).await
}

/// Records that the value is now also in localStorage. The frontend calls
/// this only after the old-format copy was written, so a failed copy leaves
/// the previous fingerprint in place and the backend stays authoritative.
#[tauri::command]
pub async fn acknowledge_frontend_state_sync(key: String, value: Value) -> Result<(), String> {
    tterm_core::frontend_state::acknowledge_frontend_state_sync_service(key, value).await
}

/// Reads every stored value at startup.
#[tauri::command]
pub async fn load_frontend_state() -> Result<BTreeMap<String, Value>, String> {
    tterm_core::frontend_state::load_frontend_state_service().await
}

/// Hands the raw localStorage values over on the first start, then returns
/// everything stored. Once the marker exists the legacy values are ignored.
#[tauri::command]
pub async fn migrate_frontend_state(
    legacy: HashMap<String, String>,
) -> Result<BTreeMap<String, Value>, String> {
    tterm_core::frontend_state::migrate_frontend_state_service(legacy).await
}
