//! The profile groups page's saved data and the views derived from it.
//!
//! Everything here is pure: it takes the groups and profiles the page loaded
//! and computes what it shows. The tree, the search, the collapse rules and
//! the move ordering can therefore be tested without a window or a database.

use std::collections::HashSet;

use super::drag::ProfileGroupsDrag;
use tterm_core::connections::profile_groups::{
    GROUP_PATH_SEPARATOR, GroupNode, GroupTree, build_group_tree, empty_group_ids,
};
use tterm_core::connections::profile_search::profile_matches_query;
use tterm_core::profiles::types::{ProfileGroup, SavedProfile};

/// The key of the card that holds the profiles in no group.
pub(crate) const UNGROUPED_KEY: &str = "__ungrouped__";

/// A group's card key: its id, or the ungrouped card's key.
pub(crate) fn group_key(group_id: Option<&str>) -> &str {
    group_id.unwrap_or(UNGROUPED_KEY)
}

/// The group a card key names; none for the ungrouped card.
pub(crate) fn group_id_from_key(key: &str) -> Option<String> {
    (key != UNGROUPED_KEY).then(|| key.to_owned())
}

/// Why a name cannot name a group where it was typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NameProblem {
    /// The name holds the character that separates a group path.
    Separator,
    /// A sibling group already has the name.
    Duplicate,
}

/// The groups the user folded during a search. They are kept for the query
/// they were folded under, so clearing the search brings the saved folds back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SearchToggles {
    pub(crate) query: String,
    pub(crate) keys: HashSet<String>,
}

/// A group delete waiting for the user to confirm it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PendingGroupDelete {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) parent_id: Option<String>,
    /// The parent's path shown in the confirmation; none at the top.
    pub(crate) parent_path: Option<String>,
    /// The profiles filed directly in the group, as the reference counts them.
    pub(crate) count: usize,
}

/// One profile delete, or a batch of them, waiting for confirmation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PendingProfileDelete {
    pub(crate) ids: Vec<String>,
    /// The profiles' names in list order, for the single-profile sentence.
    pub(crate) names: Vec<String>,
    /// The tunnels that go through the profiles, which the confirmation warns
    /// about.
    pub(crate) tunnel_names: Vec<String>,
    pub(crate) tunnel_count: usize,
}

impl PendingProfileDelete {
    pub(crate) fn single(&self) -> bool {
        self.ids.len() == 1
    }
}

/// The confirmation dialog the page currently shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PendingDelete {
    Group(PendingGroupDelete),
    Profiles(PendingProfileDelete),
}

/// A message the page shows in its inline banner and forwards as a toast.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StatusMessage {
    pub(crate) message: String,
    pub(crate) destructive: bool,
}

/// Everything the groups page shows, without any client handles.
#[derive(Clone, Debug, Default)]
pub(crate) struct ProfileGroupsState {
    pub(crate) groups: Vec<ProfileGroup>,
    pub(crate) profiles: Vec<SavedProfile>,
    /// Whether the saved groups have been read at least once.
    pub(crate) loaded: bool,
    pub(crate) load_error: Option<String>,
    /// Whether a group command is running, which disables every group action.
    pub(crate) group_busy: bool,
    /// Whether a batch delete is running.
    pub(crate) selection_busy: bool,
    pub(crate) selected_ids: HashSet<String>,
    pub(crate) query: String,
    /// The groups the user folded outside a search; saved across visits.
    pub(crate) collapsed_keys: HashSet<String>,
    /// The groups the user folded during the current search.
    pub(crate) search_toggles: SearchToggles,
    /// The group whose inline rename field is open.
    pub(crate) rename_group: Option<String>,
    /// The group a new subgroup is being named in.
    pub(crate) subgroup_parent: Option<String>,
    pub(crate) pending_delete: Option<PendingDelete>,
    /// Whether the tunnels for a delete confirmation are still being read.
    pub(crate) delete_preparing: bool,
    pub(crate) status: Option<StatusMessage>,
    /// The value a drag that started on the page carries.
    pub(crate) dragging: Option<ProfileGroupsDrag>,
}

