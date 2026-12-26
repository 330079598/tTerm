//! Specification tests transcribed from `src/lib/collapsedTabs.test.ts`, the
//! `tab_detail` of `CollapsedSetItem.tsx`, and the stored JSON shape.

use super::*;
use crate::workspace::tab_groups::{PaneNode, SplitOrientation, pane_leaf};
use serde_json::json;

fn ids(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

fn tab(id: &str, overrides: Value) -> Tab {
    let mut value = json!({
        "id": id,
        "title": id,
        "type": "terminal",
        "isActive": false,
        "sessionNonce": 2,
        "pid": 7,
        "connection": { "type": "terminal", "cwd": format!("/work/{id}") },
    });
    let fields = value.as_object_mut().expect("the fixture is an object");
    for (key, value) in overrides.as_object().expect("overrides are an object") {
        if value.is_null() {
            fields.shift_remove(key);
        } else {
            fields.insert(key.clone(), value.clone());
        }
    }
    serde_json::from_value(value).expect("the fixture is a tab")
}

fn page() -> Value {
    json!({ "type": "settings", "connection": null })
}

fn single(id: &str) -> TabGroup {
    TabGroup {
        id: format!("g-{id}"),
        root: pane_leaf(id),
        active_tab_id: id.to_owned(),
        zoomed_tab_id: None,
    }
}

fn split(children: Vec<PaneNode>, sizes: Vec<f64>) -> PaneNode {
    PaneNode::Split {
        orientation: SplitOrientation::Horizontal,
        children,
        sizes,
    }
}

fn split_group() -> TabGroup {
    TabGroup {
        id: "g-split".to_owned(),
        root: split(vec![pane_leaf("b"), pane_leaf("c")], vec![0.5, 0.5]),
        active_tab_id: "c".to_owned(),
        zoomed_tab_id: None,
    }
}

fn titles(tabs: &[ClosedTab]) -> Vec<&str> {
    tabs.iter().map(ClosedTab::title).collect()
}

fn group(id: &str, tabs: &[&str]) -> CollapsedGroup {
    CollapsedGroup {
        id: id.to_owned(),
        tabs: tabs
            .iter()
            .map(|title| {
                ClosedTab::from_map(
                    json!({ "title": title, "type": "terminal" })
                        .as_object()
                        .cloned()
                        .expect("the fixture is an object"),
                )
            })
            .collect(),
        content_keys: vec![None; tabs.len()],
        shape: LayoutShape::Pane,
        active_index: 0,
        pinned: false,
    }
}

fn set(id: &str, group_ids: &[&str]) -> CollapsedSet {
    CollapsedSet {
        id: id.to_owned(),
        collapsed_at: 1,
        groups: group_ids
            .iter()
            .map(|group_id| group(group_id, &[group_id]))
            .collect(),
        pinned: false,
        name: None,
        updated_at: None,
    }
}

fn pinned(mut value: CollapsedSet) -> CollapsedSet {
    value.pinned = true;
    value
}

#[test]
fn collapsible_groups_leave_out_tabs_of_the_bar_holding_only_pages() {
    let tabs = [tab("a", json!({})), tab("s", page())];
    let groups = [single("a"), single("s")];
    assert_eq!(collapsible_group_ids(&tabs, &groups), ids(&["g-a"]));
}

#[test]
fn collapsing_keeps_each_tab_of_the_bar_with_its_split_and_focused_pane() {
    let tabs = [
        tab("a", json!({})),
        tab("b", json!({ "type": "ssh" })),
        tab("c", json!({})),
    ];
    let groups = [single("a"), split_group()];
    let mut next = 0;
    let set = collapsed_set_of(
        &tabs,
        &groups,
        &ids(&["g-a", "g-split"]),
        100,
        || {
            next += 1;
            format!("id-{next}")
        },
        |_| None,
    )
    .expect("both groups hold sessions");

    assert_eq!(set.collapsed_at, 100);
    assert_eq!(set.groups.len(), 2);
    assert_eq!(titles(&set.groups[0].tabs), ["a"]);
    assert_eq!(set.groups[0].shape, LayoutShape::Pane);
    assert_eq!(titles(&set.groups[1].tabs), ["b", "c"]);
    assert!(matches!(set.groups[1].shape, LayoutShape::Split { .. }));
    assert_eq!(set.groups[1].active_index, 1);
    assert!(set.groups[1].tabs[0].field("pid").is_none());
    assert!(set.groups[1].tabs[0].field("id").is_none());
}

#[test]
fn collapsing_keeps_a_local_tabs_directory_so_it_starts_there_again() {
    let set = collapsed_set_of(
        &[tab("a", json!({}))],
        &[single("a")],
        &ids(&["g-a"]),
        1,
        || "id".to_owned(),
        |_| None,
    )
    .expect("the group holds a session");
    let connection = set.groups[0].tabs[0]
        .field("connection")
        .expect("a local tab keeps its connection");
    assert_eq!(connection["cwd"], "/work/a");
}

#[test]
fn collapsing_only_takes_the_tabs_of_the_bar_asked_for() {
    let tabs = [
        tab("a", json!({})),
        tab("b", json!({})),
        tab("c", json!({})),
    ];
    let groups = [single("a"), split_group()];
    let set = collapsed_set_of(
        &tabs,
        &groups,
        &ids(&["g-split"]),
        1,
        || "id".to_owned(),
        |_| None,
    )
    .expect("the split holds sessions");
    assert_eq!(
        set.groups
            .iter()
            .map(|group| group.tabs.len())
            .collect::<Vec<_>>(),
        [2]
    );
}

#[test]
fn collapsing_is_none_when_nothing_holds_a_session() {
    let tabs = [tab("s", page())];
    assert_eq!(
        collapsed_set_of(
            &tabs,
            &[single("s")],
            &ids(&["g-s"]),
            1,
            || "id".to_owned(),
            |_| None,
        ),
        None
    );
}

#[test]
fn collapsing_keeps_each_panes_content_under_a_key_in_the_order_of_the_split() {
    let tabs = [tab("b", json!({})), tab("c", json!({})), tab("s", page())];
    let with_page = TabGroup {
        id: "g-split".to_owned(),
        root: split(
            vec![pane_leaf("b"), pane_leaf("s"), pane_leaf("c")],
            vec![0.3, 0.3, 0.4],
        ),
        active_tab_id: "c".to_owned(),
        zoomed_tab_id: None,
    };
    let set = collapsed_set_of(
        &tabs,
        &[with_page],
        &ids(&["g-split"]),
        1,
        || "id".to_owned(),
        |id| (id == "c").then(|| format!("key-{id}")),
    )
    .expect("the split holds sessions");
    assert_eq!(titles(&set.groups[0].tabs), ["b", "c"]);
    assert_eq!(set.groups[0].content_keys, [None, Some("key-c".to_owned())]);
}

#[test]
fn the_newest_set_goes_first() {
    let sets = add_collapsed_set(&[set("old", &["x"])], set("new", &["y"]));
    assert_eq!(
        sets.iter().map(|set| set.id.as_str()).collect::<Vec<_>>(),
        ["new", "old"]
    );
}

#[test]
fn dropping_the_last_tab_of_a_set_drops_the_set() {
    let sets = [set("one", &["x", "y"]), set("two", &["z"])];
    let fewer = remove_collapsed_group(&sets, "one", "x", 50);
    assert_eq!(fewer[0].updated_at, Some(50));
    assert_eq!(
        fewer[0]
            .groups
            .iter()
            .map(|group| group.id.as_str())
            .collect::<Vec<_>>(),
        ["y"]
    );
    assert_eq!(
        remove_collapsed_group(&sets, "two", "z", 50)
            .iter()
            .map(|set| set.id.as_str())
            .collect::<Vec<_>>(),
        ["one"]
    );
    assert_eq!(
        remove_collapsed_set(&sets, "one")
            .iter()
            .map(|set| set.id.as_str())
            .collect::<Vec<_>>(),
        ["two"]
    );
}

#[test]
fn counting_the_sessions_counts_every_tab_of_every_set() {
    assert_eq!(
        count_collapsed_tabs(&[set("one", &["x", "y"]), set("two", &["z"])]),
        3
    );
}

#[test]
fn a_collapsed_tab_of_the_bar_goes_back_at_the_end() {
    let layout = collapsed_group_layout(&set("one", &["x"]).groups[0]);
    let ClosedLayout::Group {
        active_index,
        index,
        ..
    } = layout
    else {
        panic!("a collapsed group reopens as a group");
    };
    assert_eq!(active_index, 0);
    assert_eq!(index, i64::MAX);
}

#[test]
fn tab_detail_names_the_host_of_a_connection() {
    let ssh = |connection: Value| {
        ClosedTab::from_map(
            json!({ "type": "ssh", "title": "prod", "connection": connection })
                .as_object()
                .cloned()
                .expect("the fixture is an object"),
        )
    };
    assert_eq!(
        tab_detail(&ssh(json!({ "host": "example.com", "username": "me" }))),
        Some("me@example.com".to_owned())
    );
    assert_eq!(
        tab_detail(&ssh(
            json!({ "host": "example.com", "username": "me", "port": 2222 })
        )),
        Some("me@example.com:2222".to_owned())
    );
    assert_eq!(
        tab_detail(&ssh(
            json!({ "host": "example.com", "username": "me", "port": 22 })
        )),
        Some("me@example.com".to_owned())
    );
    assert_eq!(
        tab_detail(&ssh(json!({ "host": "example.com" }))),
        Some("example.com".to_owned())
    );
}

#[test]
fn tab_detail_falls_back_to_the_directory_of_a_local_tab() {
    let local = |connection: Value| {
        ClosedTab::from_map(
            json!({ "type": "terminal", "title": "shell", "connection": connection })
                .as_object()
                .cloned()
                .expect("the fixture is an object"),
        )
    };
    assert_eq!(
        tab_detail(&local(json!({ "cwd": "  /work/a  " }))),
        Some("/work/a".to_owned())
    );
    assert_eq!(tab_detail(&local(json!({ "cwd": "   " }))), None);
    assert_eq!(tab_detail(&local(json!({ "host": "example.com" }))), None);
    assert_eq!(
        tab_detail(&local(json!({ "host": "", "cwd": "/work/a" }))),
        Some("/work/a".to_owned())
    );
    assert_eq!(
        tab_detail(&ClosedTab::from_map(
            json!({ "type": "terminal", "title": "shell" })
                .as_object()
                .cloned()
                .expect("the fixture is an object")
        )),
        None
    );
}

#[test]
fn a_saved_snapshot_is_the_tab_it_opens_again() {
    let closed = ClosedTab::from_map(
        json!({
            "title": "prod",
            "type": "ssh",
            "isActive": true,
            "connection": { "type": "ssh", "host": "example.com" },
        })
        .as_object()
        .cloned()
        .expect("the fixture is an object"),
    );
    assert_eq!(closed.title(), "prod");
    assert_eq!(closed.tab_type(), Some(TabType::Ssh));
    let tab = closed.to_tab().expect("the snapshot is a tab");
    assert!(!tab.is_active);
    assert_eq!(tab.title, "prod");
    assert_eq!(tab.tab_type, TabType::Ssh);
    assert_eq!(
        ClosedTab::from_map(Map::new()).tab_type(),
        None,
        "a snapshot without a kind names none"
    );
}

#[test]
fn content_keys_of_keeps_only_the_keys_that_were_saved() {
    let mut first = group("g1", &["a", "b"]);
    first.content_keys = vec![None, Some("key-b".to_owned())];
    let mut second = group("g2", &["c"]);
    second.content_keys = vec![Some("key-c".to_owned())];
    assert_eq!(content_keys_of(&[first, second]), ["key-b", "key-c"]);
}

#[test]
fn parsing_reads_back_what_was_saved() {
    let saved = json!([{
        "id": "s",
        "collapsedAt": 5,
        "groups": [{
            "id": "g",
            "tabs": [{ "title": "a", "type": "terminal" }],
            "contentKeys": ["k"],
            "shape": { "type": "pane" },
            "activeIndex": 0,
        }],
    }]);
    let sets = parse_collapsed_sets(&saved);
    assert_eq!(sets.len(), 1);
    assert_eq!(sets[0].id, "s");
    assert_eq!(sets[0].collapsed_at, 5);
    assert_eq!(sets[0].groups[0].id, "g");
    assert_eq!(titles(&sets[0].groups[0].tabs), ["a"]);
    assert_eq!(
        sets[0].groups[0].content_keys,
        [Some("k".to_owned())],
        "the saved key is kept"
    );
    assert_eq!(sets[0].groups[0].shape, LayoutShape::Pane);
    assert_eq!(sets[0].groups[0].active_index, 0);
    assert_eq!(
        serde_json::to_value(&sets).expect("the sets serialize"),
        saved,
        "reading and writing keeps the shape the web client stores"
    );
}

#[test]
fn parsing_drops_what_no_longer_makes_sense() {
    let saved = json!([{
        "id": "s",
        "collapsedAt": 1,
        "groups": [{
            "id": "g",
            "tabs": [{ "title": "a", "type": "terminal" }],
            "contentKeys": ["k"],
            "shape": { "type": "pane" },
            "activeIndex": 0,
        }],
    }]);
    assert_eq!(parse_collapsed_sets(&Value::Null), Vec::new());
    let mut without_time = saved.clone();
    without_time[0]
        .as_object_mut()
        .expect("the entry is an object")
        .shift_remove("collapsedAt");
    assert_eq!(parse_collapsed_sets(&without_time), Vec::new());

    let mismatched = json!({
        "id": "g",
        "tabs": [{ "title": "a", "type": "terminal" }],
        "shape": { "type": "split", "orientation": "horizontal" },
    });
    let page = json!({ "id": "g", "tabs": [{ "title": "s", "type": "settings" }], "shape": { "type": "pane" } });
    assert_eq!(
        parse_collapsed_sets(&json!([{
            "id": "s",
            "collapsedAt": 1,
            "groups": [mismatched, page],
        }])),
        Vec::new()
    );
}

#[test]
fn parsing_reads_groups_saved_without_content_as_having_none() {
    let saved = json!([{
        "id": "s",
        "collapsedAt": 1,
        "groups": [{
            "id": "g",
            "tabs": [{ "title": "a", "type": "terminal" }],
            "shape": { "type": "pane" },
            "activeIndex": 0,
        }],
    }]);
    assert_eq!(
        parse_collapsed_sets(&saved)[0].groups[0].content_keys,
        [None]
    );
}

#[test]
fn parsing_pads_the_content_keys_to_the_tabs_it_kept() {
    let saved = json!([{
        "id": "s",
        "collapsedAt": 1,
        "groups": [{
            "id": "g",
            "tabs": [
                { "title": "a", "type": "terminal" },
                { "title": "b", "type": "ssh" },
            ],
            "contentKeys": ["k"],
            "shape": {
                "type": "split",
                "orientation": "horizontal",
                "children": [{ "type": "pane" }, { "type": "pane" }],
                "sizes": [0.5, 0.5],
            },
            "activeIndex": 1,
        }],
    }]);
    let group = &parse_collapsed_sets(&saved)[0].groups[0];
    assert_eq!(group.content_keys, [Some("k".to_owned()), None]);
    assert_eq!(group.active_index, 1);
}

#[test]
fn parsing_falls_back_to_the_first_pane_for_a_focus_out_of_range() {
    let group = json!({
        "id": "g",
        "tabs": [{ "title": "a", "type": "terminal" }],
        "contentKeys": ["k"],
        "shape": { "type": "pane" },
        "activeIndex": 4,
    });
    let saved = json!([{ "id": "s", "collapsedAt": 1, "groups": [group] }]);
    assert_eq!(parse_collapsed_sets(&saved)[0].groups[0].active_index, 0);
}

#[test]
fn parsing_a_set_written_by_the_backend_keeps_its_shape() {
    // The shape `session_restore::collapsed` stores, with a secret already dropped.
    let saved = json!([{
        "id": "s",
        "collapsedAt": 3,
        "groups": [{
            "id": "g",
            "tabs": [{
                "title": "prod",
                "type": "ssh",
                "quickConnect": false,
                "connection": { "type": "ssh", "host": "h", "port": 2222, "username": "me" },
            }],
            "contentKeys": [null],
            "shape": { "type": "pane" },
            "activeIndex": 0,
        }],
    }]);
    let sets = parse_collapsed_sets(&saved);
    assert_eq!(sets.len(), 1);
    assert_eq!(
        tab_detail(&sets[0].groups[0].tabs[0]),
        Some("me@h:2222".to_owned())
    );
    assert_eq!(
        serde_json::to_value(&sets).expect("the sets serialize"),
        saved,
        "the set the backend wrote reads back unchanged"
    );
}

#[test]
fn parsing_reads_pin_name_and_update_time_and_orders_pinned_first() {
    let saved = json!([
        {
            "id": "plain",
            "collapsedAt": 2,
            "groups": [{ "id": "g1", "tabs": [{ "title": "a", "type": "terminal" }], "shape": { "type": "pane" }, "activeIndex": 0 }],
        },
        {
            "id": "named",
            "collapsedAt": 3,
            "pinned": true,
            "name": "  deploy  ",
            "updatedAt": 9,
            "groups": [{ "id": "g2", "tabs": [{ "title": "b", "type": "terminal" }], "shape": { "type": "pane" }, "activeIndex": 0 }],
        },
        {
            "id": "blank",
            "collapsedAt": 4,
            "name": "   ",
            "groups": [{ "id": "g3", "tabs": [{ "title": "c", "type": "terminal" }], "shape": { "type": "pane" }, "activeIndex": 0 }],
        },
    ]);
    let sets = parse_collapsed_sets(&saved);
    assert_eq!(
        sets.iter().map(|set| set.id.as_str()).collect::<Vec<_>>(),
        ["named", "plain", "blank"]
    );
    assert!(sets[0].pinned);
    assert_eq!(sets[0].name.as_deref(), Some("deploy"));
    assert_eq!(sets[0].updated_at, Some(9));
    assert!(!sets[1].pinned);
    assert_eq!(sets[1].name, None);
    assert_eq!(sets[1].updated_at, None);
    assert_eq!(sets[2].name, None);
}

#[test]
fn default_sets_keep_the_legacy_serialized_shape() {
    let legacy = json!([{
        "id": "old",
        "collapsedAt": 1,
        "groups": [{
            "id": "g",
            "tabs": [{ "title": "a", "type": "terminal" }],
            "contentKeys": [null],
            "shape": { "type": "pane" },
            "activeIndex": 0,
        }],
    }]);
    let sets = parse_collapsed_sets(&legacy);
    assert_eq!(serde_json::to_value(&sets).expect("sets serialize"), legacy);

    let mut rich = parsed_single("rich");
    rich.pinned = true;
    rich.name = Some("ops".to_owned());
    rich.updated_at = Some(42);
    let value = serde_json::to_value(&[rich]).expect("set serializes");
    assert_eq!(value[0]["pinned"], true);
    assert_eq!(value[0]["name"], "ops");
    assert_eq!(value[0]["updatedAt"], 42);
}

fn parsed_single(id: &str) -> CollapsedSet {
    let saved = json!([{
        "id": id,
        "collapsedAt": 1,
        "groups": [{
            "id": "g",
            "tabs": [{ "title": "a", "type": "terminal" }],
            "shape": { "type": "pane" },
            "activeIndex": 0,
        }],
    }]);
    parse_collapsed_sets(&saved).remove(0)
}

#[test]
fn adding_a_set_places_it_at_the_top_of_its_section() {
    let sets = [pinned(set("pinned-old", &["a"])), set("plain-old", &["b"])];
    let added_pinned = add_collapsed_set(&sets, pinned(set("pinned-new", &["c"])));
    assert_eq!(
        added_pinned
            .iter()
            .map(|set| set.id.as_str())
            .collect::<Vec<_>>(),
        ["pinned-new", "pinned-old", "plain-old"]
    );
    let added_plain = add_collapsed_set(&sets, set("plain-new", &["d"]));
    assert_eq!(
        added_plain
            .iter()
            .map(|set| set.id.as_str())
            .collect::<Vec<_>>(),
        ["pinned-old", "plain-new", "plain-old"]
    );
}

#[test]
fn toggling_pin_moves_sets_between_sections_and_records_the_time() {
    let sets = [set("a", &["x"]), set("b", &["y"])];
    let toggled = toggle_pin_collapsed_set(&sets, "b", 50);
    assert_eq!(
        toggled
            .iter()
            .map(|set| set.id.as_str())
            .collect::<Vec<_>>(),
        ["b", "a"]
    );
    assert!(toggled[0].pinned);
    assert_eq!(toggled[0].updated_at, Some(50));
    assert_eq!(toggled[1].updated_at, None);

    let unpinned = toggle_pin_collapsed_set(&toggled, "b", 60);
    assert_eq!(
        unpinned
            .iter()
            .map(|set| set.id.as_str())
            .collect::<Vec<_>>(),
        ["b", "a"]
    );
    assert!(!unpinned[0].pinned);
    assert_eq!(unpinned[0].updated_at, Some(60));
}

#[test]
fn toggling_the_set_pin_clears_stale_group_pins() {
    let mut mixed = set("a", &["x", "y"]);
    mixed.groups[0].pinned = true;
    let pinned_set = toggle_pin_collapsed_set(&[mixed], "a", 50);
    assert!(pinned_set[0].pinned);
    assert!(pinned_set[0].groups.iter().all(|group| !group.pinned));
}

#[test]
fn renaming_trims_and_clears_blank_names_and_records_the_time() {
    let sets = [set("a", &["x"])];
    let renamed = rename_collapsed_set(&sets, "a", Some("  ops  "), 70);
    assert_eq!(renamed[0].name.as_deref(), Some("ops"));
    assert_eq!(renamed[0].updated_at, Some(70));

    let cleared = rename_collapsed_set(&renamed, "a", Some("   "), 80);
    assert_eq!(cleared[0].name, None);
    assert_eq!(cleared[0].updated_at, Some(80));
    assert_eq!(cleared[0].collapsed_at, 1);

    let removed = rename_collapsed_set(&cleared, "a", None, 90);
    assert_eq!(removed[0].name, None);
    assert_eq!(removed[0].updated_at, Some(90));
}

#[test]
fn clearing_keeps_only_pinned_sets_and_reports_whether_any_are_unpinned() {
    let sets = [pinned(set("p", &["a"])), set("u", &["b"])];
    assert!(has_unpinned_collapsed_sets(&sets));
    let kept = clear_unpinned_collapsed_sets(&sets, 50);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].id, "p");
    assert!(!has_unpinned_collapsed_sets(&kept));
    assert!(!has_unpinned_collapsed_sets(&[]));
}

