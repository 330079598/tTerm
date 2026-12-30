//! Tests for LAN HTTPS remote-access settings and certificates.

use gpui_kit::TestAppContext;
use gpui_kit::test::TestWindowExt as _;
use tterm_core::config::AppConfig;
use tterm_core::config::mcp_file::{McpSettings, load_mcp_settings_in, save_mcp_settings_in};
use tterm_core::mcp::remote_tls::{
    generate_local_ca_and_server_cert_in, load_tls_material_in, tls_dir,
};

use crate::settings::mcp::remote_lan_ops::{
    generate_remote_cert_in, import_remote_cert_files_in, parse_cidrs_input,
    save_remote_lan_config_in, save_remote_mode_in,
};
use crate::settings::mcp::{
    MCP_TAB_POLICY_ID, REMOTE_BIND_INPUT_ID, REMOTE_CERT_EXPORT_CA_ID, REMOTE_CERT_FINGERPRINT_ID,
    REMOTE_CERT_GENERATE_ID, REMOTE_CERT_IMPORT_ID, REMOTE_CIDRS_INPUT_ID, REMOTE_LAN_APPLY_ID,
    REMOTE_MODE_LAN_ID, REMOTE_MODE_SSH_ID, REMOTE_SSH_COPY_ID,
};

use super::{click, harness, open_mcp_tab, temp_dir, wait_until};

#[test]
fn parse_cidrs_input_accepts_separators_and_rejects_wildcards() {
    let parsed = parse_cidrs_input("192.168.1.0/24, 10.0.0.0/8\nfd00::/8;192.168.2.5")
        .expect("valid CIDR entries");
    assert_eq!(
        parsed,
        vec![
            "192.168.1.0/24".to_string(),
            "10.0.0.0/8".to_string(),
            "fd00::/8".to_string(),
            "192.168.2.5".to_string(),
        ]
    );
    assert_eq!(
        parse_cidrs_input("192.168.1.0/24 10.0.0.0/8").expect("space-separated CIDRs"),
        vec!["192.168.1.0/24".to_string(), "10.0.0.0/8".to_string()]
    );
    for invalid in [
        "",
        "  , ; \n ",
        "0.0.0.0/0",
        "::/0",
        "192.168.1.0/24, ::/0",
        "10.0.0.1/33",
        "not-an-ip",
    ] {
        assert!(parse_cidrs_input(invalid).is_err(), "{invalid:?} must fail");
    }
}

#[test]
fn save_remote_mode_switches_modes_and_forces_https_for_lan() {
    let dir = temp_dir();
    let mut seed = McpSettings::default();
    seed.remote_access.https = false;
    save_mcp_settings_in(dir.path(), &seed).expect("seed settings");

    let lan = save_remote_mode_in(dir.path(), "lanHttps").expect("switch to LAN HTTPS");
    assert_eq!(lan.remote_access.mode, "lanHttps");
    assert!(lan.remote_access.https);
    let raw: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join("mcp.json")).expect("settings file"),
    )
    .expect("valid settings JSON");
    assert_eq!(raw["remoteAccess"]["mode"], "lanHttps");
    assert_eq!(raw["remoteAccess"]["https"], true);

    let ssh = save_remote_mode_in(dir.path(), "sshTunnel").expect("switch to SSH tunnel");
    assert_eq!(ssh.remote_access.mode, "sshTunnel");
    assert!(save_remote_mode_in(dir.path(), "telnet").is_err());
    let loaded = load_mcp_settings_in(dir.path()).expect("reload settings");
    assert_eq!(loaded.remote_access.mode, "sshTunnel");
}

#[test]
fn save_remote_lan_config_validates_and_persists_bind_and_cidrs() {
    let dir = temp_dir();
    let saved = save_remote_lan_config_in(
        dir.path(),
        " 192.168.1.50 ",
        "192.168.1.0/24, 10.0.0.0/8\nfd00::/8",
    )
    .expect("save LAN configuration");
    assert_eq!(saved.remote_access.bind_address, "192.168.1.50");
    assert_eq!(
        saved.remote_access.allowed_cidrs,
        vec![
            "192.168.1.0/24".to_string(),
            "10.0.0.0/8".to_string(),
            "fd00::/8".to_string(),
        ]
    );
    assert!(saved.remote_access.https);
    let raw: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join("mcp.json")).expect("settings file"),
    )
    .expect("valid settings JSON");
    assert_eq!(raw["remoteAccess"]["bindAddress"], "192.168.1.50");
    assert_eq!(
        raw["remoteAccess"]["allowedCidrs"],
        serde_json::json!(["192.168.1.0/24", "10.0.0.0/8", "fd00::/8"])
    );

    for invalid_bind in ["", "  ", "0.0.0.0", "::", "localhost", "192.168.1.999"] {
        assert!(
            save_remote_lan_config_in(dir.path(), invalid_bind, "192.168.1.0/24").is_err(),
            "{invalid_bind:?} must be rejected"
        );
    }
    for invalid_cidrs in [
        "",
        " , ; ",
        "0.0.0.0/0",
        "::/0",
        "192.168.1.0/24, 0.0.0.0/0",
    ] {
        assert!(
            save_remote_lan_config_in(dir.path(), "192.168.1.50", invalid_cidrs).is_err(),
            "{invalid_cidrs:?} must be rejected"
        );
    }
    let reloaded = load_mcp_settings_in(dir.path()).expect("reload settings");
    assert_eq!(reloaded.remote_access.bind_address, "192.168.1.50");
    assert_eq!(
        reloaded.remote_access.allowed_cidrs,
        saved.remote_access.allowed_cidrs
    );
}

