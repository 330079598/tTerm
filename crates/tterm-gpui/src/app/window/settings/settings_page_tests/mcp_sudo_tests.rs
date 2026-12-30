//! Tests for the MCP sudo capability switch, per-host sudo grants and risk dialogs.

use gpui_kit::TestAppContext;
use gpui_kit::test::TestWindowExt as _;
use tterm_core::config::AppConfig;
use tterm_core::config::mcp_file::{
    McpGrants, McpSettings, load_mcp_grants_in, load_mcp_settings_in, save_mcp_grants_in,
    save_mcp_settings_in,
};
use tterm_core::profiles::storage::upsert_profile;
use tterm_core::profiles::types::SavedProfile;

use crate::settings::mcp::operations::{GrantChange, apply_grant_change};
use crate::settings::mcp::{
    CAPABILITY_SUDO_SWITCH_ID, HOST_SUDO_PREFIX, MCP_TAB_GRANTS_ID, MCP_TAB_POLICY_ID,
    SUDO_RISK_CANCEL_ID, SUDO_RISK_CONFIRM_ID, SUDO_RISK_DIALOG_ID,
};

use super::{click, harness, open_mcp_tab, temp_dir, wait_until};

fn tall_page(visual: &mut gpui_kit::VisualTestContext) {
    visual.simulate_resize(gpui_kit::size(gpui_kit::px(1200.0), gpui_kit::px(12000.0)));
}

fn seed_host(id: &str, name: &str) {
    let profile: SavedProfile = serde_json::from_value(serde_json::json!({
        "id": id,
        "name": name,
        "connection_type": "ssh",
        "host": "example.com",
        "port": 22,
        "username": "deploy",
        "auth_method": "agent",
        "keepalive_interval_secs": 15,
        "keepalive_count_max": 3
    }))
    .expect("seed a saved host");
    tterm_core::db::write(|transaction| upsert_profile(transaction, &profile))
        .expect("insert the host into the test database");
}

#[test]
fn sudo_host_changes_write_sudo_hosts_and_respect_protection() {
    let dir = temp_dir();
    let enable = GrantChange::SudoHost {
        id: "sudo-host-1".to_string(),
        enabled: true,
    };
    let saved =
        apply_grant_change(dir.path(), &McpGrants::default(), &enable).expect("enable host sudo");
    assert_eq!(saved.sudo_hosts, vec!["sudo-host-1".to_string()]);
    assert_eq!(
        load_mcp_grants_in(dir.path())
            .expect("reload grants")
            .sudo_hosts,
        vec!["sudo-host-1".to_string()]
    );

    let protect = GrantChange::ProtectHost {
        id: "sudo-host-1".to_string(),
        protected: true,
    };
    let protected = apply_grant_change(dir.path(), &saved, &protect).expect("protect the host");
    assert!(
        protected
            .protected_hosts
            .iter()
            .any(|id| id == "sudo-host-1")
    );
    assert!(
        protected.sudo_hosts.is_empty(),
        "protecting a host must revoke its MCP sudo grant"
    );

    let ignored = apply_grant_change(dir.path(), &protected, &enable)
        .expect("enable sudo on a protected host");
    assert!(
        ignored.sudo_hosts.is_empty(),
        "a protected host must not be added to sudoHosts"
    );

    let disable = GrantChange::SudoHost {
        id: "sudo-host-1".to_string(),
        enabled: false,
    };
    let disabled = apply_grant_change(dir.path(), &saved, &disable).expect("disable host sudo");
    assert!(disabled.sudo_hosts.is_empty());
}

