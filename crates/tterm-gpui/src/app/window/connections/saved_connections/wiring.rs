//! Connects the saved-profile picker to the title bar and workspace routes.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Stateful, Window};
use tterm_core::i18n::keys;
use tterm_core::keymap::actions::KeymapActionId;
use tterm_core::profiles::types::SavedProfile;
use tterm_core::workspace::tab::TabType;

use super::OPEN_BUTTON_ID;
use crate::app::command::{CommandSpec, TabLaunch};
use crate::app::window::Prototype;
use crate::app_window::chrome::actions::action_button;
use tterm_ui::components::icons::SERVER;

impl Prototype {
    /// Opens the singleton picker above the live workspace.
    pub(in crate::app::window) fn open_saved_connections(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.picker = None;
        self.ui
            .template_ui
            .update(cx, |template_ui, cx| template_ui.dismiss(cx));
        self.ui
            .saved_connections
            .update(cx, |saved_connections, cx| {
                saved_connections.open(window, cx);
            });
    }

    /// Opens the picker with the new-connection form already open and filled
    /// from the launcher's typed text. A `None` draft leaves the form blank,
    /// which is what text that is not a connection gets. Opening the form
    /// writes and connects nothing.
    pub(in crate::app::window) fn open_new_saved_connection(
        &mut self,
        draft: Option<SavedProfile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_saved_connections(window, cx);
        let draft = draft.map(super::profile::draft_from_quick_profile);
        self.ui
            .saved_connections
            .update(cx, |saved_connections, cx| {
                saved_connections.open_new_editor_with_draft(draft, window, cx);
            });
    }

    /// Applies a profile deletion to the open tabs, matching Tauri's
    /// `handleDeleteProfile`: local shells stay open without the profile link,
    /// while SSH and serial tabs of the profile close.
    pub(in crate::app::window) fn handle_deleted_profiles(
        &mut self,
        profile_ids: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if profile_ids.is_empty() {
            return;
        }
        let previous_visible = self.visible_ids();
        let mut local_ids = Vec::new();
        let mut close_ids = Vec::new();
        let mut broadcast_ids = Vec::new();
        for (tab_id, tab) in self.tabs.ordered() {
            let Some(profile_id) = tab
                .saved
                .connection
                .as_ref()
                .and_then(|connection| connection.profile_id.as_deref())
            else {
                continue;
            };
            if !profile_ids.iter().any(|deleted| deleted == profile_id) {
                continue;
            }
            match &tab.saved.tab_type {
                TabType::Terminal => local_ids.push(tab_id),
                TabType::Ssh | TabType::Serial | TabType::Telnet | TabType::RawTcp => {
                    close_ids.push(tab_id);
                    if let Some(binding) = tab.binding.as_ref() {
                        broadcast_ids.push(binding.tab_id().to_owned());
                    }
                }
                _ => {}
            }
        }
        if local_ids.is_empty() && close_ids.is_empty() {
            return;
        }
        let mut unlinked = false;
        for tab_id in local_ids {
            let Some(tab) = self.tabs.get_mut(tab_id) else {
                continue;
            };
            let Some(mut connection) = tab.saved.connection.clone() else {
                continue;
            };
            tab.pending_connection = None;
            connection.set_profile_id(None);
            connection.set_profile_name(None);
            tab.saved.set_connection(Some(connection));
            if let Some(binding) = tab.binding.as_ref() {
                binding.set_saved_profile_id(None);
            }
            unlinked = true;
        }
        if close_ids.is_empty() {
            if unlinked {
                self.mark_workspace_dirty(cx);
                cx.notify();
            }
            return;
        }
        if !broadcast_ids.is_empty() {
            let manager = self.ui.broadcast.manager.clone();
            manager.update(cx, |manager, cx| {
                let source_is_closing = manager
                    .store
                    .source()
                    .is_some_and(|source| broadcast_ids.iter().any(|id| id == &source.tab_id));
                if source_is_closing && manager.store.stop_live() {
                    manager.publish_live_state(cx);
                    cx.notify();
                }
            });
        }
        // The window always owns at least one tab. When every remaining tab is
        // one of the deleted profile's sessions, open a local shell first so
        // closing them cannot strand the workspace with no tab.
        if close_ids.len() >= self.tabs.len() {
            self.open_deleted_profile_fallback(cx);
        }
        for tab_id in close_ids {
            if self.tabs.get(tab_id).is_some() && self.tabs.len() > 1 {
                self.close_tab(tab_id, window, cx);
            }
        }
        self.refresh_panes(previous_visible, window, cx);
        self.sync_broadcast_tabs(cx);
        if unlinked {
            self.mark_workspace_dirty(cx);
        }
        cx.notify();
    }

    /// Opens a plain local shell to keep the workspace valid after its last
    /// session tab is closed by a profile deletion.
    fn open_deleted_profile_fallback(&mut self, cx: &mut Context<Self>) {
        let saved_id = self.next_saved_id();
        self.tabs.push(|id| {
            self.factory.open_launch(
                id,
                TabLaunch::command(saved_id, CommandSpec::Shell),
                &self.ui.locale,
                cx,
            )
        });
        let new_id = self.tabs.active_id();
        self.splits.open(new_id);
        self.refresh_local_titles(cx);
    }

    /// The title-bar entry for saved SSH connections.
    pub(in crate::app::window) fn saved_connections_button(
        &self,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let saved_connections = self.ui.saved_connections.read(cx);
        let label = saved_connections.text(cx, keys::PROFILES_TITLE);
        let hint = self.shortcut_hint(&label, KeymapActionId::SavedConnectionsOpen);
        action_button(OPEN_BUTTON_ID, hint, SERVER, self.ui.theme)
            .on_click(cx.listener(|this, _, window, cx| this.open_saved_connections(window, cx)))
    }
}
