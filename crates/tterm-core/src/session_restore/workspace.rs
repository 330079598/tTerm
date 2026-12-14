//! The typed workspace shared by the Tauri and GPUI clients.
//!
//! `SessionData` keeps tabs as open JSON so older clients can preserve fields
//! they do not know. This module turns that JSON into a typed workspace without
//! silently discarding data that would be lost by writing it back.

mod load;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet, VecDeque};

use serde_json::Value;

use crate::session_restore::SessionData;
use crate::workspace::tab::{Tab, TabType, is_page_tab};
use crate::workspace::tab_groups::{TabGroup, get_pane_ids};
use crate::workspace::tab_groups_persistence::{
    RestoredTabGroup, restore_tab_groups, serialize_tab_groups,
};

/// The newest saved-session schema this client can safely write.
pub const SUPPORTED_SESSION_SCHEMA_VERSION: u32 = 1;

/// A saved workspace after filtering transient tabs.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkspaceSnapshot {
    /// The session tabs in tab-bar order, with unknown fields preserved.
    pub tabs: Vec<Tab>,
    /// The active tab, or the first surviving one when the saved id is gone.
    pub active_tab_id: Option<String>,
    /// The saved pane groups, keyed by persisted tab ids.
    pub groups: Vec<RestoredTabGroup>,
}

/// The result of reading a saved workspace.
#[derive(Debug, Clone, PartialEq)]
pub enum WorkspaceLoad {
    /// No session has been saved.
    Empty,
    /// A workspace that can be restored.
    Readable {
        /// The typed workspace.
        snapshot: WorkspaceSnapshot,
        /// Whether writing this workspace back would lose saved information.
        can_save: bool,
    },
    /// The stored session is malformed and must not be overwritten.
    Unreadable {
        /// Why the session cannot be read.
        reason: String,
    },
    /// A session written by a newer client.
    Future {
        /// The schema version that was found.
        schema_version: u32,
    },
}

/// Reads a saved session into the typed workspace.
pub fn decode_session(mut session: SessionData) -> WorkspaceLoad {
    if session.schema_version > SUPPORTED_SESSION_SCHEMA_VERSION {
        return WorkspaceLoad::Future {
            schema_version: session.schema_version,
        };
    }

    // Every tab is checked before any id is repaired, so a row this client
    // does not understand still blocks a write over it.
    let saved_ids = match validated_tab_ids(&session.tabs) {
        Ok(ids) => ids,
        Err(reason) => return unreadable(reason),
    };
    // Duplicating a tab used to save two tabs with one id, and the unreadable
    // row was never written over; fresh ids let those sessions recover.
    let reassigned = repair_duplicate_tab_ids(&mut session.tabs, &saved_ids);

    // Reading sanitizes old secrets as well as preserving fields this client
    // does not understand.
    let sanitized = super::sanitize_session_tabs(session.tabs);
    let sanitized = sanitized.as_array().cloned().unwrap_or_default();
    let mut tabs = Vec::with_capacity(sanitized.len());
    for (index, value) in sanitized.into_iter().enumerate() {
        match serde_json::from_value::<Tab>(value) {
            Ok(tab) => tabs.push(tab),
            Err(error) => {
                return unreadable(format!("Saved tab {} is invalid: {error}", index + 1));
            }
        }
    }
    tabs.retain(|tab| !is_page_tab(tab) && tab.tab_type != TabType::RemoteFileEditor);

    let active_tab_id = session
        .active_tab_id
        .filter(|id| tabs.iter().any(|tab| tab.id == *id))
        .or_else(|| tabs.first().map(|tab| tab.id.clone()));
    let tab_ids: Vec<String> = tabs.iter().map(|tab| tab.id.clone()).collect();
    let (groups, can_save) = match session.layout.as_ref() {
        None | Some(Value::Null) => (Vec::new(), true),
        Some(layout) => {
            // A session without duplicate ids keeps its layout untouched, so
            // duplicate panes stay readable but lossy, as before.
            let repaired = if reassigned.is_empty() {
                None
            } else {
                Some(repair_layout_ids(layout, &reassigned))
            };
            match decode_layout(repaired.as_ref().unwrap_or(layout), &tab_ids) {
                Ok(decoded) => decoded,
                Err(reason) => return unreadable(reason),
            }
        }
    };

    WorkspaceLoad::Readable {
        snapshot: WorkspaceSnapshot {
            tabs,
            active_tab_id,
            groups,
        },
        can_save,
    }
}

