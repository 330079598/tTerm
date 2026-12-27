//! The customisable title bar buttons: which buttons show, which zone they
//! sit in, and the order inside each zone.
//!
//! The New Tab (`+`) button stays permanently locked first in the
//! [`TitleBarButtonZone::AfterTabs`] zone and is not part of this list.

use serde::{Deserialize, Serialize};

/// The zone of the title bar a button belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TitleBarButtonZone {
    /// Immediately after the tab strip, where New Tab stays pinned first.
    AfterTabs,
    /// The far right of the title bar, beside the window controls.
    Right,
}

/// One of the sixteen buttons that can be placed in the title bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TitleBarButtonId {
    SavedConnections,
    CommandLibrary,
    Tunnels,
    Transfers,
    Broadcast,
    LogLibrary,
    LayoutTemplates,
    CommandComposer,
    TerminalFind,
    SplitRight,
    SplitDown,
    ReopenClosedTab,
    CollapsedTabs,
    TabPicker,
    Updates,
    Settings,
}

impl TitleBarButtonId {
    /// Every button, in the order the settings page lists and normalizes them.
    pub const ALL: &'static [Self] = &[
        Self::SavedConnections,
        Self::CommandLibrary,
        Self::Tunnels,
        Self::Transfers,
        Self::Broadcast,
        Self::LogLibrary,
        Self::LayoutTemplates,
        Self::CommandComposer,
        Self::TerminalFind,
        Self::SplitRight,
        Self::SplitDown,
        Self::ReopenClosedTab,
        Self::CollapsedTabs,
        Self::TabPicker,
        Self::Updates,
        Self::Settings,
    ];

    /// The stable id stored in the config file and synced between devices.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SavedConnections => "saved_connections",
            Self::CommandLibrary => "command_library",
            Self::Tunnels => "tunnels",
            Self::Transfers => "transfers",
            Self::Broadcast => "broadcast",
            Self::LogLibrary => "log_library",
            Self::LayoutTemplates => "layout_templates",
            Self::CommandComposer => "command_composer",
            Self::TerminalFind => "terminal_find",
            Self::SplitRight => "split_right",
            Self::SplitDown => "split_down",
            Self::ReopenClosedTab => "reopen_closed_tab",
            Self::CollapsedTabs => "collapsed_tabs",
            Self::TabPicker => "tab_picker",
            Self::Updates => "updates",
            Self::Settings => "settings",
        }
    }

    /// The button a stored id names, ignoring surrounding whitespace and case.
    pub fn parse(value: &str) -> Option<Self> {
        let normalized = value.trim().to_ascii_lowercase();
        Self::ALL
            .iter()
            .copied()
            .find(|id| id.as_str() == normalized)
    }

    /// The zone a button starts in before the user moves it.
    pub const fn default_zone(self) -> TitleBarButtonZone {
        match self {
            Self::CollapsedTabs | Self::TabPicker | Self::Updates | Self::Settings => {
                TitleBarButtonZone::Right
            }
            _ => TitleBarButtonZone::AfterTabs,
        }
    }

    /// Whether a button starts visible before the user hides it.
    pub const fn default_visible(self) -> bool {
        matches!(
            self,
            Self::SavedConnections
                | Self::CommandLibrary
                | Self::Tunnels
                | Self::Transfers
                | Self::Broadcast
                | Self::LogLibrary
                | Self::CollapsedTabs
                | Self::Settings
        )
    }

    /// A button that must always stay visible in the title bar.
    pub const fn is_required(self) -> bool {
        matches!(self, Self::Settings)
    }

    /// A button the title bar shows only while its state has something to show.
    pub const fn is_dynamic(self) -> bool {
        matches!(self, Self::Transfers)
    }
}

/// The stored placement of one title bar button.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TitleBarButtonEntry {
    /// The stable id of the button.
    pub id: String,
    /// The zone the button sits in.
    pub zone: TitleBarButtonZone,
    /// Whether the button is shown in its zone.
    pub visible: bool,
}

/// The placement first launch starts from: every button in its default zone
/// and visibility, in [`TitleBarButtonId::ALL`] order.
pub fn default_titlebar_buttons() -> Vec<TitleBarButtonEntry> {
    TitleBarButtonId::ALL
        .iter()
        .map(|id| TitleBarButtonEntry {
            id: id.as_str().to_owned(),
            zone: id.default_zone(),
            visible: id.default_visible(),
        })
        .collect()
}

/// The saved entries with unknown and duplicate ids dropped, required buttons
/// kept visible, and every missing button appended with its defaults.
///
/// An absent or empty list stands for the default layout.
pub fn normalize_titlebar_buttons(
    entries: Option<&[TitleBarButtonEntry]>,
) -> Vec<TitleBarButtonEntry> {
    let Some(entries) = entries.filter(|entries| !entries.is_empty()) else {
        return default_titlebar_buttons();
    };

    let mut normalized: Vec<TitleBarButtonEntry> = Vec::with_capacity(TitleBarButtonId::ALL.len());
    for entry in entries {
        let Some(id) = TitleBarButtonId::parse(&entry.id) else {
            continue;
        };
        if normalized
            .iter()
            .any(|existing| TitleBarButtonId::parse(&existing.id) == Some(id))
        {
            continue;
        }
        normalized.push(TitleBarButtonEntry {
            id: id.as_str().to_owned(),
            zone: entry.zone,
            visible: entry.visible || id.is_required(),
        });
    }
    for id in TitleBarButtonId::ALL {
        if normalized
            .iter()
            .any(|existing| TitleBarButtonId::parse(&existing.id) == Some(*id))
        {
            continue;
        }
        normalized.push(TitleBarButtonEntry {
            id: id.as_str().to_owned(),
            zone: id.default_zone(),
            visible: id.default_visible(),
        });
    }
    normalized
}

