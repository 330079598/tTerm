//! Puts the pinned and unpinned slices of one collapsed set back together.

use std::collections::HashMap;

use crate::workspace::collapsed_tabs::{CollapsedGroup, CollapsedSet, effective_updated_at};

/// What one slice says about its set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SliceKind {
    /// The whole set is pinned.
    WholePinned,
    /// The individually pinned groups of an unpinned set.
    PinnedGroups,
    /// The unpinned groups of an unpinned set.
    UnpinnedGroups,
}

/// One slice of a collapsed set, local or synced.
#[derive(Debug, Clone)]
pub(super) struct Slice {
    pub set: CollapsedSet,
    pub kind: SliceKind,
    /// The tab-bar order of every group of the set, when it is known.
    pub order: Vec<String>,
    /// Whether this slice only stayed on this device.
    pub local_only: bool,
}

impl Slice {
    fn changed_at(&self) -> i64 {
        effective_updated_at(&self.set)
    }

    /// Breaks ties between slices changed at the same time: a synced slice
    /// before a local-only one, and the pinned side before the unpinned one.
    fn tie_rank(&self) -> u8 {
        let synced = u8::from(!self.local_only) * 2;
        let pinned = u8::from(self.kind != SliceKind::UnpinnedGroups);
        synced + pinned
    }
}

/// Whether `left` is the later of two slices.
fn newer(left: &Slice, right: &Slice) -> bool {
    (left.changed_at(), left.tie_rank()) > (right.changed_at(), right.tie_rank())
}

/// The set the slices of one id make, in tab-bar order.
///
/// `local_order` is the order this device had before the sync, used when no
/// slice records one.
pub(super) fn reconcile(slices: &[Slice], local_order: &[String]) -> Option<CollapsedSet> {
    let newest = slices
        .iter()
        .reduce(|kept, next| if newer(next, kept) { next } else { kept })?;
    let pinned = newest.kind == SliceKind::WholePinned;
    let mut groups = choose_groups(slices, pinned);
    if groups.is_empty() {
        return None;
    }
    let order = chosen_order(slices, local_order);
    groups.sort_by_key(|(index, group)| {
        order
            .iter()
            .position(|id| id == &group.id)
            .unwrap_or(order.len() + index)
    });
    Some(CollapsedSet {
        id: newest.set.id.clone(),
        collapsed_at: newest.set.collapsed_at,
        groups: groups.into_iter().map(|(_, group)| group).collect(),
        pinned,
        name: newest.set.name.clone(),
        updated_at: slices.iter().filter_map(|slice| slice.set.updated_at).max(),
    })
}

/// Each group once, taken from the newest slice that has it.
fn choose_groups(slices: &[Slice], whole_pinned: bool) -> Vec<(usize, CollapsedGroup)> {
    let mut chosen: Vec<(usize, CollapsedGroup)> = Vec::new();
    let mut owners: HashMap<String, usize> = HashMap::new();
    let mut sources: Vec<&Slice> = Vec::new();
    for slice in slices {
        for group in &slice.set.groups {
            let mut next = group.clone();
            next.pinned = !whole_pinned && slice.kind == SliceKind::PinnedGroups;
            match owners.get(&group.id).copied() {
                Some(index) => {
                    if newer(slice, sources[index]) {
                        chosen[index].1 = next;
                        sources[index] = slice;
                    }
                }
                None => {
                    let index = chosen.len();
                    owners.insert(group.id.clone(), index);
                    chosen.push((index, next));
                    sources.push(slice);
                }
            }
        }
    }
    chosen
}

/// The tab-bar order the newest slice records, else this device's own.
fn chosen_order(slices: &[Slice], local_order: &[String]) -> Vec<String> {
    let recorded = slices
        .iter()
        .filter(|slice| !slice.order.is_empty())
        .reduce(|kept, next| if newer(next, kept) { next } else { kept });
    let mut order = recorded
        .map(|slice| slice.order.clone())
        .unwrap_or_else(|| local_order.to_vec());
    // Groups an older slice knows and the chosen order does not keep their
    // place after the groups before them in that older slice.
    for slice in slices {
        let source = if slice.order.is_empty() {
            slice
                .set
                .groups
                .iter()
                .map(|group| group.id.clone())
                .collect::<Vec<_>>()
        } else {
            slice.order.clone()
        };
        let mut previous: Option<usize> = None;
        for id in source {
            if let Some(position) = order.iter().position(|known| known == &id) {
                previous = Some(position);
                continue;
            }
            let at = previous.map_or(order.len(), |position| position + 1);
            order.insert(at.min(order.len()), id);
            previous = Some(at.min(order.len() - 1));
        }
    }
    order
}
