//! The server monitor's place in the window: the view each SSH tab owns, the
//! header toggle that shows or hides it, and the lifecycle that keeps its
//! polling in step with the pane in sight and the session's connection state.
//!
//! Every lifecycle call moves one flag on the tab's own [`ServerMonitorView`],
//! so a monitor never has to be rebuilt: a hidden tab pauses one, a reconnect
//! rebinds it to the new session generation, and a closing tab hands its
//! backend session back. The polling, the history and the drawing all stay in
//! the standalone module.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{App, AppContext as _, Context, Entity};
use tterm_core::config::AppConfig;
use tterm_core::config::monitor_metrics::normalize_monitor_visible_metrics;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::profiles::service::set_profile_server_monitor_visible;
use tterm_core::services::AppServices;
use tterm_core::workspace::tab::Tab;
use tterm_ui::components::toast::ToastVariant;
use tterm_ui::tokens::theme::Theme;

use crate::app::binding::TabBinding;
use crate::app::binding::scoped::ConnectionState;
use crate::app::window::{Prototype, TabFactory, WindowTab};
use crate::server_monitor::{
    CopyIpHook, LiveMonitorBackend, MonitorBackend, ServerMonitorConfig, ServerMonitorInit,
    ServerMonitorTarget, ServerMonitorView,
};

impl TabFactory {
    /// The monitor an SSH tab follows, or `None` for every other tab.
    ///
    /// The tab's saved connection, its saved visibility and the running
    /// configuration all seed the view, so a restored tab shows the bar the
    /// user left behind without a separate restore step.
    pub(in crate::app::window) fn server_monitor(
        &self,
        binding: &Rc<TabBinding>,
        saved: &Tab,
        session_nonce: u32,
        config: &AppConfig,
        cx: &mut Context<Prototype>,
    ) -> Option<Entity<ServerMonitorView>> {
        if !binding.capabilities().monitor {
            return None;
        }
        let visible = saved
            .connection
            .as_ref()
            .and_then(|connection| connection.server_monitor_visible)
            .unwrap_or(false);
        let mut init = ServerMonitorInit::new(
            ServerMonitorTarget {
                tab_id: binding.tab_id().to_owned(),
                session_nonce: u64::from(session_nonce),
                connection: saved.connection.clone().unwrap_or_default(),
            },
            server_monitor_config(config),
            self.theme.ui,
            self.monitor_backend(),
        );
        init.visible = visible;
        // A new tab is placed on screen by the workspace, which pauses the
        // monitors of the tabs it hides right after this.
        init.active = true;
        init.connected = binding.scoped_state().connection_state() == ConnectionState::Connected;
        init.on_copy_ip = Some(copy_ip_hook(cx));
        let owner = cx.weak_entity();
        let session = binding.tab_id().to_owned();
        init.open_mount = Some(Rc::new(move |path, window, cx| {
            let _ = owner.update(cx, |workspace, cx| {
                let Some(index) = workspace.tab_index_for(&session) else {
                    return;
                };
                let Some(connection) = workspace
                    .tabs
                    .get(index)
                    .and_then(|tab| tab.binding.as_ref())
                    .and_then(|b| b.sftp_connection())
                else {
                    return;
                };
                let Some(drawer) = workspace.ui.sftp_drawer.clone() else {
                    return;
                };
                workspace.select_tab(index, window, cx);
                if let Err(error) = drawer.update(cx, |drawer, cx| {
                    drawer.open_at_path(session.clone(), connection, path, true, window, cx)
                }) {
                    workspace.push_toast(
                        ToastVariant::Destructive,
                        "SFTP".to_owned(),
                        Some(error),
                        cx,
                    );
                }
                cx.notify();
            });
        }));
        let owner = cx.weak_entity();
        init.forward = Some(Rc::new(move |endpoint, profile, window, cx| {
            let _ = owner.update(cx, |workspace, cx| {
                workspace.forward_listener(endpoint, profile, window, cx)
            });
        }));
        let monitor = cx.new(|cx| ServerMonitorView::new(init, cx));
        // Seed the bar's window appearance before its first frame so it does
        // not flash an opaque background over the window blur.
        monitor.update(cx, |monitor, cx| {
            monitor.set_window_appearance(
                config.window_blur,
                config.window_blur_cells,
                config.window_opacity_percent,
                cx,
            );
        });
        Some(monitor)
    }

