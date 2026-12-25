//! Creating, renaming, moving and deleting saved-connection groups.
//!
//! Every change goes through the shared profile group service, so the GPUI
//! picker and the Tauri settings page file groups the same way. The name field
//! doubles as the create and rename input: selecting a group fills it with that
//! group's name.

use std::collections::{HashMap, HashSet};

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Window};
use tterm_core::connections::profile_groups::normalize_group_path;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::profiles::group_service::{
    create_profile_group, delete_profile_group, list_profile_groups, move_profile_group,
    rename_profile_group,
};
use tterm_core::profiles::groups::group_paths;
use tterm_core::profiles::types::ProfileGroup;

use super::SavedConnectionsUi;

mod view;

pub(super) const GROUP_ADMIN_BUTTON_ID: &str = "saved-connections-groups";
pub(super) const GROUP_ADMIN_PANEL_ID: &str = "saved-connections-groups-panel";
pub(super) const GROUP_ADMIN_CREATE_ID: &str = "saved-connections-groups-create";
pub(super) const GROUP_ADMIN_NEW_SUBGROUP_ID: &str = "saved-connections-groups-new-subgroup";
pub(super) const GROUP_ADMIN_PARENT_ID: &str = "saved-connections-groups-parent";
pub(super) const GROUP_ADMIN_CLEAR_PARENT_ID: &str = "saved-connections-groups-clear-parent";
pub(super) const GROUP_ADMIN_ROW_PREFIX: &str = "saved-connections-groups-row-";
pub(super) const GROUP_ADMIN_RENAME_ID: &str = "saved-connections-groups-rename";
pub(super) const GROUP_ADMIN_DELETE_ID: &str = "saved-connections-groups-delete";
pub(super) const GROUP_ADMIN_DELETE_DIALOG_ID: &str = "saved-connections-groups-delete-dialog";
pub(super) const GROUP_ADMIN_DELETE_CONFIRM_ID: &str = "saved-connections-groups-delete-confirm";
pub(super) const GROUP_ADMIN_DELETE_CANCEL_ID: &str = "saved-connections-groups-delete-cancel";
pub(super) const GROUP_ADMIN_DELETE_CLOSE_ID: &str = "saved-connections-groups-delete-close";
pub(super) const GROUP_ADMIN_MOVE_ID: &str = "saved-connections-groups-move";
pub(super) const GROUP_ADMIN_MOVE_PANEL_ID: &str = "saved-connections-groups-move-panel";
pub(super) const GROUP_ADMIN_MOVE_TOP_ID: &str = "saved-connections-groups-move-top";
pub(super) const GROUP_ADMIN_MOVE_TARGET_PREFIX: &str = "saved-connections-groups-move-target-";

/// One write the group panel can send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum GroupChange {
    Create {
        name: String,
        parent_id: Option<String>,
    },
    Rename {
        id: String,
        name: String,
    },
    Delete {
        id: String,
    },
    Move {
        id: String,
        parent_id: Option<String>,
    },
}

/// A group delete waiting for the modal confirmation. The snapshot is taken
/// when the delete is requested, so a reload cannot change what the dialog
/// names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct GroupDeleteConfirm {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) parent_path: Option<String>,
    pub(super) count: usize,
}

/// The group panel's state; dropping it drops its name field.
#[derive(Default)]
pub(super) struct GroupAdmin {
    /// Outlives one panel so a late read cannot write into a reopened panel.
    instance: u64,
    panel: Option<GroupPanel>,
    delete_confirm: Option<GroupDeleteConfirm>,
    #[cfg(test)]
    injected_groups: Option<Result<Vec<ProfileGroup>, String>>,
    #[cfg(test)]
    injected_change: Option<Result<Vec<ProfileGroup>, String>>,
    #[cfg(test)]
    last_change: Option<GroupChange>,
}

#[derive(Default)]
struct GroupPanel {
    groups: Vec<ProfileGroup>,
    selected: Option<String>,
    /// The parent a create will file the new group under, when not the top.
    create_parent: Option<String>,
    name: Option<Entity<InputState>>,
    loading: bool,
    busy: bool,
    /// Whether the move-target picker is open for the selected group.
    moving: bool,
    error: Option<String>,
    notice: Option<String>,
}

