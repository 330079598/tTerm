//! The delete confirmations: groups, one profile, and a selected batch.
//!
//! A delete reads the tunnels that go through the profiles first, so the
//! confirmation can warn that they will stop. No dialog opens while another
//! one waits, and the page keeps the running delete's busy flag set until the
//! backend answers.

use std::collections::HashSet;

use gpui_kit::{Context, Window};
use tterm_core::i18n::keys;

use super::operations::GroupTask;
use super::state::{PendingDelete, PendingGroupDelete, PendingProfileDelete};
use super::{ProfileGroupsEvent, ProfileGroupsSetting};

impl ProfileGroupsSetting {
    /// Opens the confirmation for deleting a group, counting the profiles
    /// filed directly in it from the whole tree, search or no search.
    pub(crate) fn request_delete_group(&mut self, group_id: &str, cx: &mut Context<Self>) {
        if self.state.group_busy
            || self.state.delete_preparing
            || self.state.pending_delete.is_some()
        {
            return;
        }
        let tree = self.state.tree();
        let Some(node) = tree.nodes.get(group_id) else {
            return;
        };
        let parent_path = node
            .group
            .parent_id
            .as_deref()
            .and_then(|parent| tree.nodes.get(parent))
            .map(|parent| parent.path.clone());
        self.state.pending_delete = Some(PendingDelete::Group(PendingGroupDelete {
            id: node.group.id.clone(),
            name: node.group.name.clone(),
            parent_id: node.group.parent_id.clone(),
            parent_path,
            count: node.profiles.len(),
        }));
        cx.notify();
    }

    /// Reads the tunnels that go through one profile, then asks to confirm.
    pub(crate) fn request_delete_profile(&mut self, profile_id: &str, cx: &mut Context<Self>) {
        if self.state.delete_preparing
            || self.state.selection_busy
            || self.state.pending_delete.is_some()
        {
            return;
        }
        let Some(profile) = self
            .state
            .profiles
            .iter()
            .find(|profile| profile.id == profile_id)
            .cloned()
        else {
            return;
        };
        self.state.delete_preparing = true;
        cx.notify();
        let backend = self.backend.clone();
        let generation = self.generation;
        let id = profile.id.clone();
        cx.spawn(async move |this, cx| {
            let tunnels = backend.list_tunnels().await.unwrap_or_default();
            let tunnel_names: Vec<String> = tunnels
                .iter()
                .filter(|tunnel| tunnel.profile_id == id)
                .map(|tunnel| tunnel.name.clone())
                .collect();
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation || !this.open {
                    return;
                }
                this.state.delete_preparing = false;
                this.state.pending_delete = Some(PendingDelete::Profiles(PendingProfileDelete {
                    ids: vec![profile.id],
                    names: vec![profile.name],
                    tunnel_count: tunnel_names.len(),
                    tunnel_names,
                }));
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads the tunnels that go through the selected profiles, then asks to
    /// confirm deleting all of them.
    pub(crate) fn request_delete_selected(&mut self, cx: &mut Context<Self>) {
        if self.state.delete_preparing
            || self.state.selection_busy
            || self.state.pending_delete.is_some()
        {
            return;
        }
        let ids = self.state.selected_in_list_order();
        if ids.is_empty() {
            return;
        }
        let names: Vec<String> = ids
            .iter()
            .filter_map(|id| {
                self.state
                    .profiles
                    .iter()
                    .find(|profile| profile.id == *id)
                    .map(|profile| profile.name.clone())
            })
            .collect();
        self.state.delete_preparing = true;
        cx.notify();
        let backend = self.backend.clone();
        let generation = self.generation;
        cx.spawn(async move |this, cx| {
            let tunnels = backend.list_tunnels().await.unwrap_or_default();
            let selected: HashSet<&str> = ids.iter().map(String::as_str).collect();
            let tunnel_names: Vec<String> = tunnels
                .iter()
                .filter(|tunnel| selected.contains(tunnel.profile_id.as_str()))
                .map(|tunnel| tunnel.name.clone())
                .collect();
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation || !this.open {
                    return;
                }
                this.state.delete_preparing = false;
                this.state.pending_delete = Some(PendingDelete::Profiles(PendingProfileDelete {
                    ids,
                    names,
                    tunnel_count: tunnel_names.len(),
                    tunnel_names,
                }));
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn cancel_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.pending_delete.take().is_some() {
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    /// Confirms the open delete dialog.
    pub(crate) fn confirm_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pending) = self.state.pending_delete.take() else {
            return;
        };
        // The dialog is gone, so focus returns to the page before the task
        // runs, and Escape keeps reaching the route.
        self.focus.focus(window, cx);
        match pending {
            PendingDelete::Group(pending) => {
                if self.state.group_busy {
                    self.state.pending_delete = Some(PendingDelete::Group(pending));
                    return;
                }
                self.start_group_task(
                    GroupTask::Delete {
                        id: pending.id,
                        parent_id: pending.parent_id,
                    },
                    window,
                    cx,
                );
            }
            PendingDelete::Profiles(pending) => self.confirm_delete_profiles(pending, cx),
        }
    }

    fn confirm_delete_profiles(&mut self, pending: PendingProfileDelete, cx: &mut Context<Self>) {
        if self.state.selection_busy {
            self.state.pending_delete = Some(PendingDelete::Profiles(pending));
            return;
        }
        let ids = pending.ids.clone();
        let single = pending.single();
        self.state.selection_busy = true;
        cx.notify();
        let backend = self.backend.clone();
        let generation = self.generation;
        cx.spawn(async move |this, cx| {
            let result = if single {
                backend
                    .delete_profile(ids.first().cloned().unwrap_or_default())
                    .await
            } else {
                backend.delete_profiles(ids.clone()).await
            };
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.state.selection_busy = false;
                match result {
                    Ok(()) => {
                        let deleted: HashSet<&str> = ids.iter().map(String::as_str).collect();
                        this.state
                            .profiles
                            .retain(|profile| !deleted.contains(profile.id.as_str()));
                        for id in &ids {
                            this.state.selected_ids.remove(id);
                        }
                        this.state.prune_selection();
                        cx.emit(ProfileGroupsEvent::ProfilesDeleted(ids.clone()));
                    }
                    Err(error) => {
                        let title_key = if single {
                            keys::profile_groups::DELETE_PROFILE
                        } else {
                            keys::profile_groups::DELETE_SELECTED_FAILED
                        };
                        let title = this.text(cx, title_key);
                        this.set_status(format!("{title}: {error}"), true, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}
