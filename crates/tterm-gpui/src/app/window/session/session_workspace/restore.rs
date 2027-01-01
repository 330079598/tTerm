//! Builds the native tab and split collections from a decoded workspace.

use std::collections::HashMap;

use gpui_kit::{Context, Entity};
use tterm_core::session_restore::scrollback::SavedScrollback;
use tterm_core::session_restore::workspace::WorkspaceSnapshot;

use super::super::super::{Locale, Prototype, TabFactory, Tabs, WindowTab};
use super::super::split_state;
use super::launch::launch_for_tab;
use super::legacy;
use crate::app::command::TabLaunch;

/// The restored tab collection, its split cards, and the next persisted id.
pub(in crate::app::window) struct RestoredWorkspace {
    pub tabs: Tabs<WindowTab>,
    pub splits: split_state::SplitState,
    pub next_saved_tab: u64,
    /// The restored SSH tabs that wait for saved passwords, with the launch
    /// that opens each one.
    pub deferred_ssh: Vec<(usize, TabLaunch)>,
}

/// Opens every saved tab in order. Tabs that cannot be opened safely remain
/// inert placeholders so their saved fields survive the next write.
pub(in crate::app::window) fn restore_workspace(
    factory: &TabFactory,
    snapshot: WorkspaceSnapshot,
    mut legacy_content: HashMap<String, SavedScrollback>,
    defer_ssh: bool,
    locale: &Entity<Locale>,
    cx: &mut Context<Prototype>,
) -> Option<RestoredWorkspace> {
    if snapshot.tabs.is_empty() {
        return None;
    }
    let config = factory.config.read(cx).config().clone();
    let mut entries = Vec::with_capacity(snapshot.tabs.len());
    let mut deferred_ssh = Vec::new();
    let internal_ids: HashMap<_, _> = snapshot
        .tabs
        .iter()
        .enumerate()
        .map(|(i, t)| (t.id.clone(), i + 1))
        .collect();
    let active = snapshot
        .active_tab_id
        .as_deref()
        .and_then(|id| internal_ids.get(id).copied())
        .unwrap_or(1);
    let mut splits =
        split_state::SplitState::restore(&snapshot.groups, |id| internal_ids.get(id).copied());
    let visible = splits.visible_ids(active);

    let mut next_saved_tab = 1u64;
    for (index, tab) in snapshot.tabs.iter().enumerate() {
        let internal = index + 1;
        if let Some(number) = tab
            .id
            .strip_prefix("tab-")
            .and_then(|suffix| suffix.parse::<u64>().ok())
        {
            next_saved_tab = next_saved_tab.max(number.saturating_add(1));
        }
        let restored = legacy_content
            .remove(&tab.id)
            .and_then(|saved| legacy::restored_history(locale.read(cx), saved));
        let launch = launch_for_tab(tab, &config).with_restored_history(restored);
        // SSH also waits for the vault. Hidden panes wait for first display
        // unless the user explicitly requested all connections.
        if defer_ssh
            && (launch.is_ssh()
                || (config.startup_session_restore_mode != "all" && !visible.contains(&internal)))
        {
            entries.push(factory.open_deferred_ssh(internal, &launch, cx));
            deferred_ssh.push((internal, launch));
        } else {
            entries.push(factory.open_launch(internal, launch, locale, cx));
        }
    }
    let mut tabs = Tabs::restore(entries, active)?;
    for (id, _) in tabs.ordered() {
        splits.open(id);
    }
    // Saved cards and saved tabs must describe the same strip; the card
    // order is authoritative when they disagree.
    tabs.reorder(&splits.tab_order());
    Some(RestoredWorkspace {
        tabs,
        splits,
        next_saved_tab,
        deferred_ssh,
    })
}
