//! Collapsed tabs as two sync collections, pinned sets and recent sets.
//!
//! A set carries scrollback keys and agent resume state that belong to the
//! device it was collapsed on. Those fields stay local: the synced record
//! strips them and the merge restores the ones this device already had for the
//! same set and group. Local home directories are written as `~`, so another
//! machine can open the same folder under its own home.

pub(crate) mod handoff;
mod paths;
mod reconcile;

use std::collections::{BTreeMap, HashMap};

use rusqlite::{Connection, Transaction};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::session_restore::collapsed::{read_sets_from_db, write_sets_to_db};
use crate::sync::collapsed_tabs::paths::expand_cwd_from_sync;
use crate::sync::collapsed_tabs::paths::normalize_cwd_for_sync as normalize_cwd;
use crate::sync::collapsed_tabs::reconcile::{Slice, SliceKind, reconcile};
use crate::sync::document::Collections;
use crate::sync::merge::{Collection, SyncRecord};
use crate::workspace::collapsed_tabs::{
    CollapsedGroup, CollapsedSet, effective_updated_at, parse_collapsed_sets,
};
use crate::workspace::tabs_state::reopen::history::ClosedTab;

#[cfg(test)]
mod tests;

pub const COLLAPSED_TABS_PINNED: &str = "collapsedTabsPinned";
pub const COLLAPSED_TABS_RECENT: &str = "collapsedTabsRecent";

/// The synced field that keeps the tab-bar order of a set split in slices.
const GROUP_ORDER: &str = "groupOrder";

/// Which collapsed sets this device keeps equal with other devices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CollapsedTabsSyncScope {
    #[default]
    Pinned,
    All,
}

/// Whether `name` is one of the two collapsed-tabs sync collections.
pub fn is_collapsed_tabs_category(name: &str) -> bool {
    name == COLLAPSED_TABS_PINNED || name == COLLAPSED_TABS_RECENT
}

/// `cwd` with this device's home directory replaced by `~`.
pub fn normalize_cwd_for_sync(cwd: &str, home: Option<&str>) -> String {
    normalize_cwd(cwd, home)
}

/// The home directory this device expands `~` to, when it can be found.
pub(crate) fn current_home_dir() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        if let Ok(userprofile) = std::env::var("USERPROFILE") {
            let userprofile = userprofile.trim();
            if !userprofile.is_empty() {
                return Some(userprofile.to_string());
            }
        }
        if let (Ok(home_drive), Ok(home_path)) =
            (std::env::var("HOMEDRIVE"), std::env::var("HOMEPATH"))
        {
            let home_drive = home_drive.trim();
            let home_path = home_path.trim();
            if !home_drive.is_empty() && !home_path.is_empty() {
                return Some(format!("{home_drive}{home_path}"));
            }
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let home = home.trim();
        if !home.is_empty() {
            return Some(home.to_string());
        }
    }
    dirs::home_dir()
        .and_then(|path| path.to_str().map(str::to_string))
        .filter(|home| !home.trim().is_empty())
}

/// The pinned or recent sets as a sync collection.
///
/// A pinned collection carries whole pinned sets and only the pinned groups of
/// unpinned sets; the recent collection carries only unpinned groups of
/// unpinned sets.
pub(crate) fn collect(connection: &Connection, pinned: bool) -> Result<Collection, String> {
    let home = current_home_dir();
    read_sets_from_db(connection)?
        .into_iter()
        .filter_map(|set| {
            let order = group_ids(&set);
            collect_slice(set, pinned).map(|slice| (slice, order))
        })
        .map(|(set, order)| {
            let id = set.id.clone();
            let updated_at = Some(effective_updated_at(&set));
            let data = set_to_synced_value(&set, home.as_deref(), &order)?;
            Ok((id, SyncRecord::new(data, updated_at)))
        })
        .collect()
}

fn group_ids(set: &CollapsedSet) -> Vec<String> {
    set.groups.iter().map(|group| group.id.clone()).collect()
}

