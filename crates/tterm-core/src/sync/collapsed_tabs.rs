//! Collapsed tabs as two sync collections, pinned sets and recent sets.
//!
//! A set carries scrollback keys and agent resume state that belong to the
//! device it was collapsed on. Those fields stay local: the synced record
//! strips them and the merge restores the keys this device already had for the
//! same set and group. Local home directories are written as `~`, so another
//! machine can open the same folder under its own home.

use std::collections::{BTreeMap, HashMap};

use rusqlite::{Connection, Transaction};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::session_restore::collapsed::{read_sets_from_db, write_sets_to_db};
use crate::sync::document::Collections;
use crate::sync::merge::{Collection, SyncRecord};
use crate::workspace::collapsed_tabs::{CollapsedSet, effective_updated_at, parse_collapsed_sets};

pub const COLLAPSED_TABS_PINNED: &str = "collapsedTabsPinned";
pub const COLLAPSED_TABS_RECENT: &str = "collapsedTabsRecent";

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

/// `cwd` with this device's home directory replaced by `~`.
///
/// Paths outside the home directory, and paths that only share a prefix that
/// is not followed by a separator, stay unchanged.
pub fn normalize_cwd_for_sync(cwd: &str, home: Option<&str>) -> String {
    let Some(home) = home.map(str::trim).filter(|home| !home.is_empty()) else {
        return cwd.to_string();
    };
    let home = home.trim_end_matches(['/', '\\']);
    if home.is_empty() {
        return cwd.to_string();
    }
    if path_equals(cwd, home) {
        return "~".to_string();
    }
    let Some(prefix) = path_prefix(cwd, home) else {
        return cwd.to_string();
    };
    let tail = &cwd[prefix.len()..];
    let Some(rest) = tail.strip_prefix('/').or_else(|| tail.strip_prefix('\\')) else {
        return cwd.to_string();
    };
    format!("~/{}", rest.replace('\\', "/"))
}

fn path_equals(left: &str, right: &str) -> bool {
    if cfg!(windows) {
        left.eq_ignore_ascii_case(right)
    } else {
        left == right
    }
}

fn path_prefix<'a>(path: &'a str, home: &str) -> Option<&'a str> {
    if path.len() < home.len() || !path.is_char_boundary(home.len()) {
        return None;
    }
    let prefix = &path[..home.len()];
    let matches = if cfg!(windows) {
        prefix.eq_ignore_ascii_case(home)
    } else {
        prefix == home
    };
    matches.then_some(prefix)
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
        .filter_map(|set| collect_slice(set, pinned))
        .map(|set| {
            let id = set.id.clone();
            let updated_at = Some(effective_updated_at(&set));
            let data = set_to_synced_value(&set, home.as_deref())?;
            Ok((id, SyncRecord::new(data, updated_at)))
        })
        .collect()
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
    set_to_synced_value(&set, current_home_dir().as_deref())
}

