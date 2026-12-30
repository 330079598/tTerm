//! Tests for managing allowed local transfer folders on the MCP settings page.

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{PathPromptOptions, TestAppContext};
use tterm_core::config::AppConfig;
use tterm_core::config::mcp_file::load_mcp_settings_in;

use crate::settings::mcp::operations::{add_allowed_local_path_in, remove_allowed_local_path_in};
use crate::settings::mcp::{
    LOCAL_PATHS_ADD_ID, LOCAL_PATHS_EMPTY_ID, LOCAL_PATHS_SECTION_ID, MCP_TAB_POLICY_ID,
    local_path_remove_id, local_path_row_id,
};

use super::{click, click_id, harness, open_mcp_tab, temp_dir, wait_until};

#[test]
fn allowed_local_paths_round_trip_through_mcp_json() {
    let dir = temp_dir();
    let added = add_allowed_local_path_in(dir.path(), "  /tmp/downloads  ").expect("add path");
    assert_eq!(
        added.allowed_local_paths,
        vec!["/tmp/downloads".to_string()]
    );

    let duplicate = add_allowed_local_path_in(dir.path(), "/tmp/downloads").expect("dedupe path");
    assert_eq!(
        duplicate.allowed_local_paths,
        vec!["/tmp/downloads".to_string()]
    );

    let blank = add_allowed_local_path_in(dir.path(), "   ").expect("ignore blank path");
    assert_eq!(
        blank.allowed_local_paths,
        vec!["/tmp/downloads".to_string()]
    );

    let second = add_allowed_local_path_in(dir.path(), "/tmp/uploads").expect("add second path");
    assert_eq!(
        second.allowed_local_paths,
        vec!["/tmp/downloads".to_string(), "/tmp/uploads".to_string()]
    );
    let raw: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join("mcp.json")).expect("settings file"),
    )
    .expect("valid settings JSON");
    assert_eq!(
        raw["allowedLocalPaths"],
        serde_json::json!(["/tmp/downloads", "/tmp/uploads"])
    );

    let removed = remove_allowed_local_path_in(dir.path(), "/tmp/downloads").expect("remove path");
    assert_eq!(
        removed.allowed_local_paths,
        vec!["/tmp/uploads".to_string()]
    );
    let reloaded = load_mcp_settings_in(dir.path()).expect("reload settings");
    assert_eq!(
        reloaded.allowed_local_paths,
        vec!["/tmp/uploads".to_string()]
    );
}

#[gpui_kit::test]
fn the_mcp_page_adds_and_removes_allowed_local_paths(cx: &mut TestAppContext) {
    crate::app::window::connections::saved_connections_tests::ensure_storage();
    let mut harness = harness(cx, AppConfig::default());
    harness
        .visual
        .simulate_resize(gpui_kit::size(gpui_kit::px(1200.0), gpui_kit::px(3200.0)));
    let config_dir = harness._runtime.services.shared.paths.config_dir.clone();
    let page = open_mcp_tab(&mut harness, MCP_TAB_POLICY_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness
            .visual
            .debug_bounds(LOCAL_PATHS_SECTION_ID)
            .is_some()
    );
    assert!(harness.visual.debug_bounds(LOCAL_PATHS_EMPTY_ID).is_some());

    click(harness.visual, LOCAL_PATHS_ADD_ID);
    assert!(
        harness.visual.did_prompt_for_paths(),
        "the add button opens the platform's folder picker"
    );
    let directory = temp_dir();
    let chosen = directory.path().to_string_lossy().into_owned();
    let chosen_path = directory.path().to_path_buf();
    harness
        .visual
        .simulate_path_prompt_response(move |options: &PathPromptOptions| {
            assert!(!options.files, "only directories may be allowed");
            assert!(options.directories, "the picker selects a folder");
            assert!(!options.multiple, "one folder per click");
            Some(vec![chosen_path.clone()])
        });
    wait_until("the allowed local path to save", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let state = page.read(cx).state();
            !state.saving
                && state
                    .settings
                    .as_ref()
                    .is_some_and(|settings| settings.allowed_local_paths.contains(&chosen))
        })
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(LOCAL_PATHS_EMPTY_ID).is_none());
    let row_id: &'static str = Box::leak(local_path_row_id(0).into_boxed_str());
    assert!(harness.visual.debug_bounds(row_id).is_some());
    let saved = load_mcp_settings_in(&config_dir).expect("reload settings");
    assert!(saved.allowed_local_paths.contains(&chosen));

    click_id(harness.visual, &local_path_remove_id(0));
    wait_until("the allowed local path to be removed", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let state = page.read(cx).state();
            !state.saving
                && state
                    .settings
                    .as_ref()
                    .is_some_and(|settings| settings.allowed_local_paths.is_empty())
        })
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(LOCAL_PATHS_EMPTY_ID).is_some());
    assert!(harness.visual.debug_bounds(row_id).is_none());
    let reloaded = load_mcp_settings_in(&config_dir).expect("reload settings after removal");
    assert!(reloaded.allowed_local_paths.is_empty());
    harness.visual.update(|window, _| window.remove_window());
}