    /// Where samples come from. A test may install an in-memory backend.
    fn monitor_backend(&self) -> Arc<dyn MonitorBackend> {
        self.monitor_backend_override
            .clone()
            .unwrap_or_else(|| Arc::new(LiveMonitorBackend::new(self.sessions.services())))
    }
}

/// The monitor configuration the saved settings ask for.
pub(in crate::app::window) fn server_monitor_config(config: &AppConfig) -> ServerMonitorConfig {
    ServerMonitorConfig {
        refresh_interval_secs: config.monitor_refresh_interval_secs,
        visible_metrics: normalize_monitor_visible_metrics(Some(&config.monitor_visible_metrics))
            .into_iter()
            .map(|metric| metric.as_str().to_owned())
            .collect(),
    }
}

/// The hook the monitor calls after the host's address reached the clipboard.
fn copy_ip_hook(cx: &mut Context<Prototype>) -> CopyIpHook {
    let workspace = cx.weak_entity();
    Rc::new(move |address: String, cx: &mut App| {
        let _ = workspace.update(cx, |prototype, cx| {
            prototype.announce_copied_ip(Ok(address), cx);
        });
    })
}

/// Saves the choice to the profile it came from, off the UI thread.
///
/// A failed write only costs the remembered choice, so it is logged instead of
/// reaching the user: the monitor the user just toggled already shows the new
/// state and the saved workspace keeps it too.
fn persist_server_monitor_visible(services: &Arc<AppServices>, profile_id: String, visible: bool) {
    let handle = services.shared.runtime.clone();
    drop(handle.spawn(async move {
        if let Err(error) = set_profile_server_monitor_visible(profile_id, visible).await {
            eprintln!("tterm-gpui: failed to save the server monitor preference: {error}");
        }
    }));
}

/// Attaches the monitor an SSH tab owns.
///
/// Window tests open a local shell and mark it as an SSH session, so nothing
/// dials a host; this builds the same [`ServerMonitorView`] the SSH launch
/// path builds for it.
#[cfg(test)]
impl Prototype {
    pub(in crate::app::window) fn attach_test_server_monitor(
        &mut self,
        tab_id: usize,
        cx: &mut Context<Self>,
    ) {
        let Some((binding, saved)) = self
            .tabs
            .get(tab_id)
            .map(|tab| (tab.binding.clone(), tab.saved.clone()))
        else {
            return;
        };
        let Some(binding) = binding else {
            return;
        };
        let session_nonce = binding.scoped_state().session_nonce();
        let config = self.factory.config.read(cx).config().clone();
        let monitor = self
            .factory
            .server_monitor(&binding, &saved, session_nonce, &config, cx);
        if let Some(tab) = self.tabs.get_mut(tab_id) {
            tab.server_monitor = monitor;
        }
    }
}

impl Prototype {
    /// Whether `tab_id` shows its monitor bar, or `None` when it owns none.
    pub(in crate::app::window) fn server_monitor_visible(
        &self,
        tab_id: usize,
        cx: &App,
    ) -> Option<bool> {
        Some(
            self.tabs
                .get(tab_id)?
                .server_monitor
                .as_ref()?
                .read(cx)
                .is_visible(),
        )
    }

    /// The strip and the island margin share a fill. Give both to the strip
    /// only when it is the last row of the whole workspace.
    pub(in crate::app::window) fn monitor_uses_bottom_margin(&self, cx: &App) -> bool {
        self.uses_islands(cx)
            && !self.settings_is_open()
            && !self.tunnel_page_is_open()
            && !self.remote_editor_in_front()
            && !self.is_split_workspace()
            && self.command_composer_dock(cx).is_none()
            && self.server_monitor_visible(self.tabs.active_id(), cx) == Some(true)
    }

