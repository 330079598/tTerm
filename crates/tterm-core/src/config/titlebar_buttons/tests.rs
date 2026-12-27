use serde_json::json;

use super::*;

fn entry(id: TitleBarButtonId, zone: TitleBarButtonZone, visible: bool) -> TitleBarButtonEntry {
    TitleBarButtonEntry {
        id: id.as_str().to_owned(),
        zone,
        visible,
    }
}

fn ids(entries: &[TitleBarButtonEntry]) -> Vec<&str> {
    entries.iter().map(|entry| entry.id.as_str()).collect()
}

#[test]
fn every_button_is_listed_in_the_required_order() {
    assert_eq!(
        TitleBarButtonId::ALL
            .iter()
            .map(|id| id.as_str())
            .collect::<Vec<_>>(),
        [
            "saved_connections",
            "command_library",
            "tunnels",
            "transfers",
            "broadcast",
            "log_library",
            "layout_templates",
            "command_composer",
            "terminal_find",
            "split_right",
            "split_down",
            "reopen_closed_tab",
            "collapsed_tabs",
            "tab_picker",
            "updates",
            "settings",
        ]
    );
}

#[test]
fn parse_trims_and_ignores_case() {
    for id in TitleBarButtonId::ALL {
        assert_eq!(TitleBarButtonId::parse(id.as_str()), Some(*id));
        assert_eq!(
            TitleBarButtonId::parse(&format!("  {}  ", id.as_str().to_ascii_uppercase())),
            Some(*id)
        );
    }
    assert_eq!(TitleBarButtonId::parse("unknown"), None);
    assert_eq!(TitleBarButtonId::parse(""), None);
}

#[test]
fn defaults_match_the_feature_table() {
    let defaults = default_titlebar_buttons();
    assert_eq!(defaults.len(), 16);
    let visible: Vec<_> = defaults
        .iter()
        .filter(|entry| entry.visible)
        .map(|entry| entry.id.as_str())
        .collect();
    assert_eq!(
        visible,
        [
            "saved_connections",
            "command_library",
            "tunnels",
            "transfers",
            "broadcast",
            "log_library",
            "collapsed_tabs",
            "settings",
        ]
    );
    for entry in &defaults {
        let id = TitleBarButtonId::parse(&entry.id).expect("known id");
        assert_eq!(entry.zone, id.default_zone());
        assert_eq!(entry.visible, id.default_visible());
    }
    for id in TitleBarButtonId::ALL {
        let right = matches!(
            id,
            TitleBarButtonId::CollapsedTabs
                | TitleBarButtonId::TabPicker
                | TitleBarButtonId::Updates
                | TitleBarButtonId::Settings
        );
        assert_eq!(
            id.default_zone() == TitleBarButtonZone::Right,
            right,
            "{}",
            id.as_str()
        );
    }
    assert!(TitleBarButtonId::Settings.is_required());
    assert!(!TitleBarButtonId::Transfers.is_required() && TitleBarButtonId::Transfers.is_dynamic());
    for id in TitleBarButtonId::ALL {
        if *id != TitleBarButtonId::Settings {
            assert!(!id.is_required(), "{}", id.as_str());
        }
        if *id != TitleBarButtonId::Transfers {
            assert!(!id.is_dynamic(), "{}", id.as_str());
        }
    }
}

#[test]
fn entries_serialize_and_deserialize_with_snake_case_zones() {
    let entries = default_titlebar_buttons();
    let value = serde_json::to_value(&entries).expect("serialize entries");
    assert_eq!(value[0]["zone"], json!("after_tabs"));
    assert_eq!(value[12]["zone"], json!("right"));
    let parsed: Vec<TitleBarButtonEntry> =
        serde_json::from_value(value).expect("deserialize entries");
    assert_eq!(parsed, entries);
}

#[test]
fn normalize_without_entries_returns_the_defaults() {
    assert_eq!(normalize_titlebar_buttons(None), default_titlebar_buttons());
    assert_eq!(
        normalize_titlebar_buttons(Some(&[])),
        default_titlebar_buttons()
    );
}

