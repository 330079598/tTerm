//! The OS and agent capabilities the Notifications page runs on.
//!
//! Every operation is a future so the page can spawn it on the shared runtime
//! and keep the UI thread free; the production implementations call
//! `tterm-core` and `tterm-platform`, while a test supplies a fake and
//! never shows a real notification or rewrites a real agent's config.

use std::collections::BTreeMap;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;

use gpui_kit::{App, Window};
use tterm_core::agents::custom::CustomAgent;
use tterm_core::agents::integration::AgentIntegrationStatus;
use tterm_core::core::blocking::run_blocking;
use tterm_core::notification::{self, NotificationPermission, NotificationRequest};
use tterm_core::services::AppServices;

/// A backend operation the page spawns on the shared runtime.
pub(crate) type BackendFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send + 'a>>;

/// The OS side of the page: permission, the test notification, the sound file
/// and playing a preview.
pub trait NotificationBackend: Send + Sync + 'static {
    /// Whether notifications reach the user, and if not, why.
    fn permission(&self) -> BackendFuture<'_, NotificationPermission>;
    /// Shows one system notification.
    fn show(&self, request: NotificationRequest) -> BackendFuture<'_, ()>;
    /// Copies `path` in as the notification sound and returns its name.
    fn import_sound(&self, path: PathBuf) -> BackendFuture<'_, String>;
    /// Plays a built-in tone, reporting whether a player accepted it.
    fn play_builtin(&self, name: String) -> BackendFuture<'_, bool>;
    /// Plays the copied sound file, reporting whether a player accepted it.
    fn play_custom(&self) -> BackendFuture<'_, bool>;
}

/// The agent side of the page: reading and changing each agent's hooks.
pub trait AgentIntegrationBackend: Send + Sync + 'static {
    /// The status of every built-in and custom agent.
    fn statuses(
        &self,
        custom_agents: BTreeMap<String, CustomAgent>,
    ) -> BackendFuture<'_, Vec<AgentIntegrationStatus>>;
    /// Installs or removes one agent's hooks and returns its new status.
    fn change(
        &self,
        key: String,
        install: bool,
        custom_agents: BTreeMap<String, CustomAgent>,
    ) -> BackendFuture<'_, AgentIntegrationStatus>;
}

/// The production notification backend over the shared platform services.
pub(crate) struct LiveNotificationBackend {
    notifications: Arc<dyn tterm_platform::notifications::Notifications>,
}

impl LiveNotificationBackend {
    /// Wraps the notification capability the application started with.
    pub(crate) fn new(services: &Arc<AppServices>) -> Self {
        Self {
            notifications: Arc::clone(&services.shared.platform.notifications),
        }
    }
}

impl NotificationBackend for LiveNotificationBackend {
    fn permission(&self) -> BackendFuture<'_, NotificationPermission> {
        let notifications = Arc::clone(&self.notifications);
        Box::pin(async move { Ok(notification::permission(notifications.as_ref()).await) })
    }

    fn show(&self, request: NotificationRequest) -> BackendFuture<'_, ()> {
        let notifications = Arc::clone(&self.notifications);
        Box::pin(async move { notification::show(notifications.as_ref(), request).await })
    }

    fn import_sound(&self, path: PathBuf) -> BackendFuture<'_, String> {
        Box::pin(async move {
            run_blocking(move || tterm_core::notification::sound::import(&path)).await
        })
    }

    fn play_builtin(&self, name: String) -> BackendFuture<'_, bool> {
        Box::pin(async move {
            run_blocking(move || Ok(tterm_platform::native::sound::play_builtin_sound(&name))).await
        })
    }

    fn play_custom(&self) -> BackendFuture<'_, bool> {
        Box::pin(async move {
            run_blocking(|| {
                let path = tterm_core::config::paths::get_config_path()?
                    .join(tterm_core::notification::sound::SOUND_FILE);
                Ok(tterm_platform::native::sound::play_custom_sound_file(&path))
            })
            .await
        })
    }
}

/// The production agent backend over the shared core hooks.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LiveAgentIntegrationBackend;

impl AgentIntegrationBackend for LiveAgentIntegrationBackend {
    fn statuses(
        &self,
        custom_agents: BTreeMap<String, CustomAgent>,
    ) -> BackendFuture<'_, Vec<AgentIntegrationStatus>> {
        Box::pin(async move {
            run_blocking(move || {
                Ok(tterm_core::agents::integration::all_statuses(
                    &custom_agents,
                ))
            })
            .await
        })
    }

    fn change(
        &self,
        key: String,
        install: bool,
        custom_agents: BTreeMap<String, CustomAgent>,
    ) -> BackendFuture<'_, AgentIntegrationStatus> {
        Box::pin(async move {
            run_blocking(move || {
                tterm_core::agents::integration::change_by_key(&key, install, &custom_agents)
            })
            .await
        })
    }
}

/// The backend used where no platform services exist, such as a headless test
/// that only renders the page.
#[derive(Clone, Copy, Debug)]
pub(crate) struct OfflineNotificationBackend;

impl NotificationBackend for OfflineNotificationBackend {
    fn permission(&self) -> BackendFuture<'_, NotificationPermission> {
        Box::pin(async { Ok(NotificationPermission::Granted) })
    }

    fn show(&self, _request: NotificationRequest) -> BackendFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn import_sound(&self, _path: PathBuf) -> BackendFuture<'_, String> {
        Box::pin(async { Err("No sound file can be imported in this build.".to_string()) })
    }

    fn play_builtin(&self, _name: String) -> BackendFuture<'_, bool> {
        Box::pin(async { Ok(false) })
    }

    fn play_custom(&self) -> BackendFuture<'_, bool> {
        Box::pin(async { Ok(false) })
    }
}

impl AgentIntegrationBackend for OfflineNotificationBackend {
    fn statuses(
        &self,
        _custom_agents: BTreeMap<String, CustomAgent>,
    ) -> BackendFuture<'_, Vec<AgentIntegrationStatus>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn change(
        &self,
        _key: String,
        _install: bool,
        _custom_agents: BTreeMap<String, CustomAgent>,
    ) -> BackendFuture<'_, AgentIntegrationStatus> {
        Box::pin(async { Err("Agent integrations are unavailable in this build.".to_string()) })
    }
}

/// What the route calls when the finished-command hint's link is pressed, so
/// the user lands on the page that turns shell integration on.
pub(crate) type OpenTerminalSettings = Arc<dyn Fn(&mut Window, &mut App) + 'static>;
