//! Loads and opens confirmed saved profiles without blocking
//! the window.

use gpui_kit::{Context, Task, Window};
use tterm_core::connections::quick_connect::QuickConnection;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::profiles::launch::{
    SavedProfileLaunch, SavedProfileLaunchError, SavedProfileSummary, load_saved_profile_launch,
    load_saved_profile_summaries,
};
use tterm_core::services::AppServices;

use super::super::{Prototype, TabLaunch};

const ALREADY_OPENING: &str = "That saved connection is already opening.";

/// Reads only display metadata on the blocking pool.
pub(in crate::app::window) async fn load_saved_profiles(
    services: &AppServices,
) -> Result<Vec<SavedProfileSummary>, String> {
    services
        .shared
        .runtime
        .spawn_blocking(load_saved_profile_summaries)
        .await
        .map_err(|error| format!("Failed to read saved connection profiles: {error}"))?
}

impl Prototype {
    /// Loads one exact saved profile and, when it is ready, opens a new tab.
    ///
    /// The pending marker is reserved before the background task starts, so
    /// repeated confirmation cannot start two loads or two tabs.
    pub(in crate::app::window) fn open_saved_profile(
        &mut self,
        profile_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        if !self.pending_profile_opens.insert(profile_id.clone()) {
            return Task::ready(Err(ALREADY_OPENING.to_string()));
        }
        let services = self.factory.sessions.services();
        let pending_id = profile_id.clone();
        cx.spawn_in(window, async move |prototype, cx| {
            let result = load_launch(&services, profile_id).await;
            let updated = cx.update(|window, app| {
                prototype.update(app, |prototype, cx| {
                    prototype.pending_profile_opens.remove(&pending_id);
                    match result {
                        Ok(launch) => prototype
                            .open_saved_profile_launch(launch, window, cx)
                            .map(|_| ())
                            .ok_or_else(|| {
                                "The saved connection could not open a new tab.".to_string()
                            }),
                        Err(error) => Err(error),
                    }
                })
            });
            match updated {
                Ok(Ok(result)) => result,
                Ok(Err(error)) => Err(error.to_string()),
                Err(_) => {
                    Err("The workspace closed before the saved connection opened.".to_string())
                }
            }
        })
    }

    /// A linked shell follows Settings even when the profile was saved on another device.
    pub(in crate::app::window) fn resolve_profile_shell(
        &self,
        launch: &mut SavedProfileLaunch,
        cx: &gpui_kit::App,
    ) {
        if !launch.summary.is_local() {
            return;
        }
        let Some(connection) = launch.saved_tab.connection.as_ref() else {
            return;
        };
        let Some(id) = connection
            .saved_field("terminalShellId")
            .and_then(|id| id.as_str())
        else {
            return;
        };
        let Some(shell) = self
            .factory
            .config
            .read(cx)
            .config()
            .local_shells
            .iter()
            .find(|shell| shell.id == id)
        else {
            return;
        };
        let path = Some(shell.path.trim().to_string());
        let args = (!shell.args.trim().is_empty()).then(|| shell.args.trim().to_string());
        launch.connection.terminal_shell_custom_path = path.clone();
        launch.connection.terminal_shell_custom_args = args.clone();
        let mut current = connection.clone();
        current.set_terminal_shell_custom_path(path);
        current.set_terminal_shell_custom_args(args);
        launch.saved_tab.set_connection(Some(current));
    }

    /// Opens a prepared launch in one new tab without changing existing panes.
    pub(in crate::app::window) fn open_saved_profile_launch(
        &mut self,
        launch: impl Into<SavedProfileLaunch>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        let mut launch = launch.into();
        self.resolve_profile_shell(&mut launch, cx);
        self.tabs.next_id()?;
        let previous = self.leave_overlay_pages(cx);
        let saved_id = self.next_saved_id();
        self.tabs.push(|id| {
            self.factory.open_launch(
                id,
                TabLaunch::saved_profile(saved_id, launch),
                &self.ui.locale,
                cx,
            )
        });
        let new_id = self.tabs.active_id();
        self.splits.open(new_id);
        self.review_startup_commands(new_id, window, cx);
        self.refresh_panes(previous, window, cx);
        self.mark_workspace_dirty(cx);
        Some(new_id)
    }

    /// Opens a quick connection typed in the launcher in one new SSH tab.
    pub(in crate::app::window) fn open_quick_connection(
        &mut self,
        connection: QuickConnection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        self.tabs.next_id()?;
        let previous = self.leave_overlay_pages(cx);
        let saved_id = self.next_saved_id();
        self.tabs.push(|id| {
            self.factory.open_launch(
                id,
                TabLaunch::quick_connection(saved_id, connection),
                &self.ui.locale,
                cx,
            )
        });
        let new_id = self.tabs.active_id();
        self.splits.open(new_id);
        self.refresh_panes(previous, window, cx);
        self.mark_workspace_dirty(cx);
        Some(new_id)
    }

    /// Opens an ad-hoc SSH session from prepared options (such as a jump-host
    /// hop) in a new tab, optionally opening its SFTP drawer immediately.
    pub(in crate::app::window) fn open_ssh_connection(
        &mut self,
        options: PtyConnectionOptions,
        open_sftp: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        self.tabs.next_id()?;
        let previous = self.leave_overlay_pages(cx);
        let saved_id = self.next_saved_id();
        self.tabs.push(|id| {
            self.factory.open_launch(
                id,
                TabLaunch::ssh_options(saved_id, options),
                &self.ui.locale,
                cx,
            )
        });
        let new_id = self.tabs.active_id();
        self.splits.open(new_id);
        self.refresh_panes(previous, window, cx);
        self.mark_workspace_dirty(cx);
        if open_sftp && !self.sftp_drawer_open(cx) {
            self.toggle_active_sftp(window, cx);
        }
        Some(new_id)
    }
}

async fn load_launch(
    services: &AppServices,
    profile_id: String,
) -> Result<SavedProfileLaunch, String> {
    services
        .shared
        .runtime
        .spawn_blocking(move || load_saved_profile_launch(&profile_id))
        .await
        .map_err(|error| format!("Failed to read the saved connection profile: {error}"))?
        .map_err(saved_launch_error)
}

fn saved_launch_error(error: SavedProfileLaunchError) -> String {
    match error {
        SavedProfileLaunchError::NotFound => {
            "The saved connection no longer exists. Choose another saved connection.".to_string()
        }
        SavedProfileLaunchError::UnsupportedType => {
            "Choose a saved SSH, serial or local terminal connection.".to_string()
        }
        SavedProfileLaunchError::Unavailable(error) => error,
    }
}

#[cfg(test)]
mod tests {
    use super::saved_launch_error;
    use tterm_core::profiles::launch::SavedProfileLaunchError;

    #[test]
    fn launch_errors_say_what_the_user_can_do_next() {
        assert!(saved_launch_error(SavedProfileLaunchError::NotFound).contains("no longer exists"));
        assert!(
            saved_launch_error(SavedProfileLaunchError::UnsupportedType)
                .contains("SSH, serial or local")
        );
        assert_eq!(
            saved_launch_error(SavedProfileLaunchError::Unavailable(
                "profile data is corrupt".to_string()
            )),
            "profile data is corrupt"
        );
    }
}
