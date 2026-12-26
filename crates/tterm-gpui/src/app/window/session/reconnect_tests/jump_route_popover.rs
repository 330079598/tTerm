//! Interactive jump-host route popover tests over a live workspace window.

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Modifiers, TestAppContext, VisualTestContext};
use tterm_core::config::AppConfig;
use tterm_core::core::session::types::JumpHostOptions;

use super::{mark_ssh, quiet_child, selector, ssh_options, with_workspace};
use crate::app::window::connections::connection_header::ROUTE_ID;
use crate::app::window::connections::jump_route_popover::{
    JUMP_ROUTE_BACKDROP_ID, JUMP_ROUTE_COPY_PROXY_JUMP_ID, JUMP_ROUTE_COPY_RSYNC_ID,
    JUMP_ROUTE_COPY_SCP_ID, JUMP_ROUTE_COPY_SSH_DEBUG_ID, JUMP_ROUTE_COPY_SSH_ID,
    JUMP_ROUTE_HOP_COPY_PREFIX, JUMP_ROUTE_HOP_PREFIX, JUMP_ROUTE_HOP_SFTP_PREFIX,
    JUMP_ROUTE_HOP_TERMINAL_PREFIX, JUMP_ROUTE_POPOVER_ID, JUMP_ROUTE_TARGET_ID,
};

fn jump_host(host: &str, port: u16, username: &str) -> JumpHostOptions {
    JumpHostOptions {
        host: Some(host.to_string()),
        port: Some(port),
        username: Some(username.to_string()),
        password: None,
        auth_method: Some("key".to_string()),
        private_key_path: None,
        private_key_passphrase: None,
        certificate_path: None,
        profile_id: None,
    }
}

fn drawn(visual: &mut VisualTestContext, id: &str) -> bool {
    visual.update(|window, cx| window.render_frame(cx));
    visual.debug_bounds(selector(id.to_string())).is_some()
}

fn click(visual: &mut VisualTestContext, id: &str) {
    visual.update(|window, cx| window.render_frame(cx));
    let bounds = visual
        .debug_bounds(selector(id.to_string()))
        .unwrap_or_else(|| panic!("expected {id} in the rendered frame"));
    visual.simulate_click(bounds.center(), Modifiers::default());
    visual.update(|window, cx| window.render_frame(cx));
}

#[gpui_kit::test]
fn clicking_the_route_badge_toggles_the_popover_and_escape_dismisses_it(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, _services| {
            let mut options = ssh_options(None);
            options.host = Some("target.example".to_string());
            options.port = Some(2222);
            options.username = Some("deploy".to_string());
            options.jump_hosts = vec![
                jump_host("bastion-1.example", 22, "ops"),
                jump_host("bastion-2.example", 2200, "relay"),
            ];
            mark_ssh(visual, &root, 1, options);

            assert!(
                !drawn(visual, JUMP_ROUTE_POPOVER_ID),
                "the jump route popover starts closed"
            );

            click(visual, ROUTE_ID);
            assert!(
                drawn(visual, JUMP_ROUTE_POPOVER_ID),
                "clicking the route badge opens the popover"
            );
            assert!(
                drawn(visual, &format!("{JUMP_ROUTE_HOP_PREFIX}0")),
                "the first hop card is shown"
            );
            assert!(
                drawn(visual, &format!("{JUMP_ROUTE_HOP_PREFIX}1")),
                "the second hop card is shown"
            );
            assert!(
                drawn(visual, JUMP_ROUTE_TARGET_ID),
                "the target card is shown"
            );

            visual.simulate_keystrokes("escape");
            assert!(
                !drawn(visual, JUMP_ROUTE_POPOVER_ID),
                "Escape closes the open jump route popover"
            );

            click(visual, ROUTE_ID);
            assert!(drawn(visual, JUMP_ROUTE_POPOVER_ID));
            let backdrop = visual
                .debug_bounds(JUMP_ROUTE_BACKDROP_ID)
                .expect("backdrop is drawn");
            visual.simulate_click(
                gpui_kit::point(
                    backdrop.left() + gpui_kit::px(8.0),
                    backdrop.bottom() - gpui_kit::px(8.0),
                ),
                Modifiers::default(),
            );
            assert!(
                !drawn(visual, JUMP_ROUTE_POPOVER_ID),
                "clicking the backdrop outside the card dismisses the popover"
            );
        },
    );
}

