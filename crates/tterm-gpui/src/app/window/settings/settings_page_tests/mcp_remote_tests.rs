//! Tests for remote access (SSH tunnel) settings on the MCP page.

use gpui_kit::TestAppContext;
use gpui_kit::test::TestWindowExt as _;
use tterm_core::config::AppConfig;
use tterm_core::config::mcp_file::load_mcp_settings_in;
use tterm_core::mcp::remote_token::{load_remote_token_in, mask_token_preview, remote_token_path};

use crate::settings::mcp::remote_ops::{
    save_remote_enabled_in, save_remote_port_in, ssh_tunnel_example, validate_remote_port,
};
use crate::settings::mcp::{
    MCP_TAB_POLICY_ID, REMOTE_ENABLE_ID, REMOTE_RISK_CANCEL_ID, REMOTE_RISK_CONFIRM_ID,
    REMOTE_RISK_DIALOG_ID, REMOTE_SECTION_ID, REMOTE_TOKEN_ROTATE_ID,
};

use super::{click, harness, open_mcp_tab, temp_dir, wait_until};

fn tall_page(visual: &mut gpui_kit::VisualTestContext) {
    visual.simulate_resize(gpui_kit::size(gpui_kit::px(1200.0), gpui_kit::px(4000.0)));
}

#[test]
fn remote_port_validation_enforces_the_loopback_range() {
    for invalid in ["", "0", "80", "1023", "65536", "abc", "-1", "1024.5"] {
        assert!(
            validate_remote_port(invalid).is_err(),
            "{invalid:?} should be rejected"
        );
    }
    for valid in ["1024", "3847", "65535", " 3847 "] {
        assert!(
            validate_remote_port(valid).is_ok(),
            "{valid:?} should be accepted"
        );
    }
    assert_eq!(validate_remote_port("3847"), Ok(3847));
    assert_eq!(validate_remote_port("1024"), Ok(1024));
    assert_eq!(validate_remote_port("65535"), Ok(65535));
}

#[test]
fn enabling_remote_access_creates_the_token_and_persists_acknowledgement() {
    let dir = temp_dir();
    let saved = save_remote_enabled_in(dir.path(), true, true).expect("enable remote access");
    assert!(saved.remote_access.enabled);
    assert!(saved.remote_access.risk_acknowledged);
    assert!(
        remote_token_path(dir.path()).exists(),
        "the first enable creates the bearer token"
    );
    let token = load_remote_token_in(dir.path())
        .expect("read the token")
        .expect("the token exists");
    assert_eq!(token.len(), 64);

    let loaded = load_mcp_settings_in(dir.path()).expect("reload settings");
    assert!(loaded.remote_access.enabled);
    assert!(loaded.remote_access.risk_acknowledged);
    let raw: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join("mcp.json")).expect("settings file"),
    )
    .expect("valid settings JSON");
    assert_eq!(raw["remoteAccess"]["enabled"], true);
    assert_eq!(raw["remoteAccess"]["riskAcknowledged"], true);

    let disabled = save_remote_enabled_in(dir.path(), false, false).expect("disable remote");
    assert!(!disabled.remote_access.enabled);
    assert!(
        disabled.remote_access.risk_acknowledged,
        "disabling keeps the acknowledgement"
    );
}

#[test]
fn remote_port_round_trips_and_rejects_out_of_range_ports() {
    let dir = temp_dir();
    let saved = save_remote_port_in(dir.path(), 4040).expect("save remote port");
    assert_eq!(saved.remote_access.port, 4040);
    let loaded = load_mcp_settings_in(dir.path()).expect("reload settings");
    assert_eq!(loaded.remote_access.port, 4040);
    let raw: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join("mcp.json")).expect("settings file"),
    )
    .expect("valid settings JSON");
    assert_eq!(raw["remoteAccess"]["port"], 4040);

    assert!(save_remote_port_in(dir.path(), 80).is_err());
    assert!(save_remote_port_in(dir.path(), 0).is_err());
    let reloaded = load_mcp_settings_in(dir.path()).expect("reload after rejected port");
    assert_eq!(reloaded.remote_access.port, 4040);
}

#[test]
fn the_ssh_tunnel_example_uses_the_saved_port_on_loopback() {
    assert_eq!(
        ssh_tunnel_example(3847),
        "ssh -L 3847:127.0.0.1:3847 user@this-host"
    );
    assert_eq!(
        ssh_tunnel_example(5000),
        "ssh -L 5000:127.0.0.1:5000 user@this-host"
    );
}