/// The part of one stored set that belongs to the pinned or recent collection.
fn collect_slice(mut set: CollapsedSet, pinned: bool) -> Option<CollapsedSet> {
    if pinned {
        if set.pinned {
            return Some(set);
        }
        set.groups.retain(|group| group.pinned);
    } else {
        if set.pinned {
            return None;
        }
        set.groups.retain(|group| !group.pinned);
    }
    (!set.groups.is_empty()).then_some(set)
}

/// Validates a synced set and returns its safe, canonical representation.
pub(crate) fn normalize(value: &Value) -> Result<Value, String> {
    let parsed = parse_collapsed_sets(&Value::Array(vec![value.clone()]));
    let set = parsed
        .into_iter()
        .next()
        .ok_or_else(|| "Synced collapsed tab set is invalid.".to_string())?;
    let order = read_order(value);
    set_to_synced_value(&set, current_home_dir().as_deref(), &order)
}

fn read_order(value: &Value) -> Vec<String> {
    value
        .get(GROUP_ORDER)
        .and_then(Value::as_array)
        .map(|ids| {
            ids.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// Writes the merged pinned and recent sets locally, preserving the scrollback
/// keys and agent resume state this device kept for the groups that stayed.
pub(crate) fn apply(
    transaction: &Transaction<'_>,
    collections: &Collections,
    categories: &[&str],
) -> Result<Vec<CollapsedSet>, String> {
    let existing = read_sets_from_db(transaction)?;
    let sync_pinned = categories.contains(&COLLAPSED_TABS_PINNED);
    let sync_recent = categories.contains(&COLLAPSED_TABS_RECENT);
    if !sync_pinned && !sync_recent {
        return Ok(existing);
    }
    let local_groups = existing
        .iter()
        .flat_map(|set| {
            set.groups
                .iter()
                .map(move |group| ((set.id.clone(), group.id.clone()), group.clone()))
        })
        .collect::<HashMap<_, _>>();
    let local_orders = existing
        .iter()
        .map(|set| (set.id.clone(), group_ids(set)))
        .collect::<HashMap<_, _>>();

    let mut by_id: BTreeMap<String, Vec<Slice>> = BTreeMap::new();
    for set in &existing {
        for kept in retained_local_slices(set, sync_pinned, sync_recent) {
            by_id.entry(kept.set.id.clone()).or_default().push(kept);
        }
    }
    for (category, pinned, active) in [
        (COLLAPSED_TABS_PINNED, true, sync_pinned),
        (COLLAPSED_TABS_RECENT, false, sync_recent),
    ] {
        if !active {
            continue;
        }
        if let Some(collection) = collections.get(category) {
            for (id, record) in collection {
                by_id
                    .entry(id.clone())
                    .or_default()
                    .push(parse_record(id, record, pinned)?);
            }
        }
    }
    if sync_pinned && !sync_recent {
        for demoted in demoted_slices(&existing, collections)? {
            by_id
                .entry(demoted.set.id.clone())
                .or_default()
                .push(demoted);
        }
    }

    let home = current_home_dir();
    let mut sets = Vec::with_capacity(by_id.len());
    for (id, slices) in by_id {
        let local_order = local_orders.get(&id).map(Vec::as_slice).unwrap_or(&[]);
        if let Some(mut set) = reconcile(&slices, local_order) {
            for group in &mut set.groups {
                let local = local_groups.get(&(set.id.clone(), group.id.clone()));
                restore_local_fields(group, local, home.as_deref());
            }
            sets.push(set);
        }
    }
    sets.sort_by(|left, right| {
        right
            .pinned
            .cmp(&left.pinned)
            .then_with(|| right.collapsed_at.cmp(&left.collapsed_at))
            .then_with(|| left.id.cmp(&right.id))
    });
    write_sets_to_db(transaction, &sets)?;
    Ok(sets)
}

/// Puts back what only this device keeps for a group it already had.
fn restore_local_fields(
    group: &mut CollapsedGroup,
    local: Option<&CollapsedGroup>,
    home: Option<&str>,
) {
    let same_tabs = local.filter(|local| local.tabs.len() == group.tabs.len());
    group.content_keys = same_tabs
        .map(|local| local.content_keys.clone())
        .filter(|keys| keys.len() == group.tabs.len())
        .unwrap_or_else(|| vec![None; group.tabs.len()]);
    for (index, tab) in group.tabs.iter_mut().enumerate() {
        let local_tab = same_tabs.and_then(|local| local.tabs.get(index));
        restore_tab_fields(tab, local_tab, home);
    }
}

fn restore_tab_fields(tab: &mut ClosedTab, local: Option<&ClosedTab>, home: Option<&str>) {
    let local_connection = local.and_then(ClosedTab::connection).cloned();
    let Some(connection) = tab.connection_mut() else {
        return;
    };
    if let Some(local_connection) = &local_connection
        && same_session(local_connection, connection)
        && let Some(resume) = local_connection.get("agentResume")
    {
        connection.insert("agentResume".to_string(), resume.clone());
    }
    let Some(Value::String(cwd)) = connection.get("cwd").cloned() else {
        return;
    };
    let local_cwd = local_connection
        .as_ref()
        .and_then(|local| local.get("cwd"))
        .and_then(Value::as_str)
        .filter(|local| normalize_cwd(local, home) == normalize_cwd(&cwd, home));
    let restored = match local_cwd {
        Some(local) => local.to_string(),
        None => expand_cwd_from_sync(&cwd, home),
    };
    connection.insert("cwd".to_string(), Value::String(restored));
}

/// Whether two connection snapshots describe the same session target.
fn same_session(
    local: &serde_json::Map<String, Value>,
    synced: &serde_json::Map<String, Value>,
) -> bool {
    ["type", "host", "port", "username"]
        .iter()
        .all(|key| local.get(*key) == synced.get(*key))
}

/// The local slices of one set that stay when only part of the collections is
/// synced.
fn retained_local_slices(set: &CollapsedSet, sync_pinned: bool, sync_recent: bool) -> Vec<Slice> {
    let order = group_ids(set);
    let mut kept = Vec::new();
    if !sync_pinned {
        if set.pinned {
            kept.push(local_slice(set.clone(), SliceKind::WholePinned, &order));
        } else {
            let groups = set
                .groups
                .iter()
                .filter(|group| group.pinned)
                .cloned()
                .collect::<Vec<_>>();
            if !groups.is_empty() {
                let mut next = set.clone();
                next.groups = groups;
                kept.push(local_slice(next, SliceKind::PinnedGroups, &order));
            }
        }
    }
    if !sync_recent && !set.pinned {
        let groups = set
            .groups
            .iter()
            .filter(|group| !group.pinned)
            .cloned()
            .collect::<Vec<_>>();
        if !groups.is_empty() {
            let mut next = set.clone();
            next.groups = groups;
            kept.push(local_slice(next, SliceKind::UnpinnedGroups, &order));
        }
    }
    kept
}

fn local_slice(set: CollapsedSet, kind: SliceKind, order: &[String]) -> Slice {
    Slice {
        set,
        kind,
        order: order.to_vec(),
        local_only: true,
    }
}

/// Local pinned items another device unpinned, kept here as unpinned.
///
/// A pinned-only device does not sync the recent collection, but an unpin
/// leaves the item there. Without this the item would look deleted.
fn demoted_slices(
    existing: &[CollapsedSet],
    collections: &Collections,
) -> Result<Vec<Slice>, String> {
    let Some(recent) = collections.get(COLLAPSED_TABS_RECENT) else {
        return Ok(Vec::new());
    };
    let pinned = collections.get(COLLAPSED_TABS_PINNED);
    let mut demoted = Vec::new();
    for set in existing {
        let Some(record) = recent.get(&set.id) else {
            continue;
        };
        let unpinned = parse_record(&set.id, record, false)?;
        if effective_updated_at(&unpinned.set) < effective_updated_at(set) {
            continue;
        }
        let still_pinned = match pinned.and_then(|pinned| pinned.get(&set.id)) {
            Some(record) => group_ids(&parse_record(&set.id, record, true)?.set),
            None => Vec::new(),
        };
        let groups = unpinned
            .set
            .groups
            .iter()
            .filter(|group| {
                !still_pinned.contains(&group.id)
                    && set
                        .groups
                        .iter()
                        .any(|local| local.id == group.id && (set.pinned || local.pinned))
            })
            .cloned()
            .collect::<Vec<_>>();
        if groups.is_empty() {
            continue;
        }
        let mut next = unpinned;
        next.set.groups = groups;
        next.local_only = true;
        demoted.push(next);
    }
    Ok(demoted)
}

fn parse_record(
    id: &str,
    record: &SyncRecord,
    from_pinned_collection: bool,
) -> Result<Slice, String> {
    let mut value = record.data.clone();
    if let Some(fields) = value.as_object_mut() {
        fields.insert("id".to_string(), Value::String(id.to_string()));
    }
    let order = read_order(&value);
    let mut sets = parse_collapsed_sets(&Value::Array(vec![value]));
    let mut set = sets
        .pop()
        .ok_or_else(|| format!("Synced collapsed tab set '{id}' is invalid."))?;
    set.id = id.to_string();
    let kind = if from_pinned_collection {
        if set.pinned || !set.groups.iter().any(|group| group.pinned) {
            set.pinned = true;
            for group in &mut set.groups {
                group.pinned = false;
            }
            SliceKind::WholePinned
        } else {
            SliceKind::PinnedGroups
        }
    } else {
        set.pinned = false;
        for group in &mut set.groups {
            group.pinned = false;
        }
        SliceKind::UnpinnedGroups
    };
    set.updated_at = record.updated_at;
    Ok(Slice {
        set,
        kind,
        order,
        local_only: false,
    })
}

fn set_to_synced_value(
    set: &CollapsedSet,
    home: Option<&str>,
    order: &[String],
) -> Result<Value, String> {
    let mut value = serde_json::to_value(set)
        .map_err(|error| format!("Failed to encode collapsed tabs: {error}"))?;
    let Some(fields) = value.as_object_mut() else {
        return Err("Collapsed tabs are not an object.".to_string());
    };
    fields.remove("updatedAt");
    if !order.is_empty() {
        fields.insert(
            GROUP_ORDER.to_string(),
            Value::Array(order.iter().cloned().map(Value::String).collect()),
        );
    }
    if let Some(Value::Array(groups)) = fields.get_mut("groups") {
        for group in groups {
            let Some(group) = group.as_object_mut() else {
                continue;
            };
            let tab_count = {
                let Some(tabs) = group.get_mut("tabs").and_then(Value::as_array_mut) else {
                    continue;
                };
                let tab_count = tabs.len();
                for tab in tabs.iter_mut() {
                    *tab = crate::session_restore::sanitize_session_tab(std::mem::take(tab));
                    strip_tab_local_fields(tab, home);
                }
                tab_count
            };
            group.insert(
                "contentKeys".to_string(),
                Value::Array(vec![Value::Null; tab_count]),
            );
        }
    }
    Ok(value)
}

fn strip_tab_local_fields(tab: &mut Value, home: Option<&str>) {
    let Some(fields) = tab.as_object_mut() else {
        return;
    };
    let Some(Value::Object(connection)) = fields.get_mut("connection") else {
        return;
    };
    connection.remove("agentResume");
    if let Some(Value::String(cwd)) = connection.get("cwd").cloned() {
        let normalized = normalize_cwd(&cwd, home);
        connection.insert("cwd".to_string(), Value::String(normalized));
    }
}