#[gpui_kit::test]
fn global_sudo_switch_confirms_before_writing_mcp_json(cx: &mut TestAppContext) {
    crate::app::window::connections::saved_connections_tests::ensure_storage();
    let mut harness = harness(cx, AppConfig::default());
    tall_page(harness.visual);
    let config_dir = harness._runtime.services.shared.paths.config_dir.clone();
    let page = open_mcp_tab(&mut harness, MCP_TAB_POLICY_ID);

    click(harness.visual, CAPABILITY_SUDO_SWITCH_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness.visual.debug_bounds(SUDO_RISK_DIALOG_ID).is_some(),
        "enabling global MCP sudo shows the risk dialog"
    );
    click(harness.visual, SUDO_RISK_CANCEL_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(SUDO_RISK_DIALOG_ID).is_none());
    harness.visual.update(|_, cx| {
        let state = page.read(cx).state();
        assert!(
            !state
                .settings
                .as_ref()
                .expect("loaded settings")
                .capabilities
                .sudo
        );
    });
    assert!(
        !config_dir.join("mcp.json").exists(),
        "cancelling must not write mcp.json"
    );

    click(harness.visual, CAPABILITY_SUDO_SWITCH_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(SUDO_RISK_DIALOG_ID).is_some());
    click(harness.visual, SUDO_RISK_CONFIRM_ID);
    wait_until("the global MCP sudo capability to save", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let state = page.read(cx).state();
            !state.saving
                && state
                    .settings
                    .as_ref()
                    .is_some_and(|settings| settings.capabilities.sudo)
        })
    });
    let saved = load_mcp_settings_in(&config_dir).expect("reload MCP settings");
    assert!(saved.capabilities.sudo);
    let raw: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(config_dir.join("mcp.json")).expect("settings file"),
    )
    .expect("valid settings JSON");
    assert_eq!(raw["capabilities"]["sudo"], true);
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn host_sudo_switch_confirms_writes_and_protected_hosts_cannot_enable(cx: &mut TestAppContext) {
    crate::app::window::connections::saved_connections_tests::ensure_storage();
    let open_id = "mcp-sudo-host-open";
    let protected_id = "mcp-sudo-host-protected";
    seed_host(open_id, "Sudo Open Host");
    seed_host(protected_id, "Sudo Protected Host");
    let mut harness = harness(cx, AppConfig::default());
    tall_page(harness.visual);
    let config_dir = harness._runtime.services.shared.paths.config_dir.clone();
    save_mcp_settings_in(&config_dir, &McpSettings::default()).expect("seed MCP settings");
    save_mcp_grants_in(
        &config_dir,
        &McpGrants {
            protected_hosts: vec![protected_id.to_string()],
            ..McpGrants::default()
        },
    )
    .expect("seed MCP grants");
    let page = open_mcp_tab(&mut harness, MCP_TAB_GRANTS_ID);
    harness.visual.update(|window, cx| {
        page.update(cx, |this, cx| {
            this.set_grants_query("Sudo".to_string(), cx);
        });
        window.render_frame(cx);
    });
    let open_switch: &'static str =
        Box::leak(format!("{HOST_SUDO_PREFIX}{open_id}").into_boxed_str());
    let protected_switch: &'static str =
        Box::leak(format!("{HOST_SUDO_PREFIX}{protected_id}").into_boxed_str());

    click(harness.visual, open_switch);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness.visual.debug_bounds(SUDO_RISK_DIALOG_ID).is_some(),
        "enabling host MCP sudo shows the risk dialog"
    );
    click(harness.visual, SUDO_RISK_CONFIRM_ID);
    wait_until("the host MCP sudo grant to save", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let state = page.read(cx).state();
            !state.saving && state.grants.sudo_hosts.iter().any(|id| id == open_id)
        })
    });
    let saved = load_mcp_grants_in(&config_dir).expect("reload grants");
    assert!(saved.sudo_hosts.iter().any(|id| id == open_id));

    click(harness.visual, open_switch);
    wait_until("the host MCP sudo grant to clear", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let state = page.read(cx).state();
            !state.saving && !state.grants.sudo_hosts.iter().any(|id| id == open_id)
        })
    });
    let cleared = load_mcp_grants_in(&config_dir).expect("reload grants");
    assert!(!cleared.sudo_hosts.iter().any(|id| id == open_id));

    click(harness.visual, protected_switch);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness.visual.debug_bounds(SUDO_RISK_DIALOG_ID).is_none(),
        "a protected host's sudo switch cannot open the confirmation"
    );
    harness.visual.update(|_, cx| {
        assert!(
            page.read(cx).state().confirming_sudo_risk.is_none(),
            "a protected host's sudo switch does nothing"
        );
    });
    let after = load_mcp_grants_in(&config_dir).expect("reload grants");
    assert!(!after.sudo_hosts.iter().any(|id| id == protected_id));
    harness.visual.update(|window, _| window.remove_window());
}