#[test]
fn normalize_drops_unknown_duplicates_and_repairs_required_buttons() {
    let entries = vec![
        TitleBarButtonEntry {
            id: "  TUNNELS ".to_string(),
            zone: TitleBarButtonZone::Right,
            visible: false,
        },
        entry(
            TitleBarButtonId::Tunnels,
            TitleBarButtonZone::AfterTabs,
            true,
        ),
        TitleBarButtonEntry {
            id: "future_button".to_string(),
            zone: TitleBarButtonZone::Right,
            visible: true,
        },
        entry(TitleBarButtonId::Settings, TitleBarButtonZone::Right, false),
    ];

    let normalized = normalize_titlebar_buttons(Some(&entries));

    assert_eq!(normalized.len(), TitleBarButtonId::ALL.len());
    let tunnels = normalized
        .iter()
        .find(|entry| entry.id == "tunnels")
        .expect("tunnels kept");
    assert_eq!(tunnels.zone, TitleBarButtonZone::Right);
    assert!(!tunnels.visible);
    assert_eq!(normalized[0].id, "tunnels");
    assert_eq!(
        normalized
            .iter()
            .filter(|entry| entry.id == "tunnels")
            .count(),
        1
    );
    let settings = normalized
        .iter()
        .find(|entry| entry.id == "settings")
        .expect("settings present");
    assert!(settings.visible);
    for id in TitleBarButtonId::ALL {
        assert_eq!(
            normalized
                .iter()
                .filter(|entry| entry.id == id.as_str())
                .count(),
            1,
            "{}",
            id.as_str()
        );
    }
}

#[test]
fn zone_queries_preserve_order_and_filter_visibility() {
    let entries = vec![
        entry(
            TitleBarButtonId::SavedConnections,
            TitleBarButtonZone::Right,
            true,
        ),
        entry(
            TitleBarButtonId::CommandLibrary,
            TitleBarButtonZone::AfterTabs,
            false,
        ),
        entry(
            TitleBarButtonId::Tunnels,
            TitleBarButtonZone::AfterTabs,
            true,
        ),
        entry(TitleBarButtonId::Settings, TitleBarButtonZone::Right, true),
    ];

    let after_tabs = buttons_in_zone(&entries, TitleBarButtonZone::AfterTabs);
    assert_eq!(ids(&after_tabs)[0], "command_library");
    assert_eq!(ids(&after_tabs)[1], "tunnels");
    assert_eq!(
        visible_buttons_in_zone(&entries, TitleBarButtonZone::AfterTabs)[0],
        TitleBarButtonId::Tunnels
    );
    assert!(
        !visible_buttons_in_zone(&entries, TitleBarButtonZone::AfterTabs)
            .contains(&TitleBarButtonId::CommandLibrary)
    );

    let right = buttons_in_zone(&entries, TitleBarButtonZone::Right);
    assert_eq!(ids(&right)[0], "saved_connections");
    assert_eq!(ids(&right)[1], "settings");
    let visible_right = visible_buttons_in_zone(&entries, TitleBarButtonZone::Right);
    assert_eq!(
        visible_right,
        vec![
            TitleBarButtonId::SavedConnections,
            TitleBarButtonId::Settings,
            TitleBarButtonId::CollapsedTabs
        ]
    );
}

#[test]
fn visibility_lookup_uses_normalized_entries() {
    let entries = vec![entry(
        TitleBarButtonId::LogLibrary,
        TitleBarButtonZone::AfterTabs,
        true,
    )];
    assert!(is_titlebar_button_visible(
        &entries,
        TitleBarButtonId::LogLibrary
    ));
    assert!(!is_titlebar_button_visible(
        &entries,
        TitleBarButtonId::TabPicker
    ));
    assert!(is_titlebar_button_visible(&[], TitleBarButtonId::Settings));
}

#[test]
fn toggle_flips_optional_buttons_and_never_hides_settings() {
    let defaults = default_titlebar_buttons();
    let hidden = toggle_titlebar_button(&defaults, TitleBarButtonId::Tunnels);
    assert!(!is_titlebar_button_visible(
        &hidden,
        TitleBarButtonId::Tunnels
    ));
    let shown = toggle_titlebar_button(&hidden, TitleBarButtonId::Tunnels);
    assert!(is_titlebar_button_visible(
        &shown,
        TitleBarButtonId::Tunnels
    ));

    let required = toggle_titlebar_button(&defaults, TitleBarButtonId::Settings);
    assert!(is_titlebar_button_visible(
        &required,
        TitleBarButtonId::Settings
    ));
}

