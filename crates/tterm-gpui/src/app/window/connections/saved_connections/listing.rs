//! Browsing the saved SSH connections: grouping, searching and ordering.
//!
//! Search and grouping use the shared core rules the Tauri connections panel
//! uses, so both clients find and arrange the same connections. Only display
//! metadata is kept here; no secret is read or retained. The groups the user
//! collapsed are part of that view, so they are read and written through the
//! shared app state and survive a reopen.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui_kit::{Context, Window};
use tterm_core::connections::profile_groups::{
    GroupNode, GroupTree, build_group_tree, normalize_group_path, visible_tree_profiles,
};
use tterm_core::connections::profile_recents::{
    RecentProfile, profile_last_used, read_recent_profiles,
};
use tterm_core::connections::profile_search::{profile_matches_query, rank_profiles};
use tterm_core::profiles::launch::SavedProfileSummary;
use tterm_core::profiles::types::{ProfileGroup, SavedProfile};
use tterm_core::serial::settings::default_serial_options;

use super::SavedConnectionsUi;

mod body;
pub(super) mod navigation;
#[cfg(test)]
mod navigation_tests;
mod row;
mod search;
mod sort_store;
#[cfg(test)]
mod tests;

/// The key of the section that holds the profiles in no group.
pub(super) const UNGROUPED_KEY: &str = "__ungrouped__";
/// The search field and its accessible name.
pub(super) const SEARCH_INPUT_ID: &str = "saved-connections-search";
/// The search field's clear button.
pub(super) const SEARCH_CLEAR_ID: &str = "saved-connections-search-clear";
/// The empty state shown when a search has no matches.
pub(super) const SEARCH_EMPTY_ID: &str = "saved-connections-search-empty";
/// The two order choices in the sort toggle.
pub(super) const SORT_GROUP_ID: &str = "saved-connections-sort-group";
pub(super) const SORT_RECENT_ID: &str = "saved-connections-sort-recent";
/// A group heading is identified by its canonical path.
pub(super) const GROUP_ID_PREFIX: &str = "saved-connections-group-";
/// The Ungrouped heading.
pub(super) const UNGROUPED_ID: &str = "saved-connections-ungrouped";

/// How the picker lists the saved connections.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum ProfileSort {
    /// The group tree, as `profiles.sort.default` names it.
    #[default]
    Group,
    /// One list with the connection used last first.
    Recent,
}

impl ProfileSort {
    /// Reads the stored `profile_sort` value, defaulting to the group tree.
    pub(super) fn from_config(value: &str) -> Self {
        if value == "recent" {
            Self::Recent
        } else {
            Self::Group
        }
    }

    /// The value the shared config file stores.
    pub(super) fn config_value(self) -> &'static str {
        match self {
            Self::Group => "default",
            Self::Recent => "recent",
        }
    }
}

/// The settings read aside from the profiles themselves.
#[derive(Clone, Debug, Default)]
pub(super) struct ListingOptions {
    pub(super) sort: ProfileSort,
    pub(super) recents: Vec<RecentProfile>,
    /// The groups the picker opens collapsed. A test injects them beside the
    /// order and recents; the window reads the stored set on its own so a
    /// group toggled before that read finishes is not overwritten.
    pub(super) collapsed_keys: Vec<String>,
}

/// One saved connection with the metadata-only projection the core rules use.
struct ListedProfile {
    summary: SavedProfileSummary,
    search: SavedProfile,
    /// The keyboard and drawing order, absent when filtered or collapsed.
    row_index: Option<usize>,
}

impl ListedProfile {
    /// Projects the summary without reading or holding any secret.
    fn new(summary: SavedProfileSummary) -> Self {
        let group_path = summary
            .group_path
            .as_deref()
            .map(normalize_group_path)
            .filter(|path| !path.is_empty());
        let search = SavedProfile {
            id: summary.id.clone(),
            name: summary.name.clone(),
            group_id: group_path.clone(),
            group_path: group_path.clone(),
            legacy_group: String::new(),
            connection_type: summary.connection_type.clone(),
            host: summary.host.clone(),
            port: summary.port,
            username: summary.username.clone(),
            password: None,
            ignore_saved_password: false,
            remember_password: false,
            auth_method: None,
            agent_forward: false,
            private_key_path: None,
            private_key_passphrase: None,
            certificate_path: None,
            keepalive_interval_secs: 15,
            keepalive_count_max: 3,
            server_monitor_visible: false,
            use_jump_host: None,
            legacy_jump_host: None,
            jump_hosts: Vec::new(),
            sudo_autofill: true,
            sudo_password: None,
            clear_sudo_password: false,
            encoding: None,
            terminal_theme: None,
            login_script: None,
            ssh_shell_integration: None,
            legacy_shell_integration: false,
            session_log: None,
            sftp_start_directory: None,
            highlight_set: None,
            proxy: Default::default(),
            tab_icon: None,
            distro: None,
            // A serial profile is found by its port as well as its name and
            // group, as the launcher's search expects.
            serial: summary.is_serial().then(|| {
                let mut serial = default_serial_options();
                serial.port = summary.serial_port.clone().unwrap_or_default();
                serial
            }),
            local_terminal: None,
        };
        Self {
            summary,
            search,
            row_index: None,
        }
    }

