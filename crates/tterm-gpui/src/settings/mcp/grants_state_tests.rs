//! Tests for the pure MCP grants tree and UI state.

use super::*;
use tterm_core::profiles::launch::SavedSshProfileSummary;

fn group(id: &str, name: &str, parent_id: Option<&str>) -> ProfileGroup {
    ProfileGroup {
        id: id.to_string(),
        name: name.to_string(),
        parent_id: parent_id.map(str::to_string),
    }
}

fn summary(
    id: &str,
    name: &str,
    username: Option<&str>,
    host: Option<&str>,
    port: Option<u16>,
) -> SavedSshProfileSummary {
    SavedSshProfileSummary {
        id: id.to_string(),
        name: name.to_string(),
        username: username.map(str::to_string),
        host: host.map(str::to_string),
        port,
        group_path: None,
        auth_method: None,
        use_jump_host: None,
        jump_hosts: Vec::new(),
    }
}

fn host(id: &str, name: &str, group_id: Option<&str>) -> McpHostRecord {
    McpHostRecord {
        summary: summary(id, name, Some("deploy"), Some("example.com"), Some(22)),
        group_id: group_id.map(str::to_string),
    }
}

fn host_details(
    id: &str,
    name: &str,
    username: &str,
    address: &str,
    port: u16,
    group_id: Option<&str>,
) -> McpHostRecord {
    McpHostRecord {
        summary: summary(id, name, Some(username), Some(address), Some(port)),
        group_id: group_id.map(str::to_string),
    }
}

fn build<'a>(
    groups: &'a [ProfileGroup],
    hosts: &'a [McpHostRecord],
    grants: &'a McpGrants,
    query: &'a str,
    filter: GrantsFilter,
) -> GrantTree {
    let input = GrantTreeQuery {
        groups,
        hosts,
        grants,
        default_access: McpAccessLevel::Confirm,
        access_ceiling: McpAccessLevel::FullyTrusted,
        query,
        filter,
    };
    build_grant_tree(&input)
}

fn host_ids(hosts: &[McpHostRecord]) -> Vec<&str> {
    hosts.iter().map(|host| host.summary.id.as_str()).collect()
}

fn names(nodes: &[GrantTreeNode]) -> Vec<&str> {
    nodes.iter().map(|node| node.group.name.as_str()).collect()
}

#[test]
fn nested_groups_build_paths_depths_and_totals() {
    let groups = vec![
        group("prod", "prod", None),
        group("web", "web", Some("prod")),
        group("db", "db", Some("web")),
        group("dev", "dev", None),
    ];
    let hosts = vec![
        host("h1", "zeta", Some("prod")),
        host("h2", "Alpha", Some("db")),
        host("h3", "beta", Some("web")),
        host("h4", "alpha", None),
        host("h5", "beta", Some("missing")),
    ];
    let grants = McpGrants::default();
    let tree = build(&groups, &hosts, &grants, "", GrantsFilter::All);
    assert_eq!(names(&tree.roots), ["dev", "prod"]);
    assert_eq!(tree.roots[0].path, "dev");
    assert_eq!(tree.roots[0].depth, 0);
    let prod = &tree.roots[1];
    assert_eq!(prod.path, "prod");
    assert_eq!(prod.total_hosts, 3);
    let web = &prod.children[0];
    assert_eq!(web.path, "prod / web");
    assert_eq!(web.depth, 1);
    assert_eq!(web.total_hosts, 2);
    assert_eq!(host_ids(&web.hosts), ["h3"]);
    let db = &web.children[0];
    assert_eq!(db.path, "prod / web / db");
    assert_eq!(db.depth, 2);
    assert_eq!(db.total_hosts, 1);
    assert_eq!(host_ids(&db.hosts), ["h2"]);
    assert_eq!(host_ids(&tree.ungrouped), ["h4", "h5"]);
    assert_eq!(tree.total_hosts, 5);
    assert_eq!(tree.matched_hosts, 5);
}