#[test]
fn set_zone_moves_the_button_to_the_end_of_the_target_zone() {
    let defaults = default_titlebar_buttons();
    let moved = set_titlebar_button_zone(
        &defaults,
        TitleBarButtonId::Tunnels,
        TitleBarButtonZone::Right,
    );
    assert_eq!(
        buttons_in_zone(&moved, TitleBarButtonZone::Right)
            .last()
            .map(|entry| entry.id.as_str()),
        Some("tunnels")
    );
    let after_tabs = buttons_in_zone(&moved, TitleBarButtonZone::AfterTabs);
    assert_eq!(
        ids(&after_tabs),
        [
            "saved_connections",
            "command_library",
            "transfers",
            "broadcast",
            "log_library",
            "layout_templates",
            "command_composer",
            "terminal_find",
            "split_right",
            "split_down",
            "reopen_closed_tab",
        ]
    );

    let back = set_titlebar_button_zone(
        &moved,
        TitleBarButtonId::Tunnels,
        TitleBarButtonZone::AfterTabs,
    );
    assert_eq!(
        buttons_in_zone(&back, TitleBarButtonZone::AfterTabs)
            .last()
            .map(|entry| entry.id.as_str()),
        Some("tunnels")
    );
}

#[test]
fn setting_the_current_zone_moves_the_button_to_the_end_of_that_zone() {
    let defaults = default_titlebar_buttons();
    let moved = set_titlebar_button_zone(
        &defaults,
        TitleBarButtonId::CollapsedTabs,
        TitleBarButtonZone::Right,
    );
    let right = buttons_in_zone(&moved, TitleBarButtonZone::Right);
    assert_eq!(
        ids(&right),
        ["tab_picker", "updates", "settings", "collapsed_tabs"]
    );
}

#[test]
fn move_in_zone_swaps_only_within_the_same_zone() {
    let defaults = default_titlebar_buttons();
    let moved = move_titlebar_button_in_zone(&defaults, TitleBarButtonId::CommandLibrary, -1);
    let after_tabs = buttons_in_zone(&moved, TitleBarButtonZone::AfterTabs);
    assert_eq!(ids(&after_tabs)[0], "command_library");
    assert_eq!(ids(&after_tabs)[1], "saved_connections");

    let moved = move_titlebar_button_in_zone(&defaults, TitleBarButtonId::SavedConnections, -1);
    assert_eq!(
        ids(&buttons_in_zone(&moved, TitleBarButtonZone::AfterTabs)),
        ids(&buttons_in_zone(&defaults, TitleBarButtonZone::AfterTabs))
    );

    let moved = move_titlebar_button_in_zone(&defaults, TitleBarButtonId::ReopenClosedTab, -1);
    let after_tabs = buttons_in_zone(&moved, TitleBarButtonZone::AfterTabs);
    assert_eq!(ids(&after_tabs)[10], "reopen_closed_tab");
    assert_eq!(ids(&after_tabs)[11], "split_down");

    let moved = move_titlebar_button_in_zone(&defaults, TitleBarButtonId::CollapsedTabs, 1);
    let right = buttons_in_zone(&moved, TitleBarButtonZone::Right);
    assert_eq!(
        ids(&right),
        ["tab_picker", "collapsed_tabs", "updates", "settings"]
    );

    let moved = move_titlebar_button_in_zone(&defaults, TitleBarButtonId::Settings, 1);
    assert_eq!(
        ids(&buttons_in_zone(&moved, TitleBarButtonZone::Right)),
        ids(&buttons_in_zone(&defaults, TitleBarButtonZone::Right))
    );
    let moved = move_titlebar_button_in_zone(&defaults, TitleBarButtonId::Settings, -1);
    let right = buttons_in_zone(&moved, TitleBarButtonZone::Right);
    assert_eq!(
        ids(&right),
        ["collapsed_tabs", "tab_picker", "settings", "updates"]
    );
    assert_eq!(
        ids(&buttons_in_zone(&moved, TitleBarButtonZone::AfterTabs)),
        ids(&buttons_in_zone(&defaults, TitleBarButtonZone::AfterTabs))
    );
}