fn unreadable(reason: impl Into<String>) -> WorkspaceLoad {
    WorkspaceLoad::Unreadable {
        reason: reason.into(),
    }
}

/// The fresh ids given to duplicated tabs, per original id and in the order
/// the saved layout's pane references need them.
type ReassignedIds = HashMap<String, VecDeque<String>>;

/// The saved tab ids in tab-bar order, or why a saved tab cannot be read.
fn validated_tab_ids(tabs: &Value) -> Result<Vec<String>, String> {
    let raw_tabs = tabs
        .as_array()
        .ok_or_else(|| "The saved session's tabs are not an array.".to_string())?;
    let mut ids = Vec::with_capacity(raw_tabs.len());
    for (index, tab) in raw_tabs.iter().enumerate() {
        let object = tab
            .as_object()
            .ok_or_else(|| format!("Saved tab {} is not an object.", index + 1))?;
        match object.get("id").and_then(Value::as_str) {
            Some(id) if !id.is_empty() => ids.push(id.to_string()),
            _ => {
                return Err(format!(
                    "Saved tab {} has no non-empty string id.",
                    index + 1
                ));
            }
        }
    }
    Ok(ids)
}

/// Gives every tab after the first copy of a duplicated id a fresh id.
///
/// The first copy keeps its id, so the active tab, the saved layout and the
/// scrollback saved under that id still name it. The returned map holds each
/// original id's fresh ids in order, letting the saved layout follow the same
/// reassignment.
fn repair_duplicate_tab_ids(tabs: &mut Value, saved_ids: &[String]) -> ReassignedIds {
    let mut taken: HashSet<String> = saved_ids.iter().cloned().collect();
    if taken.len() == saved_ids.len() {
        return ReassignedIds::new();
    }
    let mut next = next_tab_number(saved_ids);
    let mut seen: HashSet<&str> = HashSet::new();
    let mut reassigned = ReassignedIds::new();
    let entries = tabs
        .as_array_mut()
        .map(Vec::as_mut_slice)
        .unwrap_or_default();
    for (entry, id) in entries.iter_mut().zip(saved_ids) {
        if seen.insert(id.as_str()) {
            continue;
        }
        let fresh = allocate_tab_id(&mut next, &mut taken);
        let Some(object) = entry.as_object_mut() else {
            continue;
        };
        object.insert("id".to_string(), Value::String(fresh.clone()));
        reassigned.entry(id.clone()).or_default().push_back(fresh);
    }
    reassigned
}

/// The number a fresh `tab-<N>` id starts from, just past the largest saved N.
fn next_tab_number(ids: &[String]) -> u64 {
    ids.iter()
        .filter_map(|id| id.strip_prefix("tab-")?.parse::<u64>().ok())
        .max()
        .map_or(1, |largest| largest.wrapping_add(1))
}

/// Reserves and returns the next `tab-<N>` id that no saved tab uses.
fn allocate_tab_id(next: &mut u64, taken: &mut HashSet<String>) -> String {
    loop {
        let candidate = format!("tab-{}", *next);
        // Wrapping keeps the search going if the saved ids ever reach the top.
        *next = next.wrapping_add(1);
        if taken.insert(candidate.clone()) {
            return candidate;
        }
    }
}

/// The state of one layout repair: each duplicated id's remaining fresh ids,
/// plus the ids whose first pane reference already kept the original id.
struct LayoutRemap {
    pending: ReassignedIds,
    started: HashSet<String>,
}

impl LayoutRemap {
    /// The state for a layout whose duplicated ids were reassigned.
    fn new(reassigned: &ReassignedIds) -> Self {
        Self {
            pending: reassigned.clone(),
            started: HashSet::new(),
        }
    }

