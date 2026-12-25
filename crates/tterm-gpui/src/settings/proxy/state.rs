//! The proxy settings page's loaded list, default choice and open dialogs.

use tterm_core::proxy::forms::ProxyDraftError;
use tterm_core::proxy::{ProxyChoice, ProxyServerEntry};

/// A proxy the user asked to delete, with how many hosts still use it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingProxyDelete {
    pub(crate) server: ProxyServerEntry,
    pub(crate) profile_count: usize,
}

/// Everything the proxies page shows, without any client handles so it can be
/// built and compared in tests.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ProxySettingState {
    pub(crate) servers: Vec<ProxyServerEntry>,
    /// Whether the saved list has been read at least once.
    pub(crate) loaded: bool,
    pub(crate) load_error: Option<String>,
    /// This device's default proxy id; empty for no default.
    pub(crate) default_proxy_id: String,
    /// Whether the default choice is being written.
    pub(crate) default_saving: bool,
    pub(crate) default_save_error: Option<String>,
    pub(crate) delete_error: Option<String>,
    /// The proxy whose delete is running.
    pub(crate) deleting_id: Option<String>,
    /// The delete waiting for the user to confirm it.
    pub(crate) pending_delete: Option<PendingProxyDelete>,
    pub(crate) editor_error: Option<String>,
    pub(crate) editor_validation_error: Option<ProxyDraftError>,
    /// Whether the editor's save is running.
    pub(crate) saving: bool,
}

impl ProxySettingState {
    /// Whether the saved default names a proxy the list no longer holds, so
    /// the choice shows it as deleted instead of silently falling back.
    pub fn default_missing(&self) -> bool {
        self.loaded
            && !self.default_proxy_id.is_empty()
            && !self
                .servers
                .iter()
                .any(|entry| entry.server.id == self.default_proxy_id)
    }
}

/// How many saved profiles connect through the server with `proxy_id`.
///
/// A profile that follows the default or connects directly does not count.
/// An unreadable database counts none, matching the web client, which treats
/// a failed profile read as an empty list.
pub fn count_profiles_using_proxy_in_db(proxy_id: &str) -> usize {
    let Ok(profiles) = tterm_core::profiles::storage::load_profiles() else {
        return 0;
    };
    let chosen = ProxyChoice::Server {
        id: proxy_id.to_owned(),
    };
    profiles
        .iter()
        .filter(|profile| profile.proxy == chosen)
        .count()
}