#[test]
fn generate_remote_cert_requires_bind_ip_and_pins_the_new_fingerprint() {
    let dir = temp_dir();
    let error = generate_remote_cert_in(dir.path()).expect_err("missing bind address must fail");
    assert!(error.contains("bind IP"), "{error}");
    let mut invalid = McpSettings::default();
    invalid.remote_access.bind_address = "0.0.0.0".to_string();
    save_mcp_settings_in(dir.path(), &invalid).expect("seed invalid bind address");
    assert!(generate_remote_cert_in(dir.path()).is_err());

    save_remote_lan_config_in(dir.path(), "127.0.0.1", "127.0.0.0/8")
        .expect("save loopback LAN config");
    let (saved, material) = generate_remote_cert_in(dir.path()).expect("generate certificate");
    assert!(material.has_local_ca);
    assert_eq!(material.fingerprint_sha256.len(), 95);
    assert_eq!(
        saved.remote_access.pinned_cert_fingerprint.as_deref(),
        Some(material.fingerprint_sha256.as_str())
    );
    assert!(saved.remote_access.https);
    let loaded_material = load_tls_material_in(dir.path())
        .expect("load TLS material")
        .expect("generated material");
    assert_eq!(
        loaded_material.fingerprint_sha256,
        material.fingerprint_sha256
    );
    assert!(loaded_material.has_local_ca);
    let raw: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join("mcp.json")).expect("settings file"),
    )
    .expect("valid settings JSON");
    assert_eq!(
        raw["remoteAccess"]["pinnedCertFingerprint"],
        material.fingerprint_sha256
    );
}

#[test]
fn import_remote_cert_files_pins_the_fingerprint_and_rejects_mismatched_keys() {
    let source = temp_dir();
    let generated = generate_local_ca_and_server_cert_in(
        source.path(),
        "127.0.0.1".parse().expect("valid loopback IP"),
    )
    .expect("generate source material");
    let files = temp_dir();
    let cert_path = files.path().join("chain.pem");
    let key_path = files.path().join("key.pem");
    std::fs::write(&cert_path, &generated.cert_chain_pem).expect("write certificate chain");
    std::fs::copy(tls_dir(source.path()).join("server-key.pem"), &key_path)
        .expect("copy private key");

    let target = temp_dir();
    let (saved, imported) =
        import_remote_cert_files_in(target.path(), &cert_path, &key_path).expect("import");
    assert_eq!(imported.fingerprint_sha256, generated.fingerprint_sha256);
    assert!(!imported.has_local_ca);
    assert_eq!(
        saved.remote_access.pinned_cert_fingerprint.as_deref(),
        Some(generated.fingerprint_sha256.as_str())
    );
    assert!(saved.remote_access.https);
    let raw: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(target.path().join("mcp.json")).expect("settings file"),
    )
    .expect("valid settings JSON");
    assert_eq!(
        raw["remoteAccess"]["pinnedCertFingerprint"],
        generated.fingerprint_sha256
    );

    let other = temp_dir();
    generate_local_ca_and_server_cert_in(
        other.path(),
        "127.0.0.1".parse().expect("valid loopback IP"),
    )
    .expect("generate other material");
    let other_key = tls_dir(other.path()).join("server-key.pem");
    let error = import_remote_cert_files_in(target.path(), &cert_path, &other_key)
        .expect_err("mismatched key must fail");
    assert!(!error.is_empty());
    let reloaded = load_tls_material_in(target.path())
        .expect("reload target material")
        .expect("target material");
    assert_eq!(reloaded.fingerprint_sha256, generated.fingerprint_sha256);
}

#[gpui_kit::test]
fn the_mcp_page_switches_to_lan_https_and_shows_certificate_controls(cx: &mut TestAppContext) {
    crate::app::window::connections::saved_connections_tests::ensure_storage();
    let mut harness = harness(cx, AppConfig::default());
    harness
        .visual
        .simulate_resize(gpui_kit::size(gpui_kit::px(1200.0), gpui_kit::px(6000.0)));
    let config_dir = harness._runtime.services.shared.paths.config_dir.clone();
    let page = open_mcp_tab(&mut harness, MCP_TAB_POLICY_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));

    assert!(harness.visual.debug_bounds(REMOTE_MODE_SSH_ID).is_some());
    assert!(harness.visual.debug_bounds(REMOTE_MODE_LAN_ID).is_some());
    assert!(harness.visual.debug_bounds(REMOTE_SSH_COPY_ID).is_some());
    assert!(harness.visual.debug_bounds(REMOTE_BIND_INPUT_ID).is_none());

    click(harness.visual, REMOTE_MODE_LAN_ID);
    wait_until("the MCP remote mode to switch to LAN HTTPS", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let state = page.read(cx).state();
            !state.saving
                && state
                    .settings
                    .as_ref()
                    .is_some_and(|settings| settings.remote_access.mode == "lanHttps")
        })
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    for id in [
        REMOTE_BIND_INPUT_ID,
        REMOTE_CIDRS_INPUT_ID,
        REMOTE_LAN_APPLY_ID,
        REMOTE_CERT_FINGERPRINT_ID,
        REMOTE_CERT_GENERATE_ID,
        REMOTE_CERT_EXPORT_CA_ID,
        REMOTE_CERT_IMPORT_ID,
    ] {
        assert!(
            harness.visual.debug_bounds(id).is_some(),
            "{id} should render in LAN HTTPS mode"
        );
    }
    assert!(harness.visual.debug_bounds(REMOTE_SSH_COPY_ID).is_none());
    let saved = load_mcp_settings_in(&config_dir).expect("reload settings");
    assert_eq!(saved.remote_access.mode, "lanHttps");
    assert!(saved.remote_access.https);
    harness.visual.update(|window, _| window.remove_window());
}
