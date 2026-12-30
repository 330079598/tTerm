//! Tests for the bridge-launch switch and the inherited group access notice.

use gpui_kit::TestAppContext;
use gpui_kit::test::TestWindowExt as _;
use tterm_core::config::AppConfig;
use tterm_core::config::mcp_file::{
    McpGrants, McpSettings, load_mcp_settings_in, save_mcp_grants_in, save_mcp_settings_in,
};
use tterm_core::i18n::language::Language;
use tterm_core::mcp::McpAccessLevel;
use tterm_core::profiles::types::ProfileGroup;

use crate::locale::Locale;
use crate::settings::mcp::group_notice::{
    format_inherited_group_notice, inherited_group_notice_in,
};
use crate::settings::mcp::{ALLOW_LAUNCH_SWITCH_ID, MCP_TAB_POLICY_ID};

use super::{click, harness, open_mcp_tab, temp_dir, wait_until};

fn tall_page(visual: &mut gpui_kit::VisualTestContext) {
    visual.simulate_resize(gpui_kit::size(gpui_kit::px(1200.0), gpui_kit::px(12000.0)));
}

#[gpui_kit::test]
fn allow_launch_from_bridge_switch_writes_mcp_json(cx: &mut TestAppContext) {
    crate::app::window::connections::saved_connections_tests::ensure_storage();
    let mut harness = harness(cx, AppConfig::default());
    tall_page(harness.visual);
    let config_dir = harness._runtime.services.shared.paths.config_dir.clone();
    let page = open_mcp_tab(&mut harness, MCP_TAB_POLICY_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let state = page.read(cx).state();
        assert_eq!(
            state
                .settings
                .as_ref()
                .map(|settings| settings.allow_launch_from_bridge),
            Some(false),
            "allowing the bridge to launch the app starts off"
        );
    });

    click(harness.visual, ALLOW_LAUNCH_SWITCH_ID);
    wait_until("the bridge launch switch to turn on", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let state = page.read(cx).state();
            !state.saving
                && state
                    .settings
                    .as_ref()
                    .is_some_and(|settings| settings.allow_launch_from_bridge)
        })
    });
    let saved = load_mcp_settings_in(&config_dir).expect("reload MCP settings");
    assert!(saved.allow_launch_from_bridge);
    let raw: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(config_dir.join("mcp.json")).expect("settings file"),
    )
    .expect("valid settings JSON");
    assert_eq!(raw["allowLaunchFromBridge"], true);

    click(harness.visual, ALLOW_LAUNCH_SWITCH_ID);
    wait_until("the bridge launch switch to turn off", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let state = page.read(cx).state();
            !state.saving
                && state
                    .settings
                    .as_ref()
                    .is_some_and(|settings| !settings.allow_launch_from_bridge)
        })
    });
    let saved = load_mcp_settings_in(&config_dir).expect("reload MCP settings");
    assert!(!saved.allow_launch_from_bridge);
    let raw: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(config_dir.join("mcp.json")).expect("settings file"),
    )
    .expect("valid settings JSON");
    assert_eq!(raw["allowLaunchFromBridge"], false);
    harness.visual.update(|window, _| window.remove_window());
}

#[test]
fn inherited_group_notice_reports_non_hidden_inherited_access() {
    let dir = temp_dir();
    let group = ProfileGroup {
        id: "group-prod".to_string(),
        name: "Prod".to_string(),
        parent_id: None,
    };
    let groups = vec![group.clone()];
    let settings = McpSettings {
        enabled: true,
        ..McpSettings::default()
    };
    save_mcp_settings_in(dir.path(), &settings).expect("seed MCP settings");
    let mut grants = McpGrants::default();
    grants
        .groups
        .insert(group.id.clone(), McpAccessLevel::Confirm);
    save_mcp_grants_in(dir.path(), &grants).expect("seed MCP grants");

    assert_eq!(
        inherited_group_notice_in(dir.path(), &group.id, &groups),
        Some(("Prod".to_string(), McpAccessLevel::Confirm))
    );

    let locale = Locale::new(Language::En);
    let message = format_inherited_group_notice(&locale, "Prod", McpAccessLevel::Confirm);
    assert!(message.contains("Prod"), "the notice names the group");
    assert!(message.contains("Confirm"), "the notice names the level");

    let disabled = McpSettings {
        enabled: false,
        ..McpSettings::default()
    };
    save_mcp_settings_in(dir.path(), &disabled).expect("disable MCP");
    assert_eq!(
        inherited_group_notice_in(dir.path(), &group.id, &groups),
        None
    );

    save_mcp_settings_in(dir.path(), &settings).expect("re-enable MCP");
    grants
        .groups
        .insert(group.id.clone(), McpAccessLevel::Hidden);
    save_mcp_grants_in(dir.path(), &grants).expect("hide the group grant");
    assert_eq!(
        inherited_group_notice_in(dir.path(), &group.id, &groups),
        None
    );
}
