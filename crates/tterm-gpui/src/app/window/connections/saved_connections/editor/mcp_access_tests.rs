//! Regressions for the host editor's per-host MCP access field.
//!
//! Pure tests cover grant inheritance, caps and the local file rules. Window
//! tests cover the SSH-only section, the sudo-autofill note, saving an
//! override into `mcp-grants.json` and keeping MCP data out of `SavedProfile`.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{App, Entity, MouseButton, TestAppContext, VisualTestContext};
use serde_json::json;
use tterm_core::config::AppConfig;
use tterm_core::config::mcp_file::{
    McpGrants, McpSettings, load_mcp_grants_in, save_mcp_grants_in, save_mcp_settings_in,
};
use tterm_core::i18n::keys;
use tterm_core::mcp::McpAccessLevel;
use tterm_core::profiles::launch::SavedProfileSummary;
use tterm_core::profiles::types::{ProfileGroup, SavedProfile};
use tterm_core::serial::settings::default_serial_options;

use super::super::state::EditorField;
use super::super::view::EDITOR_BODY_ID;
use super::{
    EDITOR_MCP_ACCESS_ID, EDITOR_MCP_LOAD_ERROR_ID, EDITOR_MCP_PROTECTED_ID, EDITOR_MCP_SECTION_ID,
    EDITOR_MCP_SUDO_CANCEL_ID, EDITOR_MCP_SUDO_CONFIRM_ID, EDITOR_MCP_SUDO_SWITCH_ID,
    EDITOR_SUDO_AUTOFILL_NOTE_ID, EditorMcpGrantUpdate, load_editor_mcp_access_blocking,
    mcp_access_option_id, pending_mcp_grant_update, resolve_editor_mcp_level,
    write_host_mcp_access,
};
use crate::app::command::CommandSpec;
use crate::app::runtime::{GpuiRuntime, test_runtime};
use crate::app::window::Prototype;
use crate::app::window::connections::saved_connections::profile::{
    AuthKind, ProfileDraft, ProfileKind,
};
use crate::app::window::connections::saved_connections::{
    EDIT_BUTTON_ID, EDITOR_SAVE_ID, EMPTY_NEW_BUTTON_ID, OPEN_BUTTON_ID, SavedConnectionsUi,
};
use crate::app::window::session::split_session_tests::make_workspace_with;

struct Harness<'a> {
    runtime: GpuiRuntime,
    root: Entity<Prototype>,
    visual: &'a mut VisualTestContext,
}

const FIRST_ROW: &str = "saved-connections-row-0";

fn shell() -> CommandSpec {
    #[cfg(windows)]
    let (program, args) = ("cmd.exe", vec!["/d".into(), "/q".into()]);
    #[cfg(not(windows))]
    let (program, args) = ("/bin/sh", vec!["-i".into()]);
    CommandSpec::Program {
        program: program.into(),
        args,
    }
}

fn harness<'a>(cx: &'a mut TestAppContext) -> Harness<'a> {
    let mut runtime = test_runtime();
    let events = std::mem::replace(
        &mut runtime.events,
        tokio::sync::mpsc::unbounded_channel().1,
    );
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        tterm_terminal_view::view::bind_keys(cx);
    });
    let (root, visual) = cx.add_window_view(|_, cx| {
        make_workspace_with(&runtime, events, shell(), AppConfig::default(), cx)
    });
    Harness {
        runtime,
        root,
        visual,
    }
}

fn config_dir(harness: &Harness<'_>) -> PathBuf {
    harness.runtime.services.shared.paths.config_dir.clone()
}

fn prepare_config(config_dir: &Path, settings: &McpSettings) {
    std::fs::create_dir_all(config_dir).expect("create the test config directory");
    save_mcp_settings_in(config_dir, settings).expect("save test MCP settings");
}

fn summary(id: &str, name: &str) -> tterm_core::profiles::launch::SavedSshProfileSummary {
    tterm_core::profiles::launch::SavedSshProfileSummary {
        id: id.to_string(),
        name: name.to_string(),
        username: Some("deploy".to_string()),
        host: Some("example.com".to_string()),
        port: Some(22),
        group_path: None,
        auth_method: None,
        use_jump_host: None,
        jump_hosts: Vec::new(),
    }
}

fn picker<'a>(root: &'a Entity<Prototype>, cx: &'a App) -> &'a SavedConnectionsUi {
    root.read(cx).ui.saved_connections.read(cx)
}

fn with_picker(
    root: &Entity<Prototype>,
    cx: &mut App,
    update: impl FnOnce(&mut SavedConnectionsUi, &mut gpui_kit::Context<SavedConnectionsUi>),
) {
    let picker = root.read(cx).ui.saved_connections.clone();
    picker.update(cx, update);
}