impl ProfileGroupsState {
    /// The whole group tree, as the delete confirmation and validation read it.
    pub(crate) fn tree(&self) -> GroupTree {
        build_group_tree(&self.groups, &self.profiles)
    }

    /// Whether the search field holds a query.
    pub(crate) fn is_filtering(&self) -> bool {
        !self.query.trim().is_empty()
    }

    /// The profiles a search finds, in saved order; every profile without one.
    pub(crate) fn matched_profiles(&self) -> Vec<SavedProfile> {
        if !self.is_filtering() {
            return self.profiles.clone();
        }
        self.profiles
            .iter()
            .filter(|profile| profile_matches_query(profile, &self.query))
            .cloned()
            .collect()
    }

    /// The tree that holds only the search's matches, while searching.
    pub(crate) fn search_tree(&self) -> Option<GroupTree> {
        self.is_filtering()
            .then(|| build_group_tree(&self.groups, &self.matched_profiles()))
    }

    /// The tree the page renders: the search's matches, or every profile.
    pub(crate) fn view_tree(&self) -> GroupTree {
        self.search_tree().unwrap_or_else(|| self.tree())
    }

    /// Which cards are folded right now.
    ///
    /// Without a search this is what the user saved. A search folds the
    /// groups it found nothing in and opens the rest; a card the user folds
    /// or opens then stays so until the query changes.
    pub(crate) fn collapsed(&self) -> HashSet<String> {
        let Some(tree) = self.search_tree() else {
            return self.collapsed_keys.clone();
        };
        let mut folded = empty_group_ids(&tree);
        if tree.ungrouped.is_empty() {
            folded.insert(UNGROUPED_KEY.to_string());
        }
        if self.search_toggles.query == self.query {
            for key in &self.search_toggles.keys {
                if !folded.remove(key) {
                    folded.insert(key.clone());
                }
            }
        }
        folded
    }

    /// The selected profiles, in the order the saved list holds them.
    pub(crate) fn selected_in_list_order(&self) -> Vec<String> {
        self.profiles
            .iter()
            .filter(|profile| self.selected_ids.contains(&profile.id))
            .map(|profile| profile.id.clone())
            .collect()
    }

    /// The search's matches that are not ticked yet, in saved order.
    pub(crate) fn unselected_match_ids(&self) -> Vec<String> {
        if !self.is_filtering() {
            return Vec::new();
        }
        self.matched_profiles()
            .into_iter()
            .filter(|profile| !self.selected_ids.contains(&profile.id))
            .map(|profile| profile.id)
            .collect()
    }

    /// Drops selected ids that left the profiles the page currently shows.
    pub(crate) fn prune_selection(&mut self) {
        if self.selected_ids.is_empty() {
            return;
        }
        let selectable: HashSet<String> = self
            .matched_profiles()
            .into_iter()
            .map(|profile| profile.id)
            .collect();
        self.selected_ids.retain(|id| selectable.contains(id));
    }

    /// The group a profile is filed in; none when it is ungrouped.
    pub(crate) fn profile_group_id(&self, profile_id: &str) -> Option<String> {
        self.profiles
            .iter()
            .find(|profile| profile.id == profile_id)
            .and_then(|profile| profile.group_id.clone())
    }

    /// Why `name` cannot name a group under `parent_id`, or none if it can.
    pub(crate) fn name_problem(
        &self,
        tree: &GroupTree,
        name: &str,
        parent_id: Option<&str>,
        except: Option<&str>,
    ) -> Option<NameProblem> {
        if name.contains(GROUP_PATH_SEPARATOR) {
            return Some(NameProblem::Separator);
        }
        let siblings: &[GroupNode] = match parent_id {
            Some(id) => tree
                .nodes
                .get(id)
                .map(|node| node.children.as_slice())
                .unwrap_or_default(),
            None => tree.roots.as_slice(),
        };
        siblings
            .iter()
            .any(|node| node.group.name == name && Some(node.group.id.as_str()) != except)
            .then_some(NameProblem::Duplicate)
    }
}