    fn summary(&self) -> &SavedProfileSummary {
        &self.summary
    }

    fn group_path(&self) -> Option<&str> {
        self.search.group_path.as_deref()
    }
}

/// The profiles as the picker currently shows them, and the filters that
/// decide that order.
pub(super) struct ProfileListing {
    entries: Vec<ListedProfile>,
    /// The entries stay in saved order. Looking up each drawn row must not scan them.
    by_id: HashMap<String, usize>,
    tree: GroupTree,
    query: String,
    collapsed: HashSet<String>,
    sort: ProfileSort,
    last_used: HashMap<String, i64>,
    /// Stable ids in the order the rows are shown and the keyboard walks.
    visible: Vec<String>,
}

impl Default for ProfileListing {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            by_id: HashMap::new(),
            tree: build_group_tree(&[], &[]),
            query: String::new(),
            collapsed: HashSet::new(),
            sort: ProfileSort::Group,
            last_used: HashMap::new(),
            visible: Vec::new(),
        }
    }
}

impl ProfileListing {
    /// Replaces the profiles while keeping the search, order and collapsed
    /// groups, so an asynchronous reload does not reset the user's view.
    pub(super) fn replace_profiles<T>(&mut self, profiles: &[T])
    where
        T: Clone + Into<SavedProfileSummary>,
    {
        self.entries = profiles
            .iter()
            .cloned()
            .map(Into::into)
            .map(ListedProfile::new)
            .collect();
        self.by_id = self
            .entries
            .iter()
            .enumerate()
            .map(|(index, entry)| (entry.summary.id.clone(), index))
            .collect();
        let groups = projected_groups(&self.entries);
        let searchable: Vec<SavedProfile> = self
            .entries
            .iter()
            .map(|entry| entry.search.clone())
            .collect();
        self.tree = build_group_tree(&groups, &searchable);
        self.refresh_visible();
    }

    /// Drops the rows without forgetting the chosen order or collapsed groups.
    pub(super) fn clear_profiles(&mut self) {
        self.entries.clear();
        self.by_id.clear();
        self.tree = build_group_tree(&[], &[]);
        self.visible.clear();
    }

    /// Replaces the recent uses without changing a sort the user chose.
    pub(super) fn set_recents(&mut self, recents: &[RecentProfile]) {
        self.last_used = profile_last_used(recents);
        if self.sort == ProfileSort::Recent {
            self.refresh_visible();
        }
    }

    /// Changes the order, reporting whether it changed the visible list.
    pub(super) fn set_sort(&mut self, sort: ProfileSort) -> bool {
        if self.sort == sort {
            return false;
        }
        self.sort = sort;
        self.refresh_visible();
        true
    }

    /// Replaces the search text, reporting whether it changed the list.
    pub(super) fn set_query(&mut self, query: String) -> bool {
        if self.query == query {
            return false;
        }
        self.query = query;
        self.refresh_visible();
        true
    }

    /// Collapses or expands one group, reporting whether it changed.
    pub(super) fn toggle_group(&mut self, key: &str) -> bool {
        let changed = if self.collapsed.remove(key) {
            true
        } else {
            self.collapsed.insert(key.to_string());
            true
        };
        if changed {
            self.refresh_visible();
        }
        changed
    }

    pub(super) fn sort(&self) -> ProfileSort {
        self.sort
    }

    /// Whether a search is entered; groups give way to one ranked list.
    pub(super) fn is_filtering(&self) -> bool {
        !self.query.trim().is_empty()
    }

    /// Whether the rows form one list rather than the group tree.
    pub(super) fn is_flat(&self) -> bool {
        self.is_filtering() || self.sort == ProfileSort::Recent
    }

    pub(super) fn visible_is_empty(&self) -> bool {
        self.visible.is_empty()
    }

    pub(super) fn visible_ids(&self) -> &[String] {
        &self.visible
    }