#[test]
fn effective_update_time_falls_back_to_collapse_time() {
    let plain = set("a", &["x"]);
    assert_eq!(effective_updated_at(&plain), 1);
    let mut updated = plain;
    updated.updated_at = Some(99);
    assert_eq!(effective_updated_at(&updated), 99);
}

#[test]
fn sorting_is_a_stable_partition() {
    let sorted = sort_collapsed_sets(vec![
        set("u1", &["a"]),
        pinned(set("p1", &["b"])),
        set("u2", &["c"]),
        pinned(set("p2", &["d"])),
    ]);
    assert_eq!(
        sorted.iter().map(|set| set.id.as_str()).collect::<Vec<_>>(),
        ["p1", "p2", "u1", "u2"]
    );
}

#[test]
fn toggling_a_group_pin_pins_one_group_and_unpins_one_group_of_a_pinned_set() {
    let sets = [set("plain", &["a", "b"]), set("other", &["x"])];
    let pinned_group = toggle_pin_collapsed_group(&sets, "plain", "a", 5);
    assert!(!pinned_group[0].pinned);
    assert!(pinned_group[0].groups[0].pinned);
    assert!(!pinned_group[0].groups[1].pinned);
    assert_eq!(pinned_group[0].updated_at, Some(5));
    assert_eq!(pinned_group[1], sets[1]);

    let unpinned_group = toggle_pin_collapsed_group(&pinned_group, "plain", "a", 6);
    assert!(!unpinned_group[0].groups[0].pinned);
    assert_eq!(unpinned_group[0].updated_at, Some(6));

    let whole = pinned(set("whole", &["a", "b"]));
    let split = toggle_pin_collapsed_group(&[whole], "whole", "a", 7);
    assert!(!split[0].pinned);
    assert!(!split[0].groups[0].pinned);
    assert!(split[0].groups[1].pinned);
    assert_eq!(split[0].updated_at, Some(7));

    let single = pinned(set("single", &["a"]));
    let unpinned = toggle_pin_collapsed_group(&[single], "single", "a", 8);
    assert!(!unpinned[0].pinned);
    assert!(!unpinned[0].groups[0].pinned);
}

