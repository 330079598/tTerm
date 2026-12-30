//! Pure grant-tree building, filtering and selection state for the MCP grants
//! page.
//!
//! The view renders groups and hosts as a tree, filters it by query and grant
//! kind, and tracks collapsed groups and checked hosts. Everything here is
//! free of GPUI handles so it can be tested without a window.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use tterm_core::config::mcp_file::McpGrants;
use tterm_core::mcp::grants::resolve_host_grant;
use tterm_core::mcp::policy::effective_level;
use tterm_core::mcp::{ClientNarrowing, HostGrant, McpAccessLevel};
use tterm_core::profiles::groups::group_paths;
use tterm_core::profiles::launch::McpHostRecord;
use tterm_core::profiles::types::ProfileGroup;

/// The collapse key of hosts that are not filed in any known group.
pub(crate) const UNGROUPED_KEY: &str = "__ungrouped__";

/// The number of hosts from which groups start collapsed on first load.
pub(crate) const AUTO_COLLAPSE_HOST_THRESHOLD: usize = 12;

/// The grant-kind filter above the host tree.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum GrantsFilter {
    /// Every host is shown.
    #[default]
    All,
    /// Only hosts whose effective access is not hidden.
    Exposed,
    /// Only hosts with a host-level grant override.
    Overridden,
    /// Only protected production hosts.
    Protected,
    /// Only non-protected hosts with sudo elevation enabled.
    SudoEnabled,
}

impl GrantsFilter {
    /// Every filter in display order.
    pub(crate) const ALL: [Self; 5] = [
        Self::All,
        Self::Exposed,
        Self::Overridden,
        Self::Protected,
        Self::SudoEnabled,
    ];

    /// A stable lowercase label used for element ids and diagnostics.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Exposed => "exposed",
            Self::Overridden => "overridden",
            Self::Protected => "protected",
            Self::SudoEnabled => "sudo",
        }
    }
}

/// The tri-state of a group checkbox derived from its hosts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GroupCheckState {
    /// None of the group's hosts are selected.
    Unchecked,
    /// Some but not all of the group's hosts are selected.
    Partial,
    /// Every host in the group is selected.
    Checked,
}

/// What the open access-level menu applies to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum GrantLevelMenuTarget {
    /// A profile group.
    Group(String),
    /// A single host.
    Host(String),
    /// The current host selection.
    Batch,
}

/// One profile group in the grant tree with its matching hosts and totals.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GrantTreeNode {
    /// The group this node represents.
    pub(crate) group: ProfileGroup,
    /// The group's display path from the top.
    pub(crate) path: String,
    /// The nesting depth, zero for a root group.
    pub(crate) depth: usize,
    /// Nested child groups in display order.
    pub(crate) children: Vec<GrantTreeNode>,
    /// Matching hosts filed directly in this group.
    pub(crate) hosts: Vec<McpHostRecord>,
    /// Matching hosts in this group and all its descendants.
    pub(crate) total_hosts: usize,
    /// Matching hosts with a host-level override in this subtree.
    pub(crate) overridden_hosts: usize,
    /// Matching hosts whose effective access is not hidden in this subtree.
    pub(crate) exposed_hosts: usize,
}

/// The filtered group and host tree for one query and filter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GrantTree {
    /// Root groups in display order.
    pub(crate) roots: Vec<GrantTreeNode>,
    /// Matching hosts without a known group, in display order.
    pub(crate) ungrouped: Vec<McpHostRecord>,
    /// The number of hosts given to the builder before filtering.
    pub(crate) total_hosts: usize,
    /// The number of hosts that passed the query and filter.
    pub(crate) matched_hosts: usize,
}

