use std::fs;

use serde_json::json;

use super::*;
use crate::mcp::McpAccessLevel;

fn temp_dir() -> tempfile::TempDir {
    tempfile::tempdir().expect("a temporary directory")
}

#[test]
fn missing_files_load_the_safe_defaults() {
    let dir = temp_dir();

    let settings = load_mcp_settings_in(dir.path()).expect("default settings");
    assert_eq!(settings, McpSettings::default());
    assert!(!settings.enabled);
    assert!(!settings.risk_acknowledged);
    assert_eq!(settings.default_access, McpAccessLevel::Hidden);
    assert_eq!(settings.access_ceiling, McpAccessLevel::Trusted);
    assert!(settings.expose_addresses);
    assert!(!settings.local_sessions_visible);
    assert_eq!(settings.approval_timeout_secs, 120);
    assert!(!settings.allow_launch_from_bridge);
    assert!(!settings.remote_access.enabled);
    assert_eq!(settings.remote_access.port, DEFAULT_REMOTE_PORT);
    assert!(!settings.remote_access.risk_acknowledged);
    assert_eq!(settings.remote_access.mode, "sshTunnel");
    assert_eq!(settings.remote_access.bind_address, "");
    assert!(settings.remote_access.allowed_cidrs.is_empty());
    assert!(settings.remote_access.https);
    assert_eq!(settings.remote_access.pinned_cert_fingerprint, None);
    assert!(settings.capabilities.exec);
    assert!(settings.capabilities.sftp);
    assert!(settings.capabilities.sessions);
    assert!(settings.capabilities.tunnels);
    assert!(settings.capabilities.ui_handoff);
    assert!(!settings.capabilities.sudo);
    assert_eq!(settings.limits.max_clients, 8);
    assert_eq!(settings.limits.max_concurrent_calls_per_client, 4);
    assert_eq!(settings.limits.max_calls_per_minute, 120);
    assert_eq!(settings.limits.max_output_bytes, 1_048_576);
    assert_eq!(
        settings.limits.max_concurrent_per_host,
        DEFAULT_MAX_CONCURRENT_PER_HOST
    );
    assert_eq!(settings.audit.retention_days, 30);
    assert_eq!(settings.audit.store_output_prefix_bytes, 0);
    assert!(settings.mcp_enabled_snippets.is_empty());
    assert!(settings.allowed_local_paths.is_empty());

    let grants = load_mcp_grants_in(dir.path()).expect("default grants");
    assert_eq!(grants, McpGrants::default());
    assert!(grants.groups.is_empty());
    assert!(grants.hosts.is_empty());
    assert!(grants.protected_groups.is_empty());
    assert!(grants.protected_hosts.is_empty());
    assert!(grants.sudo_hosts.is_empty());
}