#[test]
fn clearing_and_filtering_keep_individually_pinned_groups_in_unpinned_sets() {
    let mut mixed = set("mixed", &["a", "b"]);
    mixed.groups[0].pinned = true;
    let sets = [
        pinned(set("whole", &["p", "q"])),
        mixed.clone(),
        set("plain", &["c"]),
    ];
    assert_eq!(count_collapsed_groups(&sets), 2 + 2 + 1);
    assert_eq!(count_pinned_collapsed_groups(&sets), 2 + 1);
    assert!(has_unpinned_collapsed_sets(&sets));

    let kept = clear_unpinned_collapsed_sets(&sets, 50);
    assert_eq!(kept.len(), 2);
    assert_eq!(kept[0].id, "whole");
    assert!(kept[0].pinned);
    assert_eq!(kept[0].groups.len(), 2);
    assert_eq!(kept[1].id, "mixed");
    assert!(!kept[1].pinned);
    assert_eq!(kept[1].groups.len(), 1);
    assert_eq!(kept[1].groups[0].id, "a");
    assert!(kept[1].groups[0].pinned);
    assert!(!has_unpinned_collapsed_sets(&kept));

    let pinned_only = filter_pinned_collapsed_sets(&sets);
    assert_eq!(pinned_only.len(), 2);
    assert_eq!(pinned_only[0].id, "whole");
    assert_eq!(pinned_only[0].groups.len(), 2);
    assert_eq!(pinned_only[1].id, "mixed");
    assert!(!pinned_only[1].pinned);
    assert_eq!(pinned_only[1].groups.len(), 1);
    assert_eq!(pinned_only[1].groups[0].id, "a");
    assert!(pinned_only[1].groups[0].pinned);
}