/// The inputs needed to build a grant tree.
pub(crate) struct GrantTreeQuery<'a> {
    /// Every profile group.
    pub(crate) groups: &'a [ProfileGroup],
    /// Every saved host.
    pub(crate) hosts: &'a [McpHostRecord],
    /// The saved grant overrides and guards.
    pub(crate) grants: &'a McpGrants,
    /// The global default access level.
    pub(crate) default_access: McpAccessLevel,
    /// The global access ceiling.
    pub(crate) access_ceiling: McpAccessLevel,
    /// The user's search text.
    pub(crate) query: &'a str,
    /// The active grant-kind filter.
    pub(crate) filter: GrantsFilter,
}

/// A host that already passed the filter and query, with cached flags.
#[derive(Clone)]
struct ScopedHost {
    record: McpHostRecord,
    overridden: bool,
    exposed: bool,
}

/// Shared data for the recursive node builder.
struct BuildContext<'a, 'q> {
    input: &'a GrantTreeQuery<'q>,
    paths: &'a HashMap<String, String>,
    children: &'a HashMap<String, Vec<usize>>,
    hosts_by_group: &'a HashMap<String, Vec<ScopedHost>>,
    query_lower: &'a str,
}

/// Builds the filtered tree of groups and hosts for the grants page.
pub(crate) fn build_grant_tree(input: &GrantTreeQuery<'_>) -> GrantTree {
    let paths = group_paths(input.groups);
    let known_groups: HashSet<&str> = input.groups.iter().map(|group| group.id.as_str()).collect();
    let query_lower = input.query.trim().to_lowercase();
    let scoped_hosts: Vec<ScopedHost> = input
        .hosts
        .iter()
        .filter_map(|host| scope_host(host, input, &paths, &query_lower))
        .collect();
    let matched_hosts = scoped_hosts.len();
    let mut hosts_by_group: HashMap<String, Vec<ScopedHost>> = HashMap::new();
    let mut ungrouped = Vec::new();
    for scoped in scoped_hosts {
        let Some(group_id) = scoped
            .record
            .group_id
            .as_deref()
            .filter(|id| known_groups.contains(id))
        else {
            ungrouped.push(scoped);
            continue;
        };
        hosts_by_group
            .entry(group_id.to_string())
            .or_default()
            .push(scoped);
    }
    ungrouped.sort_by(host_order);
    let children = build_children_index(input.groups);
    let context = BuildContext {
        input,
        paths: &paths,
        children: &children,
        hosts_by_group: &hosts_by_group,
        query_lower: &query_lower,
    };
    let mut root_indices: Vec<usize> = input
        .groups
        .iter()
        .enumerate()
        .filter(|(_, group)| resolved_parent(input.groups, group).is_none())
        .map(|(index, _)| index)
        .collect();
    root_indices.sort_by(|&left, &right| group_order(&input.groups[left], &input.groups[right]));
    let mut roots = Vec::new();
    for index in root_indices {
        if let Some(node) = build_node(&input.groups[index], 0, &context) {
            roots.push(node);
        }
    }
    GrantTree {
        roots,
        ungrouped: ungrouped.into_iter().map(|host| host.record).collect(),
        total_hosts: input.hosts.len(),
        matched_hosts,
    }
}

fn scope_host(
    host: &McpHostRecord,
    input: &GrantTreeQuery<'_>,
    paths: &HashMap<String, String>,
    query_lower: &str,
) -> Option<ScopedHost> {
    let grant = resolve_host_grant(
        &host.summary.id,
        host.group_id.as_deref(),
        input.groups,
        input.grants,
        input.default_access,
    );
    let effective = effective_level(
        grant.access,
        input.access_ceiling,
        &ClientNarrowing::default(),
        grant.protected,
    );
    if !host_passes_filter(host, &grant, effective, input.grants, input.filter) {
        return None;
    }
    if !query_lower.is_empty() {
        let group_path = host
            .group_id
            .as_deref()
            .and_then(|id| paths.get(id).map(String::as_str));
        if !host_matches_query(host, group_path, query_lower) {
            return None;
        }
    }
    Some(ScopedHost {
        record: host.clone(),
        overridden: input.grants.hosts.contains_key(&host.summary.id),
        exposed: !effective.is_hidden(),
    })
}