#[test]
fn old_settings_without_allowed_local_paths_load_with_none_allowed() {
    let dir = temp_dir();
    let path = mcp_settings_path(dir.path());
    fs::write(&path, r#"{"enabled":true}"#).expect("write old settings");

    let loaded = load_mcp_settings_in(dir.path()).expect("legacy settings load");
    assert!(loaded.enabled);
    assert!(loaded.allowed_local_paths.is_empty());
}

#[test]
fn old_remote_access_without_pinned_fingerprint_loads_none() {
    let dir = temp_dir();
    let path = mcp_settings_path(dir.path());
    fs::write(
        &path,
        r#"{"remoteAccess":{"https":true,"allowedCidrs":["10.0.0.0/8"]}}"#,
    )
    .expect("write old remote access settings");

    let loaded = load_mcp_settings_in(dir.path()).expect("legacy remote access loads");
    assert_eq!(loaded.remote_access.pinned_cert_fingerprint, None);
    assert_eq!(
        loaded.remote_access.allowed_cidrs,
        vec!["10.0.0.0/8".to_string()]
    );
}

#[test]
fn old_remote_access_without_port_or_risk_acknowledged_loads_defaults() {
    let dir = temp_dir();
    let path = mcp_settings_path(dir.path());
    fs::write(
        &path,
        r#"{"remoteAccess":{"enabled":true,"mode":"sshTunnel"}}"#,
    )
    .expect("write old remote access settings");

    let loaded = load_mcp_settings_in(dir.path()).expect("legacy remote access loads");
    assert!(loaded.remote_access.enabled);
    assert_eq!(loaded.remote_access.port, DEFAULT_REMOTE_PORT);
    assert!(!loaded.remote_access.risk_acknowledged);
    assert_eq!(loaded.remote_access.mode, "sshTunnel");
    assert_eq!(loaded.remote_access.pinned_cert_fingerprint, None);
}

#[test]
fn old_limits_without_max_concurrent_per_host_load_default() {
    let dir = temp_dir();
    let path = mcp_settings_path(dir.path());
    fs::write(
        &path,
        r#"{"limits":{"maxOutputBytes":2048,"maxClients":3}}"#,
    )
    .expect("write old limits settings");

    let loaded = load_mcp_settings_in(dir.path()).expect("legacy limits load");
    assert_eq!(loaded.limits.max_output_bytes, 2048);
    assert_eq!(loaded.limits.max_clients, 3);
    assert_eq!(
        loaded.limits.max_concurrent_per_host,
        DEFAULT_MAX_CONCURRENT_PER_HOST
    );
}

#[test]
fn settings_round_trip_and_write_camel_case_fields() {
    let dir = temp_dir();
    let settings = McpSettings {
        enabled: true,
        risk_acknowledged: true,
        default_access: McpAccessLevel::ReadOnly,
        access_ceiling: McpAccessLevel::FullyTrusted,
        expose_addresses: false,
        local_sessions_visible: true,
        approval_timeout_secs: 45,
        allow_launch_from_bridge: true,
        remote_access: McpRemoteAccess {
            enabled: true,
            port: 4444,
            risk_acknowledged: true,
            mode: "customMode".to_string(),
            bind_address: "127.0.0.1".to_string(),
            allowed_cidrs: vec!["10.0.0.0/8".to_string()],
            https: false,
            pinned_cert_fingerprint: Some("AA:BB:CC:DD:EE:FF".to_string()),
        },
        capabilities: McpCapabilities {
            exec: false,
            sftp: false,
            sessions: false,
            tunnels: false,
            ui_handoff: false,
            sudo: true,
        },
        limits: McpLimits {
            max_clients: 2,
            max_concurrent_calls_per_client: 1,
            max_calls_per_minute: 10,
            max_output_bytes: 4096,
            max_concurrent_per_host: 6,
        },
        audit: McpAuditSettings {
            retention_days: 7,
            store_output_prefix_bytes: 512,
        },
        mcp_enabled_snippets: vec!["cmd-1".to_string(), "cmd-2".to_string()],
        allowed_local_paths: vec!["/tmp/downloads".to_string(), "/tmp/uploads".to_string()],
    };

    save_mcp_settings_in(dir.path(), &settings).expect("save settings");
    let loaded = load_mcp_settings_in(dir.path()).expect("reload settings");
    assert_eq!(loaded, settings);

    let raw: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(mcp_settings_path(dir.path())).unwrap()).unwrap();
    for key in [
        "enabled",
        "riskAcknowledged",
        "defaultAccess",
        "accessCeiling",
        "exposeAddresses",
        "localSessionsVisible",
        "approvalTimeoutSecs",
        "allowLaunchFromBridge",
        "remoteAccess",
        "capabilities",
        "limits",
        "audit",
        "mcpEnabledSnippets",
        "allowedLocalPaths",
    ] {
        assert!(raw.get(key).is_some(), "missing field {key}");
    }
    assert_eq!(raw["mcpEnabledSnippets"], json!(["cmd-1", "cmd-2"]));
    assert_eq!(
        raw["allowedLocalPaths"],
        json!(["/tmp/downloads", "/tmp/uploads"])
    );
    assert_eq!(raw["riskAcknowledged"], json!(true));
    assert_eq!(raw["defaultAccess"], "readOnly");
    assert_eq!(raw["accessCeiling"], "fullyTrusted");
    assert_eq!(raw["remoteAccess"]["allowedCidrs"], json!(["10.0.0.0/8"]));
    assert_eq!(raw["remoteAccess"]["port"], json!(4444));
    assert_eq!(raw["remoteAccess"]["riskAcknowledged"], json!(true));
    assert_eq!(raw["remoteAccess"]["https"], json!(false));
    assert_eq!(
        raw["remoteAccess"]["pinnedCertFingerprint"],
        json!("AA:BB:CC:DD:EE:FF")
    );
    assert_eq!(raw["capabilities"]["uiHandoff"], json!(false));
    assert_eq!(raw["limits"]["maxOutputBytes"], 4096);
    assert_eq!(raw["limits"]["maxConcurrentPerHost"], 6);
    assert_eq!(raw["audit"]["storeOutputPrefixBytes"], 512);
}

#[test]
fn grants_round_trip_and_keep_unknown_ids() {
    let dir = temp_dir();
    let grants = McpGrants {
        groups: BTreeMap::from([
            ("group-prod".to_string(), McpAccessLevel::Confirm),
            ("group-removed".to_string(), McpAccessLevel::ReadOnly),
        ]),
        hosts: BTreeMap::from([
            ("host-1".to_string(), McpAccessLevel::Trusted),
            ("host-unknown".to_string(), McpAccessLevel::FullyTrusted),
        ]),
        protected_groups: vec!["group-prod".to_string(), "group-unknown".to_string()],
        protected_hosts: vec!["host-prod".to_string()],
        sudo_hosts: vec!["host-1".to_string(), "host-gone".to_string()],
    };

    save_mcp_grants_in(dir.path(), &grants).expect("save grants");
    let loaded = load_mcp_grants_in(dir.path()).expect("reload grants");
    assert_eq!(loaded, grants);

    let raw: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(mcp_grants_path(dir.path())).unwrap()).unwrap();
    assert_eq!(raw["groups"]["group-removed"], "readOnly");
    assert_eq!(raw["hosts"]["host-unknown"], "fullyTrusted");
    assert_eq!(
        raw["protectedGroups"],
        json!(["group-prod", "group-unknown"])
    );
    assert_eq!(raw["protectedHosts"], json!(["host-prod"]));
    assert_eq!(raw["sudoHosts"], json!(["host-1", "host-gone"]));
}

