//! The core proxy services behind the settings page.
//!
//! Every call that touches the database, the credential store or the config
//! file runs inside a spawned runtime task, so the window never waits on it.
//! The settings entity applies the result to its state only after these calls
//! return, which keeps a failed save from publishing an optimistic edit.

use gpui_kit::{App, Entity, Task};
use tterm_core::core::blocking::run_blocking;
use tterm_core::proxy::{self, ProxyServerEntry, SaveProxyInput};
use tterm_core::ssh::secret_store::types::SecretStoreState;

use crate::config_state::ConfigState;

use super::state::{PendingProxyDelete, count_profiles_using_proxy_in_db};

/// Reads the saved proxy servers and whether each has a saved password.
pub async fn load_proxies(secrets: SecretStoreState) -> Result<Vec<ProxyServerEntry>, String> {
    proxy::list_proxies_service(secrets).await
}

/// Saves one proxy server and its password change, then returns the list the
/// database now holds.
pub async fn save_proxy(
    secrets: SecretStoreState,
    input: SaveProxyInput,
) -> Result<Vec<ProxyServerEntry>, String> {
    proxy::save_proxy_service(secrets, input).await
}

/// Counts the saved profiles a delete would leave without a proxy.
///
/// A failed profile read counts none, like the web client's empty fallback, so
/// a database problem never blocks the delete itself.
pub async fn prepare_delete(server: ProxyServerEntry) -> PendingProxyDelete {
    let id = server.server.id.clone();
    let profile_count = run_blocking(move || Ok(count_profiles_using_proxy_in_db(&id)))
        .await
        .unwrap_or(0);
    PendingProxyDelete {
        server,
        profile_count,
    }
}

/// Deletes one proxy server and reports whether this device's default named it.
///
/// The caller clears the default by saving an empty id after this succeeds;
/// that write goes through [`ConfigState`] so the live snapshot follows the
/// config file, which a raw file write here could not do.
pub async fn delete_proxy(
    secrets: SecretStoreState,
    id: String,
    was_default: bool,
) -> Result<(Vec<ProxyServerEntry>, bool), String> {
    let servers = proxy::delete_proxy_service(secrets, id).await?;
    Ok((servers, was_default))
}

/// Saves `id` as this device's default proxy through the live config state.
pub fn set_default_proxy(
    config: &Entity<ConfigState>,
    id: String,
    cx: &mut App,
) -> Task<Result<(), String>> {
    config.update(cx, |state, cx| state.save_default_proxy_id(id, cx))
}