    /// The id a reference to `original` moves to, or `None` to keep it.
    ///
    /// The first reference keeps the id, matching the first saved tab that
    /// kept it; every later reference takes the next fresh id.
    fn take(&mut self, original: &str) -> Option<String> {
        if !self.pending.contains_key(original) {
            return None;
        }
        if self.started.insert(original.to_string()) {
            return None;
        }
        self.pending.get_mut(original)?.pop_front()
    }
}

/// Rewrites the saved pane references that named a duplicated tab id.
///
/// Only the second and later references to an original id are reassigned, so
/// the pane that kept the original tab stays where it was saved.
fn repair_layout_ids(layout: &Value, reassigned: &ReassignedIds) -> Value {
    let mut layout = layout.clone();
    if let Some(object) = layout.as_object_mut() {
        if object.get("version").and_then(Value::as_f64) == Some(2.0) {
            if let Some(groups) = object.get_mut("groups").and_then(Value::as_array_mut) {
                let mut remap = LayoutRemap::new(reassigned);
                for group in groups {
                    repair_group_ids(group, &mut remap);
                }
            }
        } else if let Some(root) = object.get_mut("grid").and_then(|grid| grid.get_mut("root")) {
            let mut remap = LayoutRemap::new(reassigned);
            repair_dockview_ids(root, &mut remap);
        }
    }
    layout
}

/// Remaps one saved version 2 group and the active references that named a
/// pane whose tab was moved to a fresh id.
fn repair_group_ids(group: &mut Value, remap: &mut LayoutRemap) {
    let Some(object) = group.as_object_mut() else {
        return;
    };
    let mut moved: HashMap<String, Vec<String>> = HashMap::new();
    if let Some(root) = object.get_mut("root") {
        repair_pane_ids(root, remap, &mut moved);
    }
    if moved.is_empty() {
        return;
    }
    let pane_ids = object
        .get("root")
        .and_then(current_pane_ids)
        .unwrap_or_default();
    for key in ["activeTabId", "zoomedTabId"] {
        let Some(Value::String(active)) = object.get(key).cloned() else {
            continue;
        };
        // A group that still holds the original id keeps pointing at it; only
        // a reference the remap moved out of the group follows its new id.
        if pane_ids.contains(&active) {
            continue;
        }
        if let Some(first) = moved.get(&active).and_then(|ids| ids.first()) {
            object.insert(key.to_string(), Value::String(first.clone()));
        }
    }
}

/// Replaces the second and later pane references to a duplicated tab id.
fn repair_pane_ids(
    node: &mut Value,
    remap: &mut LayoutRemap,
    moved: &mut HashMap<String, Vec<String>>,
) {
    let Some(object) = node.as_object_mut() else {
        return;
    };
    let kind = object
        .get("type")
        .and_then(Value::as_str)
        .map(str::to_owned);
    match kind.as_deref() {
        Some("pane") => {
            let Some(original) = object
                .get("tabId")
                .and_then(Value::as_str)
                .map(str::to_owned)
            else {
                return;
            };
            let Some(fresh) = remap.take(&original) else {
                return;
            };
            object.insert("tabId".to_string(), Value::String(fresh.clone()));
            moved.entry(original).or_default().push(fresh);
        }
        Some("split") => {
            if let Some(children) = object.get_mut("children").and_then(Value::as_array_mut) {
                for child in children {
                    repair_pane_ids(child, remap, moved);
                }
            }
        }
        _ => {}
    }
}

/// Remaps duplicate view references in one saved Dockview node.
fn repair_dockview_ids(node: &mut Value, remap: &mut LayoutRemap) {
    let Some(object) = node.as_object_mut() else {
        return;
    };
    let kind = object
        .get("type")
        .and_then(Value::as_str)
        .map(str::to_owned);
    match kind.as_deref() {
        Some("leaf") => repair_dockview_leaf(object, remap),
        Some("branch") => {
            if let Some(children) = object.get_mut("data").and_then(Value::as_array_mut) {
                for child in children {
                    repair_dockview_ids(child, remap);
                }
            }
        }
        _ => {}
    }
}

