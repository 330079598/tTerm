//! The AI access (MCP) settings page: sidebar/search navigation and the
//! focused file-saving helpers.

use super::*;
use crate::settings::mcp::operations::{
    GrantChange, apply_grant_change, save_audit_settings, save_enabled,
};
use crate::settings::mcp::{
    AUDIT_ROW_PREFIX, AUDIT_SECTION_ID, MASTER_SWITCH_ID, McpSetting, PAGE_ID, RISK_CANCEL_ID,
    RISK_CONFIRM_ID, RISK_DIALOG_ID,
};
use tterm_core::config::mcp_file::{
    McpGrants, McpSettings, load_mcp_grants_in, load_mcp_settings_in, save_mcp_settings_in,
};
use tterm_core::mcp::McpAccessLevel;
use tterm_core::mcp::audit::store::insert;
use tterm_core::mcp::audit::{AuditAuthorization, AuditRecordInput, AuditResult, build_record};

fn temp_dir() -> tempfile::TempDir {
    tempfile::tempdir().expect("a temporary directory")
}

fn mcp_of(harness: &mut Harness<'_>) -> Entity<McpSetting> {
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        root.read(cx)
            .ui
            .settings_page
            .read(cx)
            .mcp()
            .cloned()
            .expect("the MCP page is available with services")
    })
}

fn wait_for_mcp_loaded(harness: &mut Harness<'_>, page: &Entity<McpSetting>) {
    wait_until("the MCP settings to load", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            page.read(cx).state().loaded
        })
    });
}

#[gpui_kit::test]
fn the_mcp_tab_opens_from_the_sidebar_and_from_search(cx: &mut TestAppContext) {
    crate::app::window::connections::saved_connections_tests::ensure_storage();
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    assert!(
        harness
            .visual
            .debug_bounds(settings_page::SETTINGS_TAB_MCP_ID)
            .is_some(),
        "the data group should list AI access"
    );
    let security = page_bounds(harness.visual, settings_page::SETTINGS_TAB_SECURITY_ID);
    let mcp = page_bounds(harness.visual, settings_page::SETTINGS_TAB_MCP_ID);
    assert!(
        mcp.origin.y > security.origin.y,
        "AI access follows security in the data group"
    );

    click(harness.visual, settings_page::SETTINGS_TAB_MCP_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(PAGE_ID).is_some());
    let page = mcp_of(&mut harness);
    wait_for_mcp_loaded(&mut harness, &page);
    harness.visual.update(|_, cx| {
        assert_eq!(
            root.read(cx).ui.settings_page.read(cx).active_tab(),
            SettingsTab::Mcp
        );
    });

    click(harness.visual, settings_page::SETTINGS_SEARCH_FIELD_ID);
    type_search(&mut harness, "AI access");
    press(harness.visual, "enter");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert_eq!(page.search_query(), "");
        assert_eq!(page.active_tab(), SettingsTab::Mcp);
    });
    assert!(harness.visual.debug_bounds(PAGE_ID).is_some());

    harness.visual.update(|_, cx| {
        let locale = root.read(cx).ui.locale.clone();
        locale.update(cx, |locale, cx| locale.set_language(Language::Zh, cx));
    });
    click(harness.visual, settings_page::SETTINGS_SEARCH_FIELD_ID);
    type_search(&mut harness, "AI 访问");
    press(harness.visual, "enter");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert_eq!(page.search_query(), "");
        assert_eq!(page.active_tab(), SettingsTab::Mcp);
    });
    assert!(harness.visual.debug_bounds(PAGE_ID).is_some());

    press(harness.visual, "escape");
    assert!(settings_page_visible(harness.visual));
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn the_master_switch_explains_the_risk_once_and_keeps_mcp_off_when_cancelled(
    cx: &mut TestAppContext,
) {
    crate::app::window::connections::saved_connections_tests::ensure_storage();
    let mut harness = harness(cx, AppConfig::default());
    let page = {
        let root = harness.root.clone();
        click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
        click(harness.visual, settings_page::SETTINGS_TAB_MCP_ID);
        harness.visual.update(|_, cx| {
            root.read(cx)
                .ui
                .settings_page
                .read(cx)
                .mcp()
                .cloned()
                .expect("the MCP page is available with services")
        })
    };
    wait_for_mcp_loaded(&mut harness, &page);
    let config_dir = harness._runtime.services.shared.paths.config_dir.clone();

    click(harness.visual, MASTER_SWITCH_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness.visual.debug_bounds(RISK_DIALOG_ID).is_some(),
        "the first enable shows the risk explanation"
    );
    click(harness.visual, RISK_CANCEL_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(RISK_DIALOG_ID).is_none());
    harness.visual.update(|_, cx| {
        let state = page.read(cx).state();
        assert_eq!(
            state.settings.as_ref().map(|settings| settings.enabled),
            Some(false)
        );
        assert_eq!(
            state
                .settings
                .as_ref()
                .map(|settings| settings.risk_acknowledged),
            Some(false)
        );
    });
    assert!(
        !config_dir.join("mcp.json").exists(),
        "cancelling must not write the master switch"
    );

    click(harness.visual, MASTER_SWITCH_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(RISK_DIALOG_ID).is_some());
    click(harness.visual, RISK_CONFIRM_ID);
    wait_until("the enabled MCP settings to save", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let state = page.read(cx).state();
            !state.saving
                && state
                    .settings
                    .as_ref()
                    .is_some_and(|settings| settings.enabled)
        })
    });
    let saved = load_mcp_settings_in(&config_dir).expect("reload MCP settings");
    assert!(saved.enabled);
    assert!(saved.risk_acknowledged);
    assert!(harness.visual.debug_bounds(RISK_DIALOG_ID).is_none());

    // A later disable and re-enable no longer shows the risk explanation.
    click(harness.visual, MASTER_SWITCH_ID);
    wait_until("the disabled MCP settings to save", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let state = page.read(cx).state();
            !state.saving
                && state
                    .settings
                    .as_ref()
                    .is_some_and(|settings| !settings.enabled)
        })
    });
    click(harness.visual, MASTER_SWITCH_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(RISK_DIALOG_ID).is_none());
    harness.visual.update(|window, _| window.remove_window());
}