fn host_passes_filter(
    host: &McpHostRecord,
    grant: &HostGrant,
    effective: McpAccessLevel,
    grants: &McpGrants,
    filter: GrantsFilter,
) -> bool {
    match filter {
        GrantsFilter::All => true,
        GrantsFilter::Exposed => !effective.is_hidden(),
        GrantsFilter::Overridden => grants.hosts.contains_key(&host.summary.id),
        GrantsFilter::Protected => grant.protected,
        GrantsFilter::SudoEnabled => {
            !grant.protected && grants.sudo_hosts.iter().any(|id| id == &host.summary.id)
        }
    }
}

fn host_matches_query(host: &McpHostRecord, group_path: Option<&str>, query_lower: &str) -> bool {
    let summary = &host.summary;
    let contains = |value: &str| value.to_lowercase().contains(query_lower);
    if contains(&summary.name) {
        return true;
    }
    if summary.host.as_deref().is_some_and(contains)
        || summary.username.as_deref().is_some_and(contains)
        || contains(&summary.endpoint())
    {
        return true;
    }
    if summary.group_path.as_deref().is_some_and(contains) {
        return true;
    }
    group_path.is_some_and(contains)
}

fn build_children_index(groups: &[ProfileGroup]) -> HashMap<String, Vec<usize>> {
    let mut children: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, group) in groups.iter().enumerate() {
        if let Some(parent_id) = resolved_parent(groups, group) {
            children.entry(parent_id).or_default().push(index);
        }
    }
    children
}

/// The parent a group attaches to, or `None` when it is a root.
///
/// A missing parent, a self-parent and any group that participates in a parent
/// cycle become roots so the tree stays acyclic.
fn resolved_parent(groups: &[ProfileGroup], group: &ProfileGroup) -> Option<String> {
    let parent_id = group.parent_id.as_deref()?;
    if parent_id == group.id || !groups.iter().any(|candidate| candidate.id == parent_id) {
        return None;
    }
    let mut seen = HashSet::new();
    let mut current = Some(parent_id);
    while let Some(id) = current {
        if id == group.id {
            return None;
        }
        if !seen.insert(id) {
            break;
        }
        let Some(found) = groups.iter().find(|candidate| candidate.id == id) else {
            break;
        };
        current = found.parent_id.as_deref();
    }
    Some(parent_id.to_string())
}

fn build_node(
    group: &ProfileGroup,
    depth: usize,
    context: &BuildContext<'_, '_>,
) -> Option<GrantTreeNode> {
    let mut hosts = context
        .hosts_by_group
        .get(&group.id)
        .cloned()
        .unwrap_or_default();
    hosts.sort_by(host_order);
    let mut total_hosts = hosts.len();
    let mut overridden_hosts = hosts.iter().filter(|host| host.overridden).count();
    let mut exposed_hosts = hosts.iter().filter(|host| host.exposed).count();
    let mut children = Vec::new();
    if let Some(indices) = context.children.get(&group.id) {
        let mut sorted = indices.clone();
        sorted.sort_by(|&left, &right| {
            group_order(&context.input.groups[left], &context.input.groups[right])
        });
        for index in sorted {
            if let Some(child) = build_node(&context.input.groups[index], depth + 1, context) {
                total_hosts += child.total_hosts;
                overridden_hosts += child.overridden_hosts;
                exposed_hosts += child.exposed_hosts;
                children.push(child);
            }
        }
    }
    let path = context
        .paths
        .get(&group.id)
        .cloned()
        .unwrap_or_else(|| group.name.clone());
    let keep = (context.query_lower.is_empty() && context.input.filter == GrantsFilter::All)
        || total_hosts > 0
        || !children.is_empty()
        || (context.input.filter == GrantsFilter::All
            && !context.query_lower.is_empty()
            && path.to_lowercase().contains(context.query_lower));
    keep.then(|| GrantTreeNode {
        group: group.clone(),
        path,
        depth,
        children,
        hosts: hosts.into_iter().map(|host| host.record).collect(),
        total_hosts,
        overridden_hosts,
        exposed_hosts,
    })
}