/// Remaps a Dockview leaf's duplicate views and an active view moved to a
/// fresh id.
fn repair_dockview_leaf(node: &mut serde_json::Map<String, Value>, remap: &mut LayoutRemap) {
    let Some(data) = node.get_mut("data").and_then(Value::as_object_mut) else {
        return;
    };
    let mut moved: HashMap<String, Vec<String>> = HashMap::new();
    if let Some(views) = data.get_mut("views").and_then(Value::as_array_mut) {
        for view in views.iter_mut() {
            let Some(original) = view.as_str().map(str::to_owned) else {
                continue;
            };
            let Some(fresh) = remap.take(&original) else {
                continue;
            };
            *view = Value::String(fresh.clone());
            moved.entry(original).or_default().push(fresh);
        }
    }
    if moved.is_empty() {
        return;
    }
    let Some(Value::String(active)) = data.get("activeView").cloned() else {
        return;
    };
    let remaining: Vec<String> = data
        .get("views")
        .and_then(Value::as_array)
        .map(|views| {
            views
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    if remaining.contains(&active) {
        return;
    }
    if let Some(first) = moved.get(&active).and_then(|ids| ids.first()) {
        data.insert("activeView".to_string(), Value::String(first.clone()));
    }
}

fn decode_layout(
    layout: &Value,
    tab_ids: &[String],
) -> Result<(Vec<RestoredTabGroup>, bool), String> {
    let object = layout
        .as_object()
        .ok_or_else(|| "The saved session layout is not an object.".to_string())?;
    if object.get("version").and_then(Value::as_f64) == Some(2.0) {
        decode_current_layout(layout, object, tab_ids)
    } else {
        decode_dockview_layout(layout, object, tab_ids)
    }
}

fn decode_current_layout(
    layout: &Value,
    object: &serde_json::Map<String, Value>,
    tab_ids: &[String],
) -> Result<(Vec<RestoredTabGroup>, bool), String> {
    let saved_groups = object
        .get("groups")
        .and_then(Value::as_array)
        .ok_or_else(|| "The saved session layout has no groups array.".to_string())?;
    let mut lossless = true;
    let mut raw_ids = Vec::new();
    for group in saved_groups {
        let Some(group) = group.as_object() else {
            lossless = false;
            continue;
        };
        let Some(root) = group.get("root") else {
            lossless = false;
            continue;
        };
        let Some(ids) = current_pane_ids(root) else {
            lossless = false;
            continue;
        };
        let active_ok = group
            .get("activeTabId")
            .and_then(Value::as_str)
            .is_some_and(|active| ids.iter().any(|id| id == active));
        if !active_ok {
            lossless = false;
        }
        match group.get("zoomedTabId") {
            None => {}
            Some(Value::String(zoomed)) if ids.iter().any(|id| id == zoomed) => {}
            Some(_) => lossless = false,
        }
        raw_ids.extend(ids);
    }

    let groups = restore_tab_groups(layout, tab_ids);
    if restored_ids(&groups) != raw_ids {
        lossless = false;
    }
    Ok((groups, lossless))
}

fn current_pane_ids(node: &Value) -> Option<Vec<String>> {
    let object = node.as_object()?;
    match object.get("type")?.as_str()? {
        "pane" => {
            let id = object.get("tabId")?.as_str()?;
            (!id.is_empty()).then(|| vec![id.to_string()])
        }
        "split" => {
            match object.get("orientation")?.as_str()? {
                "horizontal" | "vertical" => {}
                _ => return None,
            }
            let children = object.get("children")?.as_array()?;
            let sizes = object.get("sizes")?.as_array()?;
            if children.len() < 2 || children.len() != sizes.len() {
                return None;
            }
            let mut total = 0.0;
            for size in sizes {
                let size = size.as_f64()?;
                if !size.is_finite() || size <= 0.0 {
                    return None;
                }
                total += size;
            }
            if (total - 1.0).abs() > 1e-6 {
                return None;
            }
            let mut ids = Vec::new();
            for child in children {
                let same_orientation_split = child.as_object().is_some_and(|child| {
                    child.get("type").and_then(Value::as_str) == Some("split")
                        && child.get("orientation").and_then(Value::as_str)
                            == object.get("orientation").and_then(Value::as_str)
                });
                if same_orientation_split {
                    return None;
                }
                ids.extend(current_pane_ids(child)?);
            }
            Some(ids)
        }
        _ => None,
    }
}

fn decode_dockview_layout(
    layout: &Value,
    object: &serde_json::Map<String, Value>,
    tab_ids: &[String],
) -> Result<(Vec<RestoredTabGroup>, bool), String> {
    let grid = object
        .get("grid")
        .and_then(Value::as_object)
        .ok_or_else(|| "The saved session layout is neither version 2 nor Dockview.".to_string())?;
    let root = grid
        .get("root")
        .filter(|root| root.is_object())
        .ok_or_else(|| "The saved Dockview layout has no grid root object.".to_string())?;
    let orientation = if grid.get("orientation").and_then(Value::as_str) == Some("VERTICAL") {
        crate::workspace::tab_groups::SplitOrientation::Vertical
    } else {
        crate::workspace::tab_groups::SplitOrientation::Horizontal
    };
    let mut lossless = true;
    let mut raw_ids = Vec::new();
    let mut group_ids = HashSet::new();
    inspect_dockview_node(
        root,
        orientation,
        &mut raw_ids,
        &mut group_ids,
        &mut lossless,
    );
    match object.get("activeGroup").and_then(Value::as_str) {
        None => {}
        Some(active) if group_ids.contains(active) => {}
        Some(_) => lossless = false,
    }
    if object
        .get("activeGroup")
        .is_some_and(|active| !active.is_string())
    {
        lossless = false;
    }

    let groups = restore_tab_groups(layout, tab_ids);
    let mut saved_ids = raw_ids;
    let mut restored = restored_ids(&groups);
    saved_ids.sort();
    restored.sort();
    if saved_ids != restored {
        lossless = false;
    }
    Ok((groups, lossless))
}

fn inspect_dockview_node(
    node: &Value,
    orientation: crate::workspace::tab_groups::SplitOrientation,
    ids: &mut Vec<String>,
    group_ids: &mut HashSet<String>,
    lossless: &mut bool,
) {
    let Some(object) = node.as_object() else {
        *lossless = false;
        return;
    };
    match object.get("type").and_then(Value::as_str) {
        Some("leaf") => {
            let Some(data) = object.get("data").and_then(Value::as_object) else {
                *lossless = false;
                return;
            };
            let Some(views) = data.get("views").and_then(Value::as_array) else {
                *lossless = false;
                return;
            };
            let mut leaf_views = Vec::new();
            for view in views {
                match view.as_str() {
                    Some(view) if !view.is_empty() => leaf_views.push(view.to_string()),
                    _ => *lossless = false,
                }
            }
            if leaf_views.is_empty() {
                *lossless = false;
            }
            let active_ok = data
                .get("activeView")
                .and_then(Value::as_str)
                .is_some_and(|active| leaf_views.iter().any(|view| view == active));
            if !active_ok {
                *lossless = false;
            }
            if let Some(id) = data.get("id").and_then(Value::as_str) {
                group_ids.insert(id.to_string());
            }
            ids.extend(leaf_views);
        }
        Some("branch") => {
            let Some(children) = object.get("data").and_then(Value::as_array) else {
                *lossless = false;
                return;
            };
            if children.len() < 2 {
                *lossless = false;
            }
            let crossed = match orientation {
                crate::workspace::tab_groups::SplitOrientation::Horizontal => {
                    crate::workspace::tab_groups::SplitOrientation::Vertical
                }
                crate::workspace::tab_groups::SplitOrientation::Vertical => {
                    crate::workspace::tab_groups::SplitOrientation::Horizontal
                }
            };
            for child in children {
                let size_ok = child
                    .as_object()
                    .and_then(|child| child.get("size"))
                    .and_then(Value::as_f64)
                    .is_some_and(|size| size.is_finite() && size > 0.0);
                if !size_ok {
                    *lossless = false;
                }
                inspect_dockview_node(child, crossed, ids, group_ids, lossless);
            }
        }
        _ => *lossless = false,
    }
}

fn restored_ids(groups: &[RestoredTabGroup]) -> Vec<String> {
    groups
        .iter()
        .flat_map(|group| get_pane_ids(&group.root))
        .collect()
}

/// Writes a workspace in the current session format.
pub fn encode_session(snapshot: WorkspaceSnapshot, now_ms: i64) -> SessionData {
    let tabs: Vec<Tab> = snapshot
        .tabs
        .into_iter()
        .filter(|tab| !is_page_tab(tab) && tab.tab_type != TabType::RemoteFileEditor)
        .collect();
    let active_tab_id = snapshot
        .active_tab_id
        .filter(|id| tabs.iter().any(|tab| tab.id == *id))
        .or_else(|| tabs.first().map(|tab| tab.id.clone()));
    let saved_ids: HashSet<String> = tabs.iter().map(|tab| tab.id.clone()).collect();
    let groups: Vec<TabGroup> = snapshot
        .groups
        .iter()
        .enumerate()
        .map(|(index, group)| TabGroup {
            id: format!("group-{}", index + 1),
            root: group.root.clone(),
            active_tab_id: group.active_tab_id.clone(),
            zoomed_tab_id: group.zoomed_tab_id.clone(),
        })
        .collect();
    let layout =
        serde_json::to_value(serialize_tab_groups(&groups, &saved_ids)).unwrap_or(Value::Null);
    let encoded_tabs: Vec<Value> = tabs
        .into_iter()
        .map(|tab| {
            let is_active = active_tab_id.as_deref() == Some(tab.id.as_str());
            serde_json::to_value(prepare_tab(tab, is_active)).unwrap_or(Value::Null)
        })
        .collect();

    SessionData {
        tabs: Value::Array(encoded_tabs),
        active_tab_id,
        layout: Some(layout),
        schema_version: SUPPORTED_SESSION_SCHEMA_VERSION,
        last_saved: now_ms,
    }
}

fn prepare_tab(mut tab: Tab, is_active: bool) -> Tab {
    tab.set_is_active(is_active);
    tab.set_has_connected(Some(is_active));
    tab.set_session_nonce(Some(0));
    tab.set_connection_header_pinned(Some(tab.connection_header_pinned.unwrap_or(true)));
    if let Some(connection) = tab.connection.clone() {
        let mut connection = connection;
        connection.set_password(None);
        connection.set_private_key_passphrase(None);
        if let Some(jump_hosts) = connection.jump_hosts.clone() {
            connection.set_jump_hosts(Some(strip_jump_host_secrets(jump_hosts)));
        }
        tab.set_connection(Some(connection));
    }
    if let Some(jump_host) = tab.saved_field("jumpHost").cloned() {
        tab.set_saved_field("jumpHost", Some(strip_jump_host_secrets(jump_host)));
    }
    tab
}

fn strip_jump_host_secrets(value: Value) -> Value {
    match value {
        Value::Array(hosts) => {
            Value::Array(hosts.into_iter().map(strip_jump_host_secrets).collect())
        }
        Value::Object(mut host) => {
            host.remove("password");
            host.remove("privateKeyPassphrase");
            Value::Object(host)
        }
        other => other,
    }
}

/// Reads the saved workspace from the app database.
pub async fn load_workspace_service() -> Result<WorkspaceLoad, String> {
    load::service().await
}

/// Saves a workspace through the session store without pruning snapshots.
///
/// The GPUI client only reads Tauri-era snapshots in this stage, so a metadata
/// save must not delete files it does not own. The Tauri session save still
/// prunes through [`crate::session_restore::save_session_service`].
pub async fn save_workspace_service(snapshot: WorkspaceSnapshot) -> Result<(), String> {
    let saved_at = chrono::Utc::now().timestamp_millis();
    super::write_session_service(encode_session(snapshot, saved_at), false).await
}