#[gpui_kit::test]
fn quick_copy_buttons_copy_troubleshooting_and_transfer_commands(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, _services| {
            let mut options = ssh_options(None);
            options.host = Some("target.example".to_string());
            options.port = Some(2222);
            options.username = Some("deploy".to_string());
            options.jump_hosts = vec![jump_host("bastion.example", 22, "ops")];
            mark_ssh(visual, &root, 1, options);

            click(visual, ROUTE_ID);

            click(visual, JUMP_ROUTE_COPY_SSH_ID);
            assert_eq!(
                visual.read_from_clipboard().and_then(|item| item.text()),
                Some("ssh -J ops@bastion.example:22 -p 2222 deploy@target.example".to_string())
            );

            click(visual, JUMP_ROUTE_COPY_SSH_DEBUG_ID);
            assert_eq!(
                visual.read_from_clipboard().and_then(|item| item.text()),
                Some("ssh -v -J ops@bastion.example:22 -p 2222 deploy@target.example".to_string())
            );

            click(visual, JUMP_ROUTE_COPY_SCP_ID);
            assert_eq!(
                visual.read_from_clipboard().and_then(|item| item.text()),
                Some(
                    "scp -J ops@bastion.example:22 -P 2222 <local-file> deploy@target.example:/tmp/"
                        .to_string()
                )
            );

            click(visual, JUMP_ROUTE_COPY_RSYNC_ID);
            assert_eq!(
                visual.read_from_clipboard().and_then(|item| item.text()),
                Some(
                    "rsync -avz -e \"ssh -J ops@bastion.example:22 -p 2222\" <local-path> deploy@target.example:/tmp/"
                        .to_string()
                )
            );

            click(visual, JUMP_ROUTE_COPY_PROXY_JUMP_ID);
            assert_eq!(
                visual.read_from_clipboard().and_then(|item| item.text()),
                Some("ops@bastion.example:22".to_string())
            );

            click(visual, &format!("{JUMP_ROUTE_HOP_COPY_PREFIX}0"));
            assert_eq!(
                visual.read_from_clipboard().and_then(|item| item.text()),
                Some("ops@bastion.example:22".to_string())
            );
        },
    );
}

#[gpui_kit::test]
fn hop_terminal_and_sftp_actions_open_dedicated_ssh_tabs(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, _services| {
            let mut options = ssh_options(None);
            options.jump_hosts = vec![
                jump_host("127.0.0.1", 1, "hop1"),
                jump_host("127.0.0.1", 1, "hop2"),
            ];
            mark_ssh(visual, &root, 1, options);

            click(visual, ROUTE_ID);
            click(visual, &format!("{JUMP_ROUTE_HOP_TERMINAL_PREFIX}1"));

            let (tab_count, active_connection, sftp_open) = visual.update(|_, cx| {
                let workspace = root.read(cx);
                let active = workspace.tabs.active();
                (
                    workspace.tabs.len(),
                    active
                        .binding
                        .as_ref()
                        .and_then(|binding| binding.sftp_connection()),
                    workspace.sftp_drawer_open(cx),
                )
            });
            assert_eq!(tab_count, 2, "Terminal button opens a new tab for hop #2");
            assert!(!sftp_open, "Terminal button leaves the SFTP drawer closed");
            let hop2 = active_connection.expect("new hop tab holds SSH connection options");
            assert_eq!(hop2.username.as_deref(), Some("hop2"));
            assert_eq!(
                hop2.jump_hosts.len(),
                1,
                "opening hop #2 preserves hop #1 in its jump chain"
            );
            assert_eq!(hop2.jump_hosts[0].username.as_deref(), Some("hop1"));

            // Switch back to tab 1 and open hop #1 directly with SFTP for file staging.
            visual.update(|window, cx| {
                root.update(cx, |workspace, cx| workspace.focus_pane(1, window, cx));
            });
            click(visual, ROUTE_ID);
            click(visual, &format!("{JUMP_ROUTE_HOP_SFTP_PREFIX}0"));

            let (tab_count, active_connection, sftp_open) = visual.update(|_, cx| {
                let workspace = root.read(cx);
                let active = workspace.tabs.active();
                (
                    workspace.tabs.len(),
                    active
                        .binding
                        .as_ref()
                        .and_then(|binding| binding.sftp_connection()),
                    workspace.sftp_drawer_open(cx),
                )
            });
            assert_eq!(tab_count, 3, "SFTP button opens a new tab for hop #1");
            assert!(
                sftp_open,
                "SFTP button immediately opens the SFTP drawer for staging files"
            );
            let hop1 = active_connection.expect("new hop tab holds SSH connection options");
            assert_eq!(hop1.username.as_deref(), Some("hop1"));
            assert!(
                hop1.jump_hosts.is_empty(),
                "opening hop #1 connects directly without preceding hops"
            );
        },
    );
}