#[gpui_kit::test]
fn the_remote_section_starts_disabled_and_stopped(cx: &mut TestAppContext) {
    crate::app::window::connections::saved_connections_tests::ensure_storage();
    let mut harness = harness(cx, AppConfig::default());
    tall_page(harness.visual);
    let page = open_mcp_tab(&mut harness, MCP_TAB_POLICY_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness.visual.debug_bounds(REMOTE_SECTION_ID).is_some(),
        "the remote section should render on the MCP page"
    );
    assert!(harness.visual.debug_bounds(REMOTE_ENABLE_ID).is_some());
    harness.visual.update(|_, cx| {
        let state = page.read(cx).state();
        let settings = state.settings.as_ref().expect("loaded settings");
        assert!(!settings.remote_access.enabled);
        assert!(!state.remote_status.listening);
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn first_remote_enable_asks_for_risk_once_and_persists_after_confirm(cx: &mut TestAppContext) {
    crate::app::window::connections::saved_connections_tests::ensure_storage();
    let mut harness = harness(cx, AppConfig::default());
    tall_page(harness.visual);
    let config_dir = harness._runtime.services.shared.paths.config_dir.clone();
    let page = open_mcp_tab(&mut harness, MCP_TAB_POLICY_ID);

    click(harness.visual, REMOTE_ENABLE_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness.visual.debug_bounds(REMOTE_RISK_DIALOG_ID).is_some(),
        "the first remote enable shows the risk dialog"
    );
    click(harness.visual, REMOTE_RISK_CANCEL_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(REMOTE_RISK_DIALOG_ID).is_none());
    harness.visual.update(|_, cx| {
        let state = page.read(cx).state();
        let settings = state.settings.as_ref().expect("loaded settings");
        assert!(!settings.remote_access.enabled);
        assert!(!settings.remote_access.risk_acknowledged);
        assert!(!state.confirming_remote_risk);
    });
    assert!(
        !config_dir.join("mcp.json").exists(),
        "cancelling must not write remote access"
    );

    click(harness.visual, REMOTE_ENABLE_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(REMOTE_RISK_DIALOG_ID).is_some());
    click(harness.visual, REMOTE_RISK_CONFIRM_ID);
    wait_until("the remote switch to save", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let state = page.read(cx).state();
            !state.saving
                && state
                    .settings
                    .as_ref()
                    .is_some_and(|settings| settings.remote_access.enabled)
        })
    });
    harness.visual.update(|_, cx| {
        let state = page.read(cx).state();
        let settings = state.settings.as_ref().expect("loaded settings");
        assert!(settings.remote_access.enabled);
        assert!(settings.remote_access.risk_acknowledged);
        assert!(state.remote_token_preview.is_some());
        assert!(!state.confirming_remote_risk);
    });
    let saved = load_mcp_settings_in(&config_dir).expect("reload settings");
    assert!(saved.remote_access.enabled);
    assert!(saved.remote_access.risk_acknowledged);
    assert!(
        load_remote_token_in(&config_dir)
            .expect("read token")
            .is_some(),
        "confirming creates the bearer token"
    );

    // A later disable and re-enable no longer shows the risk dialog.
    click(harness.visual, REMOTE_ENABLE_ID);
    wait_until("the remote switch to disable", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let state = page.read(cx).state();
            !state.saving
                && state
                    .settings
                    .as_ref()
                    .is_some_and(|settings| !settings.remote_access.enabled)
        })
    });
    click(harness.visual, REMOTE_ENABLE_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness.visual.debug_bounds(REMOTE_RISK_DIALOG_ID).is_none(),
        "the acknowledgement is remembered"
    );
    wait_until("the remote switch to enable again", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let state = page.read(cx).state();
            !state.saving
                && state
                    .settings
                    .as_ref()
                    .is_some_and(|settings| settings.remote_access.enabled)
        })
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn rotating_the_remote_token_replaces_the_file_and_the_preview(cx: &mut TestAppContext) {
    crate::app::window::connections::saved_connections_tests::ensure_storage();
    let mut harness = harness(cx, AppConfig::default());
    tall_page(harness.visual);
    let config_dir = harness._runtime.services.shared.paths.config_dir.clone();
    let page = open_mcp_tab(&mut harness, MCP_TAB_POLICY_ID);

    click(harness.visual, REMOTE_ENABLE_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(REMOTE_RISK_DIALOG_ID).is_some());
    click(harness.visual, REMOTE_RISK_CONFIRM_ID);
    wait_until("the remote switch to save", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let state = page.read(cx).state();
            !state.saving
                && state
                    .settings
                    .as_ref()
                    .is_some_and(|settings| settings.remote_access.enabled)
        })
    });
    let path = remote_token_path(&config_dir);
    let old_token = std::fs::read_to_string(&path).expect("read old token");
    let before = harness.visual.update(|_, cx| {
        page.read(cx)
            .state()
            .remote_token_preview
            .clone()
            .expect("token preview")
    });
    click(harness.visual, REMOTE_TOKEN_ROTATE_ID);
    wait_until("the rotated remote token", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let state = page.read(cx).state();
            !state.saving && std::fs::read_to_string(&path).is_ok_and(|new| new != old_token)
        })
    });
    let new_token = std::fs::read_to_string(&path).expect("read new token");
    assert_ne!(new_token, old_token);
    harness.visual.update(|_, cx| {
        let state = page.read(cx).state();
        let preview = state.remote_token_preview.clone().expect("rotated preview");
        assert_eq!(preview, mask_token_preview(&new_token));
        assert_ne!(preview, before);
        assert_eq!(state.remote_token_preview, Some(preview));
    });
    harness.visual.update(|window, _| window.remove_window());
}