fn selector(id: String) -> &'static str {
    Box::leak(id.into_boxed_str())
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    visual.update(|window, cx| window.render_frame(cx));
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} should be laid out"));
    let center = bounds.center();
    visual.simulate_mouse_down(center, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(center, MouseButton::Left, Default::default());
    visual.update(|window, cx| window.render_frame(cx));
}

fn open_picker(harness: &mut Harness<'_>) {
    click(harness.visual, OPEN_BUTTON_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
}

fn scroll_body(harness: &mut Harness<'_>, offset: f32) {
    let root = harness.root.clone();
    harness.visual.update(|window, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.scroll_editor_body_for_test(-offset, cx);
        });
        window.render_frame(cx);
    });
}

fn is_laid_out(visual: &mut VisualTestContext, selector: &'static str) -> bool {
    visual.update(|window, cx| window.render_frame(cx));
    visual.debug_bounds(selector).is_some()
}

fn is_body_visible(harness: &mut Harness<'_>, selector: &'static str) -> bool {
    let Some(body) = harness.visual.debug_bounds(EDITOR_BODY_ID) else {
        return false;
    };
    let Some(target) = harness.visual.debug_bounds(selector) else {
        return false;
    };
    let center = target.center();
    center.x >= body.origin.x
        && center.x <= body.origin.x + body.size.width
        && center.y >= body.origin.y
        && center.y <= body.origin.y + body.size.height
}

fn scroll_until_visible(harness: &mut Harness<'_>, selector: &'static str) {
    let mut offset = 0.0;
    while offset <= 6000.0 {
        scroll_body(harness, offset);
        if is_body_visible(harness, selector) {
            return;
        }
        offset += 40.0;
    }
    panic!("{selector} never scrolled into the editor body");
}

fn click_scrolled(harness: &mut Harness<'_>, selector: &'static str) {
    scroll_until_visible(harness, selector);
    click(harness.visual, selector);
}

fn wait_until(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if condition() {
            return;
        }
        assert!(Instant::now() < deadline, "{what} did not finish in time");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn wait_for_mcp_loaded(harness: &mut Harness<'_>) {
    let root = harness.root.clone();
    wait_until("the host editor MCP access load", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let picker = root.read(cx).ui.saved_connections.read(cx);
            picker
                .editor
                .as_ref()
                .is_some_and(|editor| editor.mcp_access.loaded)
        })
    });
}

fn wait_for_grants(
    config_dir: &Path,
    host_id: &str,
    expected: Option<McpAccessLevel>,
) -> McpGrants {
    let mut saved = None;
    wait_until("the local MCP grants write", || {
        let Ok(grants) = load_mcp_grants_in(config_dir) else {
            return false;
        };
        if grants.hosts.get(host_id).copied() == expected {
            saved = Some(grants);
            return true;
        }
        false
    });
    saved.expect("the grants write should have completed")
}

fn wait_for_sudo_host(config_dir: &Path, host_id: &str, enabled: bool) -> McpGrants {
    let mut saved = None;
    wait_until("the local MCP sudo host write", || {
        let Ok(grants) = load_mcp_grants_in(config_dir) else {
            return false;
        };
        if grants.sudo_hosts.iter().any(|id| id == host_id) == enabled {
            saved = Some(grants);
            return true;
        }
        false
    });
    saved.expect("the sudo host write should have completed")
}

fn wait_for_protected_host(config_dir: &Path, host_id: &str) -> McpGrants {
    let mut saved = None;
    wait_until("the protected host write", || {
        let Ok(grants) = load_mcp_grants_in(config_dir) else {
            return false;
        };
        if grants.protected_hosts.iter().any(|id| id == host_id)
            && !grants.sudo_hosts.iter().any(|id| id == host_id)
        {
            saved = Some(grants);
            return true;
        }
        false
    });
    saved.expect("the protected host write should have completed")
}