#[test]
fn cycles_and_orphans_become_roots() {
    let groups = vec![
        group("a", "A", Some("b")),
        group("b", "B", Some("a")),
        group("c", "C", Some("missing")),
        group("d", "D", Some("a")),
        group("self", "Self", Some("self")),
    ];
    let hosts = vec![host("h1", "host", Some("d"))];
    let grants = McpGrants::default();
    let tree = build(&groups, &hosts, &grants, "", GrantsFilter::All);
    assert_eq!(names(&tree.roots), ["A", "B", "C", "Self"]);
    let a = tree
        .roots
        .iter()
        .find(|node| node.group.id == "a")
        .expect("group A is a root");
    assert_eq!(names(&a.children), ["D"]);
    assert_eq!(a.total_hosts, 1);
    assert_eq!(a.children[0].total_hosts, 1);
}

#[test]
fn sorts_groups_and_hosts_case_insensitively_with_id_tie_break() {
    let groups = vec![
        group("g2", "alpha", None),
        group("g1", "Alpha", None),
        group("g3", "Beta", None),
    ];
    let hosts = vec![
        host("h3", "delta", Some("g1")),
        host("h2", "Alpha", Some("g1")),
        host("h1", "alpha", Some("g1")),
    ];
    let grants = McpGrants::default();
    let tree = build(&groups, &hosts, &grants, "", GrantsFilter::All);
    assert_eq!(
        tree.roots
            .iter()
            .map(|node| node.group.id.as_str())
            .collect::<Vec<_>>(),
        ["g1", "g2", "g3"]
    );
    assert_eq!(host_ids(&tree.roots[0].hosts), ["h1", "h2", "h3"]);
}

#[test]
fn filters_each_grant_kind() {
    let groups = vec![group("g", "g", None)];
    let hosts = vec![
        host("h1", "a-one", Some("g")),
        host("h2", "b-two", Some("g")),
        host("h3", "c-three", Some("g")),
        host("h4", "d-four", Some("g")),
        host("h5", "e-five", Some("g")),
        host("h6", "f-six", Some("g")),
    ];
    let mut grants = McpGrants::default();
    grants
        .hosts
        .insert("h1".to_string(), McpAccessLevel::Trusted);
    grants
        .hosts
        .insert("h5".to_string(), McpAccessLevel::Hidden);
    grants.protected_hosts.push("h3".to_string());
    grants.protected_hosts.push("h6".to_string());
    grants.sudo_hosts.push("h4".to_string());
    grants.sudo_hosts.push("h6".to_string());

    let all = build(&groups, &hosts, &grants, "", GrantsFilter::All);
    assert_eq!(all.matched_hosts, 6);
    assert_eq!(all.roots[0].overridden_hosts, 2);
    assert_eq!(all.roots[0].exposed_hosts, 5);

    let exposed = build(&groups, &hosts, &grants, "", GrantsFilter::Exposed);
    assert_eq!(
        host_ids(&exposed.roots[0].hosts),
        ["h1", "h2", "h3", "h4", "h6"]
    );

    let overridden = build(&groups, &hosts, &grants, "", GrantsFilter::Overridden);
    assert_eq!(host_ids(&overridden.roots[0].hosts), ["h1", "h5"]);

    let protected = build(&groups, &hosts, &grants, "", GrantsFilter::Protected);
    assert_eq!(host_ids(&protected.roots[0].hosts), ["h3", "h6"]);

    let sudo = build(&groups, &hosts, &grants, "", GrantsFilter::SudoEnabled);
    assert_eq!(host_ids(&sudo.roots[0].hosts), ["h4"]);

    assert_eq!(
        GrantsFilter::ALL.map(GrantsFilter::as_str),
        ["all", "exposed", "overridden", "protected", "sudo"]
    );
}

#[test]
fn empty_groups_follow_filter_and_query() {
    let groups = vec![
        group("prod", "prod", None),
        group("dev", "dev", None),
        group("web", "web", Some("prod")),
    ];
    let hosts: Vec<McpHostRecord> = Vec::new();
    let grants = McpGrants::default();

    let all = build(&groups, &hosts, &grants, "", GrantsFilter::All);
    assert_eq!(names(&all.roots), ["dev", "prod"]);
    assert_eq!(names(&all.roots[1].children), ["web"]);

    let filtered = build(&groups, &hosts, &grants, "", GrantsFilter::Exposed);
    assert!(filtered.roots.is_empty());

    let searched = build(&groups, &hosts, &grants, "  PROD ", GrantsFilter::All);
    assert_eq!(names(&searched.roots), ["prod"]);

    let non_all_query = build(&groups, &hosts, &grants, "prod", GrantsFilter::Protected);
    assert!(non_all_query.roots.is_empty());
}