/// The visible buttons of `zone`, in order.
pub fn visible_buttons_in_zone(
    entries: &[TitleBarButtonEntry],
    zone: TitleBarButtonZone,
) -> Vec<TitleBarButtonId> {
    buttons_in_zone(entries, zone)
        .into_iter()
        .filter(|entry| entry.visible)
        .filter_map(|entry| TitleBarButtonId::parse(&entry.id))
        .collect()
}

/// The normalized entries that belong to `zone`, preserving their order.
pub fn buttons_in_zone(
    entries: &[TitleBarButtonEntry],
    zone: TitleBarButtonZone,
) -> Vec<TitleBarButtonEntry> {
    normalize_titlebar_buttons(Some(entries))
        .into_iter()
        .filter(|entry| entry.zone == zone)
        .collect()
}

/// Whether a button is visible in the normalized layout.
pub fn is_titlebar_button_visible(entries: &[TitleBarButtonEntry], id: TitleBarButtonId) -> bool {
    normalize_titlebar_buttons(Some(entries))
        .iter()
        .find(|entry| TitleBarButtonId::parse(&entry.id) == Some(id))
        .is_some_and(|entry| entry.visible)
}

/// Toggles a button's visibility; required buttons never turn off.
pub fn toggle_titlebar_button(
    entries: &[TitleBarButtonEntry],
    id: TitleBarButtonId,
) -> Vec<TitleBarButtonEntry> {
    let mut normalized = normalize_titlebar_buttons(Some(entries));
    if id.is_required() {
        return normalized;
    }
    if let Some(entry) = normalized
        .iter_mut()
        .find(|entry| TitleBarButtonId::parse(&entry.id) == Some(id))
    {
        entry.visible = !entry.visible;
    }
    normalized
}

/// Moves a button to the end of `zone`, preserving every other entry's order.
pub fn set_titlebar_button_zone(
    entries: &[TitleBarButtonEntry],
    id: TitleBarButtonId,
    zone: TitleBarButtonZone,
) -> Vec<TitleBarButtonEntry> {
    let mut normalized = normalize_titlebar_buttons(Some(entries));
    let Some(index) = normalized
        .iter()
        .position(|entry| TitleBarButtonId::parse(&entry.id) == Some(id))
    else {
        return normalized;
    };
    let mut entry = normalized.remove(index);
    entry.zone = zone;
    let insert_at = normalized
        .iter()
        .rposition(|existing| existing.zone == zone)
        .map(|index| index + 1)
        .unwrap_or(normalized.len());
    normalized.insert(insert_at, entry);
    normalized
}

/// Moves `dragged` into `target_zone`, placed relative to `target`.
///
/// Dropping onto a button in the same zone inserts after it when dragging
/// downward and before it when dragging upward, so every adjacent drop moves
/// the item. Dropping across zones onto a button inserts before it, and
/// `target == None` appends to the end of `target_zone`.
pub fn reorder_titlebar_button(
    entries: &[TitleBarButtonEntry],
    dragged: TitleBarButtonId,
    target_zone: TitleBarButtonZone,
    target: Option<TitleBarButtonId>,
) -> Vec<TitleBarButtonEntry> {
    let mut normalized = normalize_titlebar_buttons(Some(entries));
    if target == Some(dragged) {
        return normalized;
    }
    let Some(dragged_index) = normalized
        .iter()
        .position(|entry| TitleBarButtonId::parse(&entry.id) == Some(dragged))
    else {
        return normalized;
    };
    let same_zone = normalized[dragged_index].zone == target_zone;
    if let Some(target_id) = target
        && let Some(target_index) = normalized.iter().position(|entry| {
            TitleBarButtonId::parse(&entry.id) == Some(target_id) && entry.zone == target_zone
        })
    {
        let insert_after = same_zone && dragged_index < target_index;
        let mut entry = normalized.remove(dragged_index);
        entry.zone = target_zone;
        let new_target_index = normalized
            .iter()
            .position(|existing| TitleBarButtonId::parse(&existing.id) == Some(target_id))
            .unwrap_or(normalized.len());
        let insert_at = if insert_after {
            (new_target_index + 1).min(normalized.len())
        } else {
            new_target_index
        };
        normalized.insert(insert_at, entry);
        return normalized;
    }
    set_titlebar_button_zone(&normalized, dragged, target_zone)
}

/// Moves a button up (`delta < 0`) or down (`delta > 0`) within its own zone;
/// it never crosses into another zone or past its zone's edge.
pub fn move_titlebar_button_in_zone(
    entries: &[TitleBarButtonEntry],
    id: TitleBarButtonId,
    delta: isize,
) -> Vec<TitleBarButtonEntry> {
    let mut normalized = normalize_titlebar_buttons(Some(entries));
    let Some(mut current) = normalized
        .iter()
        .position(|entry| TitleBarButtonId::parse(&entry.id) == Some(id))
    else {
        return normalized;
    };
    let zone = normalized[current].zone;
    for _ in 0..delta.unsigned_abs() {
        let neighbor = if delta < 0 {
            (0..current)
                .rev()
                .find(|&index| normalized[index].zone == zone)
        } else {
            ((current + 1)..normalized.len()).find(|&index| normalized[index].zone == zone)
        };
        let Some(neighbor) = neighbor else {
            break;
        };
        normalized.swap(current, neighbor);
        current = neighbor;
    }
    normalized
}

#[cfg(test)]
mod tests;
