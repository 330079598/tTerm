//! Tests for the MCP settings sub-tabs, search routing and host grants tree.

use std::collections::BTreeMap;
use std::path::Path;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, TestAppContext};
use tterm_core::config::AppConfig;
use tterm_core::config::mcp_file::{McpGrants, load_mcp_grants_in, save_mcp_grants_in};
use tterm_core::mcp::McpAccessLevel;
use tterm_core::profiles::groups::create_group;
use tterm_core::profiles::storage::upsert_profile;
use tterm_core::profiles::types::{ProfileGroup, SavedProfile};

use crate::app::window::settings::settings_page;
use crate::settings::mcp::{
    AUDIT_SECTION_ID, GRANTS_BASELINE_EDIT_POLICY_ID, GRANTS_BASELINE_ID,
    GRANTS_BATCH_LEVEL_PREFIX, GRANTS_BATCH_LEVEL_TRIGGER_ID, GRANTS_BATCH_SUDO_OFF_ID,
    GRANTS_BATCH_SUDO_ON_ID, GRANTS_CLEAR_SELECTION_ID, GRANTS_EXPAND_ALL_ID, GRANTS_FILTER_PREFIX,
    GRANTS_SECTION_ID, GRANTS_SELECTION_BAR_ID, GROUP_LEVEL_PREFIX, GROUP_LEVEL_TRIGGER_PREFIX,
    GROUP_RESET_HOSTS_PREFIX, GROUP_ROW_PREFIX, GROUP_SELECT_PREFIX, GROUP_TOGGLE_PREFIX,
    HOST_ROW_PREFIX, MASTER_SWITCH_ID, MCP_TAB_AUDIT_ID, MCP_TAB_GRANTS_ID, MCP_TAB_POLICY_ID,
    McpSetting, POLICY_SECTION_ID, REMOTE_SECTION_ID, STATUS_BADGE_ID, STATUS_SECTION_ID,
    SUDO_RISK_CONFIRM_ID, SUDO_RISK_DIALOG_ID, UNGROUPED_CARD_ID,
};

use super::{
    Harness, click, click_id, harness, mcp_of, open_mcp_page, open_mcp_tab, press, type_search,
    wait_for_mcp_loaded, wait_until,
};

fn tall_page(visual: &mut gpui_kit::VisualTestContext) {
    visual.simulate_resize(gpui_kit::size(gpui_kit::px(1200.0), gpui_kit::px(12000.0)));
}

fn selector(id: String) -> &'static str {
    Box::leak(id.into_boxed_str())
}

fn unique(prefix: &str) -> String {
    format!("{prefix}-{}", uuid::Uuid::new_v4())
}

fn seed_group(name: &str) -> ProfileGroup {
    tterm_core::db::write(|transaction| create_group(transaction, name, None))
        .expect("seed the profile group")
}

fn seed_host(id: &str, name: &str, group_id: Option<&str>) -> SavedProfile {
    let profile: SavedProfile = serde_json::from_value(serde_json::json!({
        "id": id,
        "name": name,
        "group_id": group_id,
        "connection_type": "ssh",
        "host": "example.com",
        "port": 22,
        "username": "grants-test",
        "auth_method": "agent",
        "keepalive_interval_secs": 15,
        "keepalive_count_max": 3
    }))
    .expect("seed a saved host");
    tterm_core::db::write(|transaction| upsert_profile(transaction, &profile))
        .expect("insert the host into the test database");
    profile
}

fn grants_json(config_dir: &Path) -> serde_json::Value {
    let text = std::fs::read_to_string(config_dir.join("mcp-grants.json")).expect("grants file");
    serde_json::from_str(&text).expect("valid grants JSON")
}

fn wait_for_grants_saved(
    harness: &mut Harness<'_>,
    page: &Entity<McpSetting>,
    what: &str,
    expected: impl Fn(&McpGrants) -> bool,
) {
    wait_until(what, || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let state = page.read(cx).state();
            !state.saving && expected(&state.grants)
        })
    });
}

fn open_settings_search_result(harness: &mut Harness<'_>, query: &str) {
    click(harness.visual, settings_page::SETTINGS_SEARCH_FIELD_ID);
    type_search(harness, query);
    press(harness.visual, "enter");
    let page = mcp_of(harness);
    wait_for_mcp_loaded(harness, &page);
    harness.visual.update(|window, cx| window.render_frame(cx));
}