    /// Shows or hides one SSH tab's monitor bar and remembers the choice.
    ///
    /// The choice is written into the tab's saved connection, which the
    /// workspace save carries across a restart, and into the saved profile the
    /// tab was opened from, which is what a later launch of that profile
    /// reads. Showing a monitor that is already on screen starts its polling
    /// from a fresh baseline.
    pub(in crate::app::window) fn toggle_server_monitor(
        &mut self,
        tab_id: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(monitor) = self
            .tabs
            .get(tab_id)
            .and_then(|tab| tab.server_monitor.clone())
        else {
            return;
        };
        let next = !monitor.read(cx).is_visible();
        monitor.update(cx, |monitor, cx| monitor.set_visible(next, cx));
        let profile_id = self.remember_server_monitor_visible(tab_id, next);
        if let Some(profile_id) = profile_id {
            persist_server_monitor_visible(&self.factory.sessions.services(), profile_id, next);
        }
        // Showing a tab's bar while it is on screen starts polling, hiding it
        // releases the session, and a background tab stays paused either way.
        self.sync_server_monitor_activity(cx);
        self.mark_workspace_dirty(cx);
        cx.notify();
    }

    /// Shows one SSH tab's monitor bar, leaving it visible if it already is.
    pub(in crate::app::window) fn show_server_monitor(
        &mut self,
        tab_id: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(monitor) = self
            .tabs
            .get(tab_id)
            .and_then(|tab| tab.server_monitor.clone())
        else {
            return false;
        };
        if monitor.read(cx).is_visible() {
            return true;
        }
        monitor.update(cx, |monitor, cx| monitor.set_visible(true, cx));
        if let Some(profile_id) = self.remember_server_monitor_visible(tab_id, true) {
            persist_server_monitor_visible(&self.factory.sessions.services(), profile_id, true);
        }
        self.sync_server_monitor_activity(cx);
        self.mark_workspace_dirty(cx);
        cx.notify();
        true
    }

    /// Writes the choice into the tab's saved connection and reports the
    /// profile the tab was opened from, when it names one.
    fn remember_server_monitor_visible(&mut self, tab_id: usize, visible: bool) -> Option<String> {
        let tab = self.tabs.get_mut(tab_id)?;
        let mut connection = tab.saved.connection.clone()?;
        connection.set_server_monitor_visible(Some(visible));
        let profile_id = connection.profile_id.clone();
        tab.saved.set_connection(Some(connection));
        profile_id
    }

    /// Pauses the monitors of the tabs that are not on screen and resumes the
    /// ones that are, without releasing any backend session.
    ///
    /// A tab that is merely out of sight keeps its pooled monitor connection
    /// and its history, so returning to it costs no new login.
    pub(in crate::app::window) fn sync_server_monitor_activity(&self, cx: &mut Context<Self>) {
        let visible = self.visible_ids();
        let page_open = self.settings_open || self.tunnel_page_is_open();
        for (id, tab) in self.tabs.ordered() {
            let Some(monitor) = &tab.server_monitor else {
                continue;
            };
            let active = !page_open && visible.contains(&id);
            monitor.update(cx, |monitor, cx| monitor.set_active(active, cx));
        }
    }

    /// Hands the session's newest connection state to the tab's monitor.
    ///
    /// Only a ready connection may sample the host, so a disconnect or an
    /// error releases the pooled monitor session and the next ready starts a
    /// fresh one.
    pub(in crate::app::window) fn sync_server_monitor_connection(
        &self,
        binding: &Rc<TabBinding>,
        cx: &mut Context<Self>,
    ) {
        let monitor = self.tabs.ordered().find_map(|(_, tab)| {
            tab.binding
                .as_ref()
                .is_some_and(|other| Rc::ptr_eq(other, binding))
                .then(|| tab.server_monitor.clone())
                .flatten()
        });
        let Some(monitor) = monitor else {
            return;
        };
        let connected = binding.scoped_state().connection_state() == ConnectionState::Connected;
        monitor.update(cx, |monitor, cx| monitor.set_connected(connected, cx));
    }

