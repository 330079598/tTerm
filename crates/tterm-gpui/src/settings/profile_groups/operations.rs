//! The groups page's commands: loading, editing, deleting, selecting and the
//! moves a drag and drop asks for.
//!
//! Every backend call runs as a spawned task. A result is applied only while
//! the page is still open and belongs to its latest generation, so reopening
//! the page never shows an answer an earlier visit asked for.

use std::collections::HashSet;

use gpui_kit::component::input::InputState;
use gpui_kit::{AppContext as _, Context, Entity, Window};
use tterm_core::connections::profile_groups::group_and_descendant_ids;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_core::profiles::types::ProfileGroup;
use tterm_platform::native::run_blocking;

use crate::settings::mcp::group_notice::{
    format_inherited_group_notice, inherited_group_notice_in,
};

use super::state::{
    NameProblem, SearchToggles, group_id_from_key, is_move_unchanged, move_profiles_in_list,
};
use super::{ProfileGroupsDrag, ProfileGroupsDropTarget, ProfileGroupsEvent, ProfileGroupsSetting};

/// One group command the page runs in the background.
#[derive(Clone, Debug)]
pub(super) enum GroupTask {
    Create {
        name: String,
        parent_id: Option<String>,
    },
    Rename {
        id: String,
        name: String,
    },
    Move {
        id: String,
        parent_id: Option<String>,
    },
    Delete {
        id: String,
        parent_id: Option<String>,
    },
}