#[test]
fn saving_a_host_override_writes_the_grants_file() {
    let dir = temp_dir();
    let change = GrantChange::SetHost {
        id: "host-1".to_string(),
        level: Some(McpAccessLevel::ReadOnly),
    };
    let saved = apply_grant_change(dir.path(), &McpGrants::default(), &change)
        .expect("save the host override");
    assert_eq!(saved.hosts.get("host-1"), Some(&McpAccessLevel::ReadOnly));
    let loaded = load_mcp_grants_in(dir.path()).expect("reload grants");
    assert_eq!(loaded.hosts.get("host-1"), Some(&McpAccessLevel::ReadOnly));
    let raw: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join("mcp-grants.json")).expect("grants file"),
    )
    .expect("valid grants JSON");
    assert_eq!(raw["hosts"]["host-1"], "readOnly");

    let clear = GrantChange::SetHost {
        id: "host-1".to_string(),
        level: None,
    };
    let cleared = apply_grant_change(dir.path(), &saved, &clear).expect("clear override");
    assert!(cleared.hosts.is_empty());
}

#[test]
fn group_override_and_protection_write_the_grants_file() {
    let dir = temp_dir();
    let set = GrantChange::SetGroup {
        id: "group-prod".to_string(),
        level: Some(McpAccessLevel::Confirm),
    };
    let saved = apply_grant_change(dir.path(), &McpGrants::default(), &set).expect("save group");
    let protect = GrantChange::ProtectGroup {
        id: "group-prod".to_string(),
        protected: true,
    };
    let saved = apply_grant_change(dir.path(), &saved, &protect).expect("protect group");
    let loaded = load_mcp_grants_in(dir.path()).expect("reload grants");
    assert_eq!(saved, loaded);
    assert_eq!(
        loaded.groups.get("group-prod"),
        Some(&McpAccessLevel::Confirm)
    );
    assert_eq!(loaded.protected_groups, vec!["group-prod".to_string()]);
}

#[test]
fn enabling_after_acknowledgement_writes_enabled_true() {
    let dir = temp_dir();
    let saved = save_enabled(dir.path(), true, true).expect("save the enabled switch");
    assert!(saved.enabled);
    assert!(saved.risk_acknowledged);
    let loaded = load_mcp_settings_in(dir.path()).expect("reload settings");
    assert!(loaded.enabled);
    assert!(loaded.risk_acknowledged);
    let raw: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join("mcp.json")).expect("settings file"),
    )
    .expect("valid settings JSON");
    assert_eq!(raw["enabled"], true);
    assert_eq!(raw["riskAcknowledged"], true);
}

#[test]
fn disabling_keeps_the_recorded_acknowledgement() {
    let dir = temp_dir();
    save_enabled(dir.path(), true, true).expect("enable after acknowledgement");
    let disabled = save_enabled(dir.path(), false, false).expect("disable");
    assert!(!disabled.enabled);
    assert!(disabled.risk_acknowledged);
    let raw: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join("mcp.json")).expect("settings file"),
    )
    .expect("valid settings JSON");
    assert_eq!(raw["enabled"], false);
    assert_eq!(raw["riskAcknowledged"], true);
}