/// Files profiles in a group before the target, or last, keeping the order
/// they had among themselves.
pub(crate) fn move_profiles_in_list(
    profiles: &[SavedProfile],
    profile_ids: &[String],
    target_group_id: Option<&str>,
    target_profile_id: Option<&str>,
) -> Vec<SavedProfile> {
    let moving: HashSet<&str> = profile_ids.iter().map(String::as_str).collect();
    let moved: Vec<SavedProfile> = profiles
        .iter()
        .filter(|profile| moving.contains(profile.id.as_str()))
        .map(|profile| SavedProfile {
            group_id: target_group_id.map(str::to_owned),
            ..profile.clone()
        })
        .collect();
    if moved.is_empty() {
        return profiles.to_vec();
    }

    let mut next: Vec<SavedProfile> = profiles
        .iter()
        .filter(|profile| !moving.contains(profile.id.as_str()))
        .cloned()
        .collect();
    let target_index = target_profile_id
        .and_then(|id| next.iter().position(|profile| profile.id == id))
        .unwrap_or(next.len());
    next.splice(target_index..target_index, moved);
    next
}

/// Whether a move leaves the page as it was: every moved profile was in the
/// target group already, and that group lists them in the same order.
pub(crate) fn is_move_unchanged(
    before: &[SavedProfile],
    after: &[SavedProfile],
    profile_ids: &[String],
    target_group_id: Option<&str>,
) -> bool {
    let target_key = group_key(target_group_id);
    let moving: HashSet<&str> = profile_ids.iter().map(String::as_str).collect();
    let group_order = |profiles: &[SavedProfile]| {
        profiles
            .iter()
            .filter(|profile| group_key(profile.group_id.as_deref()) == target_key)
            .map(|profile| profile.id.clone())
            .collect::<Vec<_>>()
    };
    before.iter().all(|profile| {
        !moving.contains(profile.id.as_str())
            || group_key(profile.group_id.as_deref()) == target_key
    }) && group_order(before) == group_order(after)
}

/// The first three names, with how many more there are.
pub(crate) fn summarize_names(names: &[String]) -> String {
    let shown: Vec<&str> = names.iter().take(3).map(String::as_str).collect();
    let more = names.len().saturating_sub(shown.len());
    if more > 0 {
        format!("{} (+{more})", shown.join(", "))
    } else {
        shown.join(", ")
    }
}

/// The pill a profile row shows for its connection type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProfileBadge {
    /// A local terminal.
    Local,
    /// A serial port.
    Serial,
    /// A plain network terminal.
    Network(&'static str),
    /// An SSH connection.
    Ssh,
}

/// The badge for a profile's connection type.
pub(crate) fn profile_badge(profile: &SavedProfile) -> ProfileBadge {
    match profile.connection_type.as_str() {
        "terminal" => ProfileBadge::Local,
        "tcp" => ProfileBadge::Network("Raw TCP"),
        "telnet" => ProfileBadge::Network("Telnet"),
        "serial" => ProfileBadge::Serial,
        _ => ProfileBadge::Ssh,
    }
}

/// A profile's detail line: the local shell, the serial port, or the host.
pub(crate) fn profile_detail(profile: &SavedProfile) -> ProfileDetail {
    match profile_badge(profile) {
        ProfileBadge::Local => ProfileDetail::Local,
        ProfileBadge::Serial => ProfileDetail::Serial(
            profile
                .serial
                .as_ref()
                .map(|serial| serial.port.clone())
                .unwrap_or_default(),
        ),
        ProfileBadge::Ssh | ProfileBadge::Network(_) => {
            match profile.host.as_deref().filter(|host| !host.is_empty()) {
                Some(host) => {
                    let username = profile
                        .username
                        .as_deref()
                        .filter(|name| !name.is_empty())
                        .map(|name| format!("{name}@"))
                        .unwrap_or_default();
                    let port = match profile.port {
                        Some(port) if port != 22 || profile.connection_type != "ssh" => {
                            format!(":{port}")
                        }
                        _ => String::new(),
                    };
                    ProfileDetail::Host(format!("{username}{host}{port}"))
                }
                None => ProfileDetail::Unavailable,
            }
        }
    }
}

/// The kind of detail a profile row shows below its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ProfileDetail {
    Local,
    Serial(String),
    Host(String),
    Unavailable,
}

#[cfg(test)]
#[path = "state_tests.rs"]
mod state_tests;
