//! Window tests for the jump-host route notice.

use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AppContext as _, Entity, TestAppContext, VisualTestContext};
use tterm_core::config::AppConfig;
use tterm_core::connections::quick_connect::JumpHostConnection;
use tterm_core::events::AppEvent;
use tterm_core::events::ssh::{SshConnectionProgressPayload, SshEvent};

use super::super::super::Prototype;
use super::super::jump_info::{
    JUMP_HOST_INFO_CLOSE_ID, JUMP_HOST_INFO_COPY_COMMAND_ID, JUMP_HOST_INFO_DIALOG_ID,
    JUMP_HOST_INFO_DONT_SHOW_ID,
};
use super::dialog::{open_with_config, pump_until, render};
use crate::config_state::{ConfigState, JumpHostInfoWriter};
use crate::terminal_demo::binding::TabBinding;
use crate::terminal_demo::binding::jump_route::JumpHostRouteInfo;
use crate::terminal_demo::command::CommandSpec;
use crate::terminal_demo::runtime::{GpuiRuntime, test_runtime};

fn unique_path() -> std::path::PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    std::env::temp_dir().join(format!(
        "gpui-jump-host-info-{}-{}.json",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ))
}

fn route() -> JumpHostRouteInfo {
    JumpHostRouteInfo {
        host: "target.example".to_string(),
        port: 2222,
        username: "deploy".to_string(),
        jump_hosts: vec![
            JumpHostConnection {
                host: "jump1.example".to_string(),
                port: 22,
                username: "jump1-user".to_string(),
                auth_method: "key".to_string(),
                private_key_path: Some("tterm-key:corp-key".to_string()),
            },
            JumpHostConnection {
                host: "jump2.example".to_string(),
                port: 2200,
                username: "jump2-user".to_string(),
                auth_method: "password".to_string(),
                private_key_path: None,
            },
        ],
    }
}

fn ready(tab_id: &str) -> AppEvent {
    AppEvent::Ssh(SshEvent::ConnectionProgress {
        tab_id: tab_id.to_string(),
        payload: SshConnectionProgressPayload::new("ready", "connected"),
    })
}

fn binding(visual: &mut VisualTestContext, root: &Entity<Prototype>) -> Rc<TabBinding> {
    visual.update(|_, cx| {
        root.read(cx)
            .tabs
            .active()
            .binding
            .clone()
            .expect("the tab has a live session")
    })
}

fn dispatch(harness: &mut super::dialog::Harness<'_>, binding: &Rc<TabBinding>, event: AppEvent) {
    let services = harness.runtime.services.clone();
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        root.update(cx, |prototype, cx| {
            prototype.dispatch_tab_event(binding, event, &services, cx);
        });
    });
}

fn show_notice(harness: &mut super::dialog::Harness<'_>, binding: &Rc<TabBinding>) {
    dispatch(harness, binding, ready(binding.tab_id()));
    let tab_id = binding.tab_id().to_string();
    let root = harness.root.clone();
    pump_until(harness.visual, "the jump-host notice", |visual| {
        visual.update(|_, cx| {
            root.read(cx)
                .ssh_prompts
                .active_jump_info(&tab_id)
                .is_some()
        })
    });
    render(harness.visual);
    assert!(
        harness
            .visual
            .debug_bounds(JUMP_HOST_INFO_DIALOG_ID)
            .is_some(),
        "the notice shows its dialog"
    );
}

fn config_state(
    cx: &mut TestAppContext,
    runtime: &GpuiRuntime,
    config: AppConfig,
    writer: JumpHostInfoWriter,
) -> Entity<ConfigState> {
    cx.update(|cx| {
        cx.new(|_| {
            ConfigState::with_jump_host_info_writer(config, runtime._runtime.handle(), writer)
        })
    })
}

fn scratch_state(
    cx: &mut TestAppContext,
    runtime: &GpuiRuntime,
    config: AppConfig,
) -> Entity<ConfigState> {
    config_state(cx, runtime, config, Arc::new(|_| Ok(())))
}

