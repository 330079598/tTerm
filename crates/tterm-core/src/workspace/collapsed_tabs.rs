//! Collapsed tab sets, from `src/lib/collapsedTabs.ts`.
//!
//! Collapsing puts the tabs of the bar away without closing their sessions for
//! good: the set keeps a snapshot of each session, the split it showed and the
//! pane that had the focus. The set is stored under `collapsed_tabs` in the app
//! metadata, in the same JSON shape the web client writes, so both clients read
//! back each other's sets.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::js_number::format_f64;
use super::pane_templates::LayoutShape;
use super::tab::{Tab, TabType, is_session_tab};
use super::tab_groups::{TabGroup, get_pane_ids};
use super::tabs_state::reopen::ClosedLayout;
use super::tabs_state::reopen::history::{ClosedTab, closed_entries};

#[cfg(test)]
mod tests;

/// One tab of the bar put away: the sessions of its panes, its split, and the
/// pane that had the focus. Opening it again connects each session anew.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CollapsedGroup {
    /// The group's unique id.
    pub id: String,
    /// The sessions of its panes, in the order of the split.
    pub tabs: Vec<ClosedTab>,
    /// For each of `tabs`, the key its terminal content is kept under, shown again
    /// above its new session; `None` for a terminal that showed nothing.
    pub content_keys: Vec<Option<String>>,
    /// The split the group showed.
    pub shape: LayoutShape,
    /// The pane of `tabs` that had the focus.
    pub active_index: usize,
    /// Whether restoring this group keeps it in the list and keeps its content
    /// for another restore.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
}

/// The tabs of the bar put away by one click, kept until they are opened or
/// deleted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CollapsedSet {
    /// The set's unique id.
    pub id: String,
    /// Milliseconds since the Unix epoch.
    pub collapsed_at: i64,
    /// The tabs of the bar put away, in tab-bar order.
    pub groups: Vec<CollapsedGroup>,
    /// Whether restoring the set keeps it in the list and keeps its content
    /// for another restore.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    /// The user's name for the set, absent when it shows its timestamp title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// When the set was last pinned or renamed, in milliseconds since the Unix
    /// epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<i64>,
}

/// The tabs of the bar that hold a session, the ones collapsing all of them
/// puts away.
pub fn collapsible_group_ids(tabs: &[Tab], groups: &[TabGroup]) -> Vec<String> {
    let sessions = tabs
        .iter()
        .filter(|tab| is_session_tab(tab))
        .map(|tab| tab.id.as_str())
        .collect::<HashSet<_>>();
    groups
        .iter()
        .filter(|group| {
            get_pane_ids(&group.root)
                .iter()
                .any(|id| sessions.contains(id.as_str()))
        })
        .map(|group| group.id.clone())
        .collect()
}

/// The set that putting away the tabs of the bar `group_ids` makes, or `None`
/// when none of them holds a session.
///
/// Pages and remote files in their splits are not kept, as closing a tab does
/// not keep them either.
pub fn collapsed_set_of(
    tabs: &[Tab],
    groups: &[TabGroup],
    group_ids: &[String],
    now: i64,
    mut create_id: impl FnMut() -> String,
    mut keep_content: impl FnMut(&str) -> Option<String>,
) -> Option<CollapsedSet> {
    let wanted = group_ids.iter().map(String::as_str).collect::<HashSet<_>>();
    let by_id = tabs
        .iter()
        .map(|tab| (tab.id.as_str(), tab))
        .collect::<HashMap<_, _>>();
    let collapsed = groups
        .iter()
        .filter(|group| wanted.contains(group.id.as_str()))
        .filter_map(|group| {
            let pane_ids = get_pane_ids(&group.root);
            let entry = closed_entries(tabs, std::slice::from_ref(group), &pane_ids)
                .into_iter()
                .next()?;
            let ClosedLayout::Group {
                ref shape,
                active_index,
                ..
            } = entry.layout
            else {
                return None;
            };
            if entry.tabs.is_empty() {
                return None;
            }
            // The entry keeps the sessions in the order of the split, pages left out.
            let content_keys = pane_ids
                .iter()
                .filter(|id| {
                    by_id
                        .get(id.as_str())
                        .is_some_and(|tab| is_session_tab(tab))
                })
                .map(|id| keep_content(id))
                .collect();
            let active_index = clamp_active_index(active_index, entry.tabs.len());
            Some(CollapsedGroup {
                id: create_id(),
                tabs: entry.tabs,
                content_keys,
                shape: shape.clone(),
                active_index,
                pinned: false,
            })
        })
        .collect::<Vec<_>>();
    if collapsed.is_empty() {
        return None;
    }
    Some(CollapsedSet {
        id: create_id(),
        collapsed_at: now,
        groups: collapsed,
        pinned: false,
        name: None,
        updated_at: None,
    })
}

