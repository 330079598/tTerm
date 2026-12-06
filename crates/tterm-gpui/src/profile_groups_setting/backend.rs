//! The storage the profile groups page reads and writes.
//!
//! The page only knows this trait, so every interaction can be tested against
//! a fake that records its calls and answers immediately, without touching the
//! user's database or tunnels. [`LiveProfileGroupsBackend`] is the production
//! implementation over the same core services the Tauri commands use.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use tterm_core::profiles::types::{ProfileGroup, SavedProfile};
use tterm_core::services::AppServices;
use tterm_core::tunnel::types::TunnelRule;

/// A backend call the page spawns on its own executor.
pub(crate) type BackendFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send + 'a>>;

/// The result of a task that stopped before it answered.
fn stopped(error: impl std::fmt::Display) -> String {
    format!("The profile groups task stopped before it reported a result: {error}")
}

/// The groups, the saved profiles, the tunnels and the folded cards.
pub(crate) trait ProfileGroupsBackend: Send + Sync + 'static {
    fn list_groups(&self) -> BackendFuture<'_, Vec<ProfileGroup>>;
    fn list_profiles(&self) -> BackendFuture<'_, Vec<SavedProfile>>;
    fn create_group(
        &self,
        name: String,
        parent_id: Option<String>,
    ) -> BackendFuture<'_, Vec<ProfileGroup>>;
    fn rename_group(&self, id: String, name: String) -> BackendFuture<'_, Vec<ProfileGroup>>;
    fn move_group(
        &self,
        id: String,
        parent_id: Option<String>,
    ) -> BackendFuture<'_, Vec<ProfileGroup>>;
    fn delete_group(&self, id: String) -> BackendFuture<'_, Vec<ProfileGroup>>;
    fn move_profiles(
        &self,
        ids: Vec<String>,
        group_id: Option<String>,
        target_id: Option<String>,
    ) -> BackendFuture<'_, ()>;
    fn delete_profile(&self, id: String) -> BackendFuture<'_, ()>;
    fn delete_profiles(&self, ids: Vec<String>) -> BackendFuture<'_, ()>;
    fn list_tunnels(&self) -> BackendFuture<'_, Vec<TunnelRule>>;
    fn load_collapsed_keys(&self) -> BackendFuture<'_, Vec<String>>;
    fn save_collapsed_keys(&self, keys: Vec<String>) -> BackendFuture<'_, ()>;
}

/// The production backend over the shared core services.
pub(crate) struct LiveProfileGroupsBackend {
    services: Arc<AppServices>,
}

impl LiveProfileGroupsBackend {
    pub(crate) fn new(services: Arc<AppServices>) -> Self {
        Self { services }
    }
}

impl ProfileGroupsBackend for LiveProfileGroupsBackend {
    fn list_groups(&self) -> BackendFuture<'_, Vec<ProfileGroup>> {
        let services = self.services.clone();
        Box::pin(async move {
            services
                .shared
                .runtime
                .spawn(tterm_core::profiles::group_service::list_profile_groups())
                .await
                .map_err(stopped)?
        })
    }

    fn list_profiles(&self) -> BackendFuture<'_, Vec<SavedProfile>> {
        let services = self.services.clone();
        Box::pin(async move {
            services
                .shared
                .runtime
                .spawn(tterm_core::profiles::service::list_profiles())
                .await
                .map_err(stopped)?
        })
    }

    fn create_group(
        &self,
        name: String,
        parent_id: Option<String>,
    ) -> BackendFuture<'_, Vec<ProfileGroup>> {
        let services = self.services.clone();
        Box::pin(async move {
            services
                .shared
                .runtime
                .spawn(tterm_core::profiles::group_service::create_profile_group(
                    name, parent_id,
                ))
                .await
                .map_err(stopped)?
        })
    }

    fn rename_group(&self, id: String, name: String) -> BackendFuture<'_, Vec<ProfileGroup>> {
        let services = self.services.clone();
        Box::pin(async move {
            services
                .shared
                .runtime
                .spawn(tterm_core::profiles::group_service::rename_profile_group(
                    id, name,
                ))
                .await
                .map_err(stopped)?
        })
    }

    fn move_group(
        &self,
        id: String,
        parent_id: Option<String>,
    ) -> BackendFuture<'_, Vec<ProfileGroup>> {
        let services = self.services.clone();
        Box::pin(async move {
            services
                .shared
                .runtime
                .spawn(tterm_core::profiles::group_service::move_profile_group(
                    id, parent_id,
                ))
                .await
                .map_err(stopped)?
        })
    }

    fn delete_group(&self, id: String) -> BackendFuture<'_, Vec<ProfileGroup>> {
        let services = self.services.clone();
        Box::pin(async move {
            services
                .shared
                .runtime
                .spawn(tterm_core::profiles::group_service::delete_profile_group(
                    id,
                ))
                .await
                .map_err(stopped)?
        })
    }

    fn move_profiles(
        &self,
        ids: Vec<String>,
        group_id: Option<String>,
        target_id: Option<String>,
    ) -> BackendFuture<'_, ()> {
        let services = self.services.clone();
        Box::pin(async move {
            services
                .shared
                .runtime
                .spawn(tterm_core::profiles::group_service::move_profiles_to_group(
                    ids, group_id, target_id,
                ))
                .await
                .map_err(stopped)?
        })
    }

    fn delete_profile(&self, id: String) -> BackendFuture<'_, ()> {
        let services = self.services.clone();
        Box::pin(async move {
            let runtime = services.shared.runtime.clone();
            let secrets = services.shared.secrets.clone();
            let tunnels = services.app.tunnels.clone();
            runtime
                .spawn(async move {
                    tterm_core::profiles::service::delete_profile(&secrets, tunnels.as_ref(), id)
                        .await
                })
                .await
                .map_err(stopped)?
        })
    }

    fn delete_profiles(&self, ids: Vec<String>) -> BackendFuture<'_, ()> {
        let services = self.services.clone();
        Box::pin(async move {
            let runtime = services.shared.runtime.clone();
            let secrets = services.shared.secrets.clone();
            let tunnels = services.app.tunnels.clone();
            runtime
                .spawn(async move {
                    tterm_core::profiles::service::delete_profiles(&secrets, tunnels.as_ref(), ids)
                        .await
                })
                .await
                .map_err(stopped)?
        })
    }

    fn list_tunnels(&self) -> BackendFuture<'_, Vec<TunnelRule>> {
        let services = self.services.clone();
        Box::pin(async move {
            services
                .shared
                .runtime
                .spawn(tterm_core::tunnel::manager::list_tunnels_service())
                .await
                .map_err(stopped)?
        })
    }

    fn load_collapsed_keys(&self) -> BackendFuture<'_, Vec<String>> {
        let services = self.services.clone();
        Box::pin(async move {
            services
                .shared
                .runtime
                .spawn_blocking(|| {
                    tterm_core::db::read(tterm_core::app_state::collapsed_profile_group_keys)
                })
                .await
                .map_err(stopped)?
        })
    }

    fn save_collapsed_keys(&self, keys: Vec<String>) -> BackendFuture<'_, ()> {
        let services = self.services.clone();
        Box::pin(async move {
            services
                .shared
                .runtime
                .spawn_blocking(move || {
                    tterm_core::db::write(|transaction| {
                        tterm_core::app_state::set_collapsed_profile_group_keys(transaction, &keys)
                    })
                })
                .await
                .map_err(stopped)?
        })
    }
}
