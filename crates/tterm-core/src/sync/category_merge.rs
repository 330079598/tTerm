//! Merges the categories one device syncs and carries the others over.

use crate::sync::collapsed_tabs;
use crate::sync::document::Collections;
use crate::sync::merge::{Collection, merge_collection};
use crate::sync::snapshot;

/// Merges the categories this device syncs and carries the others over
/// from the remote file unchanged. A category missing from the remote file
/// (it was deleted or never had it) is taken from this device as is.
#[cfg(test)]
pub(super) fn merge_all(
    categories: &[&str],
    base: Option<&Collections>,
    local: &Collections,
    remote: Option<&Collections>,
) -> Collections {
    merge_categories(categories, base, local, remote, |_| true)
}

/// The merge of one sync, including which categories the base was applied for.
pub(super) struct MergeInput<'a> {
    pub categories: &'a [&'a str],
    pub base: Option<&'a Collections>,
    pub local: &'a Collections,
    pub remote: Option<&'a Collections>,
    /// `None` without a base; `Some(None)` for a base saved before applied
    /// categories were recorded.
    pub applied: Option<Option<&'a [String]>>,
    pub local_unpinned: Option<&'a Collection>,
}

pub(super) fn merge_with_handoff(input: MergeInput<'_>) -> Result<Collections, String> {
    let MergeInput {
        categories,
        base,
        local,
        remote,
        applied,
        local_unpinned,
    } = input;
    let was_applied = |category: &str| match applied {
        None => false,
        Some(Some(applied)) => applied.iter().any(|name| name == category),
        // Bases from before this record may hold collapsed tabs this device
        // never applied, so those start over as a union.
        Some(None) => !collapsed_tabs::is_collapsed_tabs_category(category),
    };
    let mut merged = merge_categories(categories, base, local, remote, was_applied);
    // Drop empty overrides from simultaneous resets before uploading the merge.
    if categories.contains(&snapshot::MONITOR_RECORDING)
        && let Some(rows) = merged.get_mut(snapshot::MONITOR_RECORDING)
    {
        *rows = super::monitor::normalize(rows)?;
    }
    let handoff_base = base.filter(|_| was_applied(collapsed_tabs::COLLAPSED_TABS_PINNED));
    collapsed_tabs::handoff::handoff_unpinned(
        &mut merged,
        &collapsed_tabs::handoff::UnpinHandoff {
            categories,
            base: handoff_base,
            local,
            local_unpinned,
        },
    )?;
    Ok(merged)
}

fn merge_categories(
    categories: &[&str],
    base: Option<&Collections>,
    local: &Collections,
    remote: Option<&Collections>,
    was_applied: impl Fn(&str) -> bool,
) -> Collections {
    let mut merged = remote.cloned().unwrap_or_default();
    for &category in categories {
        let local = local.get(category).cloned().unwrap_or_default();
        let category_base = base
            .filter(|_| was_applied(category))
            .and_then(|base| base.get(category));
        let collection = match remote.and_then(|remote| remote.get(category)) {
            Some(remote) => merge_collection(category_base, &local, remote).merged,
            None => local,
        };
        merged.insert(category.to_string(), collection);
    }
    merged
}

/// This device's unpinned collapsed tabs when it syncs only pinned ones.
pub(super) fn pinned_only_unpinned(
    connection: &rusqlite::Connection,
    categories: &[&str],
) -> Result<Option<Collection>, String> {
    let pinned_only = categories.contains(&collapsed_tabs::COLLAPSED_TABS_PINNED)
        && !categories.contains(&collapsed_tabs::COLLAPSED_TABS_RECENT);
    pinned_only
        .then(|| collapsed_tabs::collect(connection, false))
        .transpose()
}

/// Normalizes the base like the local side. A record that no longer fits
/// the model is kept as stored; it then just counts as changed remotely.
pub(super) fn normalize_lenient(collections: &Collections, categories: &[&str]) -> Collections {
    let mut normalized = collections.clone();
    for &category in categories {
        if let Some(collection) = collections.get(category) {
            let entry = normalized.entry(category.to_string()).or_default();
            for (id, record) in collection {
                let single = crate::sync::merge::Collection::from([(id.clone(), record.clone())]);
                if let Ok(mut done) = snapshot::normalize(category, &single)
                    && let Some(record) = done.remove(id)
                {
                    entry.insert(id.clone(), record);
                }
            }
        }
    }
    normalized
}