/// Where a collapsed tab of the bar goes when it opens again: at the end of the
/// bar.
pub fn collapsed_group_layout(group: &CollapsedGroup) -> ClosedLayout {
    ClosedLayout::Group {
        shape: group.shape.clone(),
        active_index: i64::try_from(group.active_index).unwrap_or(i64::MAX),
        index: i64::MAX,
    }
}

/// The sets with `set` added, the newest first as the panel lists them.
///
/// Pinned sets stay ahead of unpinned ones: a new pinned set lands first in
/// the pinned section and a new unpinned one lands first in the unpinned
/// section.
pub fn add_collapsed_set(sets: &[CollapsedSet], set: CollapsedSet) -> Vec<CollapsedSet> {
    let (mut pinned, mut unpinned): (Vec<_>, Vec<_>) =
        sets.iter().cloned().partition(|set| set.pinned);
    if set.pinned {
        pinned.insert(0, set);
    } else {
        unpinned.insert(0, set);
    }
    pinned.extend(unpinned);
    pinned
}

/// Orders sets with the pinned ones first, keeping the relative order inside
/// each section.
pub fn sort_collapsed_sets(sets: Vec<CollapsedSet>) -> Vec<CollapsedSet> {
    let (mut pinned, unpinned): (Vec<_>, Vec<_>) = sets.into_iter().partition(|set| set.pinned);
    pinned.extend(unpinned);
    pinned
}

/// Toggles whether the set `set_id` is pinned and records the change time.
pub fn toggle_pin_collapsed_set(
    sets: &[CollapsedSet],
    set_id: &str,
    now: i64,
) -> Vec<CollapsedSet> {
    let toggled = sets
        .iter()
        .map(|set| {
            if set.id != set_id {
                return set.clone();
            }
            let mut next = set.clone();
            next.pinned = !next.pinned;
            for group in &mut next.groups {
                group.pinned = false;
            }
            next.updated_at = Some(now);
            next
        })
        .collect::<Vec<_>>();
    sort_collapsed_sets(toggled)
}

/// Whether one group of the set stays listed when it is restored.
pub fn is_group_pinned(set: &CollapsedSet, group: &CollapsedGroup) -> bool {
    set.pinned || group.pinned
}

/// Whether any set or group is pinned and would survive Clear All.
pub fn has_pinned_collapsed_items(sets: &[CollapsedSet]) -> bool {
    sets.iter()
        .any(|set| set.pinned || set.groups.iter().any(|group| group.pinned))
}

/// Counts the groups across all sets.
pub fn count_collapsed_groups(sets: &[CollapsedSet]) -> usize {
    sets.iter().map(|set| set.groups.len()).sum()
}

/// Counts the groups that stay listed when restored.
pub fn count_pinned_collapsed_groups(sets: &[CollapsedSet]) -> usize {
    sets.iter()
        .flat_map(|set| {
            set.groups
                .iter()
                .map(move |group| is_group_pinned(set, group))
        })
        .filter(|pinned| *pinned)
        .count()
}