#[test]
fn inheritance_resolves_default_group_ancestor_protection_and_ceiling() {
    let settings = McpSettings {
        default_access: McpAccessLevel::ReadOnly,
        access_ceiling: McpAccessLevel::Trusted,
        ..McpSettings::default()
    };
    let groups = vec![
        ProfileGroup {
            id: "prod".to_string(),
            name: "Prod".to_string(),
            parent_id: None,
        },
        ProfileGroup {
            id: "web".to_string(),
            name: "Web".to_string(),
            parent_id: Some("prod".to_string()),
        },
    ];
    let grants = McpGrants::default();
    let default_resolution = resolve_editor_mcp_level(&settings, &grants, &groups, "", None, false);
    assert_eq!(
        default_resolution.inherited_level,
        McpAccessLevel::ReadOnly,
        "an ungrouped host inherits the default level"
    );
    assert!(!default_resolution.inherited_protected);
    assert_eq!(default_resolution.effective_level, McpAccessLevel::ReadOnly);

    let mut granted = McpGrants::default();
    granted
        .groups
        .insert("prod".to_string(), McpAccessLevel::Trusted);
    granted.protected_groups.push("prod".to_string());
    let inherited =
        resolve_editor_mcp_level(&settings, &granted, &groups, "Prod / Web", None, false);
    assert_eq!(inherited.inherited_level, McpAccessLevel::Trusted);
    assert!(
        inherited.inherited_protected,
        "a protected ancestor group guards the child host"
    );
    assert_eq!(inherited.selected_level, McpAccessLevel::Trusted);
    assert_eq!(
        inherited.effective_level,
        McpAccessLevel::Confirm,
        "the production guard caps an inherited level at Confirm"
    );
    assert!(inherited.protected_capped);

    let mut capped = McpGrants::default();
    capped
        .groups
        .insert("web".to_string(), McpAccessLevel::FullyTrusted);
    let ceiling = resolve_editor_mcp_level(&settings, &capped, &groups, "Prod / Web", None, false);
    assert_eq!(ceiling.inherited_level, McpAccessLevel::FullyTrusted);
    assert_eq!(ceiling.selected_level, McpAccessLevel::FullyTrusted);
    assert_eq!(
        ceiling.effective_level,
        McpAccessLevel::Trusted,
        "the global ceiling caps an explicit or inherited level"
    );
    assert!(ceiling.ceiling_capped);
    assert!(!ceiling.protected_capped);

    let own = resolve_editor_mcp_level(
        &settings,
        &capped,
        &groups,
        "Prod / Web",
        Some(McpAccessLevel::Hidden),
        false,
    );
    assert_eq!(own.inherited_level, McpAccessLevel::FullyTrusted);
    assert_eq!(own.selected_level, McpAccessLevel::Hidden);
    assert_eq!(own.effective_level, McpAccessLevel::Hidden);
}

#[test]
fn changing_the_selected_group_updates_the_inherited_level() {
    let settings = McpSettings {
        access_ceiling: McpAccessLevel::FullyTrusted,
        ..McpSettings::default()
    };
    let groups = vec![
        ProfileGroup {
            id: "prod".to_string(),
            name: "Prod".to_string(),
            parent_id: None,
        },
        ProfileGroup {
            id: "dev".to_string(),
            name: "Dev".to_string(),
            parent_id: None,
        },
    ];
    let mut grants = McpGrants::default();
    grants
        .groups
        .insert("prod".to_string(), McpAccessLevel::ReadOnly);
    grants
        .groups
        .insert("dev".to_string(), McpAccessLevel::Trusted);
    let prod = resolve_editor_mcp_level(&settings, &grants, &groups, " Prod ", None, false);
    let dev = resolve_editor_mcp_level(&settings, &grants, &groups, "Dev", None, false);
    assert_eq!(prod.inherited_level, McpAccessLevel::ReadOnly);
    assert_eq!(dev.inherited_level, McpAccessLevel::Trusted);
    assert_ne!(prod, dev);
}

#[test]
fn saving_an_override_and_protection_then_inheriting_updates_mcp_grants() {
    let dir = tempfile::tempdir().expect("a temporary config directory");
    let config_dir = dir.path();
    std::fs::create_dir_all(config_dir).expect("create the config directory");
    let mut seed = McpGrants::default();
    seed.hosts
        .insert("other".to_string(), McpAccessLevel::Confirm);
    seed.protected_hosts.push("other".to_string());
    seed.groups
        .insert("ops".to_string(), McpAccessLevel::ReadOnly);
    save_mcp_grants_in(config_dir, &seed).expect("seed the grants file");

    write_host_mcp_access(
        config_dir,
        "host-1",
        Some(McpAccessLevel::Trusted),
        true,
        false,
    )
    .expect("save the host override");
    let grants = load_mcp_grants_in(config_dir).expect("reload the grants file");
    assert_eq!(grants.hosts.get("host-1"), Some(&McpAccessLevel::Trusted));
    assert!(grants.protected_hosts.iter().any(|id| id == "host-1"));
    assert_eq!(grants.hosts.get("other"), Some(&McpAccessLevel::Confirm));
    assert_eq!(grants.groups.get("ops"), Some(&McpAccessLevel::ReadOnly));

    write_host_mcp_access(config_dir, "host-1", None, false, false)
        .expect("remove the host override");
    let grants = load_mcp_grants_in(config_dir).expect("reload the grants file");
    assert!(!grants.hosts.contains_key("host-1"));
    assert!(!grants.protected_hosts.iter().any(|id| id == "host-1"));
    assert_eq!(
        grants.hosts.get("other"),
        Some(&McpAccessLevel::Confirm),
        "other hosts keep their local grants"
    );
    assert_eq!(grants.groups.get("ops"), Some(&McpAccessLevel::ReadOnly));
}

