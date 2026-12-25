//! Keeping a tab's icon true to its connection.
//!
//! An icon belongs to the connection rather than to one tab: every open tab of
//! a saved SSH profile shows the distribution its host reports and the icon
//! the user picked, and the profile remembers both for the next window. A
//! local tab's icon follows the shell it runs, including the distribution a
//! WSL launcher reports.

use gpui_kit::Context;
use tterm_core::config::tab_icons::TabIconStyle as SavedTabIconStyle;
use tterm_core::connections::profile_connections::same_connection_tabs;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::distro::{DistroId, detect_distro_id};
use tterm_core::events::AppEvent;
use tterm_core::events::ssh::{LinuxDistributionInfo, SshEvent};
use tterm_core::os_reports::handle_os_report;
use tterm_core::profiles::service::{set_profile_distro, set_profile_tab_icon};
use tterm_core::services::AppServices;
use tterm_core::terminal::pty::{LocalTerminalShellNameInput, local_terminal_shell_name_service};
use tterm_core::workspace::tab::{Tab, TabType};
use tterm_core::workspace::tab_icons::{TabIconStyle, normalize_tab_icon_style, with_local_distro};

use crate::app::window::Prototype;

#[cfg(test)]
mod tests;

/// The saved tab a launch opens, with a local tab's shell named.
///
/// A restored tab keeps the shell it already saved, so only a fresh local tab
/// asks the platform. Naming the shell is best effort: a machine that cannot
/// answer leaves the tab unnamed instead of failing the launch.
pub(in crate::app::window) fn shell_named(
    mut saved: Tab,
    connection: Option<&PtyConnectionOptions>,
) -> Tab {
    if saved.tab_type != TabType::Terminal || has_shell_name(&saved) {
        return saved;
    }
    let Some(connection) = connection.filter(|connection| is_local_connection(connection)) else {
        return saved;
    };
    let name = local_terminal_shell_name_service(LocalTerminalShellNameInput {
        shell: connection.terminal_shell.clone(),
        custom_path: connection.terminal_shell_custom_path.clone(),
    });
    if let Some(name) = name.filter(|name| !name.trim().is_empty()) {
        saved.set_shell_name(Some(name));
    }
    saved
}

impl Prototype {
    /// Applies the icon metadata an application event carries.
    ///
    /// A host's distribution arrives as a static event rather than a
    /// tab-scoped one, so the window applies it before the tab lookup that
    /// would drop it. Returns whether the event was one of these.
    pub(in crate::app::window) fn handle_tab_icon_event(
        &mut self,
        event: &AppEvent,
        services: &AppServices,
        cx: &mut Context<Self>,
    ) -> bool {
        let AppEvent::Ssh(SshEvent::RemoteOs(payload)) = event else {
            return false;
        };
        if let Some(tab) = self.tab_index_for(&payload.tab_id) {
            self.set_connection_distro(tab, payload.distribution.as_ref(), services, cx);
        }
        true
    }

    /// Records the distribution an SSH host reports for `tab`'s connection.
    ///
    /// The tab and every other open tab of the same saved profile redraw with
    /// the host's logo, and the profile keeps the distribution for the next
    /// window.
    fn set_connection_distro(
        &mut self,
        tab: usize,
        distribution: Option<&LinuxDistributionInfo>,
        services: &AppServices,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.tabs.get(tab) else {
            return;
        };
        if entry.saved.tab_type != TabType::Ssh {
            return;
        }
        let distro_id = remote_distro_id(distribution);
        if entry.saved.distro_id == distro_id {
            return;
        }
        let changed = self.update_connection_tabs(tab, |saved| {
            if saved.distro_id == distro_id {
                return false;
            }
            saved.set_distro_id(distro_id.clone());
            true
        });
        if !changed {
            return;
        }
        self.mark_workspace_dirty(cx);
        if let Some(profile_id) = self
            .tabs
            .get(tab)
            .and_then(|entry| connection_profile_id(entry.saved()))
        {
            save_distro(services, profile_id, distro_id);
        }
        cx.notify();
    }

    /// Records the distribution a local shell's own launcher reported.
    ///
    /// A remote tab reads its host's distribution on a channel of its own, so
    /// a program printing the same report inside one is ignored.
    pub(in crate::app::window) fn apply_session_os_report(
        &mut self,
        tab_id: &str,
        data: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tab_index_for(tab_id) else {
            return;
        };
        let Some(entry) = self.tabs.get(tab) else {
            return;
        };
        let Some(distro_id) = reported_local_distro(entry.saved(), data) else {
            return;
        };
        self.set_local_distro(tab, distro_id, cx);
    }

    /// Gives a local tab the distribution its WSL shell reported.
    fn set_local_distro(&mut self, tab: usize, distro_id: DistroId, cx: &mut Context<Self>) {
        let changed = {
            let Some(entry) = self.tabs.get_mut(tab) else {
                return;
            };
            let updated = with_local_distro(entry.saved(), distro_id);
            let changed = updated.distro_id != entry.saved.distro_id;
            if changed {
                entry.saved = updated;
            }
            changed
        };
        if !changed {
            return;
        }
        self.mark_workspace_dirty(cx);
        cx.notify();
    }