/// Toggles whether one group of the set `set_id` is pinned.
///
/// Unpinning one group of a pinned set splits the pin onto its remaining
/// siblings, so the set becomes pinned per group instead of as a whole.
pub fn toggle_pin_collapsed_group(
    sets: &[CollapsedSet],
    set_id: &str,
    group_id: &str,
    now: i64,
) -> Vec<CollapsedSet> {
    let toggled = sets
        .iter()
        .map(|set| {
            if set.id != set_id {
                return set.clone();
            }
            let mut next = set.clone();
            if set.pinned {
                next.pinned = false;
                for group in &mut next.groups {
                    group.pinned = group.id != group_id;
                }
            } else {
                for group in &mut next.groups {
                    if group.id == group_id {
                        group.pinned = !group.pinned;
                    }
                }
            }
            next.updated_at = Some(now);
            next
        })
        .collect::<Vec<_>>();
    sort_collapsed_sets(toggled)
}

/// Renames the set `set_id`, clearing the name when it is blank or absent.
pub fn rename_collapsed_set(
    sets: &[CollapsedSet],
    set_id: &str,
    name: Option<&str>,
    now: i64,
) -> Vec<CollapsedSet> {
    let normalized = name
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned);
    sets.iter()
        .map(|set| {
            if set.id != set_id {
                return set.clone();
            }
            let mut next = set.clone();
            next.name = normalized.clone();
            next.updated_at = Some(now);
            next
        })
        .collect()
}

/// The sets without the unpinned items, keeping pinned sets whole and pinned
/// groups inside unpinned sets. A set that loses groups records `now`.
pub fn clear_unpinned_collapsed_sets(sets: &[CollapsedSet], now: i64) -> Vec<CollapsedSet> {
    sets.iter()
        .filter_map(|set| {
            if set.pinned {
                return Some(set.clone());
            }
            let groups = set
                .groups
                .iter()
                .filter(|group| group.pinned)
                .cloned()
                .collect::<Vec<_>>();
            if groups.is_empty() {
                return None;
            }
            let mut next = set.clone();
            if groups.len() != set.groups.len() {
                next.updated_at = Some(now);
            }
            next.groups = groups;
            Some(next)
        })
        .collect()
}

/// Whether any set or group is unpinned and would be dropped by Clear All.
pub fn has_unpinned_collapsed_sets(sets: &[CollapsedSet]) -> bool {
    sets.iter()
        .any(|set| !set.pinned && set.groups.iter().any(|group| !group.pinned))
}

/// The sets filtered to their pinned items, keeping pinned sets whole and only
/// pinned groups of unpinned sets.
pub fn filter_pinned_collapsed_sets(sets: &[CollapsedSet]) -> Vec<CollapsedSet> {
    sets.iter()
        .filter_map(|set| {
            if set.pinned {
                return Some(set.clone());
            }
            let groups = set
                .groups
                .iter()
                .filter(|group| group.pinned)
                .cloned()
                .collect::<Vec<_>>();
            if groups.is_empty() {
                return None;
            }
            let mut next = set.clone();
            next.groups = groups;
            Some(next)
        })
        .collect()
}

/// The sets filtered to items matching `query` (case-insensitive substring).
///
/// Matching a set's own name keeps the whole set; otherwise only the groups
/// whose tab titles or destinations contain the query are kept. A blank
/// query returns every set unchanged.
pub fn filter_collapsed_sets_by_query(sets: &[CollapsedSet], query: &str) -> Vec<CollapsedSet> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return sets.to_vec();
    }
    sets.iter()
        .filter_map(|set| {
            if set
                .name
                .as_deref()
                .is_some_and(|name| name.to_lowercase().contains(&needle))
            {
                return Some(set.clone());
            }
            let groups = set
                .groups
                .iter()
                .filter(|group| {
                    group.tabs.iter().any(|tab| {
                        tab.title().to_lowercase().contains(&needle)
                            || tab_detail(tab)
                                .is_some_and(|detail| detail.to_lowercase().contains(&needle))
                    })
                })
                .cloned()
                .collect::<Vec<_>>();
            if groups.is_empty() {
                return None;
            }
            let mut next = set.clone();
            next.groups = groups;
            Some(next)
        })
        .collect()
}