impl GroupPanel {
    /// The pending parent while it still exists in the read groups.
    fn pending_parent(&self) -> Option<String> {
        let id = self.create_parent.clone()?;
        self.groups.iter().any(|group| group.id == id).then_some(id)
    }

    /// Forgets a stale selection or pending parent after a fresh group list.
    fn retain_existing(&mut self) {
        let groups = &self.groups;
        let present = |id: &str| groups.iter().any(|group| group.id == id);
        if self.selected.as_deref().is_some_and(|id| !present(id)) {
            self.selected = None;
            // The picker has no selection to move, so it closes with it.
            self.moving = false;
        }
        if self.create_parent.as_deref().is_some_and(|id| !present(id)) {
            self.create_parent = None;
        }
    }
}

impl GroupAdmin {
    /// Closes the panel and invalidates any request it already sent.
    pub(super) fn reset(&mut self) {
        self.panel = None;
        self.delete_confirm = None;
        self.next_instance();
    }

    fn next_instance(&mut self) -> u64 {
        self.instance = self.instance.wrapping_add(1);
        self.instance
    }
}

/// Whether `group_id` may move under `target_parent_id` without forming a
/// cycle: a group never moves under itself or one of its descendants, and a
/// move to where it already is does nothing.
pub(super) fn can_move_group_to(
    groups: &[ProfileGroup],
    group_id: &str,
    target_parent_id: Option<&str>,
) -> bool {
    let Some(group) = groups.iter().find(|group| group.id == group_id) else {
        return false;
    };
    if group.parent_id.as_deref() == target_parent_id {
        return false;
    }
    let Some(target_id) = target_parent_id else {
        return true;
    };
    if !groups.iter().any(|group| group.id == target_id) {
        return false;
    }
    let parents: HashMap<&str, Option<&str>> = groups
        .iter()
        .map(|group| (group.id.as_str(), group.parent_id.as_deref()))
        .collect();
    let mut visited = HashSet::new();
    let mut current = Some(target_id);
    while let Some(id) = current {
        if id == group_id {
            return false;
        }
        // Malformed cycles can arrive through a sync or backup, so a repeated
        // id ends the walk instead of looping forever.
        if !visited.insert(id) {
            break;
        }
        current = parents.get(id).copied().flatten();
    }
    true
}

/// Every group `group_id` may move under, in the order they were read.
pub(super) fn valid_move_parents<'a>(
    groups: &'a [ProfileGroup],
    group_id: &str,
) -> Vec<&'a ProfileGroup> {
    groups
        .iter()
        .filter(|group| can_move_group_to(groups, group_id, Some(&group.id)))
        .collect()
}

impl SavedConnectionsUi {
    pub(super) fn group_admin_is_open(&self) -> bool {
        self.group_admin.panel.is_some()
    }