/// Writes the merged pinned and recent sets locally, preserving the scrollback
/// keys this device kept for the groups that stayed.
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
    let local_content_keys = existing
        .iter()
        .flat_map(|set| {
            set.groups.iter().map(move |group| {
                (
                    (set.id.clone(), group.id.clone()),
                    group.content_keys.clone(),
                )
            })
        })
        .collect::<HashMap<_, _>>();
    let mut by_id = BTreeMap::new();
    for set in existing {
        for kept in retained_local_slices(set, sync_pinned, sync_recent) {
            insert_set(&mut by_id, kept);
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
                insert_set(&mut by_id, parse_record(id, record, pinned)?);
            }
        }
    }
    let mut sets = by_id.into_values().collect::<Vec<_>>();
    for set in &mut sets {
        for group in &mut set.groups {
            group.content_keys = local_content_keys
                .get(&(set.id.clone(), group.id.clone()))
                .filter(|keys| keys.len() == group.tabs.len())
                .cloned()
                .unwrap_or_else(|| vec![None; group.tabs.len()]);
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

/// The local slices of one set that stay when only part of the collections is
/// synced.
fn retained_local_slices(
    set: CollapsedSet,
    sync_pinned: bool,
    sync_recent: bool,
) -> Vec<CollapsedSet> {
    let mut kept = Vec::new();
    if !sync_pinned {
        if set.pinned {
            kept.push(set.clone());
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
                kept.push(next);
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
            let mut next = set;
            next.groups = groups;
            kept.push(next);
        }
    }
    kept
}

fn insert_set(sets: &mut BTreeMap<String, CollapsedSet>, incoming: CollapsedSet) {
    let id = incoming.id.clone();
    let merged = match sets.remove(&id) {
        Some(existing) => merge_sets(existing, incoming),
        None => incoming,
    };
    sets.insert(id, merged);
}

/// Merges two entries of the same set, keeping pinned sets whole and unioning
/// the groups of two unpinned slices.
fn merge_sets(existing: CollapsedSet, incoming: CollapsedSet) -> CollapsedSet {
    if incoming.pinned {
        return normalize_set_pin(incoming, true);
    }
    if existing.pinned {
        return normalize_set_pin(existing, true);
    }
    let mut groups = existing.groups;
    for group in incoming.groups {
        if let Some(index) = groups.iter().position(|kept| kept.id == group.id) {
            let kept = &groups[index];
            let mut merged = if kept.pinned && !group.pinned {
                kept.clone()
            } else {
                group
            };
            merged.pinned = kept.pinned || merged.pinned;
            groups[index] = merged;
        } else {
            groups.push(group);
        }
    }
    CollapsedSet {
        id: existing.id,
        collapsed_at: existing.collapsed_at,
        groups,
        pinned: false,
        name: incoming.name.or(existing.name),
        updated_at: match (existing.updated_at, incoming.updated_at) {
            (Some(left), Some(right)) => Some(left.max(right)),
            (left, right) => left.or(right),
        },
    }
}

/// Keeps a pinned set's groups free of stale per-group pin flags.
fn normalize_set_pin(mut set: CollapsedSet, pinned: bool) -> CollapsedSet {
    set.pinned = pinned;
    for group in &mut set.groups {
        group.pinned = false;
    }
    set
}

fn parse_record(
    id: &str,
    record: &SyncRecord,
    from_pinned_collection: bool,
) -> Result<CollapsedSet, String> {
    let mut value = record.data.clone();
    if let Some(fields) = value.as_object_mut() {
        fields.insert("id".to_string(), Value::String(id.to_string()));
    }
    let mut sets = parse_collapsed_sets(&Value::Array(vec![value]));
    let mut set = sets
        .pop()
        .ok_or_else(|| format!("Synced collapsed tab set '{id}' is invalid."))?;
    set.id = id.to_string();
    if from_pinned_collection {
        if set.pinned || !set.groups.iter().any(|group| group.pinned) {
            set = normalize_set_pin(set, true);
        }
    } else {
        set.pinned = false;
        for group in &mut set.groups {
            group.pinned = false;
        }
    }
    set.updated_at = record.updated_at;
    Ok(set)
}

fn set_to_synced_value(set: &CollapsedSet, home: Option<&str>) -> Result<Value, String> {
    let mut value = serde_json::to_value(set)
        .map_err(|error| format!("Failed to encode collapsed tabs: {error}"))?;
    let Some(fields) = value.as_object_mut() else {
        return Err("Collapsed tabs are not an object.".to_string());
    };
    fields.remove("updatedAt");
    if let Some(Value::Array(groups)) = fields.get_mut("groups") {
        for group in groups {
            let Some(group) = group.as_object_mut() else {
                continue;
            };
            let tab_count = {
                let Some(tabs) = group.get_mut("tabs").and_then(Value::as_array_mut) else {
                    continue;
                };
                for tab in tabs.iter_mut() {
                    *tab = crate::session_restore::sanitize_session_tab(std::mem::take(tab));
                    strip_tab_local_fields(tab, home);
                }
                tabs.len()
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
        let normalized = normalize_cwd_for_sync(&cwd, home);
        connection.insert("cwd".to_string(), Value::String(normalized));
    }
}

#[cfg(test)]
mod tests {
    use super::{
        COLLAPSED_TABS_PINNED, COLLAPSED_TABS_RECENT, is_collapsed_tabs_category,
        normalize_cwd_for_sync,
    };

    #[test]
    fn unix_home_paths_become_tilde_paths() {
        let home = Some("/Users/alice");
        assert_eq!(normalize_cwd_for_sync("/Users/alice", home), "~");
        assert_eq!(
            normalize_cwd_for_sync("/Users/alice/Code/tTerm", home),
            "~/Code/tTerm"
        );
        assert_eq!(normalize_cwd_for_sync("/Users/alice/", home), "~/");
        assert_eq!(
            normalize_cwd_for_sync("/Users/alice2/Code", home),
            "/Users/alice2/Code"
        );
        assert_eq!(
            normalize_cwd_for_sync("/Users/alice-other/Code", home),
            "/Users/alice-other/Code"
        );
        assert_eq!(
            normalize_cwd_for_sync("/Users/alice2/Code", home),
            "/Users/alice2/Code"
        );
        assert_eq!(normalize_cwd_for_sync("/opt/work", home), "/opt/work");
    }

    #[test]
    fn windows_home_paths_become_tilde_paths() {
        let home = Some(r"C:\Users\alice");
        assert_eq!(normalize_cwd_for_sync(r"C:\Users\alice", home), "~");
        assert_eq!(
            normalize_cwd_for_sync(r"C:\Users\alice\Code\tTerm", home),
            "~/Code/tTerm"
        );
        assert_eq!(normalize_cwd_for_sync(r"D:\work", home), r"D:\work");
    }

    #[test]
    fn collapsed_categories_and_scope_match_their_names() {
        assert!(is_collapsed_tabs_category(COLLAPSED_TABS_PINNED));
        assert!(is_collapsed_tabs_category(COLLAPSED_TABS_RECENT));
        assert!(!is_collapsed_tabs_category("collapsedTabs"));
    }
}