#[test]
fn parsing_reads_an_optional_group_pin_flag_and_keeps_the_legacy_shape() {
    let saved = json!([{
        "id": "s",
        "collapsedAt": 1,
        "groups": [
            {
                "id": "legacy",
                "tabs": [{ "title": "a", "type": "terminal" }],
                "shape": { "type": "pane" },
                "activeIndex": 0,
            },
            {
                "id": "starred",
                "tabs": [{ "title": "b", "type": "terminal" }],
                "shape": { "type": "pane" },
                "activeIndex": 0,
                "pinned": true,
            },
        ],
    }]);
    let sets = parse_collapsed_sets(&saved);
    assert!(!sets[0].groups[0].pinned);
    assert!(sets[0].groups[1].pinned);
    let serialized = serde_json::to_value(&sets).expect("sets serialize");
    assert!(serialized[0]["groups"][0].get("pinned").is_none());
    assert_eq!(serialized[0]["groups"][1]["pinned"], true);
}

fn closed_tab(value: Value) -> ClosedTab {
    ClosedTab::from_map(
        value
            .as_object()
            .cloned()
            .expect("the fixture is an object"),
    )
}

fn group_of_tabs(
    id: &str,
    tabs: Vec<ClosedTab>,
    shape: LayoutShape,
    active: usize,
) -> CollapsedGroup {
    let len = tabs.len();
    CollapsedGroup {
        id: id.to_owned(),
        tabs,
        content_keys: vec![None; len],
        shape,
        active_index: active,
        pinned: false,
    }
}

