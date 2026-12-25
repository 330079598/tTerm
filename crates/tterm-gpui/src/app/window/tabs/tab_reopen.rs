//! The closed-tab history: recording a closing and opening it again.
//!
//! The history is a bounded stack of closings, newest last. Each closing
//! remembers the sessions it removed and where they sat, so a whole card
//! returns to its place with its split and a single pane returns beside the
//! pane it was next to.

use gpui_kit::{App, Context, Window};
use tterm_core::config::AppConfig;
use tterm_core::connections::quick_connect::quick_connection_from_tab;
use tterm_core::workspace::tab::{ConnectionType, Tab, TabType};
use tterm_core::workspace::tabs_state::reopen::history::{
    ClosedTab, closed_entries, push_closed_entries,
};
use tterm_core::workspace::tabs_state::reopen::reopened_active_tab_id;

use crate::app::command::{LaunchSource, SshProfileSelector, TabLaunch};

use crate::app::window::Prototype;
use crate::app::window::session::session_workspace;

impl Prototype {
    /// Whether Reopen Closed Tab has a closing to undo.
    pub(in crate::app::window) fn has_closed_tabs(&self) -> bool {
        !self.ui.lifecycle.closed.is_empty()
    }

    /// Closes the panes after recording them for Reopen Closed Tab.
    ///
    /// Returns whether anything closed; the window's last tab never does.
    pub(in crate::app::window) fn finalize_close_panes(
        &mut self,
        panes: &[usize],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.tabs.len() <= 1 {
            return false;
        }
        let closing = panes
            .iter()
            .copied()
            .filter(|id| self.tabs.get(*id).is_some())
            .collect::<Vec<_>>();
        if closing.is_empty() {
            return false;
        }
        self.remember_closed_panes(&closing, cx);
        self.close_tabs_batch(&closing, window, cx);
        true
    }

    /// Keeps the closing panes as they are now, before anything changes.
    fn remember_closed_panes(&mut self, panes: &[usize], cx: &App) {
        let locale = self.ui.locale.read(cx);
        let tabs = self
            .tabs
            .ordered()
            .map(|(id, tab)| {
                let mut saved = tab.saved().clone();
                // The core's history names panes by id, and the window's keys
                // are the ids its cards use.
                saved.set_id(id.to_string());
                // The title the user saw is what reopening has to restore, and
                // for an automatically named local tab that title lives on the
                // tab itself rather than in a program's OSC title.
                saved.set_title(tab.display_title(locale));
                saved
            })
            .collect::<Vec<_>>();
        let ids = panes.iter().map(usize::to_string).collect::<Vec<_>>();
        let entries = closed_entries(&tabs, self.splits.groups(), &ids);
        if entries.is_empty() {
            return;
        }
        let history = std::mem::take(&mut self.ui.lifecycle.closed);
        self.ui.lifecycle.closed = push_closed_entries(&history, &entries);
    }

    /// Opens the tab closed last again, in the place it came from.
    ///
    /// Returns `false` when nothing is recorded, so the chord reaches the
    /// term instead of being swallowed.
    pub(in crate::app::window) fn reopen_closed_tab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(entry) = self.ui.lifecycle.closed.last().cloned() else {
            return false;
        };
        let config = self.factory.config.read(cx).config().clone();
        let mut launches = Vec::with_capacity(entry.tabs.len());
        for closed in &entry.tabs {
            let Some(mut saved) = closed_tab(closed) else {
                continue;
            };
            let saved_id = self.next_saved_id();
            saved.set_id(saved_id.clone());
            saved.set_is_active(false);
            launches.push(session_launch(saved, true, &config));
        }
        if launches.is_empty() {
            return false;
        }
        let previous = self.leave_overlay_pages(cx);
        let mut ids = Vec::with_capacity(launches.len());
        for launch in launches {
            self.tabs
                .push(|id| self.factory.open_launch(id, launch, &self.ui.locale, cx));
            ids.push(self.tabs.active_id());
        }
        self.ui.lifecycle.closed.pop();
        self.splits.place_reopened(&entry.layout, &ids);
        // A pane whose anchor is gone gets a card of the bar of its own.
        for id in &ids {
            self.splits.open(*id);
        }
        self.refresh_local_titles(cx);
        self.sync_tab_order();
        let keys = ids.iter().map(usize::to_string).collect::<Vec<_>>();
        let active = reopened_active_tab_id(&entry.layout, &keys)
            .and_then(|id| id.parse().ok())
            .or_else(|| ids.first().copied());
        if let Some(active) = active {
            self.tabs.select(active);
            self.splits.focus(active);
        }
        self.refresh_panes(previous, window, cx);
        self.mark_workspace_dirty(cx);
        cx.notify();
        true
    }
}

/// The saved tab a closing recorded, ready to launch again.
fn closed_tab(closed: &ClosedTab) -> Option<Tab> {
    let value = serde_json::to_value(closed).ok()?;
    let mut tab: Tab = serde_json::from_value(value).ok()?;
    tab.set_is_active(false);
    Some(tab)
}

/// The launch for a saved session tab that was not restored from a workspace.
///
/// A local tab starts its shell again in the directory it had, and a saved or
/// quick SSH tab connects again. A typed password is never kept, so the
/// connection asks for one when the server wants it.
pub(in crate::app::window) fn session_launch(
    saved: Tab,
    restored: bool,
    config: &AppConfig,
) -> TabLaunch {
    match saved.tab_type {
        TabType::Terminal if restored => session_workspace::launch::launch_for_tab(&saved, config),
        TabType::Terminal => match session_workspace::launch::local_options(&saved, config) {
            Ok(options) => TabLaunch::selected_shell(saved, options),
            Err(reason) => TabLaunch::unsupported(saved, reason),
        },
        TabType::Ssh => ssh_launch(saved),
        TabType::Serial => session_workspace::launch::launch_for_tab(&saved, config),
        _ => TabLaunch::unsupported(
            saved,
            "The saved tab is not a session this window can open again.".to_string(),
        ),
    }
}

/// The launch for a saved SSH tab: its profile when it has one, else the
/// quick connection it was typed with.
fn ssh_launch(saved: Tab) -> TabLaunch {
    if let Some(selector) = ssh_selector(&saved) {
        return TabLaunch::restored_tab(saved, LaunchSource::SshProfile { selector });
    }
    match quick_connection_from_tab(&saved) {
        Some(mut connection) => {
            // The tab's own title outranks the endpoint the connection names.
            connection.title = saved.title.clone();
            TabLaunch::quick_connection(saved.id.clone(), connection)
        }
        None => TabLaunch::unsupported(
            saved,
            "The saved SSH tab has no connection to open again.".to_string(),
        ),
    }
}

/// The saved profile a tab reconnects with, by id before name, as a workspace
/// restore does.
fn ssh_selector(tab: &Tab) -> Option<SshProfileSelector> {
    let connection = tab.connection.as_ref()?;
    if connection.connection_type != Some(ConnectionType::Ssh) {
        return None;
    }
    let text = |key: &str| {
        connection
            .saved_field(key)
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    text("profileId")
        .map(SshProfileSelector::Id)
        .or_else(|| text("profileName").map(SshProfileSelector::Name))
}