impl ProfileGroupsSetting {
    /// Reads the groups, the profiles and the folded cards.
    pub(super) fn load(&mut self, cx: &mut Context<Self>) {
        let generation = self.generation;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let groups = backend.list_groups().await;
            let profiles = backend.list_profiles().await;
            let collapsed = backend.load_collapsed_keys().await;
            let result = match (groups, profiles, collapsed) {
                (Ok(groups), Ok(profiles), Ok(collapsed)) => Ok((groups, profiles, collapsed)),
                (Err(error), _, _) | (_, Err(error), _) | (_, _, Err(error)) => Err(error),
            };
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation || !this.open {
                    return;
                }
                this.state.loaded = true;
                match result {
                    Ok((groups, profiles, collapsed)) => {
                        this.state.groups = groups;
                        this.state.profiles = profiles;
                        this.state.collapsed_keys = collapsed.into_iter().collect();
                        this.state.load_error = None;
                        this.state.prune_selection();
                    }
                    Err(error) => this.state.load_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Shows a message in the page's banner and forwards it as a toast.
    pub(super) fn set_status(
        &mut self,
        message: String,
        destructive: bool,
        cx: &mut Context<Self>,
    ) {
        self.state.status = Some(super::state::StatusMessage {
            message: message.clone(),
            destructive,
        });
        cx.emit(ProfileGroupsEvent::Toast {
            message,
            destructive,
        });
        cx.notify();
    }

    fn report_name_problem(&mut self, problem: NameProblem, cx: &mut Context<Self>) {
        let key = match problem {
            NameProblem::Separator => keys::profile_groups::NAME_HAS_SEPARATOR,
            NameProblem::Duplicate => keys::profile_groups::DUPLICATE,
        };
        let message = if problem == NameProblem::Separator {
            let separator =
                tterm_core::connections::profile_groups::GROUP_PATH_SEPARATOR.to_string();
            let arguments = [("separator", ArgumentValue::Text(&separator))];
            self.translated(cx, TranslationRequest::new(key).arguments(&arguments))
        } else {
            self.text(cx, key)
        };
        self.set_status(message, true, cx);
    }

    /// Replaces the search query and drops selected profiles it no longer finds.
    pub(crate) fn set_query(&mut self, query: String, cx: &mut Context<Self>) {
        if self.state.query == query {
            return;
        }
        self.state.query = query;
        self.state.prune_selection();
        cx.notify();
    }

    pub(crate) fn toggle_selected(&mut self, profile_id: &str, cx: &mut Context<Self>) {
        if !self.state.selected_ids.remove(profile_id) {
            self.state.selected_ids.insert(profile_id.to_owned());
        }
        cx.notify();
    }

    pub(crate) fn select_profiles(&mut self, ids: &[String], cx: &mut Context<Self>) {
        self.state.selected_ids.extend(ids.iter().cloned());
        cx.notify();
    }

    pub(crate) fn clear_selection(&mut self, cx: &mut Context<Self>) {
        if self.state.selected_ids.is_empty() {
            return;
        }
        self.state.selected_ids.clear();
        cx.notify();
    }

    /// Creates a group under `parent_id`, or at the top, after validating its
    /// name. Returns whether the command started.
    pub(crate) fn add_group(
        &mut self,
        raw_name: &str,
        parent_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.state.group_busy {
            return false;
        }
        let name = raw_name.trim().to_string();
        if name.is_empty() {
            return false;
        }
        let tree = self.state.tree();
        if let Some(problem) = self
            .state
            .name_problem(&tree, &name, parent_id.as_deref(), None)
        {
            self.report_name_problem(problem, cx);
            return false;
        }
        self.start_group_task(GroupTask::Create { name, parent_id }, window, cx);
        true
    }

    /// Creates the top-level group named in the toolbar field.
    pub(crate) fn commit_new_group(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(field) = self.new_group_input.clone() else {
            return false;
        };
        let name = field.read(cx).value().to_string();
        self.add_group(&name, None, window, cx)
    }

    /// Opens the subgroup field in `group_id`, expanding the group first.
    pub(crate) fn start_subgroup(
        &mut self,
        group_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.group_busy {
            return;
        }
        if !self.state.tree().nodes.contains_key(group_id) {
            return;
        }
        self.state.subgroup_parent = Some(group_id.to_owned());
        if self.state.collapsed().contains(group_id) {
            self.toggle_collapsed(group_id, cx);
        }
        let field = self.ensure_subgroup_input(window, cx);
        field.update(cx, |state, cx| {
            state.set_value("", window, cx);
            state.focus(window, cx);
        });
        cx.notify();
    }

    /// Creates the subgroup named in the open field.
    pub(crate) fn commit_subgroup(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(parent_id) = self.state.subgroup_parent.clone() else {
            return false;
        };
        let Some(field) = self.subgroup_input.clone() else {
            return false;
        };
        let name = field.read(cx).value().trim().to_string();
        if name.is_empty() {
            return false;
        }
        let tree = self.state.tree();
        if !tree.nodes.contains_key(&parent_id) {
            self.state.subgroup_parent = None;
            cx.notify();
            return false;
        }
        if let Some(problem) = self
            .state
            .name_problem(&tree, &name, Some(&parent_id), None)
        {
            self.report_name_problem(problem, cx);
            return false;
        }
        self.start_group_task(
            GroupTask::Create {
                name,
                parent_id: Some(parent_id),
            },
            window,
            cx,
        );
        true
    }

    pub(crate) fn cancel_subgroup(&mut self, cx: &mut Context<Self>) {
        if self.state.subgroup_parent.take().is_some() {
            cx.notify();
        }
    }

    /// Opens the inline rename field for a group, filled with its name.
    pub(crate) fn start_rename(
        &mut self,
        group_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.group_busy {
            return;
        }
        let Some(node) = self.state.tree().nodes.get(group_id).cloned() else {
            return;
        };
        self.state.rename_group = Some(group_id.to_owned());
        let field = self.ensure_rename_input(window, cx);
        let name = node.group.name.clone();
        field.update(cx, |state, cx| {
            state.set_value(name, window, cx);
            state.focus(window, cx);
        });
        cx.notify();
    }

    /// Saves the open rename field. A blank or unchanged name closes it.
    pub(crate) fn commit_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.state.rename_group.clone() else {
            return false;
        };
        let Some(field) = self.rename_input.clone() else {
            return false;
        };
        let name = field.read(cx).value().trim().to_string();
        let tree = self.state.tree();
        let Some(node) = tree.nodes.get(&id).cloned() else {
            self.state.rename_group = None;
            cx.notify();
            return false;
        };
        if name.is_empty() || name == node.group.name {
            self.state.rename_group = None;
            cx.notify();
            return false;
        }
        if let Some(problem) =
            self.state
                .name_problem(&tree, &name, node.group.parent_id.as_deref(), Some(&id))
        {
            self.report_name_problem(problem, cx);
            return false;
        }
        self.start_group_task(GroupTask::Rename { id, name }, window, cx);
        true
    }

    pub(crate) fn cancel_rename(&mut self, cx: &mut Context<Self>) {
        if self.state.rename_group.take().is_some() {
            cx.notify();
        }
    }

    fn ensure_rename_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(field) = &self.rename_input {
            return field.clone();
        }
        let field = cx.new(|cx| InputState::new(window, cx));
        cx.observe(&field, |_, _, cx| cx.notify()).detach();
        self.rename_input = Some(field.clone());
        field
    }