#[gpui_kit::test]
fn a_ready_session_through_jump_hosts_shows_the_route_and_copies_its_command(
    cx: &mut TestAppContext,
) {
    let runtime = test_runtime();
    let path = unique_path();
    let writer_path = path.clone();
    let writer: JumpHostInfoWriter = Arc::new(move |show| {
        let bytes = serde_json::to_vec_pretty(&serde_json::json!({
            "show_jump_host_connection_info": show,
        }))
        .map_err(|error| error.to_string())?;
        tterm_core::config::atomic::atomic_write(&writer_path, bytes)
    });
    let config = config_state(cx, &runtime, AppConfig::default(), writer);
    let mut harness = open_with_config(cx, runtime, config.clone());
    let binding = binding(harness.visual, &harness.root);
    let route = route();
    binding.set_jump_host_route(Some(route.clone()));
    show_notice(&mut harness, &binding);
    let command = route.ssh_command();
    let first_hop = &route.jump_hosts[0];
    let second_hop = &route.jump_hosts[1];

    harness.visual.update(|window, _| {
        assert!(
            window
                .find_by_label(
                    "This session is connected through 2 jump host(s). Review the route \
                     before continuing."
                )
                .visible(),
            "the description names the number of hops"
        );
        assert!(window.find_by_label("Jump #1").visible());
        assert!(window.find_by_label("Key auth").visible());
        assert!(
            window
                .find_by_label(&format!("{}:{}", first_hop.host, first_hop.port))
                .visible()
        );
        assert!(window.find_by_label(&first_hop.username).visible());
        assert!(
            window
                .find_by_label("Private key: a key from the key vault")
                .visible(),
            "a vault key is named as such instead of showing its id"
        );
        assert!(window.find_by_label("Jump #2").visible());
        assert!(window.find_by_label("Password auth").visible());
        assert!(
            window
                .find_by_label(&format!("{}:{}", second_hop.host, second_hop.port))
                .visible()
        );
        assert!(window.find_by_label(&route.target_label()).visible());
        assert!(window.find_by_label("ProxyJump").visible());
        assert!(
            window.find_by_label(&command).visible(),
            "the command spells out every hop and the target port"
        );
    });

    super::dialog::click(harness.visual, JUMP_HOST_INFO_COPY_COMMAND_ID);
    let copied = harness
        .visual
        .read(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(
        copied.as_deref(),
        Some(command.as_str()),
        "Copy command writes the same command to the clipboard"
    );

    // Ticking the box turns the notice off for later connections.
    super::dialog::click(harness.visual, JUMP_HOST_INFO_DONT_SHOW_ID);
    assert_eq!(
        harness
            .visual
            .update(|window, _| window.find(JUMP_HOST_INFO_DONT_SHOW_ID).checked()),
        Some(true),
        "the checkbox records the choice"
    );
    super::dialog::click(harness.visual, JUMP_HOST_INFO_CLOSE_ID);
    pump_until(harness.visual, "the saved choice", |visual| {
        visual.update(|_, cx| !config.read(cx).show_jump_host_connection_info())
    });
    render(harness.visual);
    assert!(
        harness
            .visual
            .debug_bounds(JUMP_HOST_INFO_DIALOG_ID)
            .is_none(),
        "the closed notice is gone"
    );
    let saved: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(&path).expect("the isolated config was written"),
    )
    .expect("the isolated config is JSON");
    assert_eq!(
        saved["show_jump_host_connection_info"],
        serde_json::Value::Bool(false),
        "the choice reached the isolated config file"
    );

    // A repeated ready in the same generation does not open the notice again.
    dispatch(&mut harness, &binding, ready(binding.tab_id()));
    harness.visual.run_until_parked();
    render(harness.visual);
    assert!(
        harness
            .visual
            .debug_bounds(JUMP_HOST_INFO_DIALOG_ID)
            .is_none(),
        "a repeated ready does not show the notice twice"
    );

    // A later tab through jump hosts stays quiet as well, because the saved
    // choice now turns the notice off everywhere.
    let second = harness.visual.update(|_window, cx| {
        harness.root.update(cx, |workspace, cx| {
            workspace.tabs.push(|id| {
                workspace
                    .factory
                    .open(id, CommandSpec::Shell, &workspace.ui.locale, cx)
            });
            let second = workspace.tabs.active_id();
            workspace.splits.open(second);
            workspace
                .tabs
                .get(second)
                .expect("the second tab is open")
                .binding
                .clone()
                .expect("the second tab runs a session")
        })
    });
    second.set_jump_host_route(Some(route.clone()));
    dispatch(&mut harness, &second, ready(second.tab_id()));
    harness.visual.run_until_parked();
    render(harness.visual);
    assert!(
        harness
            .visual
            .debug_bounds(JUMP_HOST_INFO_DIALOG_ID)
            .is_none(),
        "a later tab does not show a notice the user turned off"
    );

    let _ = std::fs::remove_file(path);
}

#[gpui_kit::test]
fn the_notice_stays_hidden_when_the_setting_is_off_or_the_route_is_empty(cx: &mut TestAppContext) {
    {
        let runtime = test_runtime();
        let config = scratch_state(
            cx,
            &runtime,
            AppConfig {
                show_jump_host_connection_info: false,
                ..AppConfig::default()
            },
        );
        let mut harness = open_with_config(cx, runtime, config);
        let binding = binding(harness.visual, &harness.root);
        binding.set_jump_host_route(Some(route()));
        dispatch(&mut harness, &binding, ready(binding.tab_id()));
        harness.visual.run_until_parked();
        render(harness.visual);
        assert!(
            harness
                .visual
                .debug_bounds(JUMP_HOST_INFO_DIALOG_ID)
                .is_none(),
            "the setting turns the notice off"
        );
    }

    // A local session has no jump hosts, so a ready earns no notice even
    // while the setting is on.
    let runtime = test_runtime();
    let config = scratch_state(cx, &runtime, AppConfig::default());
    let mut harness = open_with_config(cx, runtime, config);
    let binding = binding(harness.visual, &harness.root);
    dispatch(&mut harness, &binding, ready(binding.tab_id()));
    harness.visual.run_until_parked();
    render(harness.visual);
    assert!(
        harness
            .visual
            .debug_bounds(JUMP_HOST_INFO_DIALOG_ID)
            .is_none(),
        "a route without jumps shows nothing"
    );
}