fn named(mut value: CollapsedSet, name: &str) -> CollapsedSet {
    value.name = Some(name.to_owned());
    value
}

#[test]
fn filtering_by_query_returns_sets_unchanged_for_a_blank_query() {
    let sets = vec![
        named(set("a", &["alpha", "beta"]), "Release"),
        set("b", &["gamma"]),
    ];
    assert_eq!(filter_collapsed_sets_by_query(&sets, ""), sets);
    assert_eq!(filter_collapsed_sets_by_query(&sets, "   \t\n"), sets);
}

#[test]
fn filtering_by_query_matches_tab_titles_case_insensitively() {
    let sets = vec![set("a", &["Alpha", "Beta"]), set("b", &["Gamma"])];
    let filtered = filter_collapsed_sets_by_query(&sets, "aLpHa");
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].id, "a");
    assert_eq!(
        filtered[0]
            .groups
            .iter()
            .map(|group| group.id.as_str())
            .collect::<Vec<_>>(),
        vec!["Alpha"]
    );
}

#[test]
fn filtering_by_query_keeps_every_group_when_a_set_name_matches() {
    let sets = vec![
        named(set("a", &["alpha", "beta"]), "Production Cluster"),
        set("b", &["release"]),
    ];
    let filtered = filter_collapsed_sets_by_query(&sets, "CLUSTER");
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].id, "a");
    assert_eq!(filtered[0].groups.len(), 2);
    assert_eq!(filtered[0].groups, sets[0].groups);
}