    /// Moves a tab's monitor onto the session generation a reconnect opened.
    ///
    /// The old generation's monitor session is released and the monitor waits
    /// for the new session to report its own ready, exactly as a fresh tab
    /// does, so no sample is ever attributed to the connection that ended.
    pub(in crate::app::window) fn rebind_server_monitor(
        &self,
        tab_id: usize,
        session_nonce: u32,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(tab_id) else {
            return;
        };
        let Some(monitor) = &tab.server_monitor else {
            return;
        };
        let connection = tab.saved.connection.clone().unwrap_or_default();
        monitor.update(cx, |monitor, cx| {
            monitor.rebind_session(u64::from(session_nonce), connection, false, cx);
        });
    }

    /// Releases a closing tab's pooled monitor session and cancels its tasks.
    pub(in crate::app::window) fn shutdown_server_monitor(
        &self,
        tab: &WindowTab,
        cx: &mut Context<Self>,
    ) {
        if let Some(monitor) = &tab.server_monitor {
            monitor.update(cx, |monitor, cx| monitor.shutdown(cx));
        }
    }

    /// Repaints every open monitor with the window's resolved palette.
    pub(in crate::app::window) fn set_server_monitor_theme(
        &self,
        theme: Theme,
        cx: &mut Context<Self>,
    ) {
        for (_, tab) in self.tabs.ordered() {
            if let Some(monitor) = &tab.server_monitor {
                monitor.update(cx, |monitor, cx| monitor.set_theme(theme, cx));
            }
        }
    }

    /// Pushes the window's blur and opacity into every open monitor bar, so
    /// the bar tints the window blur like the surface behind it.
    pub(in crate::app::window) fn set_server_monitor_window_appearance(
        &self,
        window_blur: bool,
        window_blur_cells: bool,
        opacity_percent: u8,
        cx: &mut Context<Self>,
    ) {
        for (_, tab) in self.tabs.ordered() {
            if let Some(monitor) = &tab.server_monitor {
                monitor.update(cx, |monitor, cx| {
                    monitor.set_window_appearance(
                        window_blur,
                        window_blur_cells,
                        opacity_percent,
                        cx,
                    );
                });
            }
        }
    }

    /// Applies an accepted Connection settings edit to every open monitor, so
    /// the refresh interval and the bar's metrics change without reopening a
    /// tab or restarting its session.
    pub(in crate::app::window) fn sync_server_monitor_config(&self, cx: &mut Context<Self>) {
        let config = server_monitor_config(self.factory.config.read(cx).config());
        for (_, tab) in self.tabs.ordered() {
            if let Some(monitor) = &tab.server_monitor {
                monitor.update(cx, |monitor, cx| monitor.set_config(config.clone(), cx));
            }
        }
    }

    /// Shows the window's feedback for a copied host address.
    ///
    /// The GPUI clipboard write cannot fail, so the failure branch exists for
    /// the backends that can refuse it; the monitor view hands this hook only
    /// addresses that reached the clipboard.
    pub(in crate::app::window) fn announce_copied_ip(
        &self,
        result: Result<String, String>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(address) => {
                let title = self.server_monitor_text(cx, keys::server_monitor::COPY_IP_SUCCESS);
                self.push_toast(ToastVariant::Default, title, Some(address), cx);
            }
            Err(error) => {
                eprintln!("tterm-gpui: failed to copy the server address: {error}");
                let title = self.server_monitor_text(cx, keys::server_monitor::COPY_IP_FAILED);
                let description =
                    self.server_monitor_text(cx, keys::server_monitor::COPY_IP_FAILED_DESCRIPTION);
                self.push_toast(ToastVariant::Destructive, title, Some(description), cx);
            }
        }
    }

    /// Translates one monitor label in the window's current language.
    fn server_monitor_text(&self, cx: &App, key: TranslationKey) -> String {
        self.ui.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a server monitor label: {error}");
            key.as_str().to_string()
        })
    }

    /// Installs the in-memory backend the monitor tests answer from.
    #[cfg(test)]
    pub(in crate::app::window) fn set_test_monitor_backend(
        &mut self,
        backend: Arc<dyn MonitorBackend>,
    ) {
        self.factory.monitor_backend_override = Some(backend);
    }
}