#[gpui_kit::test]
fn escape_closes_the_notice_without_turning_it_off(cx: &mut TestAppContext) {
    let runtime = test_runtime();
    let config = scratch_state(cx, &runtime, AppConfig::default());
    let mut harness = open_with_config(cx, runtime, config.clone());
    let binding = binding(harness.visual, &harness.root);
    binding.set_jump_host_route(Some(route()));
    show_notice(&mut harness, &binding);

    harness.visual.simulate_keystrokes("escape");
    render(harness.visual);
    assert!(
        harness
            .visual
            .debug_bounds(JUMP_HOST_INFO_DIALOG_ID)
            .is_none(),
        "Escape dismisses the notice"
    );
    assert!(
        harness
            .visual
            .update(|_, cx| config.read(cx).show_jump_host_connection_info()),
        "closing without the checkbox keeps the setting on"
    );
}

#[gpui_kit::test]
fn a_background_tabs_notice_waits_for_the_user_to_switch_to_it(cx: &mut TestAppContext) {
    let runtime = test_runtime();
    let config = scratch_state(cx, &runtime, AppConfig::default());
    let mut harness = open_with_config(cx, runtime, config);
    let (second_id, second) = harness.visual.update(|window, cx| {
        harness.root.update(cx, |workspace, cx| {
            workspace.tabs.push(|id| {
                workspace
                    .factory
                    .open(id, CommandSpec::Shell, &workspace.ui.locale, cx)
            });
            let second = workspace.tabs.active_id();
            workspace.splits.open(second);
            let binding = workspace
                .tabs
                .get(second)
                .expect("the second tab is open")
                .binding
                .clone()
                .expect("the second tab runs a session");
            workspace.select_tab(1, window, cx);
            (second, binding)
        })
    });
    second.set_jump_host_route(Some(route()));
    dispatch(&mut harness, &second, ready(second.tab_id()));
    harness.visual.run_until_parked();
    render(harness.visual);
    assert!(
        harness
            .visual
            .debug_bounds(JUMP_HOST_INFO_DIALOG_ID)
            .is_none(),
        "a background tab's notice stays hidden"
    );

    harness.visual.update(|window, cx| {
        harness.root.update(cx, |workspace, cx| {
            workspace.select_tab(second_id, window, cx)
        });
    });
    render(harness.visual);
    assert!(
        harness
            .visual
            .debug_bounds(JUMP_HOST_INFO_DIALOG_ID)
            .is_some(),
        "switching to the tab shows the notice it was waiting on"
    );
}

#[gpui_kit::test]
fn long_jump_host_values_stay_inside_the_notice_dialog(cx: &mut TestAppContext) {
    let runtime = test_runtime();
    let config = scratch_state(cx, &runtime, AppConfig::default());
    let mut harness = open_with_config(cx, runtime, config);
    let binding = binding(harness.visual, &harness.root);
    binding.set_jump_host_route(Some(JumpHostRouteInfo {
        host: "production-target-node-01.internal-infrastructure.example.com".to_string(),
        port: 22222,
        username: "very-long-deploy-account".to_string(),
        jump_hosts: vec![JumpHostConnection {
            host: "production-bastion-gateway-01.internal-infrastructure.example.com".to_string(),
            port: 22022,
            username: "bastion-operator-account".to_string(),
            auth_method: "key".to_string(),
            private_key_path: Some(
                "/Users/operator/.ssh/production/infrastructure/cluster-access/id_ed25519_very_long_key_name"
                    .to_string(),
            ),
        }],
    }));
    show_notice(&mut harness, &binding);

    let dialog = harness
        .visual
        .debug_bounds(JUMP_HOST_INFO_DIALOG_ID)
        .expect("the jump-host notice is rendered");
    for selector in [
        "jump-host-info-address-0",
        "jump-host-info-key-0",
        "jump-host-info-value-jumpHostInfo.target",
        "jump-host-info-value-jumpHostInfo.sshCommand",
    ] {
        let bounds = harness
            .visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is rendered"));
        assert!(
            bounds.left() >= dialog.left() && bounds.right() <= dialog.right(),
            "{selector} overflows the jump-host notice: bounds={bounds:?}, dialog={dialog:?}"
        );
    }
}