#[test]
fn filtering_by_query_matches_ssh_and_local_destinations() {
    let ssh = closed_tab(json!({
        "title": "prod",
        "type": "ssh",
        "connection": { "host": "example.com", "username": "deploy", "port": 2222 }
    }));
    let local = closed_tab(json!({
        "title": "shell",
        "type": "terminal",
        "connection": { "cwd": "/work/project" }
    }));
    let sets = vec![CollapsedSet {
        id: "s".to_owned(),
        collapsed_at: 1,
        groups: vec![
            group_of_tabs("remote", vec![ssh], LayoutShape::Pane, 0),
            group_of_tabs("local", vec![local], LayoutShape::Pane, 0),
        ],
        pinned: false,
        name: None,
        updated_at: None,
    }];

    let by_user_host = filter_collapsed_sets_by_query(&sets, "DEPLOY@example.com");
    assert_eq!(by_user_host.len(), 1);
    assert_eq!(
        by_user_host[0]
            .groups
            .iter()
            .map(|group| group.id.as_str())
            .collect::<Vec<_>>(),
        vec!["remote"]
    );

    let by_port = filter_collapsed_sets_by_query(&sets, "2222");
    assert_eq!(by_port.len(), 1);
    assert_eq!(by_port[0].groups.len(), 1);
    assert_eq!(by_port[0].groups[0].id, "remote");

    let by_cwd = filter_collapsed_sets_by_query(&sets, "WORK/PROJECT");
    assert_eq!(by_cwd.len(), 1);
    assert_eq!(by_cwd[0].groups.len(), 1);
    assert_eq!(by_cwd[0].groups[0].id, "local");
}