    pub(super) fn is_visible(&self, id: &str) -> bool {
        self.row_index(id).is_some()
    }

    pub(super) fn first_visible_id(&self) -> Option<&str> {
        self.visible.first().map(String::as_str)
    }

    /// The stable id to act on: the selected one while it is visible, else
    /// the first row in sight. There is no hidden fallback.
    pub(super) fn active_id(&self, selected: Option<&str>) -> Option<String> {
        match selected {
            Some(id) if self.is_visible(id) => Some(id.to_string()),
            _ => self.visible.first().cloned(),
        }
    }

    /// The selection after a group toggle. A still-visible row is kept;
    /// otherwise the nearest row that followed it in `before` is taken, then
    /// the nearest one before it. `before` is the visible order from before
    /// the toggle, so the replacement stays beside the group the user hid.
    pub(super) fn nearby_id(&self, selected: Option<&str>, before: &[String]) -> Option<String> {
        let Some(selected) = selected else {
            return self.first_visible_id().map(str::to_string);
        };
        if self.is_visible(selected) {
            return Some(selected.to_string());
        }
        let Some(index) = before.iter().position(|id| id == selected) else {
            return self.first_visible_id().map(str::to_string);
        };
        before[index + 1..]
            .iter()
            .find(|id| self.is_visible(id))
            .or_else(|| before[..index].iter().rev().find(|id| self.is_visible(id)))
            .cloned()
    }

    pub(super) fn row_index(&self, id: &str) -> Option<usize> {
        self.profile(id)?.row_index
    }

    fn profile(&self, id: &str) -> Option<&ListedProfile> {
        self.entries.get(*self.by_id.get(id)?)
    }

    pub(super) fn is_collapsed(&self, key: &str) -> bool {
        self.collapsed.contains(key)
    }

    /// The groups the user collapsed, in a stable order so the stored set and
    /// its comparisons do not depend on hash iteration.
    pub(super) fn collapsed_keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = self.collapsed.iter().cloned().collect();
        keys.sort();
        keys
    }

    /// Replaces the collapsed groups, reporting whether the visible rows
    /// changed. An identical set changes nothing, so a late read cannot move
    /// the selection.
    pub(super) fn set_collapsed_keys(&mut self, keys: Vec<String>) -> bool {
        let next: HashSet<String> = keys.into_iter().collect();
        if next == self.collapsed {
            return false;
        }
        self.collapsed = next;
        self.refresh_visible();
        true
    }

    pub(super) fn roots(&self) -> &[GroupNode] {
        &self.tree.roots
    }

    pub(super) fn ungrouped(&self) -> &[SavedProfile] {
        &self.tree.ungrouped
    }

    fn refresh_visible(&mut self) {
        if self.is_flat() {
            let matches: Vec<SavedProfile> = self
                .entries
                .iter()
                .filter(|entry| profile_matches_query(&entry.search, &self.query))
                .map(|entry| entry.search.clone())
                .collect();
            let empty = HashMap::new();
            let last_used = if self.sort == ProfileSort::Recent {
                &self.last_used
            } else {
                &empty
            };
            self.visible = rank_profiles(&matches, &self.query, last_used)
                .into_iter()
                .map(|profile| profile.id)
                .collect();
        } else {
            self.visible = visible_tree_profiles(&self.tree, &self.collapsed, UNGROUPED_KEY)
                .into_iter()
                .map(|profile| profile.id)
                .collect();
        }
        for entry in &mut self.entries {
            entry.row_index = None;
        }
        for (index, id) in self.visible.iter().enumerate() {
            if let Some(&position) = self.by_id.get(id) {
                self.entries[position].row_index = Some(index);
            }
        }
    }
}

/// Builds the tree from the canonical group paths the summaries carry.
///
/// The tree only needs nested names for the picker, and the paths are already
/// canonical, so each prefix is used as the group id. The shared tree builder
/// then decides siblings, counts, repair of missing parents and display paths.
fn projected_groups(profiles: &[ListedProfile]) -> Vec<ProfileGroup> {
    let mut groups: HashMap<String, ProfileGroup> = HashMap::new();
    for profile in profiles {
        let Some(path) = profile.group_path() else {
            continue;
        };
        let mut prefix = String::new();
        for name in path
            .split('/')
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            let id = if prefix.is_empty() {
                name.to_string()
            } else {
                format!("{prefix} / {name}")
            };
            let parent_id = (!prefix.is_empty()).then(|| prefix.clone());
            groups.entry(id.clone()).or_insert_with(|| ProfileGroup {
                id: id.clone(),
                name: name.to_string(),
                parent_id,
            });
            prefix = id;
        }
    }
    groups.into_values().collect()
}