    /// Gives a tab its own icon, or every tab of its saved SSH connection.
    ///
    /// The choice belongs to the connection, so it reaches every open tab of
    /// the profile and the profile keeps it for the next window.
    pub(in crate::app::window) fn set_tab_icon_style(
        &mut self,
        tab: usize,
        icon_style: Option<TabIconStyle>,
        cx: &mut Context<Self>,
    ) {
        let style = normalize_style(icon_style);
        let changed = self.update_connection_tabs(tab, |saved| {
            if saved.icon_style == style {
                return false;
            }
            saved.set_icon_style(style.clone());
            true
        });
        if !changed {
            return;
        }
        self.mark_workspace_dirty(cx);
        if let Some(profile_id) = self
            .tabs
            .get(tab)
            .and_then(|entry| connection_profile_id(entry.saved()))
        {
            let services = self.factory.sessions.services();
            save_tab_icon(&services, profile_id, saved_style(style.as_ref()));
        }
        cx.notify();
    }

    /// Applies `change` to `tab` and every open tab of its saved connection,
    /// reporting whether any tab changed.
    fn update_connection_tabs(&mut self, tab: usize, change: impl Fn(&mut Tab) -> bool) -> bool {
        let shared = self.shared_profile_id(tab);
        let ids: Vec<usize> = self.tabs.ordered().map(|(id, _)| id).collect();
        let mut changed = false;
        for id in ids {
            let Some(entry) = self.tabs.get_mut(id) else {
                continue;
            };
            let same = shared.as_deref().is_some_and(|profile| {
                connection_profile_id(entry.saved()).as_deref() == Some(profile)
            });
            if id == tab || same {
                changed |= change(&mut entry.saved);
            }
        }
        changed
    }

    /// The saved profile the other tabs of `tab`'s connection share, if any.
    ///
    /// [`same_connection_tabs`] is the rule the WebView client applies too: a
    /// tab of a saved SSH profile stands for every open tab of that profile,
    /// while a local tab or a quick connection stands only for itself.
    fn shared_profile_id(&self, tab: usize) -> Option<String> {
        let target = self.tabs.get(tab)?;
        let saved: Vec<Tab> = self
            .tabs
            .ordered()
            .map(|(_, entry)| entry.saved.clone())
            .collect();
        same_connection_tabs(&saved, target.saved())
            .iter()
            .find_map(connection_profile_id)
    }
}

/// Whether a tab already knows the shell it runs.
fn has_shell_name(tab: &Tab) -> bool {
    tab.shell_name
        .as_deref()
        .is_some_and(|name| !name.trim().is_empty())
}

/// Whether connection options describe a shell on this machine.
fn is_local_connection(connection: &PtyConnectionOptions) -> bool {
    matches!(
        connection.connection_type.as_deref(),
        None | Some("terminal")
    )
}

/// The saved profile a tab was opened from.
fn connection_profile_id(tab: &Tab) -> Option<String> {
    tab.connection
        .as_ref()?
        .profile_id
        .clone()
        .filter(|id| !id.trim().is_empty())
}

/// The distribution a host's report names, or `None` when it cannot be told.
fn remote_distro_id(distribution: Option<&LinuxDistributionInfo>) -> Option<String> {
    distribution.map(|info| detect_distro_id(Some(info)).as_str().to_string())
}

/// The distribution a shell's own report names, for a tab that may be remote.
fn reported_local_distro(saved: &Tab, data: &str) -> Option<DistroId> {
    handle_os_report(data, saved.tab_type == TabType::Ssh)
}

/// A chosen style with unknown icons and malformed colors left out.
fn normalize_style(style: Option<TabIconStyle>) -> Option<TabIconStyle> {
    let value = serde_json::to_value(style?).ok()?;
    normalize_tab_icon_style(&value)
}

/// The same style in the shape a saved profile stores.
fn saved_style(style: Option<&TabIconStyle>) -> Option<SavedTabIconStyle> {
    style.map(|style| SavedTabIconStyle {
        icon: style.icon.clone(),
        color: style.color.clone(),
    })
}

/// Remembers the distribution a host runs without blocking the window.
fn save_distro(services: &AppServices, profile_id: String, distro: Option<String>) {
    drop(services.shared.runtime.spawn(async move {
        if let Err(error) = set_profile_distro(profile_id, distro).await {
            eprintln!("tterm-gpui: failed to save a host's distribution: {error}");
        }
    }));
}

/// Remembers the icon a connection's tabs show without blocking the window.
fn save_tab_icon(services: &AppServices, profile_id: String, icon: Option<SavedTabIconStyle>) {
    drop(services.shared.runtime.spawn(async move {
        if let Err(error) = set_profile_tab_icon(profile_id, icon).await {
            eprintln!("tterm-gpui: failed to save a connection's icon: {error}");
        }
    }));
}