#[test]
fn search_matches_host_fields_and_group_path() {
    let groups = vec![
        group("prod", "prod", None),
        group("web", "web", Some("prod")),
        group("other", "other", None),
    ];
    let mut by_name = host_details("h1", "Web Server", "root", "1.1.1.1", 22, Some("other"));
    by_name.summary.group_path = Some("legacy / ops".to_string());
    let by_host = host_details("h2", "database", "admin", "10.0.0.5", 2222, Some("other"));
    let by_user = host_details("h3", "worker", "deployer", "2.2.2.2", 22, Some("other"));
    let by_group = host("h4", "grouped", Some("web"));
    let hosts = vec![by_name, by_host, by_user, by_group];
    let grants = McpGrants::default();

    let check = |query: &str, expected: &[&str]| {
        let tree = build(&groups, &hosts, &grants, query, GrantsFilter::All);
        let mut tree_ids = collect_tree_host_ids(&tree);
        tree_ids.sort();
        let mut expected = expected.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        expected.sort();
        assert_eq!(tree_ids, expected, "query {query:?}");
    };
    check("web server", &["h1"]);
    check("10.0.0.5", &["h2"]);
    check("deployer", &["h3"]);
    check("deployer@2.2.2.2:22", &["h3"]);
    check("legacy / ops", &["h1"]);
    check("prod / web", &["h4"]);
    check("missing", &[]);
}

#[test]
fn group_check_state_and_selection_transitions() {
    let hosts = [host("h1", "one", None), host("h2", "two", None)];
    let ids = vec!["h1".to_string(), "h2".to_string()];
    let mut state = GrantsUiState::default();
    assert_eq!(state.group_check_state(&ids), GroupCheckState::Unchecked);
    assert_eq!(state.group_check_state(&[]), GroupCheckState::Unchecked);

    state.toggle_host_selected("h1");
    assert_eq!(state.group_check_state(&ids), GroupCheckState::Partial);
    state.toggle_group_selected(&ids);
    assert_eq!(state.group_check_state(&ids), GroupCheckState::Checked);
    state.toggle_group_selected(&ids);
    assert_eq!(state.group_check_state(&ids), GroupCheckState::Unchecked);

    state.set_hosts_selected(&ids, true);
    assert!(state.selected_host_ids.contains("h1"));
    assert!(state.selected_host_ids.contains("h2"));
    state.set_hosts_selected(&["h1".to_string()], false);
    assert_eq!(state.group_check_state(&ids), GroupCheckState::Partial);

    state.set_hosts_selected(&ids, true);
    state.prune_selection(&hosts[..1]);
    assert!(state.selected_host_ids.contains("h1"));
    assert!(!state.selected_host_ids.contains("h2"));
    state.clear_selection();
    assert!(state.selected_host_ids.is_empty());
}

#[test]
fn collapse_state_auto_collapses_at_threshold_and_expands_when_filtering() {
    let groups = vec![group("g", "g", None)];
    let few = (0..AUTO_COLLAPSE_HOST_THRESHOLD - 1)
        .map(|index| host(&format!("h{index}"), "host", Some("g")))
        .collect::<Vec<_>>();
    let mut few_state = GrantsUiState::default();
    few_state.init_collapsed_for_load(&groups, &few);
    assert!(few_state.collapsed_initialized);
    assert!(few_state.collapsed.is_empty());

    let many = (0..AUTO_COLLAPSE_HOST_THRESHOLD)
        .map(|index| host(&format!("h{index}"), "host", Some("g")))
        .collect::<Vec<_>>();
    let mut state = GrantsUiState::default();
    state.init_collapsed_for_load(&groups, &many);
    assert!(state.is_collapsed("g"));
    assert!(state.is_collapsed(UNGROUPED_KEY));

    state.toggle_collapsed("g");
    assert!(!state.is_collapsed("g"));
    state.query = "host".to_string();
    assert!(state.is_filtering());
    assert!(!state.is_collapsed(UNGROUPED_KEY));
    state.query.clear();
    state.filter = GrantsFilter::Exposed;
    assert!(state.is_filtering());
    assert!(!state.is_collapsed(UNGROUPED_KEY));

    state.filter = GrantsFilter::All;
    state.expand_all();
    assert!(state.collapsed.is_empty());
    state.collapse_all(&groups);
    assert!(state.is_collapsed("g"));
    assert!(state.is_collapsed(UNGROUPED_KEY));

    state.init_collapsed_for_load(&groups, &few);
    assert!(state.is_collapsed("g"));
}

