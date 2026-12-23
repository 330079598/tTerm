//! Keeps an item unpinned on a pinned-only device from looking deleted.
//!
//! Unpinning takes the item out of the pinned collection. The pinned-only
//! device writes it to the recent collection, so other devices keep it as an
//! unpinned item instead of dropping it.

use crate::sync::collapsed_tabs::reconcile::Slice;
use crate::sync::collapsed_tabs::{
    COLLAPSED_TABS_PINNED, COLLAPSED_TABS_RECENT, current_home_dir, parse_record,
    set_to_synced_value,
};
use crate::sync::document::Collections;
use crate::sync::merge::{Collection, SyncRecord};
use crate::workspace::collapsed_tabs::{CollapsedGroup, effective_updated_at};

/// What a pinned-only device needs to hand its unpins to other devices.
pub(crate) struct UnpinHandoff<'a> {
    pub categories: &'a [&'a str],
    pub base: Option<&'a Collections>,
    pub local: &'a Collections,
    /// This device's unpinned slices, even though it does not sync them.
    pub local_unpinned: Option<&'a Collection>,
}

/// Writes this device's unpins to the recent collection and drops recent
/// copies of items that were pinned again.
pub(crate) fn handoff_unpinned(
    merged: &mut Collections,
    handoff: &UnpinHandoff<'_>,
) -> Result<(), String> {
    if !handoff.categories.contains(&COLLAPSED_TABS_PINNED) {
        return Ok(());
    }
    let syncs_recent = handoff.categories.contains(&COLLAPSED_TABS_RECENT);
    if !syncs_recent
        && let (Some(base), Some(local_unpinned)) = (handoff.base, handoff.local_unpinned)
    {
        publish_unpins(merged, base, handoff.local, local_unpinned)?;
    }
    drop_repinned(merged)
}

fn publish_unpins(
    merged: &mut Collections,
    base: &Collections,
    local: &Collections,
    local_unpinned: &Collection,
) -> Result<(), String> {
    let Some(base_pinned) = base.get(COLLAPSED_TABS_PINNED) else {
        return Ok(());
    };
    let empty = Collection::new();
    let local_pinned = local.get(COLLAPSED_TABS_PINNED).unwrap_or(&empty);
    for (id, base_record) in base_pinned {
        let Some(unpinned_record) = local_unpinned.get(id) else {
            continue;
        };
        let before = parse_record(id, base_record, true)?;
        let unpinned = parse_record(id, unpinned_record, false)?;
        let still_pinned = match local_pinned.get(id) {
            Some(record) => parse_record(id, record, true)?
                .set
                .groups
                .into_iter()
                .map(|group| group.id)
                .collect::<Vec<_>>(),
            None => Vec::new(),
        };
        let moved = before
            .set
            .groups
            .iter()
            .filter(|group| !still_pinned.contains(&group.id))
            .filter_map(|group| {
                unpinned
                    .set
                    .groups
                    .iter()
                    .find(|candidate| candidate.id == group.id)
                    .cloned()
            })
            .collect::<Vec<_>>();
        if moved.is_empty() {
            continue;
        }
        let recent = merged.entry(COLLAPSED_TABS_RECENT.to_string()).or_default();
        let existing = match recent.get(id) {
            Some(record) => Some(parse_record(id, record, false)?),
            None => None,
        };
        let record = recent_record(id, existing, &unpinned, moved)?;
        recent.insert(id.clone(), record);
    }
    Ok(())
}

/// The recent record of `id` with the newly unpinned groups added.
fn recent_record(
    id: &str,
    existing: Option<Slice>,
    unpinned: &Slice,
    moved: Vec<CollapsedGroup>,
) -> Result<SyncRecord, String> {
    let unpinned_at = effective_updated_at(&unpinned.set);
    let (mut set, order) = match existing {
        Some(existing) => {
            let existing_at = effective_updated_at(&existing.set);
            let mut set = if existing_at > unpinned_at {
                existing.set
            } else {
                let mut next = unpinned.set.clone();
                next.groups = existing.set.groups;
                next
            };
            let order = if existing_at > unpinned_at || unpinned.order.is_empty() {
                existing.order
            } else {
                unpinned.order.clone()
            };
            for group in moved {
                match set.groups.iter().position(|kept| kept.id == group.id) {
                    Some(_) if existing_at > unpinned_at => {}
                    Some(index) => set.groups[index] = group,
                    None => set.groups.push(group),
                }
            }
            set.updated_at = Some(existing_at.max(unpinned_at));
            (set, order)
        }
        None => {
            let mut set = unpinned.set.clone();
            set.groups = moved;
            set.updated_at = Some(unpinned_at);
            (set, unpinned.order.clone())
        }
    };
    set.id = id.to_string();
    set.pinned = false;
    for group in &mut set.groups {
        group.pinned = false;
    }
    if !order.is_empty() {
        set.groups.sort_by_key(|group| {
            order
                .iter()
                .position(|known| known == &group.id)
                .unwrap_or(order.len())
        });
    }
    let updated_at = set.updated_at;
    let data = set_to_synced_value(&set, current_home_dir().as_deref(), &order)?;
    Ok(SyncRecord::new(data, updated_at))
}

/// Removes recent copies of groups the pinned collection holds at least as
/// recently, so an old unpin does not undo a later pin.
fn drop_repinned(merged: &mut Collections) -> Result<(), String> {
    let Some(pinned) = merged.get(COLLAPSED_TABS_PINNED).cloned() else {
        return Ok(());
    };
    let Some(recent) = merged.get_mut(COLLAPSED_TABS_RECENT) else {
        return Ok(());
    };
    let ids = recent.keys().cloned().collect::<Vec<_>>();
    for id in ids {
        let Some(pinned_record) = pinned.get(&id) else {
            continue;
        };
        let pinned_slice = parse_record(&id, pinned_record, true)?;
        let recent_slice = parse_record(&id, &recent[&id], false)?;
        if effective_updated_at(&recent_slice.set) > effective_updated_at(&pinned_slice.set) {
            continue;
        }
        let pinned_ids = pinned_slice
            .set
            .groups
            .iter()
            .map(|group| group.id.as_str())
            .collect::<Vec<_>>();
        let mut set = recent_slice.set;
        let before = set.groups.len();
        set.groups
            .retain(|group| !pinned_ids.contains(&group.id.as_str()));
        if set.groups.len() == before {
            continue;
        }
        if set.groups.is_empty() {
            recent.remove(&id);
            continue;
        }
        let updated_at = set.updated_at;
        let data = set_to_synced_value(&set, current_home_dir().as_deref(), &recent_slice.order)?;
        recent.insert(id, SyncRecord::new(data, updated_at));
    }
    Ok(())
}