#[test]
fn damaged_settings_return_an_error_and_stay_untouched() {
    let dir = temp_dir();
    let path = mcp_settings_path(dir.path());
    for damaged in ["{", "[]", "null", r#"{"defaultAccess":"root"}"#] {
        fs::write(&path, damaged).expect("write damaged settings");

        let error = load_mcp_settings_in(dir.path()).expect_err("damaged settings fail");
        assert!(error.contains(&path.display().to_string()), "{error}");
        assert!(error.contains("damaged"), "{error}");

        let save_error =
            save_mcp_settings_in(dir.path(), &McpSettings::default()).expect_err("save refused");
        assert!(
            save_error.contains(&path.display().to_string()),
            "{save_error}"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), damaged);
    }
}

#[test]
fn damaged_grants_return_an_error_and_stay_untouched() {
    let dir = temp_dir();
    let path = mcp_grants_path(dir.path());
    for damaged in ["{", "[]", "null", r#"{"groups":{"g":"superuser"}}"#] {
        fs::write(&path, damaged).expect("write damaged grants");

        let error = load_mcp_grants_in(dir.path()).expect_err("damaged grants fail");
        assert!(error.contains(&path.display().to_string()), "{error}");
        assert!(error.contains("damaged"), "{error}");

        let save_error =
            save_mcp_grants_in(dir.path(), &McpGrants::default()).expect_err("save refused");
        assert!(
            save_error.contains(&path.display().to_string()),
            "{save_error}"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), damaged);
    }
}

#[test]
fn saving_keeps_unknown_top_level_fields() {
    let dir = temp_dir();
    let path = mcp_settings_path(dir.path());
    save_mcp_settings_in(dir.path(), &McpSettings::default()).expect("seed settings");
    let seed = fs::read_to_string(&path).unwrap();
    let extended = seed.replacen('{', r#"{"future":{"keep":[1,2,3]},"#, 1);
    fs::write(&path, extended).expect("extend settings");

    let mut settings = load_mcp_settings_in(dir.path()).expect("load settings");
    settings.enabled = true;
    save_mcp_settings_in(dir.path(), &settings).expect("save settings");

    let reloaded: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(reloaded["future"], json!({"keep": [1, 2, 3]}));
    assert_eq!(reloaded["enabled"], json!(true));
}

#[test]
fn saving_enabled_snippets_keeps_other_settings_and_unknown_fields() {
    let dir = temp_dir();
    let path = mcp_settings_path(dir.path());
    let mut settings = McpSettings {
        enabled: true,
        approval_timeout_secs: 77,
        ..McpSettings::default()
    };
    settings.mcp_enabled_snippets = vec!["first".to_string()];
    save_mcp_settings_in(dir.path(), &settings).expect("seed settings");
    let seed = fs::read_to_string(&path).unwrap();
    let extended = seed.replacen('{', r#"{"future":{"keep":true},"#, 1);
    fs::write(&path, extended).expect("extend settings");

    set_mcp_snippet_enabled_in(dir.path(), "second", true).expect("mark snippet");
    let loaded = load_mcp_settings_in(dir.path()).expect("reload settings");
    assert_eq!(loaded.approval_timeout_secs, 77);
    assert_eq!(loaded.mcp_enabled_snippets, ["first", "second"]);

    set_mcp_snippet_enabled_in(dir.path(), "first", false).expect("unmark snippet");
    let loaded = load_mcp_settings_in(dir.path()).expect("reload settings");
    assert_eq!(loaded.mcp_enabled_snippets, ["second"]);
    assert_eq!(loaded.approval_timeout_secs, 77);
    let raw: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(raw["future"], json!({"keep": true}));
    assert_eq!(raw["mcpEnabledSnippets"], json!(["second"]));
}

#[cfg(unix)]
#[test]
fn files_are_private_to_the_owner() {
    use std::os::unix::fs::PermissionsExt;

    let dir = temp_dir();
    save_mcp_settings_in(dir.path(), &McpSettings::default()).expect("save settings");
    save_mcp_grants_in(dir.path(), &McpGrants::default()).expect("save grants");

    for path in [mcp_settings_path(dir.path()), mcp_grants_path(dir.path())] {
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "{} has mode {mode:o}", path.display());
    }
}