#[test]
fn saving_the_master_switch_keeps_snippet_marks_written_elsewhere() {
    let dir = temp_dir();
    let settings = McpSettings {
        mcp_enabled_snippets: vec!["cmd-1".to_string()],
        ..McpSettings::default()
    };
    save_mcp_settings_in(dir.path(), &settings).expect("seed snippet mark");
    let saved = save_enabled(dir.path(), true, true).expect("enable after a snippet mark");
    assert_eq!(saved.mcp_enabled_snippets, vec!["cmd-1".to_string()]);
    let loaded = load_mcp_settings_in(dir.path()).expect("reload settings");
    assert_eq!(loaded.mcp_enabled_snippets, vec!["cmd-1".to_string()]);
}

#[test]
fn the_configuration_snippet_uses_the_stable_bridge_path_and_mcp_argument() {
    let shim = tterm_core::mcp::setup::stable_bridge_path().expect("stable bridge path");
    let snippet = tterm_core::mcp::setup::configuration_snippet(&shim).expect("snippet");
    let parsed: serde_json::Value = serde_json::from_str(&snippet).expect("valid snippet JSON");
    let server = &parsed["mcpServers"]["tterm"];
    assert_eq!(server["command"], shim.to_string_lossy().as_ref());
    assert_eq!(server["args"], serde_json::json!(["--mcp"]));
    #[cfg(windows)]
    assert!(shim.ends_with("tTerm/bin/tterm-mcp.exe"));
    #[cfg(not(windows))]
    assert!(shim.ends_with(".tterm/bin/tterm-mcp"));
}

#[gpui_kit::test]
fn the_mcp_page_shows_the_audit_section_and_recent_rows(cx: &mut TestAppContext) {
    crate::app::window::connections::saved_connections_tests::ensure_storage();
    let marker = format!("audit-marker-{}", tterm_core::ssh::store::now_unix_ms());
    let record = build_record(
        &AuditRecordInput {
            created_at_ms: tterm_core::ssh::store::now_unix_ms(),
            connection_id: "test-connection".to_string(),
            client_name: Some("claude-code".to_string()),
            client_version: Some("1.0.0".to_string()),
            parent_name: Some("test".to_string()),
            tool: "run_command".to_string(),
            host_id: Some("host-audit".to_string()),
            host_name: Some("prod-web-1".to_string()),
            arguments: serde_json::json!({ "command": marker }),
            authorization: AuditAuthorization::Allowed,
            deny_reason: None,
            result: AuditResult::Success,
            error_text: None,
            exit_status: Some(0),
            output_text: Some("ok".to_string()),
            duration_ms: 5,
        },
        0,
    );
    let record_id = tterm_core::db::write(|transaction| insert(transaction, &record))
        .expect("insert the audit row");

    let mut harness = harness(cx, AppConfig::default());
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    click(harness.visual, settings_page::SETTINGS_TAB_MCP_ID);
    let page = mcp_of(&mut harness);
    wait_for_mcp_loaded(&mut harness, &page);
    wait_until("the MCP audit rows to load", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let state = page.read(cx).state();
            state.audit_loaded
                && state
                    .audit_rows
                    .iter()
                    .any(|row| row.argument_summary == marker)
        })
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness.visual.debug_bounds(AUDIT_SECTION_ID).is_some(),
        "the audit section should render on the MCP page"
    );
    let row_id: &'static str = Box::leak(format!("{AUDIT_ROW_PREFIX}{record_id}").into_boxed_str());
    assert!(
        harness.visual.debug_bounds(row_id).is_some(),
        "the recent audit row should render"
    );
    harness.visual.update(|_, cx| {
        let state = page.read(cx).state();
        assert!(
            state
                .audit_rows
                .iter()
                .any(|row| row.argument_summary == marker),
            "the command summary should be loaded"
        );
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[test]
fn audit_retention_round_trips_through_mcp_json() {
    let dir = temp_dir();
    let saved = save_audit_settings(dir.path(), 7).expect("save audit retention");
    assert_eq!(saved.audit.retention_days, 7);
    let loaded = load_mcp_settings_in(dir.path()).expect("reload settings");
    assert_eq!(loaded.audit.retention_days, 7);
    let raw: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join("mcp.json")).expect("settings file"),
    )
    .expect("valid settings JSON");
    assert_eq!(raw["audit"]["retentionDays"], 7);

    let zero = save_audit_settings(dir.path(), 0).expect("save zero retention");
    assert_eq!(zero.audit.retention_days, 0);
    let reloaded = load_mcp_settings_in(dir.path()).expect("reload after zero");
    assert_eq!(reloaded.audit.retention_days, 0);
}