/// Reads the saved order and recent uses. A failed optional read falls back
/// to the group tree and no recent ordering instead of blocking browsing.
pub(super) fn load_options() -> ListingOptions {
    let sort = sort_store::load().unwrap_or_else(|error| {
        eprintln!("tterm-gpui: failed to read the profile order: {error}");
        ProfileSort::Group
    });
    let recents = read_recent_profiles().unwrap_or_else(|error| {
        eprintln!("tterm-gpui: failed to read recent saved connections: {error}");
        Vec::new()
    });
    ListingOptions {
        sort,
        recents,
        collapsed_keys: read_collapsed_group_keys(),
    }
}

/// Reads the groups the user collapsed. The app state is optional, so a
/// missing or unreadable value opens every group instead of failing the load.
fn read_collapsed_group_keys() -> Vec<String> {
    tterm_core::db::read(tterm_core::app_state::collapsed_profile_group_keys).unwrap_or_else(
        |error| {
            eprintln!("tterm-gpui: failed to read the collapsed profile groups: {error}");
            Vec::new()
        },
    )
}

impl SavedConnectionsUi {
    /// Reads the stored collapsed groups without blocking the window.
    ///
    /// The read finishes after the first paint, so it is dropped once the user
    /// toggled a group in this opening; their choice wins over the stored one.
    /// It goes through the same saved-browsing-state loader as the order and
    /// the recents, so one function defines what an opening reads.
    pub(in crate::app::window) fn load_collapsed_groups(
        &mut self,
        generation: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(test)]
        if let Some(options) = self.injected_listing_options.clone() {
            self.apply_collapsed_keys(generation, &options.collapsed_keys, cx);
            return;
        }
        #[cfg(test)]
        if self.injected.is_some() {
            return;
        }
        let services = Arc::clone(&self.services);
        let load = async move { services.shared.runtime.spawn_blocking(load_options).await };
        cx.spawn_in(window, async move |this, cx| {
            let options = match load.await {
                Ok(options) => options,
                Err(error) => {
                    eprintln!("tterm-gpui: failed to read the collapsed profile groups: {error}");
                    return;
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.apply_collapsed_keys(generation, &options.collapsed_keys, cx);
            });
        })
        .detach();
    }

    fn apply_collapsed_keys(&mut self, generation: u64, keys: &[String], cx: &mut Context<Self>) {
        if !self.open || generation != self.generation || self.collapsed_touched {
            return;
        }
        if self.listing.set_collapsed_keys(keys.to_vec()) {
            self.settle_selection(cx);
            cx.notify();
        }
    }

    /// Collapses or expands one group and remembers the choice, reporting
    /// whether the visible rows changed.
    pub(super) fn toggle_group(&mut self, key: &str) -> bool {
        if !self.listing.toggle_group(key) {
            return false;
        }
        self.collapsed_touched = true;
        self.save_collapsed_keys();
        true
    }

    /// Writes the collapsed groups so the next opening shows the same tree.
    /// Tests that injected their options never touch the shared database.
    fn save_collapsed_keys(&self) {
        #[cfg(test)]
        if self.injected_listing_options.is_some() {
            return;
        }
        let keys = self.listing.collapsed_keys();
        let runtime = self.services.shared.runtime.clone();
        runtime.spawn_blocking(move || {
            let result = tterm_core::db::write(|transaction| {
                tterm_core::app_state::set_collapsed_profile_group_keys(transaction, &keys)
            });
            if let Err(error) = result {
                eprintln!("tterm-gpui: failed to save the collapsed profile groups: {error}");
            }
        });
    }

    #[cfg(test)]
    pub(super) fn collapsed_keys_for_test(&self) -> Vec<String> {
        self.listing.collapsed_keys()
    }

    /// The metadata line one row renders, so a test can check the items the
    /// Tauri row builds without reading painted text.
    #[cfg(test)]
    pub(super) fn metadata_items_for_test(&self, id: &str, cx: &gpui_kit::App) -> Vec<String> {
        match self.listing.profile(id) {
            Some(profile) => self.metadata_items(profile.summary(), cx),
            None => Vec::new(),
        }
    }

    /// Delivers a stored collapsed set as the background read would, so a test
    /// can check that a toggle made first is not overwritten.
    #[cfg(test)]
    pub(super) fn load_collapsed_keys_for_test(
        &mut self,
        keys: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let generation = self.generation;
        self.apply_collapsed_keys(generation, &keys, cx);
    }
}