fn group_order(left: &ProfileGroup, right: &ProfileGroup) -> Ordering {
    left.name
        .to_lowercase()
        .cmp(&right.name.to_lowercase())
        .then_with(|| left.id.cmp(&right.id))
}

fn host_order(left: &ScopedHost, right: &ScopedHost) -> Ordering {
    left.record
        .summary
        .name
        .to_lowercase()
        .cmp(&right.record.summary.name.to_lowercase())
        .then_with(|| left.record.summary.id.cmp(&right.record.summary.id))
}

/// The interaction state of the grants tree.
#[derive(Default)]
pub(crate) struct GrantsUiState {
    /// The search field's text.
    pub(crate) query: String,
    /// The active grant-kind filter.
    pub(crate) filter: GrantsFilter,
    /// Group and section keys that are currently collapsed.
    pub(crate) collapsed: HashSet<String>,
    /// Whether the auto-collapse choice for the first load was applied.
    pub(crate) collapsed_initialized: bool,
    /// Host ids ticked for a batch action.
    pub(crate) selected_host_ids: HashSet<String>,
    /// The level menu currently open, if any.
    pub(crate) open_level_menu: Option<GrantLevelMenuTarget>,
}

impl GrantsUiState {
    /// Applies the one-time auto-collapse on the first load with many hosts.
    pub(crate) fn init_collapsed_for_load(
        &mut self,
        groups: &[ProfileGroup],
        hosts: &[McpHostRecord],
    ) {
        if self.collapsed_initialized {
            return;
        }
        self.collapsed_initialized = true;
        if hosts.len() >= AUTO_COLLAPSE_HOST_THRESHOLD {
            self.collapse_all(groups);
        }
    }

    /// Whether a search query or non-default filter currently narrows the tree.
    pub(crate) fn is_filtering(&self) -> bool {
        !self.query.trim().is_empty() || self.filter != GrantsFilter::All
    }

    /// Whether the collapsed key hides its contents right now.
    pub(crate) fn is_collapsed(&self, key: &str) -> bool {
        !self.is_filtering() && self.collapsed.contains(key)
    }

    /// Flips one key between collapsed and expanded.
    pub(crate) fn toggle_collapsed(&mut self, key: &str) {
        if !self.collapsed.remove(key) {
            self.collapsed.insert(key.to_string());
        }
    }

    /// Expands every group and the ungrouped section.
    pub(crate) fn expand_all(&mut self) {
        self.collapsed.clear();
    }

    /// Collapses every group and the ungrouped section.
    pub(crate) fn collapse_all(&mut self, groups: &[ProfileGroup]) {
        self.collapsed.clear();
        self.collapsed
            .extend(groups.iter().map(|group| group.id.clone()));
        self.collapsed.insert(UNGROUPED_KEY.to_string());
    }

    /// Flips one host's selection.
    pub(crate) fn toggle_host_selected(&mut self, host_id: &str) {
        if !self.selected_host_ids.remove(host_id) {
            self.selected_host_ids.insert(host_id.to_string());
        }
    }

    /// Selects or clears every host id in a group or batch.
    pub(crate) fn set_hosts_selected(&mut self, host_ids: &[String], selected: bool) {
        for host_id in host_ids {
            if selected {
                self.selected_host_ids.insert(host_id.clone());
            } else {
                self.selected_host_ids.remove(host_id);
            }
        }
    }

    /// Clears the whole host selection.
    pub(crate) fn clear_selection(&mut self) {
        self.selected_host_ids.clear();
    }