/// When a set changed last, falling back to when it was collapsed.
pub fn effective_updated_at(set: &CollapsedSet) -> i64 {
    set.updated_at.unwrap_or(set.collapsed_at)
}

/// The sets without the set `set_id`.
pub fn remove_collapsed_set(sets: &[CollapsedSet], set_id: &str) -> Vec<CollapsedSet> {
    sets.iter()
        .filter(|set| set.id != set_id)
        .cloned()
        .collect()
}

/// The sets without one tab of the bar; a set left empty goes too.
pub fn remove_collapsed_group(
    sets: &[CollapsedSet],
    set_id: &str,
    group_id: &str,
    now: i64,
) -> Vec<CollapsedSet> {
    remove_collapsed_groups(sets, set_id, &[group_id.to_owned()], now)
}

/// The sets without the groups of `set_id` named in `group_ids`; a set left
/// empty goes too. A set that loses groups records `now`, so a concurrent
/// edit on another device does not bring the removed groups back.
pub fn remove_collapsed_groups(
    sets: &[CollapsedSet],
    set_id: &str,
    group_ids: &[String],
    now: i64,
) -> Vec<CollapsedSet> {
    sets.iter()
        .filter_map(|set| {
            if set.id != set_id {
                return Some(set.clone());
            }
            let groups = set
                .groups
                .iter()
                .filter(|group| !group_ids.contains(&group.id))
                .cloned()
                .collect::<Vec<_>>();
            if groups.is_empty() {
                return None;
            }
            let mut kept = set.clone();
            if groups.len() != set.groups.len() {
                kept.updated_at = Some(now);
            }
            kept.groups = groups;
            Some(kept)
        })
        .collect()
}

/// The sets read back from storage, leaving out whatever no longer makes sense.
pub fn parse_collapsed_sets(value: &Value) -> Vec<CollapsedSet> {
    let Some(entries) = value.as_array() else {
        return Vec::new();
    };
    sort_collapsed_sets(
        entries
            .iter()
            .filter_map(parse_set)
            .filter(|set| !set.groups.is_empty())
            .collect(),
    )
}

/// Counts the sessions across all sets, including split panes.
pub fn count_collapsed_tabs(sets: &[CollapsedSet]) -> usize {
    sets.iter()
        .flat_map(|set| set.groups.iter())
        .map(|group| group.tabs.len())
        .sum()
}

/// The keys of the terminal content the groups still refer to.
pub fn content_keys_of(groups: &[CollapsedGroup]) -> Vec<String> {
    groups
        .iter()
        .flat_map(|group| group.content_keys.iter())
        .filter_map(|key| key.clone())
        .collect()
}

/// What a collapsed tab reached: the host of a connection, the directory of a
/// local shell.
pub fn tab_detail(tab: &ClosedTab) -> Option<String> {
    let Some(Value::Object(connection)) = tab.field("connection") else {
        return None;
    };
    if tab.tab_type() == Some(TabType::Ssh)
        && let Some(host) = connection.get("host").and_then(Value::as_str)
        && !host.is_empty()
    {
        let host = match port_of(connection) {
            Some(port) => format!("{host}:{port}"),
            None => host.to_owned(),
        };
        return Some(match connection.get("username").and_then(Value::as_str) {
            Some(username) if !username.is_empty() => format!("{username}@{host}"),
            _ => host,
        });
    }
    connection
        .get("cwd")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|cwd| !cwd.is_empty())
        .map(str::to_owned)
}

/// The port shown beside a host, left out for the default SSH port.
fn port_of(connection: &Map<String, Value>) -> Option<String> {
    let port = connection.get("port")?;
    match port {
        Value::Number(number) => {
            let port = number.as_f64()?;
            if port == 0.0 || port == 22.0 {
                return None;
            }
            Some(format_f64(port))
        }
        // Unsaved tabs keep whatever the client wrote, including a port as text.
        Value::String(port) if !port.is_empty() && port != "22" => Some(port.clone()),
        _ => None,
    }
}