#[test]
fn reorder_dragging_down_in_the_same_zone_inserts_after_the_target() {
    let defaults = default_titlebar_buttons();
    let adjacent = reorder_titlebar_button(
        &defaults,
        TitleBarButtonId::SavedConnections,
        TitleBarButtonZone::AfterTabs,
        Some(TitleBarButtonId::CommandLibrary),
    );
    assert_eq!(
        ids(&buttons_in_zone(&adjacent, TitleBarButtonZone::AfterTabs))[..4],
        [
            "command_library",
            "saved_connections",
            "tunnels",
            "transfers",
        ]
    );

    let last = reorder_titlebar_button(
        &defaults,
        TitleBarButtonId::SavedConnections,
        TitleBarButtonZone::AfterTabs,
        Some(TitleBarButtonId::ReopenClosedTab),
    );
    let after_tabs = buttons_in_zone(&last, TitleBarButtonZone::AfterTabs);
    assert_eq!(after_tabs[0].id, "command_library");
    assert_eq!(
        after_tabs.last().map(|entry| entry.id.as_str()),
        Some("saved_connections")
    );
}

#[test]
fn reorder_dragging_up_in_the_same_zone_inserts_before_the_target() {
    let defaults = default_titlebar_buttons();
    let adjacent = reorder_titlebar_button(
        &defaults,
        TitleBarButtonId::CommandLibrary,
        TitleBarButtonZone::AfterTabs,
        Some(TitleBarButtonId::SavedConnections),
    );
    assert_eq!(
        ids(&buttons_in_zone(&adjacent, TitleBarButtonZone::AfterTabs))[..4],
        [
            "command_library",
            "saved_connections",
            "tunnels",
            "transfers",
        ]
    );

    let first = reorder_titlebar_button(
        &defaults,
        TitleBarButtonId::Tunnels,
        TitleBarButtonZone::AfterTabs,
        Some(TitleBarButtonId::SavedConnections),
    );
    assert_eq!(
        ids(&buttons_in_zone(&first, TitleBarButtonZone::AfterTabs))[..4],
        [
            "tunnels",
            "saved_connections",
            "command_library",
            "transfers",
        ]
    );
}

#[test]
fn reorder_dropping_onto_self_leaves_the_layout_unchanged() {
    let defaults = default_titlebar_buttons();
    let unchanged = reorder_titlebar_button(
        &defaults,
        TitleBarButtonId::Tunnels,
        TitleBarButtonZone::AfterTabs,
        Some(TitleBarButtonId::Tunnels),
    );
    assert_eq!(unchanged, normalize_titlebar_buttons(Some(&defaults)));

    let other_zone_target = reorder_titlebar_button(
        &defaults,
        TitleBarButtonId::Tunnels,
        TitleBarButtonZone::Right,
        Some(TitleBarButtonId::Tunnels),
    );
    assert_eq!(other_zone_target, unchanged);
}

#[test]
fn reorder_across_zones_onto_a_button_inserts_before_it() {
    let defaults = default_titlebar_buttons();
    let moved = reorder_titlebar_button(
        &defaults,
        TitleBarButtonId::SavedConnections,
        TitleBarButtonZone::Right,
        Some(TitleBarButtonId::Updates),
    );
    assert_eq!(
        ids(&buttons_in_zone(&moved, TitleBarButtonZone::Right)),
        [
            "collapsed_tabs",
            "tab_picker",
            "saved_connections",
            "updates",
            "settings",
        ]
    );
    assert!(
        !buttons_in_zone(&moved, TitleBarButtonZone::AfterTabs)
            .iter()
            .any(|entry| entry.id == "saved_connections")
    );
}

#[test]
fn reorder_onto_the_zone_container_appends_to_the_end() {
    let defaults = default_titlebar_buttons();
    let appended = reorder_titlebar_button(
        &defaults,
        TitleBarButtonId::SavedConnections,
        TitleBarButtonZone::Right,
        None,
    );
    let right = buttons_in_zone(&appended, TitleBarButtonZone::Right);
    assert_eq!(
        ids(&right),
        [
            "collapsed_tabs",
            "tab_picker",
            "updates",
            "settings",
            "saved_connections",
        ]
    );

    let all_after_tabs: Vec<TitleBarButtonEntry> = defaults
        .iter()
        .cloned()
        .map(|mut entry| {
            entry.zone = TitleBarButtonZone::AfterTabs;
            entry
        })
        .collect();
    let moved = reorder_titlebar_button(
        &all_after_tabs,
        TitleBarButtonId::SavedConnections,
        TitleBarButtonZone::Right,
        None,
    );
    let right = buttons_in_zone(&moved, TitleBarButtonZone::Right);
    assert_eq!(ids(&right), ["saved_connections"]);
}