#[test]
fn level_menu_toggles_and_closes() {
    let mut state = GrantsUiState::default();
    assert!(!state.close_level_menu());
    let host_target = GrantLevelMenuTarget::Host("h1".to_string());
    state.toggle_level_menu(host_target.clone());
    assert_eq!(state.open_level_menu, Some(host_target.clone()));
    state.toggle_level_menu(host_target);
    assert_eq!(state.open_level_menu, None);
    state.toggle_level_menu(GrantLevelMenuTarget::Batch);
    assert!(state.close_level_menu());
    assert_eq!(state.open_level_menu, None);
    state.toggle_level_menu(GrantLevelMenuTarget::Group("g".to_string()));
    state.toggle_level_menu(GrantLevelMenuTarget::Batch);
    assert_eq!(state.open_level_menu, Some(GrantLevelMenuTarget::Batch));
}

#[test]
fn collect_helpers_cover_subtrees_and_overrides() {
    let groups = vec![
        group("p", "p", None),
        group("w", "w", Some("p")),
        group("d", "d", Some("w")),
        group("other", "other", None),
    ];
    let hosts = vec![
        host("hp", "parent", Some("p")),
        host("hw", "child", Some("w")),
        host("hd", "grandchild", Some("d")),
        host("ho", "other", Some("other")),
        host("hu", "ungrouped", None),
    ];
    let mut grants = McpGrants::default();
    grants
        .hosts
        .insert("hp".to_string(), McpAccessLevel::Trusted);
    grants
        .hosts
        .insert("hd".to_string(), McpAccessLevel::Trusted);
    grants
        .hosts
        .insert("ho".to_string(), McpAccessLevel::Trusted);

    let tree = build(&groups, &hosts, &grants, "", GrantsFilter::All);
    let p = tree
        .roots
        .iter()
        .find(|node| node.group.id == "p")
        .expect("group p is a root");
    assert_eq!(collect_node_host_ids(p), ["hp", "hw", "hd"]);
    let mut tree_ids = collect_tree_host_ids(&tree);
    tree_ids.sort();
    let mut expected = vec!["hd", "hp", "ho", "hu", "hw"];
    expected.sort();
    assert_eq!(tree_ids, expected);

    let mut descendants = collect_group_descendant_ids(&groups, "p")
        .into_iter()
        .collect::<Vec<_>>();
    descendants.sort();
    assert_eq!(descendants, ["d", "p", "w"]);
    assert!(collect_group_descendant_ids(&groups, "missing").is_empty());

    let mut overrides = hosts_with_overrides_in_group("p", &groups, &hosts, &grants);
    overrides.sort();
    assert_eq!(overrides, ["hd", "hp"]);
    assert_eq!(
        hosts_with_overrides_in_group("w", &groups, &hosts, &grants),
        vec!["hd".to_string()]
    );
    assert!(hosts_with_overrides_in_group("missing", &groups, &hosts, &grants).is_empty());
}

#[test]
fn cyclic_groups_do_not_loop_descendant_collection() {
    let groups = vec![
        group("a", "a", Some("b")),
        group("b", "b", Some("a")),
        group("c", "c", Some("a")),
    ];
    let mut ids = collect_group_descendant_ids(&groups, "a")
        .into_iter()
        .collect::<Vec<_>>();
    ids.sort();
    assert_eq!(ids, ["a", "b", "c"]);
}
