//! The connection notices a ready phase earns, once per generation.

use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use tterm_core::config::AppConfig;
use tterm_core::connections::quick_connect::JumpHostConnection;
use tterm_core::events::AppEvent;
use tterm_core::events::ssh::{
    ShellIntegrationStatus, SshConnectionProgressPayload, UnavailableReason,
};

use super::{dispatch, local_shell, mark_ssh, progress, ssh_options, with_workspace};
use crate::terminal_demo::binding::jump_route::JumpHostRouteInfo;
use crate::terminal_demo::window::Prototype;

/// The toasts currently on screen, newest first.
fn toasts(visual: &mut VisualTestContext, root: &Entity<Prototype>) -> Vec<String> {
    visual.update(|_, cx| {
        root.read(cx)
            .ui
            .toast_center
            .read(cx)
            .titles()
            .into_iter()
            .map(str::to_string)
            .collect()
    })
}

fn ready_with(status: Option<ShellIntegrationStatus>) -> AppEvent {
    progress(SshConnectionProgressPayload::new("ready", "connected").shell_integration(status))
}

#[gpui_kit::test]
fn a_shell_integration_fallback_is_announced_once_per_generation(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        local_shell(),
        AppConfig::default(),
        |root, visual, services| {
            mark_ssh(visual, &root, 1, ssh_options(Some(true)));
            let fallback = ready_with(Some(ShellIntegrationStatus::Unavailable {
                reason: UnavailableReason::TimedOut,
            }));
            dispatch(visual, &root, &services, 1, fallback.clone());
            let shown = toasts(visual, &root);
            assert_eq!(
                shown,
                ["user@127.0.0.1:1: shell integration did not start, using a plain shell"]
            );
            // A reconnect that lands in the same state stays quiet.
            dispatch(visual, &root, &services, 1, fallback);
            assert_eq!(toasts(visual, &root).len(), 1);
        },
    );
}

#[gpui_kit::test]
fn a_fallback_the_connection_expected_stays_quiet(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        local_shell(),
        AppConfig::default(),
        |root, visual, services| {
            mark_ssh(visual, &root, 1, ssh_options(None));
            let fallback = ready_with(Some(ShellIntegrationStatus::Unavailable {
                reason: UnavailableReason::NoReply,
            }));
            dispatch(visual, &root, &services, 1, fallback);
            assert!(
                toasts(visual, &root).is_empty(),
                "a server without a POSIX shell is not news"
            );
        },
    );
}

#[gpui_kit::test]
fn a_jump_host_route_is_announced_when_the_dialog_is_off(cx: &mut TestAppContext) {
    let config = AppConfig {
        show_jump_host_connection_info: false,
        ..AppConfig::default()
    };
    with_workspace(cx, local_shell(), config, |root, visual, services| {
        let binding = super::binding(visual, &root, 1);
        binding.set_jump_host_route(Some(JumpHostRouteInfo {
            host: "target.internal".to_string(),
            port: 22,
            username: "deploy".to_string(),
            jump_hosts: vec![JumpHostConnection {
                host: "jump.internal".to_string(),
                port: 22,
                username: "deploy".to_string(),
                auth_method: "agent".to_string(),
                private_key_path: None,
            }],
        }));
        mark_ssh(visual, &root, 1, ssh_options(None));
        dispatch(
            visual,
            &root,
            &services,
            1,
            progress(SshConnectionProgressPayload::new("ready", "connected")),
        );
        assert_eq!(
            toasts(visual, &root),
            ["Jump host route ready"],
            "the route is copied through a toast"
        );
    });
}

#[gpui_kit::test]
fn a_jump_host_route_keeps_its_dialog_when_the_setting_is_on(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        local_shell(),
        AppConfig::default(),
        |root, visual, services| {
            let binding = super::binding(visual, &root, 1);
            binding.set_jump_host_route(Some(JumpHostRouteInfo {
                host: "target.internal".to_string(),
                port: 22,
                username: "deploy".to_string(),
                jump_hosts: vec![JumpHostConnection {
                    host: "jump.internal".to_string(),
                    port: 22,
                    username: "deploy".to_string(),
                    auth_method: "agent".to_string(),
                    private_key_path: None,
                }],
            }));
            mark_ssh(visual, &root, 1, ssh_options(None));
            dispatch(
                visual,
                &root,
                &services,
                1,
                progress(SshConnectionProgressPayload::new("ready", "connected")),
            );
            assert!(
                toasts(visual, &root).is_empty(),
                "the notice belongs to the dialog while the setting is on"
            );
        },
    );
}