    /// Opens the panel with an empty name field and reads the groups.
    pub(super) fn open_group_admin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open
            || self.loading
            || self.opening
            || self.editor.is_some()
            || self.import.is_some()
            || self.delete_confirm_is_open()
        {
            return;
        }
        self.move_selection.reset();
        let placeholder = self.text(cx, keys::SAVED_CONNECTIONS_GROUP_NAME_PLACEHOLDER);
        let name = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        name.update(cx, |state, cx| state.focus(window, cx));
        let instance = self.group_admin.next_instance();
        self.group_admin.panel = Some(GroupPanel {
            name: Some(name),
            loading: true,
            ..GroupPanel::default()
        });
        cx.notify();
        self.load_group_admin(instance, window, cx);
    }

    pub(super) fn close_group_admin(&mut self, cx: &mut Context<Self>) {
        if self.group_admin_is_open() {
            self.group_admin.reset();
            cx.notify();
        }
    }

    fn load_group_admin(&mut self, instance: u64, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(test)]
        if let Some(result) = self.group_admin.injected_groups.clone() {
            self.finish_group_admin_load(instance, result, cx);
            return;
        }
        let runtime = self.services.shared.runtime.clone();
        let task = runtime.spawn(list_profile_groups());
        cx.spawn_in(window, async move |this, cx| {
            let result = match task.await {
                Ok(result) => result,
                Err(error) => Err(format!("Failed to read the profile groups: {error}")),
            };
            let _ = this.update(cx, |this, cx| {
                this.finish_group_admin_load(instance, result, cx);
            });
        })
        .detach();
    }

    fn finish_group_admin_load(
        &mut self,
        instance: u64,
        result: Result<Vec<ProfileGroup>, String>,
        cx: &mut Context<Self>,
    ) {
        if self.group_admin.instance != instance {
            return;
        }
        let load_failed = self.text(cx, keys::SAVED_CONNECTIONS_GROUP_LOAD_FAILED);
        let Some(panel) = self.group_admin.panel.as_mut() else {
            return;
        };
        panel.loading = false;
        match result {
            Ok(groups) => {
                panel.groups = groups;
                panel.retain_existing();
            }
            Err(error) => {
                eprintln!("tterm-gpui: failed to read the profile groups: {error}");
                panel.error = Some(load_failed);
            }
        }
        cx.notify();
    }

    /// Selects one group and puts its name in the field, ready to rename.
    pub(super) fn select_group_for_admin(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.group_admin.delete_confirm = None;
        let Some(panel) = self.group_admin.panel.as_mut() else {
            return;
        };
        let Some(group) = panel.groups.iter().find(|group| group.id == id) else {
            return;
        };
        let (name, input) = (group.name.clone(), panel.name.clone());
        panel.selected = Some(id.to_string());
        panel.create_parent = None;
        panel.moving = false;
        panel.error = None;
        panel.notice = None;
        if let Some(input) = input {
            input.update(cx, |state, cx| state.set_value(name, window, cx));
        }
        cx.notify();
    }

    /// Creates a group from the name field, under the pending parent if any.
    pub(super) fn create_group_from_admin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.group_admin_name(cx);
        if name.is_empty() {
            self.group_admin_error(keys::SAVED_CONNECTIONS_GROUP_NAME_REQUIRED, cx);
            return;
        }
        let parent_id = self
            .group_admin
            .panel
            .as_ref()
            .and_then(GroupPanel::pending_parent);
        self.start_group_change(GroupChange::Create { name, parent_id }, window, cx);
    }

    /// Starts a subgroup under the selected group, clearing the name field.
    pub(super) fn start_subgroup_from_admin(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.group_admin.delete_confirm = None;
        let Some(panel) = self.group_admin.panel.as_mut() else {
            return;
        };
        let Some(parent) = panel.selected.clone() else {
            return;
        };
        panel.create_parent = Some(parent);
        panel.moving = false;
        panel.error = None;
        panel.notice = None;
        if let Some(name) = panel.name.clone() {
            name.update(cx, |state, cx| {
                state.set_value("", window, cx);
                state.focus(window, cx);
            });
        }
        cx.notify();
    }

    /// Drops the pending subgroup parent, so the next create is top level.
    pub(super) fn clear_create_parent_from_admin(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = self.group_admin.panel.as_mut() {
            panel.create_parent = None;
            cx.notify();
        }
    }

    /// Renames the selected group to the name field's value.
    pub(super) fn rename_group_from_admin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.group_admin.panel.as_ref() else {
            return;
        };
        let Some(id) = panel.selected.clone() else {
            return;
        };
        let name = self.group_admin_name(cx);
        if name.is_empty() {
            self.group_admin_error(keys::SAVED_CONNECTIONS_GROUP_NAME_REQUIRED, cx);
            return;
        }
        self.start_group_change(GroupChange::Rename { id, name }, window, cx);
    }

    /// Whether the group delete confirmation modal is open.
    pub(super) fn group_admin_delete_is_open(&self) -> bool {
        self.group_admin.delete_confirm.is_some()
    }

    /// Opens the destructive confirmation for the selected group, matching
    /// Tauri's `useProfileGroupActions.deleteGroup`.
    pub(super) fn delete_group_from_admin(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let pending = {
            let Some(panel) = self.group_admin.panel.as_ref() else {
                return;
            };
            if panel.loading || panel.busy {
                return;
            }
            let Some(id) = panel.selected.as_deref() else {
                return;
            };
            let Some(group) = panel.groups.iter().find(|group| group.id == id) else {
                return;
            };
            let paths = group_paths(&panel.groups);
            let path = paths
                .get(&group.id)
                .filter(|path| !path.is_empty())
                .cloned()
                .unwrap_or_else(|| group.name.clone());
            let parent_path = group
                .parent_id
                .as_deref()
                .and_then(|parent| paths.get(parent))
                .filter(|path| !path.is_empty())
                .cloned();
            let count = self
                .profiles
                .iter()
                .filter(|profile| {
                    profile
                        .group_path
                        .as_deref()
                        .is_some_and(|profile_path| normalize_group_path(profile_path) == path)
                })
                .count();
            GroupDeleteConfirm {
                id: group.id.clone(),
                name: group.name.clone(),
                parent_path,
                count,
            }
        };
        self.group_admin.delete_confirm = Some(pending);
        if let Some(panel) = self.group_admin.panel.as_mut() {
            panel.notice = None;
            panel.error = None;
        }
        cx.notify();
    }

    /// Dismisses the group delete confirmation without changing anything.
    pub(super) fn cancel_group_delete(&mut self, cx: &mut Context<Self>) {
        if self.group_admin.delete_confirm.take().is_some() {
            cx.notify();
        }
    }

    /// Runs the group delete the modal confirmed.
    pub(super) fn confirm_group_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pending) = self.group_admin.delete_confirm.take() else {
            return;
        };
        if self
            .group_admin
            .panel
            .as_ref()
            .is_none_or(|panel| panel.loading || panel.busy)
        {
            cx.notify();
            return;
        }
        self.start_group_change(GroupChange::Delete { id: pending.id }, window, cx);
    }

    /// Whether the group delete modal consumes this key.
    pub(super) fn group_admin_delete_key(
        &mut self,
        event: &gpui_kit::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.group_admin_delete_is_open() {
            return false;
        }
        match event.keystroke.key.as_str() {
            "escape" => self.cancel_group_delete(cx),
            "enter" => self.confirm_group_delete(window, cx),
            _ => {}
        }
        true
    }

    /// Opens or closes the move-target picker for the selected group.
    pub(super) fn toggle_move_group_from_admin(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = self.group_admin.panel.as_mut() else {
            return;
        };
        if panel.loading || panel.busy || panel.selected.is_none() {
            return;
        }
        panel.moving = !panel.moving;
        panel.error = None;
        panel.notice = None;
        cx.notify();
    }

    /// Moves the selected group under `parent_id`, or to the top for `None`.
    pub(super) fn move_group_from_admin(
        &mut self,
        parent_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = self.group_admin.panel.as_ref() else {
            return;
        };
        let Some(id) = panel.selected.clone() else {
            return;
        };
        if !can_move_group_to(&panel.groups, &id, parent_id.as_deref()) {
            return;
        }
        self.start_group_change(GroupChange::Move { id, parent_id }, window, cx);
    }

    #[cfg(test)]
    pub(super) fn group_admin_delete_target_for_test(&self) -> Option<(&str, Option<&str>, usize)> {
        let pending = self.group_admin.delete_confirm.as_ref()?;
        Some((
            pending.name.as_str(),
            pending.parent_path.as_deref(),
            pending.count,
        ))
    }

    fn group_admin_name(&self, cx: &App) -> String {
        self.group_admin
            .panel
            .as_ref()
            .and_then(|panel| panel.name.as_ref())
            .map(|name| name.read(cx).value().trim().to_string())
            .unwrap_or_default()
    }

    fn group_admin_error(&mut self, key: TranslationKey, cx: &mut Context<Self>) {
        let message = self.text(cx, key);
        if let Some(panel) = self.group_admin.panel.as_mut() {
            panel.error = Some(message);
            panel.notice = None;
            cx.notify();
        }
    }

    fn start_group_change(
        &mut self,
        change: GroupChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.group_admin.delete_confirm = None;
        let Some(panel) = self.group_admin.panel.as_mut() else {
            return;
        };
        if panel.loading || panel.busy {
            return;
        }
        panel.busy = true;
        panel.error = None;
        cx.notify();
        let instance = self.group_admin.instance;
        #[cfg(test)]
        {
            self.group_admin.last_change = Some(change.clone());
            if let Some(result) = self.group_admin.injected_change.clone() {
                self.finish_group_change(instance, change, result, window, cx);
                return;
            }
        }
        let runtime = self.services.shared.runtime.clone();
        let request = change.clone();
        let task = runtime.spawn(async move {
            match request {
                GroupChange::Create { name, parent_id } => {
                    create_profile_group(name, parent_id).await
                }
                GroupChange::Rename { id, name } => rename_profile_group(id, name).await,
                GroupChange::Delete { id } => delete_profile_group(id).await,
                GroupChange::Move { id, parent_id } => move_profile_group(id, parent_id).await,
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = match task.await {
                Ok(result) => result,
                Err(error) => Err(format!("Failed to change the profile groups: {error}")),
            };
            let _ = cx.update(|window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.finish_group_change(instance, change, result, window, cx);
                });
            });
        })
        .detach();
    }

    fn finish_group_change(
        &mut self,
        instance: u64,
        change: GroupChange,
        result: Result<Vec<ProfileGroup>, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.group_admin.instance != instance || self.group_admin.panel.is_none() {
            return;
        }
        let succeeded = result.is_ok();
        let (notice_key, failure_key) = match &change {
            GroupChange::Create { .. } => (
                keys::SAVED_CONNECTIONS_GROUP_CREATED,
                keys::SAVED_CONNECTIONS_GROUP_CREATE_FAILED,
            ),
            GroupChange::Rename { .. } => (
                keys::SAVED_CONNECTIONS_GROUP_RENAMED,
                keys::SAVED_CONNECTIONS_GROUP_RENAME_FAILED,
            ),
            GroupChange::Delete { .. } => (
                keys::SAVED_CONNECTIONS_GROUP_DELETED,
                keys::SAVED_CONNECTIONS_GROUP_DELETE_FAILED,
            ),
            GroupChange::Move { .. } => (
                keys::SAVED_CONNECTIONS_GROUP_MOVED,
                keys::SAVED_CONNECTIONS_GROUP_MOVE_FAILED,
            ),
        };
        let notice = succeeded.then(|| self.text(cx, notice_key));
        let failure = (!succeeded).then(|| self.text(cx, failure_key));
        let Some(panel) = self.group_admin.panel.as_mut() else {
            return;
        };
        panel.busy = false;
        match result {
            Ok(groups) => {
                panel.groups = groups;
                panel.retain_existing();
                panel.error = None;
                panel.notice = notice;
                match &change {
                    GroupChange::Create { .. } => {
                        panel.selected = None;
                        panel.create_parent = None;
                        panel.moving = false;
                        if let Some(name) = panel.name.clone() {
                            name.update(cx, |state, cx| state.set_value("", window, cx));
                        }
                    }
                    GroupChange::Rename { id, .. } => panel.selected = Some(id.clone()),
                    GroupChange::Delete { id } => {
                        if panel.selected.as_deref() == Some(id) {
                            panel.selected = None;
                        }
                    }
                    GroupChange::Move { id, .. } => {
                        panel.moving = false;
                        panel.selected = Some(id.clone());
                    }
                }
            }
            Err(error) => {
                eprintln!("tterm-gpui: failed to change saved SSH groups: {error}");
                panel.error = failure;
                panel.notice = None;
            }
        }
        cx.notify();
        self.loading = true;
        self.load(window, cx);
    }
}

#[cfg(test)]
mod tests;