#[test]
fn a_clean_failed_or_serial_editor_skips_the_grant_write() {
    assert_eq!(
        pending_mcp_grant_update(
            ProfileKind::Ssh,
            true,
            None,
            false,
            "host",
            Some(McpAccessLevel::Trusted),
            true,
        ),
        None,
        "an untouched MCP block must not write anything"
    );
    assert_eq!(
        pending_mcp_grant_update(
            ProfileKind::Ssh,
            true,
            Some("damaged"),
            true,
            "host",
            Some(McpAccessLevel::Trusted),
            true,
        ),
        None,
        "a failed MCP read must not overwrite the damaged file"
    );
    assert_eq!(
        pending_mcp_grant_update(
            ProfileKind::Serial,
            true,
            None,
            true,
            "host",
            Some(McpAccessLevel::Trusted),
            true,
        ),
        None,
        "a serial host never writes MCP grants"
    );
    assert_eq!(
        pending_mcp_grant_update(
            ProfileKind::Ssh,
            false,
            None,
            true,
            "host",
            Some(McpAccessLevel::Trusted),
            true,
        ),
        None,
        "a form that has not finished loading must not write"
    );
    assert_eq!(
        pending_mcp_grant_update(
            ProfileKind::Ssh,
            true,
            None,
            true,
            "host",
            Some(McpAccessLevel::Trusted),
            true,
        ),
        Some(EditorMcpGrantUpdate {
            host_id: "host".to_string(),
            override_level: Some(McpAccessLevel::Trusted),
            protected: true,
            sudo: false,
        })
    );
}

#[test]
fn a_damaged_mcp_file_is_reported_and_never_overwritten() {
    let dir = tempfile::tempdir().expect("a temporary config directory");
    let config_dir = dir.path();
    std::fs::create_dir_all(config_dir).expect("create the config directory");
    let grants_path = config_dir.join("mcp-grants.json");
    let damaged = "{ this is not json".to_string();
    std::fs::write(&grants_path, &damaged).expect("write a damaged grants file");
    assert!(load_editor_mcp_access_blocking(config_dir).is_err());
    assert!(
        write_host_mcp_access(
            config_dir,
            "host",
            Some(McpAccessLevel::Trusted),
            true,
            false
        )
        .is_err()
    );
    assert_eq!(
        std::fs::read_to_string(&grants_path).expect("read the damaged file"),
        damaged,
        "a damaged grants file must stay byte for byte untouched"
    );

    let settings_path = config_dir.join("mcp.json");
    let damaged_settings = "[not an object]".to_string();
    std::fs::write(&settings_path, &damaged_settings).expect("write a damaged settings file");
    std::fs::remove_file(&grants_path).expect("remove the damaged grants file");
    assert!(load_editor_mcp_access_blocking(config_dir).is_err());
    assert_eq!(
        std::fs::read_to_string(&settings_path).expect("read the damaged settings file"),
        damaged_settings
    );
}