    /// Drops selected host ids that no longer belong to a loaded host.
    pub(crate) fn prune_selection(&mut self, hosts: &[McpHostRecord]) {
        if self.selected_host_ids.is_empty() {
            return;
        }
        let known: HashSet<&str> = hosts.iter().map(|host| host.summary.id.as_str()).collect();
        self.selected_host_ids
            .retain(|host_id| known.contains(host_id.as_str()));
    }

    /// The tri-state of a group checkbox from its host ids.
    pub(crate) fn group_check_state(&self, host_ids: &[String]) -> GroupCheckState {
        if host_ids.is_empty() {
            return GroupCheckState::Unchecked;
        }
        let selected = host_ids
            .iter()
            .filter(|host_id| self.selected_host_ids.contains(host_id.as_str()))
            .count();
        if selected == 0 {
            GroupCheckState::Unchecked
        } else if selected == host_ids.len() {
            GroupCheckState::Checked
        } else {
            GroupCheckState::Partial
        }
    }

    /// Selects every host in a group, or clears them when all are selected.
    pub(crate) fn toggle_group_selected(&mut self, host_ids: &[String]) {
        let selected = self.group_check_state(host_ids) != GroupCheckState::Checked;
        self.set_hosts_selected(host_ids, selected);
    }

    /// Opens the menu for a target, or closes it when the same target is open.
    pub(crate) fn toggle_level_menu(&mut self, target: GrantLevelMenuTarget) {
        if self.open_level_menu.as_ref() == Some(&target) {
            self.open_level_menu = None;
        } else {
            self.open_level_menu = Some(target);
        }
    }

    /// Closes the menu and reports whether one was open.
    pub(crate) fn close_level_menu(&mut self) -> bool {
        self.open_level_menu.take().is_some()
    }
}

/// Every host id in a node's subtree, parent hosts first.
pub(crate) fn collect_node_host_ids(node: &GrantTreeNode) -> Vec<String> {
    let mut ids = node
        .hosts
        .iter()
        .map(|host| host.summary.id.clone())
        .collect::<Vec<_>>();
    for child in &node.children {
        ids.extend(collect_node_host_ids(child));
    }
    ids
}

/// Every matching host id in a tree, roots first and then ungrouped hosts.
pub(crate) fn collect_tree_host_ids(tree: &GrantTree) -> Vec<String> {
    let mut ids = Vec::new();
    for root in &tree.roots {
        ids.extend(collect_node_host_ids(root));
    }
    ids.extend(tree.ungrouped.iter().map(|host| host.summary.id.clone()));
    ids
}

/// The ids of a group and all groups below it, cycle-safely.
pub(crate) fn collect_group_descendant_ids(
    groups: &[ProfileGroup],
    group_id: &str,
) -> HashSet<String> {
    let mut ids = HashSet::new();
    if !groups.iter().any(|group| group.id == group_id) {
        return ids;
    }
    ids.insert(group_id.to_string());
    let mut pending = vec![group_id.to_string()];
    while let Some(current) = pending.pop() {
        for group in groups {
            if group.parent_id.as_deref() == Some(current.as_str()) && ids.insert(group.id.clone())
            {
                pending.push(group.id.clone());
            }
        }
    }
    ids
}

/// Hosts in a group or its descendants that carry a host-level grant override.
pub(crate) fn hosts_with_overrides_in_group(
    group_id: &str,
    groups: &[ProfileGroup],
    hosts: &[McpHostRecord],
    grants: &McpGrants,
) -> Vec<String> {
    let group_ids = collect_group_descendant_ids(groups, group_id);
    hosts
        .iter()
        .filter(|host| {
            host.group_id
                .as_deref()
                .is_some_and(|id| group_ids.contains(id))
        })
        .filter(|host| grants.hosts.contains_key(&host.summary.id))
        .map(|host| host.summary.id.clone())
        .collect()
}

#[cfg(test)]
#[path = "grants_state_tests.rs"]
mod tests;