/// A saved focus inside the panes the group kept.
fn clamp_active_index(index: i64, panes: usize) -> usize {
    let index = usize::try_from(index).unwrap_or(0);
    index.min(panes.saturating_sub(1))
}

/// The set a stored entry holds, or `None` when its id or timestamp is missing.
fn parse_set(entry: &Value) -> Option<CollapsedSet> {
    let id = entry.get("id")?.as_str()?.to_owned();
    let collapsed_at = entry.get("collapsedAt")?.as_f64()? as i64;
    let groups = entry
        .get("groups")?
        .as_array()?
        .iter()
        .filter_map(parse_group)
        .collect::<Vec<_>>();
    let pinned = entry
        .get("pinned")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let name = entry
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned);
    let updated_at = entry
        .get("updatedAt")
        .and_then(Value::as_f64)
        .map(|value| value as i64);
    Some(CollapsedSet {
        id,
        collapsed_at,
        groups,
        pinned,
        name,
        updated_at,
    })
}

/// A saved tab of the bar, kept only when its split still has a pane for each
/// of its sessions, so opening it can lay them out as they were.
fn parse_group(value: &Value) -> Option<CollapsedGroup> {
    let id = value.get("id")?.as_str()?.to_owned();
    let saved_tabs = value.get("tabs")?.as_array()?;
    let shape = read_shape(value.get("shape")?)?;
    let tabs = saved_tabs
        .iter()
        .filter(|tab| is_session_record(tab))
        .map(|tab| ClosedTab::from_map(tab.as_object().cloned().unwrap_or_default()))
        .collect::<Vec<_>>();
    if tabs.is_empty() || tabs.len() != count_panes(&shape) {
        return None;
    }
    let keys = value.get("contentKeys").and_then(Value::as_array);
    let content_keys = (0..tabs.len())
        .map(|index| {
            keys.and_then(|keys| keys.get(index))
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .collect();
    let active_index = parse_active_index(value.get("activeIndex"), tabs.len());
    let pinned = value
        .get("pinned")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Some(CollapsedGroup {
        id,
        tabs,
        content_keys,
        shape,
        active_index,
        pinned,
    })
}

/// The saved focus, in range and whole, or the first pane.
fn parse_active_index(value: Option<&Value>, panes: usize) -> usize {
    let Some(index) = value
        .and_then(Value::as_f64)
        .filter(|index| *index < panes as f64)
    else {
        return 0;
    };
    index.floor().max(0.0) as usize
}

/// Whether a saved tab is an object naming one of the session kinds.
fn is_session_record(value: &Value) -> bool {
    serde_json::from_value::<TabType>(value.get("type").cloned().unwrap_or(Value::Null)).is_ok_and(
        |tab_type| {
            matches!(
                tab_type,
                TabType::Terminal
                    | TabType::Ssh
                    | TabType::Serial
                    | TabType::Telnet
                    | TabType::RawTcp
            )
        },
    )
}

/// A saved split, read only when every pane and share of it makes sense.
fn read_shape(value: &Value) -> Option<LayoutShape> {
    match value.get("type")?.as_str()? {
        "pane" => Some(LayoutShape::Pane),
        "split" => {
            let orientation = serde_json::from_value(value.get("orientation")?.clone()).ok()?;
            let children = value.get("children")?.as_array()?;
            if children.is_empty() {
                return None;
            }
            let children = children
                .iter()
                .map(read_shape)
                .collect::<Option<Vec<_>>>()?;
            let sizes = value
                .get("sizes")?
                .as_array()?
                .iter()
                .map(Value::as_f64)
                .collect::<Option<Vec<_>>>()?;
            Some(LayoutShape::Split {
                orientation,
                children,
                sizes,
            })
        }
        _ => None,
    }
}

/// How many panes a saved split holds.
fn count_panes(shape: &LayoutShape) -> usize {
    match shape {
        LayoutShape::Pane => 1,
        LayoutShape::Split { children, .. } => children.iter().map(count_panes).sum(),
    }
}
