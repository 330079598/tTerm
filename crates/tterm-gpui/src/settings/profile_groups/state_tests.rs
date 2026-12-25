//! Tests for the groups page's pure data views.

use super::*;

fn group(id: &str, name: &str, parent_id: Option<&str>) -> ProfileGroup {
    ProfileGroup {
        id: id.to_owned(),
        name: name.to_owned(),
        parent_id: parent_id.map(str::to_owned),
    }
}

fn profile(id: &str, group_id: Option<&str>) -> SavedProfile {
    serde_json::from_value(serde_json::json!({
        "id": id,
        "name": id,
        "group_id": group_id,
        "connection_type": "ssh",
        "keepalive_interval_secs": 15,
        "keepalive_count_max": 3
    }))
    .expect("a test profile")
}

fn state() -> ProfileGroupsState {
    ProfileGroupsState {
        groups: vec![
            group("p", "prod", None),
            group("w", "web", Some("p")),
            group("d", "dev", None),
        ],
        profiles: vec![
            profile("1", Some("w")),
            profile("2", Some("p")),
            profile("3", None),
            profile("4", Some("d")),
        ],
        ..ProfileGroupsState::default()
    }
}

#[test]
fn files_the_profiles_in_their_groups() {
    let state = state();
    let tree = state.tree();
    assert_eq!(
        tree.roots
            .iter()
            .map(|node| node.group.name.as_str())
            .collect::<Vec<_>>(),
        ["dev", "prod"]
    );
    assert_eq!(tree.nodes["p"].total, 2);
    assert_eq!(
        tree.ungrouped
            .iter()
            .map(|profile| profile.id.as_str())
            .collect::<Vec<_>>(),
        ["3"]
    );
}

#[test]
fn validates_names_against_the_separator_and_the_siblings() {
    let state = state();
    let tree = state.tree();
    assert_eq!(
        state.name_problem(&tree, "a/b", None, None),
        Some(NameProblem::Separator)
    );
    assert_eq!(
        state.name_problem(&tree, "dev", None, None),
        Some(NameProblem::Duplicate)
    );
    assert_eq!(state.name_problem(&tree, "dev", None, Some("d")), None);
    assert_eq!(state.name_problem(&tree, "dev", Some("p"), None), None);
    assert_eq!(
        state.name_problem(&tree, "web", Some("p"), None),
        Some(NameProblem::Duplicate)
    );
}

#[test]
fn finds_the_search_matches_and_prunes_the_selection() {
    let mut state = state();
    state.profiles[0].name = "web-alpha".to_owned();
    state.selected_ids = ["1", "2", "3"].iter().map(|id| (*id).to_owned()).collect();
    state.query = "web".to_owned();
    assert!(state.is_filtering());
    assert_eq!(
        state
            .matched_profiles()
            .iter()
            .map(|profile| profile.id.as_str())
            .collect::<Vec<_>>(),
        ["1"]
    );
    state.prune_selection();
    assert_eq!(
        state.selected_ids,
        ["1".to_owned()].into_iter().collect::<HashSet<_>>()
    );
    assert_eq!(state.unselected_match_ids(), Vec::<String>::new());
}

#[test]
fn folds_empty_groups_during_a_search_and_restores_the_saved_folds() {
    let mut state = state();
    state.profiles[0].name = "web-alpha".to_owned();
    state.collapsed_keys = ["d".to_owned()].into_iter().collect();
    assert_eq!(state.collapsed(), state.collapsed_keys);

    state.query = "web".to_owned();
    let folded = state.collapsed();
    assert!(!folded.contains("p"), "the group with a match stays open");
    assert!(folded.contains("d"), "a group with no match folds");
    assert!(
        folded.contains(UNGROUPED_KEY),
        "the empty ungrouped card folds"
    );

    state.search_toggles = SearchToggles {
        query: state.query.clone(),
        keys: ["p".to_owned()].into_iter().collect(),
    };
    let folded = state.collapsed();
    assert!(folded.contains("p"), "the user's fold wins");
    assert!(
        folded.contains("d"),
        "the groups the search found nothing in stay folded"
    );
}

#[test]
fn moves_profiles_before_a_target_and_keeps_their_order() {
    let profiles = vec![
        profile("1", Some("d")),
        profile("2", Some("d")),
        profile("3", None),
        profile("4", None),
    ];
    let moved = move_profiles_in_list(
        &profiles,
        &["3".to_owned(), "4".to_owned()],
        Some("d"),
        Some("2"),
    );
    assert_eq!(
        moved
            .iter()
            .map(|profile| (profile.id.as_str(), profile.group_id.as_deref()))
            .collect::<Vec<_>>(),
        [
            ("1", Some("d")),
            ("3", Some("d")),
            ("4", Some("d")),
            ("2", Some("d"))
        ]
    );

    let appended = move_profiles_in_list(&profiles, &["1".to_owned()], None, None);
    assert_eq!(
        appended
            .iter()
            .map(|profile| (profile.id.as_str(), profile.group_id.as_deref()))
            .collect::<Vec<_>>(),
        [("2", Some("d")), ("3", None), ("4", None), ("1", None)]
    );
}

#[test]
fn spots_a_move_that_changes_nothing() {
    let profiles = vec![
        profile("1", Some("d")),
        profile("2", Some("d")),
        profile("3", None),
    ];
    let same = move_profiles_in_list(&profiles, &["1".to_owned()], Some("d"), Some("2"));
    assert!(is_move_unchanged(
        &profiles,
        &same,
        &["1".to_owned()],
        Some("d")
    ));
    let reordered = move_profiles_in_list(&profiles, &["2".to_owned()], Some("d"), Some("1"));
    assert!(!is_move_unchanged(
        &profiles,
        &reordered,
        &["2".to_owned()],
        Some("d")
    ));
}

#[test]
fn summarizes_the_first_three_tunnel_names() {
    let names = |names: &[&str]| {
        names
            .iter()
            .map(|name| (*name).to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(summarize_names(&names(&[])), "");
    assert_eq!(summarize_names(&names(&["a"])), "a");
    assert_eq!(summarize_names(&names(&["a", "b", "c"])), "a, b, c");
    assert_eq!(
        summarize_names(&names(&["a", "b", "c", "d", "e"])),
        "a, b, c (+2)"
    );
}

#[test]
fn builds_the_profile_detail_line() {
    let mut ssh = profile("1", None);
    ssh.host = Some("10.0.0.5".to_owned());
    ssh.username = Some("root".to_owned());
    ssh.port = Some(2222);
    assert_eq!(
        profile_detail(&ssh),
        ProfileDetail::Host("root@10.0.0.5:2222".to_owned())
    );
    ssh.port = Some(22);
    assert_eq!(
        profile_detail(&ssh),
        ProfileDetail::Host("root@10.0.0.5".to_owned())
    );
    let mut missing = profile("2", None);
    missing.host = None;
    assert_eq!(profile_detail(&missing), ProfileDetail::Unavailable);
    assert_eq!(profile_badge(&profile("3", None)), ProfileBadge::Ssh);
}