#[gpui_kit::test]
fn mcp_sub_tabs_switch_sections_while_keeping_master_bar_visible(cx: &mut TestAppContext) {
    crate::app::window::connections::saved_connections_tests::ensure_storage();
    let mut harness = harness(cx, AppConfig::default());
    tall_page(harness.visual);
    let _page = open_mcp_page(&mut harness);
    harness.visual.update(|window, cx| window.render_frame(cx));

    assert!(
        harness.visual.debug_bounds(MASTER_SWITCH_ID).is_some(),
        "the master switch stays visible on the overview tab"
    );
    assert!(
        harness.visual.debug_bounds(STATUS_BADGE_ID).is_some(),
        "the status badge stays visible on the overview tab"
    );
    assert!(
        harness.visual.debug_bounds(STATUS_SECTION_ID).is_some(),
        "the overview opens on the status section"
    );
    assert!(harness.visual.debug_bounds(POLICY_SECTION_ID).is_none());
    assert!(harness.visual.debug_bounds(GRANTS_SECTION_ID).is_none());
    assert!(harness.visual.debug_bounds(AUDIT_SECTION_ID).is_none());

    click(harness.visual, MCP_TAB_POLICY_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(POLICY_SECTION_ID).is_some());
    assert!(harness.visual.debug_bounds(REMOTE_SECTION_ID).is_some());
    assert!(harness.visual.debug_bounds(MASTER_SWITCH_ID).is_some());
    assert!(harness.visual.debug_bounds(STATUS_BADGE_ID).is_some());
    assert!(harness.visual.debug_bounds(STATUS_SECTION_ID).is_none());

    click(harness.visual, MCP_TAB_GRANTS_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(GRANTS_SECTION_ID).is_some());
    assert!(harness.visual.debug_bounds(GRANTS_BASELINE_ID).is_some());
    assert!(harness.visual.debug_bounds(MASTER_SWITCH_ID).is_some());
    assert!(harness.visual.debug_bounds(STATUS_BADGE_ID).is_some());
    assert!(harness.visual.debug_bounds(POLICY_SECTION_ID).is_none());

    click(harness.visual, GRANTS_BASELINE_EDIT_POLICY_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(POLICY_SECTION_ID).is_some());
    assert!(harness.visual.debug_bounds(GRANTS_SECTION_ID).is_none());
    assert!(harness.visual.debug_bounds(MASTER_SWITCH_ID).is_some());
    assert!(harness.visual.debug_bounds(STATUS_BADGE_ID).is_some());

    click(harness.visual, MCP_TAB_AUDIT_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(AUDIT_SECTION_ID).is_some());
    assert!(harness.visual.debug_bounds(MASTER_SWITCH_ID).is_some());
    assert!(harness.visual.debug_bounds(STATUS_BADGE_ID).is_some());
    assert!(harness.visual.debug_bounds(GRANTS_SECTION_ID).is_none());

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn settings_search_routes_directly_to_matching_mcp_sub_tab(cx: &mut TestAppContext) {
    crate::app::window::connections::saved_connections_tests::ensure_storage();
    let mut harness = harness(cx, AppConfig::default());
    tall_page(harness.visual);
    click(harness.visual, settings_page::SETTINGS_OPEN_BUTTON_ID);

    open_settings_search_result(&mut harness, "Audit log");
    assert!(
        harness.visual.debug_bounds(AUDIT_SECTION_ID).is_some(),
        "searching for the audit log opens the audit sub-tab"
    );
    assert!(harness.visual.debug_bounds(POLICY_SECTION_ID).is_none());

    open_settings_search_result(&mut harness, "Host grants");
    assert!(
        harness.visual.debug_bounds(GRANTS_SECTION_ID).is_some(),
        "searching for host and group grants opens the grants sub-tab"
    );
    assert!(harness.visual.debug_bounds(AUDIT_SECTION_ID).is_none());

    open_settings_search_result(&mut harness, "Remote access");
    assert!(
        harness.visual.debug_bounds(REMOTE_SECTION_ID).is_some(),
        "searching for remote access opens the policy sub-tab with its remote section"
    );
    assert!(harness.visual.debug_bounds(GRANTS_SECTION_ID).is_none());

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn grants_tree_groups_hosts_filters_and_resets_group_overrides(cx: &mut TestAppContext) {
    crate::app::window::connections::saved_connections_tests::ensure_storage();
    let suffix = uuid::Uuid::new_v4();
    let prod_group = seed_group(&format!("000-prod-{suffix}"));
    let dev_group = seed_group(&format!("001-dev-{suffix}"));
    let prod_host_a = seed_host(
        &unique("grants-prod-a"),
        &format!("000 prod-a {suffix}"),
        Some(&prod_group.id),
    );
    let prod_host_b = seed_host(
        &unique("grants-prod-b"),
        &format!("001 prod-b {suffix}"),
        Some(&prod_group.id),
    );
    let ungrouped_host = seed_host(
        &unique("grants-ungrouped"),
        &format!("002 ungrouped {suffix}"),
        None,
    );

    let mut harness = harness(cx, AppConfig::default());
    tall_page(harness.visual);
    let config_dir = harness._runtime.services.shared.paths.config_dir.clone();
    save_mcp_grants_in(
        &config_dir,
        &McpGrants {
            hosts: BTreeMap::from([(prod_host_a.id.clone(), McpAccessLevel::ReadOnly)]),
            ..McpGrants::default()
        },
    )
    .expect("seed a host override under the prod group");
    let page = open_mcp_tab(&mut harness, MCP_TAB_GRANTS_ID);
    // The shared test database may hold enough hosts to auto-collapse groups.
    click(harness.visual, GRANTS_EXPAND_ALL_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));

    let prod_card = selector(format!("{GROUP_ROW_PREFIX}{}", prod_group.id));
    let dev_card = selector(format!("{GROUP_ROW_PREFIX}{}", dev_group.id));
    let prod_host_a_row = selector(format!("{HOST_ROW_PREFIX}{}", prod_host_a.id));
    let prod_host_b_row = selector(format!("{HOST_ROW_PREFIX}{}", prod_host_b.id));
    let ungrouped_row = selector(format!("{HOST_ROW_PREFIX}{}", ungrouped_host.id));
    assert!(harness.visual.debug_bounds(prod_card).is_some());
    assert!(harness.visual.debug_bounds(dev_card).is_some());
    assert!(harness.visual.debug_bounds(UNGROUPED_CARD_ID).is_some());
    assert!(harness.visual.debug_bounds(prod_host_a_row).is_some());
    assert!(harness.visual.debug_bounds(prod_host_b_row).is_some());
    assert!(harness.visual.debug_bounds(ungrouped_row).is_some());

    click_id(
        harness.visual,
        &format!("{GROUP_TOGGLE_PREFIX}{}", prod_group.id),
    );
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(prod_card).is_some());
    assert!(harness.visual.debug_bounds(prod_host_a_row).is_none());
    assert!(harness.visual.debug_bounds(prod_host_b_row).is_none());
    assert!(harness.visual.debug_bounds(ungrouped_row).is_some());

    click_id(
        harness.visual,
        &format!("{GROUP_TOGGLE_PREFIX}{}", prod_group.id),
    );
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(prod_host_a_row).is_some());
    assert!(harness.visual.debug_bounds(prod_host_b_row).is_some());

    click_id(harness.visual, &format!("{GRANTS_FILTER_PREFIX}overridden"));
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(prod_host_a_row).is_some());
    assert!(harness.visual.debug_bounds(prod_host_b_row).is_none());
    assert!(harness.visual.debug_bounds(ungrouped_row).is_none());

    click_id(harness.visual, &format!("{GRANTS_FILTER_PREFIX}all"));
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(prod_host_a_row).is_some());
    assert!(harness.visual.debug_bounds(prod_host_b_row).is_some());
    assert!(harness.visual.debug_bounds(ungrouped_row).is_some());

    click_id(
        harness.visual,
        &format!("{GROUP_LEVEL_TRIGGER_PREFIX}{}", prod_group.id),
    );
    click_id(
        harness.visual,
        &format!(
            "{GROUP_LEVEL_PREFIX}{}-{}",
            prod_group.id,
            McpAccessLevel::ReadOnly.as_str()
        ),
    );
    wait_for_grants_saved(
        &mut harness,
        &page,
        "the prod group level to save",
        |grants| grants.groups.get(&prod_group.id) == Some(&McpAccessLevel::ReadOnly),
    );
    let saved = load_mcp_grants_in(&config_dir).expect("reload grants");
    assert_eq!(
        saved.groups.get(&prod_group.id),
        Some(&McpAccessLevel::ReadOnly)
    );
    let raw = grants_json(&config_dir);
    assert_eq!(raw["groups"][prod_group.id.as_str()], "readOnly");

    click_id(
        harness.visual,
        &format!("{GROUP_RESET_HOSTS_PREFIX}{}", prod_group.id),
    );
    wait_for_grants_saved(
        &mut harness,
        &page,
        "the prod group host overrides to reset",
        |grants| !grants.hosts.contains_key(&prod_host_a.id),
    );
    let saved = load_mcp_grants_in(&config_dir).expect("reload grants");
    assert!(!saved.hosts.contains_key(&prod_host_a.id));
    assert!(!saved.hosts.contains_key(&prod_host_b.id));
    assert_eq!(
        saved.groups.get(&prod_group.id),
        Some(&McpAccessLevel::ReadOnly)
    );
    let raw = grants_json(&config_dir);
    assert!(raw["hosts"][prod_host_a.id.as_str()].is_null());
    assert_eq!(raw["groups"][prod_group.id.as_str()], "readOnly");

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn grants_batch_selection_sets_levels_protects_and_confirms_batch_sudo_skipping_protected(
    cx: &mut TestAppContext,
) {
    crate::app::window::connections::saved_connections_tests::ensure_storage();
    let suffix = uuid::Uuid::new_v4();
    let ops_group = seed_group(&format!("000-ops-{suffix}"));
    let h1 = seed_host(
        &unique("grants-ops-h1"),
        &format!("000 h1 {suffix}"),
        Some(&ops_group.id),
    );
    let h2 = seed_host(
        &unique("grants-ops-h2"),
        &format!("001 h2 {suffix}"),
        Some(&ops_group.id),
    );
    let h3 = seed_host(
        &unique("grants-ops-h3"),
        &format!("002 h3 {suffix}"),
        Some(&ops_group.id),
    );

    let mut harness = harness(cx, AppConfig::default());
    tall_page(harness.visual);
    let config_dir = harness._runtime.services.shared.paths.config_dir.clone();
    save_mcp_grants_in(
        &config_dir,
        &McpGrants {
            protected_hosts: vec![h3.id.clone()],
            ..McpGrants::default()
        },
    )
    .expect("seed the protected host");
    let page = open_mcp_tab(&mut harness, MCP_TAB_GRANTS_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));

    click_id(
        harness.visual,
        &format!("{GROUP_SELECT_PREFIX}{}", ops_group.id),
    );
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness
            .visual
            .debug_bounds(GRANTS_SELECTION_BAR_ID)
            .is_some(),
        "selecting the group shows the batch selection bar"
    );

    click(harness.visual, GRANTS_BATCH_LEVEL_TRIGGER_ID);
    click_id(
        harness.visual,
        &format!(
            "{GRANTS_BATCH_LEVEL_PREFIX}{}",
            McpAccessLevel::Confirm.as_str()
        ),
    );
    wait_for_grants_saved(
        &mut harness,
        &page,
        "the batch Confirm level to save",
        |grants| {
            [&h1.id, &h2.id, &h3.id]
                .into_iter()
                .all(|id| grants.hosts.get(id) == Some(&McpAccessLevel::Confirm))
        },
    );
    let saved = load_mcp_grants_in(&config_dir).expect("reload grants");
    for id in [&h1.id, &h2.id, &h3.id] {
        assert_eq!(
            saved.hosts.get(id),
            Some(&McpAccessLevel::Confirm),
            "every selected host should have a Confirm override"
        );
    }
    let raw = grants_json(&config_dir);
    for id in [&h1.id, &h2.id, &h3.id] {
        assert_eq!(raw["hosts"][id.as_str()], "confirm");
    }

    click(harness.visual, GRANTS_BATCH_SUDO_ON_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness.visual.debug_bounds(SUDO_RISK_DIALOG_ID).is_some(),
        "enabling sudo for selected hosts asks for confirmation"
    );
    click(harness.visual, SUDO_RISK_CONFIRM_ID);
    wait_for_grants_saved(
        &mut harness,
        &page,
        "the batch sudo grants to save",
        |grants| {
            grants.sudo_hosts.contains(&h1.id)
                && grants.sudo_hosts.contains(&h2.id)
                && !grants.sudo_hosts.contains(&h3.id)
        },
    );
    let saved = load_mcp_grants_in(&config_dir).expect("reload grants");
    assert!(saved.sudo_hosts.contains(&h1.id));
    assert!(saved.sudo_hosts.contains(&h2.id));
    assert!(
        !saved.sudo_hosts.contains(&h3.id),
        "the protected host must be skipped by batch sudo"
    );
    assert_eq!(saved.sudo_hosts.len(), 2);

    click(harness.visual, GRANTS_BATCH_SUDO_OFF_ID);
    wait_for_grants_saved(
        &mut harness,
        &page,
        "the batch sudo grants to clear",
        |grants| grants.sudo_hosts.is_empty(),
    );
    let saved = load_mcp_grants_in(&config_dir).expect("reload grants");
    assert!(saved.sudo_hosts.is_empty());

    click(harness.visual, GRANTS_CLEAR_SELECTION_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness
            .visual
            .debug_bounds(GRANTS_SELECTION_BAR_ID)
            .is_none(),
        "clearing the selection hides the batch selection bar"
    );

    harness.visual.update(|window, _| window.remove_window());
}