#[test]
fn filtering_by_query_matches_a_non_active_pane_of_a_split_group() {
    let first = closed_tab(json!({
        "title": "build",
        "type": "terminal",
        "connection": { "cwd": "/tmp" }
    }));
    let second = closed_tab(json!({
        "title": "logs",
        "type": "terminal",
        "connection": { "cwd": "/var/log" }
    }));
    let split_shape = LayoutShape::Split {
        orientation: SplitOrientation::Horizontal,
        children: vec![LayoutShape::Pane, LayoutShape::Pane],
        sizes: vec![0.5, 0.5],
    };
    let sets = vec![CollapsedSet {
        id: "s".to_owned(),
        collapsed_at: 1,
        groups: vec![group_of_tabs("split", vec![first, second], split_shape, 0)],
        pinned: false,
        name: None,
        updated_at: None,
    }];
    let filtered = filter_collapsed_sets_by_query(&sets, "LOG");
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].groups.len(), 1);
    assert_eq!(filtered[0].groups[0].active_index, 0);
}

#[test]
fn filtering_by_query_returns_nothing_when_no_item_matches() {
    let sets = vec![named(set("a", &["alpha"]), "Release"), set("b", &["beta"])];
    assert!(filter_collapsed_sets_by_query(&sets, "missing").is_empty());
}