    fn ensure_subgroup_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(field) = &self.subgroup_input {
            return field.clone();
        }
        let placeholder = self.text(cx, keys::profile_groups::SUBGROUP_PLACEHOLDER);
        let field = cx.new(|cx| InputState::new(window, cx));
        field.update(cx, |state, cx| {
            state.set_placeholder(placeholder, window, cx);
        });
        cx.observe(&field, |_, _, cx| cx.notify()).detach();
        self.subgroup_input = Some(field.clone());
        field
    }

    /// Folds or opens a card. During a search the fold is ephemeral and
    /// belongs to the current query; otherwise it is saved.
    pub(crate) fn toggle_collapsed(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.state.search_tree().is_some() {
            let query = self.state.query.clone();
            let mut keys = if self.state.search_toggles.query == query {
                self.state.search_toggles.keys.clone()
            } else {
                HashSet::new()
            };
            if !keys.remove(key) {
                keys.insert(key.to_owned());
            }
            self.state.search_toggles = SearchToggles { query, keys };
            cx.notify();
            return;
        }
        let mut next = self.state.collapsed_keys.clone();
        if !next.remove(key) {
            next.insert(key.to_owned());
        }
        self.state.collapsed_keys = next.clone();
        let mut keys: Vec<String> = next.into_iter().collect();
        keys.sort();
        self.save_collapsed(keys, cx);
        cx.notify();
    }

    /// Saves the folded cards, reporting the error without undoing the fold.
    fn save_collapsed(&mut self, keys: Vec<String>, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let generation = self.generation;
        cx.spawn(async move |this, cx| {
            let result = backend.save_collapsed_keys(keys).await;
            let Err(error) = result else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                let title = this.text(cx, keys::profile_groups::SAVE_FAILED);
                this.set_status(format!("{title}: {error}"), true, cx);
            });
        })
        .detach();
    }

    /// Handles a drop: a group moves under the target, profiles move into it.
    pub(crate) fn drop_on(
        &mut self,
        drag: &ProfileGroupsDrag,
        target: ProfileGroupsDropTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.dragging = None;
        match drag {
            ProfileGroupsDrag::Group { id, .. } => self.move_group_drop(id, target, window, cx),
            ProfileGroupsDrag::Profiles { ids, .. } => {
                self.move_profiles_drop(ids, target, cx);
            }
        }
    }

    /// Files profiles before the target profile, or last in the target group.
    pub(crate) fn move_profiles_drop(
        &mut self,
        profile_ids: &[String],
        target: ProfileGroupsDropTarget,
        cx: &mut Context<Self>,
    ) {
        if profile_ids.is_empty() || self.state.group_busy || self.state.selection_busy {
            return;
        }
        let (target_group_id, target_profile_id) = match &target {
            ProfileGroupsDropTarget::Root => return,
            ProfileGroupsDropTarget::Group(key) => (group_id_from_key(key), None),
            ProfileGroupsDropTarget::Profile(id) => {
                if profile_ids.contains(id) {
                    return;
                }
                let Some(group_id) = self.state.profile_group_id(id) else {
                    return;
                };
                (Some(group_id), Some(id.clone()))
            }
        };
        let moved = move_profiles_in_list(
            &self.state.profiles,
            profile_ids,
            target_group_id.as_deref(),
            target_profile_id.as_deref(),
        );
        let before: Vec<&str> = self
            .state
            .profiles
            .iter()
            .map(|profile| profile.id.as_str())
            .collect();
        let after: Vec<&str> = moved.iter().map(|profile| profile.id.as_str()).collect();
        if before == after
            && is_move_unchanged(
                &self.state.profiles,
                &moved,
                profile_ids,
                target_group_id.as_deref(),
            )
        {
            return;
        }
        self.state.profiles = moved;
        self.state.prune_selection();
        cx.notify();
        let backend = self.backend.clone();
        let generation = self.generation;
        let ids = profile_ids.to_vec();
        let count = profile_ids.len();
        let group_id = target_group_id.clone();
        let target_id = target_profile_id.clone();
        let config_dir = self.config_dir.clone();
        let groups = self.state.groups.clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .move_profiles(ids, group_id.clone(), target_id.clone())
                .await;
            match result {
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        if this.generation != generation {
                            return;
                        }
                        this.load(cx);
                        let title = this.translated(
                            cx,
                            TranslationRequest::new(keys::profile_groups::MOVE_FAILED)
                                .count(count as f64),
                        );
                        this.set_status(format!("{title}: {error}"), true, cx);
                    });
                }
                Ok(()) => {
                    let (Some(config_dir), Some(group_id)) = (config_dir, group_id) else {
                        return;
                    };
                    let notice = run_blocking(move || {
                        Ok::<_, String>(inherited_group_notice_in(&config_dir, &group_id, &groups))
                    })
                    .await
                    .ok()
                    .flatten();
                    let Some((group_name, level)) = notice else {
                        return;
                    };
                    let _ = this.update(cx, |this, cx| {
                        if this.generation != generation || !this.open {
                            return;
                        }
                        let message = {
                            let locale = this.locale.read(cx);
                            format_inherited_group_notice(locale, &group_name, level)
                        };
                        this.set_status(message, false, cx);
                    });
                }
            }
        })
        .detach();
    }

    /// Moves a group under the target, or to the top for the root zone and the
    /// ungrouped card.
    pub(crate) fn move_group_drop(
        &mut self,
        group_id: &str,
        target: ProfileGroupsDropTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let parent_id = target.parent_id(|profile_id| self.state.profile_group_id(profile_id));
        if let Some(parent_id) = parent_id.as_deref() {
            let tree = self.state.tree();
            if group_and_descendant_ids(&tree, group_id).contains(parent_id) {
                return;
            }
        }
        self.request_move_group(group_id, parent_id, window, cx);
    }

    /// Moves a group after checking it would not keep its name beside a
    /// sibling that already has it.
    fn request_move_group(
        &mut self,
        group_id: &str,
        parent_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.group_busy {
            return;
        }
        let tree = self.state.tree();
        let Some(node) = tree.nodes.get(group_id).cloned() else {
            return;
        };
        if node.group.parent_id == parent_id {
            return;
        }
        if let Some(problem) = self.state.name_problem(
            &tree,
            &node.group.name,
            parent_id.as_deref(),
            Some(group_id),
        ) {
            self.report_name_problem(problem, cx);
            return;
        }
        self.start_group_task(
            GroupTask::Move {
                id: group_id.to_owned(),
                parent_id,
            },
            window,
            cx,
        );
    }

    /// Starts one group command and keeps every group action disabled until
    /// it answers.
    pub(super) fn start_group_task(
        &mut self,
        task: GroupTask,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.group_busy {
            return;
        }
        self.state.group_busy = true;
        self.state.status = None;
        cx.notify();
        let backend = self.backend.clone();
        let generation = self.generation;
        cx.spawn_in(window, async move |this, cx| {
            let result = match &task {
                GroupTask::Create { name, parent_id } => {
                    backend.create_group(name.clone(), parent_id.clone()).await
                }
                GroupTask::Rename { id, name } => {
                    backend.rename_group(id.clone(), name.clone()).await
                }
                GroupTask::Move { id, parent_id } => {
                    backend.move_group(id.clone(), parent_id.clone()).await
                }
                GroupTask::Delete { id, .. } => backend.delete_group(id.clone()).await,
            };
            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| {
                    if this.generation != generation || !this.open {
                        return;
                    }
                    this.finish_group_task(task, result, window, cx);
                });
            });
        })
        .detach();
    }

    fn finish_group_task(
        &mut self,
        task: GroupTask,
        result: Result<Vec<ProfileGroup>, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.group_busy = false;
        match result {
            Ok(groups) => {
                self.state.load_error = None;
                self.state.groups = groups;
                match task {
                    GroupTask::Create { parent_id, .. } => {
                        if parent_id.is_some() {
                            self.state.subgroup_parent = None;
                            if let Some(field) = &self.subgroup_input {
                                field.update(cx, |state, cx| state.set_value("", window, cx));
                            }
                        } else if let Some(field) = &self.new_group_input {
                            field.update(cx, |state, cx| state.set_value("", window, cx));
                        }
                    }
                    GroupTask::Rename { .. } => self.state.rename_group = None,
                    GroupTask::Delete { id, parent_id } => {
                        for profile in &mut self.state.profiles {
                            if profile.group_id.as_deref() == Some(id.as_str()) {
                                profile.group_id = parent_id.clone();
                            }
                        }
                    }
                    GroupTask::Move { .. } => {}
                }
                self.state.prune_selection();
            }
            Err(error) => {
                let title = self.text(cx, keys::profile_groups::SAVE_FAILED);
                self.set_status(format!("{title}: {error}"), true, cx);
            }
        }
        cx.notify();
    }
}