#[gpui_kit::test]
fn the_ssh_editor_shows_mcp_access_and_the_sudo_autofill_note(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    let config_dir = config_dir(&harness);
    let settings = McpSettings {
        default_access: McpAccessLevel::ReadOnly,
        ..McpSettings::default()
    };
    prepare_config(&config_dir, &settings);
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(Vec::new()), cx);
        });
    });
    open_picker(&mut harness);
    click(harness.visual, EMPTY_NEW_BUTTON_ID);
    wait_for_mcp_loaded(&mut harness);
    scroll_until_visible(&mut harness, EDITOR_MCP_SECTION_ID);
    assert!(is_laid_out(harness.visual, EDITOR_MCP_ACCESS_ID));
    assert!(is_laid_out(harness.visual, EDITOR_MCP_PROTECTED_ID));
    assert!(is_laid_out(
        harness.visual,
        selector(mcp_access_option_id(None))
    ));
    scroll_until_visible(&mut harness, EDITOR_SUDO_AUTOFILL_NOTE_ID);
    assert!(
        harness
            .visual
            .debug_bounds(EDITOR_SUDO_AUTOFILL_NOTE_ID)
            .is_some(),
        "the sudo autofill switch explains that MCP does not get sudo"
    );
    let note = harness.visual.read(|cx| {
        let locale = root.read(cx).ui.locale.clone();
        locale
            .read(cx)
            .text(keys::mcp::EDITOR_SUDO_AUTOFILL_NOTE)
            .expect("the sudo autofill note key exists")
    });
    assert!(note.to_lowercase().contains("mcp"));
    assert!(note.to_lowercase().contains("sudo"));
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn a_serial_editor_neither_shows_nor_reads_mcp_access(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    let config_dir = config_dir(&harness);
    std::fs::create_dir_all(&config_dir).expect("create the test config directory");
    std::fs::write(config_dir.join("mcp-grants.json"), "{ damaged")
        .expect("write a damaged grants file");
    let serial_summary = SavedProfileSummary {
        id: "serial-console".to_string(),
        name: "Console".to_string(),
        connection_type: "serial".to_string(),
        distro: None,
        username: None,
        host: None,
        port: None,
        group_path: None,
        auth_method: None,
        use_jump_host: None,
        jump_hosts: Vec::new(),
        serial_port: Some("/dev/ttyUSB0".to_string()),
        serial_summary: Some("115200 8N1".to_string()),
    };
    let mut serial = default_serial_options();
    serial.port = "/dev/ttyUSB0".to_string();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_connection_profiles_for_test(Ok(vec![serial_summary.clone()]), cx);
            picker.set_editor_load_for_test(Ok(ProfileDraft {
                id: Some("serial-console".to_string()),
                kind: ProfileKind::Serial,
                name: "Console".to_string(),
                serial,
                ..ProfileDraft::default()
            }));
            picker.set_serial_ports_for_test(Ok(Vec::new()));
        });
    });
    open_picker(&mut harness);
    click(harness.visual, EDIT_BUTTON_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(picker.editor_kind_for_test(), Some(ProfileKind::Serial));
        let editor = picker.editor.as_ref().expect("the serial editor is open");
        assert!(
            !editor.mcp_access.loaded,
            "a serial editor never reads local MCP files"
        );
        assert!(editor.mcp_access.load_error.is_none());
    });
    assert!(
        !is_laid_out(harness.visual, EDITOR_MCP_SECTION_ID),
        "the MCP access block belongs only to SSH hosts"
    );
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn saving_an_ssh_host_writes_local_mcp_grants_and_not_the_profile(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    let config_dir = config_dir(&harness);
    let settings = McpSettings {
        default_access: McpAccessLevel::ReadOnly,
        access_ceiling: McpAccessLevel::FullyTrusted,
        ..McpSettings::default()
    };
    prepare_config(&config_dir, &settings);
    save_mcp_grants_in(&config_dir, &McpGrants::default()).expect("seed the grants file");
    let profile: SavedProfile = serde_json::from_value(json!({
        "id": "mcp-editor-host",
        "name": "MCP Editor Host",
        "connection_type": "ssh",
        "host": "example.com",
        "port": 22,
        "username": "deploy",
        "auth_method": "agent",
        "sudo_autofill": true,
        "keepalive_interval_secs": 15,
        "keepalive_count_max": 3
    }))
    .expect("seed the saved profile");
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker
                .set_profiles_for_test(Ok(vec![summary("mcp-editor-host", "MCP Editor Host")]), cx);
            picker.set_editor_load_for_test(Ok(ProfileDraft {
                id: Some("mcp-editor-host".to_string()),
                name: "MCP Editor Host".to_string(),
                host: "example.com".to_string(),
                port: "22".to_string(),
                username: "deploy".to_string(),
                auth: AuthKind::Agent,
                sudo_autofill: true,
                ..ProfileDraft::default()
            }));
            picker.set_editor_save_for_test(Ok("mcp-editor-host".to_string()));
        });
    });
    open_picker(&mut harness);
    click(harness.visual, FIRST_ROW);
    click(harness.visual, EDIT_BUTTON_ID);
    wait_for_mcp_loaded(&mut harness);
    click_scrolled(
        &mut harness,
        selector(mcp_access_option_id(Some(McpAccessLevel::Trusted))),
    );
    click_scrolled(&mut harness, EDITOR_MCP_PROTECTED_ID);
    harness.visual.update(|_, cx| {
        let picker = picker(&root, cx);
        let editor = picker.editor.as_ref().expect("the editor is open");
        assert_eq!(
            editor.mcp_access.override_level,
            Some(McpAccessLevel::Trusted)
        );
        assert!(editor.mcp_access.protected_override);
        assert!(editor.mcp_access.dirty);
    });
    click(harness.visual, EDITOR_SAVE_ID);
    wait_until("the saved host editor to close", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            !root.read(cx).ui.saved_connections.read(cx).editor_is_open()
        })
    });
    let grants = wait_for_grants(
        &config_dir,
        "mcp-editor-host",
        Some(McpAccessLevel::Trusted),
    );
    assert!(
        grants
            .protected_hosts
            .iter()
            .any(|id| id == "mcp-editor-host")
    );
    harness.visual.update(|_, cx| {
        let picked = picker(&root, cx);
        let draft = picked
            .submitted_editor_draft_for_test()
            .expect("the saved draft");
        assert_eq!(draft.id.as_deref(), Some("mcp-editor-host"));
        assert_eq!(draft.host, "example.com");
    });
    let serialized = serde_json::to_value(&profile).expect("serialize the saved profile");
    let serialized_text = serde_json::to_string(&serialized).expect("serialize profile text");
    assert!(
        !json_keys_contain(&serialized, "mcp"),
        "MCP access must never be stored in SavedProfile: {serialized_text}"
    );
    assert!(
        !json_keys_contain(&serialized, "grant"),
        "host grants stay in mcp-grants.json only: {serialized_text}"
    );
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn a_damaged_mcp_file_shows_inline_but_still_lets_the_host_save(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    let config_dir = config_dir(&harness);
    std::fs::create_dir_all(&config_dir).expect("create the test config directory");
    let damaged = "{ damaged somewhere".to_string();
    std::fs::write(config_dir.join("mcp-grants.json"), &damaged)
        .expect("write a damaged grants file");
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(Vec::new()), cx);
            picker.set_editor_save_for_test(Ok("mcp-failed-host".to_string()));
        });
    });
    open_picker(&mut harness);
    click(harness.visual, EMPTY_NEW_BUTTON_ID);
    wait_for_mcp_loaded(&mut harness);
    harness.visual.update(|_, cx| {
        let picker = picker(&root, cx);
        let editor = picker.editor.as_ref().expect("the editor is open");
        assert!(
            editor
                .mcp_access
                .load_error
                .as_deref()
                .is_some_and(|error| error.contains("damaged"))
        );
    });
    scroll_until_visible(&mut harness, EDITOR_MCP_LOAD_ERROR_ID);
    assert!(is_laid_out(harness.visual, EDITOR_MCP_LOAD_ERROR_ID));
    let trusted = selector(mcp_access_option_id(Some(McpAccessLevel::Trusted)));
    scroll_until_visible(&mut harness, trusted);
    click(harness.visual, trusted);
    harness.visual.update(|_, cx| {
        let picker = picker(&root, cx);
        let editor = picker.editor.as_ref().expect("the editor is open");
        assert_eq!(
            editor.mcp_access.override_level, None,
            "a failed MCP read disables its controls"
        );
        assert!(!editor.mcp_access.dirty);
    });
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker
                .set_profiles_for_test(Ok(vec![summary("mcp-failed-host", "Failed MCP Host")]), cx);
        });
    });
    harness.visual.update(|window, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.focus_editor_field_for_test(EditorField::Host, window, cx);
        });
    });
    harness.visual.simulate_input("example.com");
    harness.visual.update(|window, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.focus_editor_field_for_test(EditorField::Username, window, cx);
        });
    });
    harness.visual.simulate_input("deploy");
    click(harness.visual, EDITOR_SAVE_ID);
    wait_until("the host save to finish", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            !root.read(cx).ui.saved_connections.read(cx).editor_is_open()
        })
    });
    assert_eq!(
        std::fs::read_to_string(config_dir.join("mcp-grants.json")).expect("read the damaged file"),
        damaged,
        "a failed MCP read must not overwrite the damaged file on save"
    );
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn editor_mcp_sudo_requires_inline_confirmation_and_writes_sudo_hosts(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    let config_dir = config_dir(&harness);
    let settings = McpSettings {
        default_access: McpAccessLevel::ReadOnly,
        ..McpSettings::default()
    };
    prepare_config(&config_dir, &settings);
    save_mcp_grants_in(&config_dir, &McpGrants::default()).expect("seed the grants file");
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(
                Ok(vec![summary("editor-sudo-host", "Editor Sudo Host")]),
                cx,
            );
            picker.set_editor_load_for_test(Ok(ProfileDraft {
                id: Some("editor-sudo-host".to_string()),
                name: "Editor Sudo Host".to_string(),
                host: "example.com".to_string(),
                port: "22".to_string(),
                username: "deploy".to_string(),
                auth: AuthKind::Agent,
                sudo_autofill: false,
                ..ProfileDraft::default()
            }));
            picker.set_editor_save_for_test(Ok("editor-sudo-host".to_string()));
        });
    });
    open_picker(&mut harness);
    click(harness.visual, FIRST_ROW);
    click(harness.visual, EDIT_BUTTON_ID);
    wait_for_mcp_loaded(&mut harness);
    scroll_until_visible(&mut harness, EDITOR_MCP_SUDO_SWITCH_ID);
    click(harness.visual, EDITOR_MCP_SUDO_SWITCH_ID);
    harness.visual.update(|_, cx| {
        let picker = picker(&root, cx);
        let editor = picker.editor.as_ref().expect("the editor is open");
        assert!(editor.mcp_access.confirming_sudo);
        assert!(!editor.mcp_access.sudo_override);
        assert!(
            !editor.mcp_access.dirty,
            "opening the confirmation must not mark the form dirty"
        );
    });
    scroll_until_visible(&mut harness, EDITOR_MCP_SUDO_CANCEL_ID);
    click(harness.visual, EDITOR_MCP_SUDO_CANCEL_ID);
    harness.visual.update(|_, cx| {
        let picker = picker(&root, cx);
        let editor = picker.editor.as_ref().expect("the editor is open");
        assert!(!editor.mcp_access.confirming_sudo);
        assert!(!editor.mcp_access.sudo_override);
        assert!(!editor.mcp_access.dirty);
    });
    assert!(
        load_mcp_grants_in(&config_dir)
            .expect("reload grants")
            .sudo_hosts
            .is_empty(),
        "cancelling the confirmation must not write a grant"
    );

    click_scrolled(&mut harness, EDITOR_MCP_SUDO_SWITCH_ID);
    scroll_until_visible(&mut harness, EDITOR_MCP_SUDO_CONFIRM_ID);
    click(harness.visual, EDITOR_MCP_SUDO_CONFIRM_ID);
    harness.visual.update(|_, cx| {
        let picker = picker(&root, cx);
        let editor = picker.editor.as_ref().expect("the editor is open");
        assert!(!editor.mcp_access.confirming_sudo);
        assert!(editor.mcp_access.sudo_override);
        assert!(editor.mcp_access.dirty);
    });
    assert!(
        load_mcp_grants_in(&config_dir)
            .expect("reload grants")
            .sudo_hosts
            .is_empty(),
        "the grant is written only when the host is saved"
    );
    click(harness.visual, EDITOR_SAVE_ID);
    wait_until("the saved host editor to close", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            !root.read(cx).ui.saved_connections.read(cx).editor_is_open()
        })
    });
    let grants = wait_for_sudo_host(&config_dir, "editor-sudo-host", true);
    assert!(grants.sudo_hosts.iter().any(|id| id == "editor-sudo-host"));
    harness.visual.update(|_, cx| {
        let picked = picker(&root, cx);
        let draft = picked
            .submitted_editor_draft_for_test()
            .expect("the saved draft");
        assert!(
            !draft.sudo_autofill,
            "MCP sudo is independent of SavedProfile sudo_autofill"
        );
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn protected_host_disables_editor_mcp_sudo_switch(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    let config_dir = config_dir(&harness);
    prepare_config(&config_dir, &McpSettings::default());
    let grants = McpGrants {
        protected_hosts: vec!["editor-protected-sudo-host".to_string()],
        ..McpGrants::default()
    };
    save_mcp_grants_in(&config_dir, &grants).expect("seed the protected host");
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(
                Ok(vec![summary(
                    "editor-protected-sudo-host",
                    "Protected Sudo Host",
                )]),
                cx,
            );
            picker.set_editor_load_for_test(Ok(ProfileDraft {
                id: Some("editor-protected-sudo-host".to_string()),
                name: "Protected Sudo Host".to_string(),
                host: "example.com".to_string(),
                port: "22".to_string(),
                username: "deploy".to_string(),
                auth: AuthKind::Agent,
                ..ProfileDraft::default()
            }));
        });
    });
    open_picker(&mut harness);
    click(harness.visual, FIRST_ROW);
    click(harness.visual, EDIT_BUTTON_ID);
    wait_for_mcp_loaded(&mut harness);
    scroll_until_visible(&mut harness, EDITOR_MCP_SUDO_SWITCH_ID);
    click(harness.visual, EDITOR_MCP_SUDO_SWITCH_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        let editor = picker.editor.as_ref().expect("the editor is open");
        assert!(!editor.mcp_access.sudo_override);
        assert!(
            !editor.mcp_access.confirming_sudo,
            "a protected host cannot start the sudo confirmation"
        );
    });
    assert!(
        harness
            .visual
            .debug_bounds(EDITOR_MCP_SUDO_CONFIRM_ID)
            .is_none()
    );
    assert!(
        load_mcp_grants_in(&config_dir)
            .expect("reload grants")
            .sudo_hosts
            .is_empty()
    );
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn marking_host_protected_clears_editor_mcp_sudo_override(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    let config_dir = config_dir(&harness);
    prepare_config(&config_dir, &McpSettings::default());
    save_mcp_grants_in(&config_dir, &McpGrants::default()).expect("seed the grants file");
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(
                Ok(vec![summary("editor-clear-sudo-host", "Clear Sudo Host")]),
                cx,
            );
            picker.set_editor_load_for_test(Ok(ProfileDraft {
                id: Some("editor-clear-sudo-host".to_string()),
                name: "Clear Sudo Host".to_string(),
                host: "example.com".to_string(),
                port: "22".to_string(),
                username: "deploy".to_string(),
                auth: AuthKind::Agent,
                ..ProfileDraft::default()
            }));
            picker.set_editor_save_for_test(Ok("editor-clear-sudo-host".to_string()));
        });
    });
    open_picker(&mut harness);
    click(harness.visual, FIRST_ROW);
    click(harness.visual, EDIT_BUTTON_ID);
    wait_for_mcp_loaded(&mut harness);
    click_scrolled(&mut harness, EDITOR_MCP_SUDO_SWITCH_ID);
    scroll_until_visible(&mut harness, EDITOR_MCP_SUDO_CONFIRM_ID);
    click(harness.visual, EDITOR_MCP_SUDO_CONFIRM_ID);
    harness.visual.update(|_, cx| {
        let picker = picker(&root, cx);
        let editor = picker.editor.as_ref().expect("the editor is open");
        assert!(editor.mcp_access.sudo_override);
    });
    click_scrolled(&mut harness, EDITOR_MCP_PROTECTED_ID);
    harness.visual.update(|_, cx| {
        let picker = picker(&root, cx);
        let editor = picker.editor.as_ref().expect("the editor is open");
        assert!(editor.mcp_access.protected_override);
        assert!(
            !editor.mcp_access.sudo_override,
            "marking the host protected must clear MCP sudo"
        );
        assert!(!editor.mcp_access.confirming_sudo);
        assert!(editor.mcp_access.dirty);
    });
    click(harness.visual, EDITOR_SAVE_ID);
    wait_until("the saved host editor to close", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            !root.read(cx).ui.saved_connections.read(cx).editor_is_open()
        })
    });
    let grants = wait_for_protected_host(&config_dir, "editor-clear-sudo-host");
    assert!(
        grants
            .protected_hosts
            .iter()
            .any(|id| id == "editor-clear-sudo-host")
    );
    assert!(grants.sudo_hosts.is_empty());
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn editor_mcp_sudo_does_not_modify_saved_profile_sudo_autofill(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    let config_dir = config_dir(&harness);
    prepare_config(&config_dir, &McpSettings::default());
    save_mcp_grants_in(&config_dir, &McpGrants::default()).expect("seed the grants file");
    let profile: SavedProfile = serde_json::from_value(json!({
        "id": "editor-independent-sudo-host",
        "name": "Independent Sudo Host",
        "connection_type": "ssh",
        "host": "example.com",
        "port": 22,
        "username": "deploy",
        "auth_method": "agent",
        "sudo_autofill": true,
        "keepalive_interval_secs": 15,
        "keepalive_count_max": 3
    }))
    .expect("seed the saved profile");
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(
                Ok(vec![summary(
                    "editor-independent-sudo-host",
                    "Independent Sudo Host",
                )]),
                cx,
            );
            picker.set_editor_load_for_test(Ok(ProfileDraft {
                id: Some("editor-independent-sudo-host".to_string()),
                name: "Independent Sudo Host".to_string(),
                host: "example.com".to_string(),
                port: "22".to_string(),
                username: "deploy".to_string(),
                auth: AuthKind::Agent,
                sudo_autofill: true,
                ..ProfileDraft::default()
            }));
            picker.set_editor_save_for_test(Ok("editor-independent-sudo-host".to_string()));
        });
    });
    open_picker(&mut harness);
    click(harness.visual, FIRST_ROW);
    click(harness.visual, EDIT_BUTTON_ID);
    wait_for_mcp_loaded(&mut harness);
    click_scrolled(&mut harness, EDITOR_MCP_SUDO_SWITCH_ID);
    scroll_until_visible(&mut harness, EDITOR_MCP_SUDO_CONFIRM_ID);
    click(harness.visual, EDITOR_MCP_SUDO_CONFIRM_ID);
    click(harness.visual, EDITOR_SAVE_ID);
    wait_until("the saved host editor to close", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            !root.read(cx).ui.saved_connections.read(cx).editor_is_open()
        })
    });
    wait_for_sudo_host(&config_dir, "editor-independent-sudo-host", true);
    harness.visual.update(|_, cx| {
        let picked = picker(&root, cx);
        let draft = picked
            .submitted_editor_draft_for_test()
            .expect("the saved draft");
        assert!(
            draft.sudo_autofill,
            "enabling MCP sudo must not change SavedProfile sudo_autofill"
        );
    });
    let serialized = serde_json::to_value(&profile).expect("serialize the saved profile");
    assert!(
        !json_keys_contain(&serialized, "mcp"),
        "MCP sudo must stay out of SavedProfile"
    );
    assert!(profile.sudo_autofill);
    harness.visual.update(|window, _| window.remove_window());
}

fn json_keys_contain(value: &serde_json::Value, needle: &str) -> bool {
    match value {
        serde_json::Value::Object(map) => map.iter().any(|(key, child)| {
            key.to_lowercase().contains(needle) || json_keys_contain(child, needle)
        }),
        serde_json::Value::Array(items) => items.iter().any(|item| json_keys_contain(item, needle)),
        _ => false,
    }
}
