//! The SSH strip's progress label over a live workspace window.

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    Bounds, Entity, Hsla, Modifiers, Pixels, Rgba as GpuiRgba, TestAppContext, VisualTestContext,
    point, px,
};
use tterm_core::config::AppConfig;
use tterm_core::core::session::types::JumpHostOptions;
use tterm_core::events::AppEvent;
use tterm_core::events::ssh::SshConnectionProgressPayload;
use tterm_core::workspace::tab::TabConnection;
use tterm_terminal::palette::Rgba;
use tterm_terminal_view::view::scrollbar::SCROLLBAR_WIDTH;
use tterm_ui::tokens::gpui::hsla;

use super::{dispatch, mark_ssh, progress, quiet_child, selector, ssh_options, with_workspace};
use crate::terminal_demo::window::Prototype;
use crate::terminal_demo::window::connection_header::{
    DETAIL_ID, HEADER_HEIGHT, HEADER_ID, PROGRESS_ID, RESTORE_ID, UNPIN_ID,
};
use crate::terminal_demo::window::split_state::Edge;

/// Converts a shared terminal palette color the way the strip does.
fn terminal_hsla(color: Rgba) -> Hsla {
    Hsla::from(GpuiRgba {
        r: f32::from(color.r) / 255.0,
        g: f32::from(color.g) / 255.0,
        b: f32::from(color.b) / 255.0,
        a: f32::from(color.a) / 255.0,
    })
}

fn retrying() -> AppEvent {
    progress(
        SshConnectionProgressPayload::new("retrying", "Reconnecting")
            .reason("connection reset")
            .retry_attempt(2, 3.0)
            .retry_max(5),
    )
}

fn ready() -> AppEvent {
    progress(SshConnectionProgressPayload::new("ready", "connected"))
}

/// Whether the rendered frame drew the element with `selector`.
fn drawn(visual: &mut gpui_kit::VisualTestContext, selector: &'static str) -> bool {
    visual.update(|window, cx| window.render_frame(cx));
    visual.debug_bounds(selector).is_some()
}

/// Writes `lines` numbered lines into one pane's model and asks for the frame
/// that shows them, so the pane has history for its scrollbar to scroll.
fn fill_history(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    tab_id: usize,
    lines: usize,
) {
    let mut bytes = Vec::new();
    for index in 0..lines {
        bytes.extend_from_slice(format!("line-{index:03}\r\n").as_bytes());
    }
    visual.update(|_, cx| {
        let view = root
            .read(cx)
            .tabs
            .get(tab_id)
            .expect("the tab is open")
            .view
            .clone();
        view.update(cx, |view, cx| {
            view.model().write(&bytes);
            view.notify_output(cx);
        });
    });
}

/// One pane's reserved band, content rectangle and scrollbar track, as the
/// last frame laid them out.
fn layout(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    tab_id: usize,
) -> (f32, Bounds<Pixels>, Bounds<Pixels>) {
    visual.update(|_, cx| {
        let view = root
            .read(cx)
            .tabs
            .get(tab_id)
            .expect("the tab is open")
            .view
            .clone();
        let view = view.read(cx);
        (
            view.top_inset(),
            view.content_bounds().expect("the terminal is laid out"),
            view.scrollbar_bounds().expect("the terminal is laid out"),
        )
    })
}

/// How many lines one pane's model shows above its bottom row.
fn display_offset(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    tab_id: usize,
) -> usize {
    visual.update(|_, cx| {
        root.read(cx)
            .tabs
            .get(tab_id)
            .expect("the tab is open")
            .view
            .read(cx)
            .model()
            .snapshot()
            .display_offset()
    })
}

#[gpui_kit::test]
fn a_connection_theme_paints_the_strip_with_the_tab_palette(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, _services| {
            mark_ssh(visual, &root, 1, ssh_options(None));
            visual.update(|_, cx| {
                root.update(cx, |workspace, cx| {
                    let mut connection = TabConnection::default();
                    connection.set_terminal_theme(Some("light".to_string()));
                    workspace
                        .tabs
                        .get_mut(1)
                        .expect("the first tab")
                        .saved
                        .set_connection(Some(connection));
                    cx.notify();
                });
            });
            visual.update(|window, cx| {
                window.render_frame(cx);
                let workspace = root.read(cx);
                let tab = workspace.tabs.get(1).expect("the first tab");
                let palette = workspace.tab_palette(&tab.saved, cx);
                let foreground = terminal_hsla(palette.foreground);

                let header = workspace.connection_header_palette(tab, cx);
                assert_eq!(
                    header.foreground, foreground,
                    "the strip's text takes the connection theme's terminal foreground"
                );
                assert_ne!(
                    header.muted, foreground,
                    "the muted labels recede behind the connection name"
                );
                let window_foreground = hsla(workspace.ui.theme.colors.foreground, 1.0);
                assert_ne!(
                    header.foreground, window_foreground,
                    "the strip follows the connection theme, not the window theme"
                );
            });
        },
    );
}

#[gpui_kit::test]
fn pinned_header_leaves_room_for_a_full_height_scrollbar(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, _services| {
            mark_ssh(visual, &root, 1, ssh_options(None));
            fill_history(visual, &root, 1, 200);
            visual.update(|window, cx| window.render_frame(cx));

            let pane = visual
                .debug_bounds(selector("workspace-pane-1".to_string()))
                .expect("the pane is laid out");
            let header = visual
                .debug_bounds(HEADER_ID)
                .expect("the pinned strip is drawn");
            let (inset, content, scrollbar) = layout(visual, &root, 1);
            assert_eq!(
                inset, HEADER_HEIGHT,
                "the pinned strip reserves its own band at the top of the terminal"
            );
            assert_eq!(
                scrollbar.origin.y, pane.origin.y,
                "the scrollbar track reaches the pane's top edge"
            );
            assert_eq!(
                content.origin.y,
                pane.origin.y + px(HEADER_HEIGHT),
                "the rows start below the band the strip covers"
            );
            assert!(
                header.right() <= scrollbar.right() - px(SCROLLBAR_WIDTH),
                "the strip stops before the scrollbar track: {header:?} against {scrollbar:?}"
            );

            // The top of the track lies inside the band the strip covers, and
            // it still belongs to the terminal rather than to the strip.
            let track_top = point(scrollbar.right() - px(5.0), scrollbar.origin.y + px(4.0));
            visual.simulate_click(track_top, Modifiers::default());
            visual.update(|window, cx| window.render_frame(cx));
            assert!(
                display_offset(visual, &root, 1) > 0,
                "a click at the top of the track scrolls to the oldest retained line"
            );

            // Unpinning gives the band back, so the rows reach the top edge.
            let unpin = visual
                .debug_bounds(UNPIN_ID)
                .expect("the pinned strip shows its unpin action");
            visual.simulate_click(unpin.center(), Modifiers::default());
            visual.update(|window, cx| window.render_frame(cx));
            let (inset, content, scrollbar) = layout(visual, &root, 1);
            assert_eq!(inset, 0.0, "an unpinned pane reserves no band");
            assert_eq!(
                content.origin.y, scrollbar.origin.y,
                "the rows reach the top edge once the strip is unpinned"
            );
        },
    );
}

#[gpui_kit::test]
fn the_strip_shows_the_progress_label_while_a_connection_opens(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            mark_ssh(visual, &root, 1, ssh_options(None));
            let detail = selector(format!("{DETAIL_ID}-1-0"));
            let label = selector(format!("{PROGRESS_ID}-1"));
            assert!(
                !drawn(visual, label),
                "a fresh generation shows its details, not a phase"
            );
            assert!(drawn(visual, detail));
            dispatch(visual, &root, &services, 1, retrying());
            assert!(
                drawn(visual, label),
                "the reconnecting strip shows the retry phase"
            );
            assert!(
                !drawn(visual, detail),
                "the phase replaces the details while it opens"
            );
            dispatch(visual, &root, &services, 1, ready());
            assert!(
                !drawn(visual, label),
                "a connected strip drops the progress label"
            );
            assert!(
                drawn(visual, detail),
                "the settled strip restores its details"
            );
        },
    );
}

#[gpui_kit::test]
fn the_unpinned_strip_leaves_a_compact_chip_in_the_corner(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, _services| {
            mark_ssh(visual, &root, 1, ssh_options(None));
            visual.update(|window, cx| window.render_frame(cx));
            let unpin = visual
                .debug_bounds(UNPIN_ID)
                .expect("the pinned strip shows its unpin action");
            visual.simulate_click(unpin.center(), gpui_kit::Modifiers::default());
            visual.update(|window, cx| window.render_frame(cx));
            let chip = visual
                .debug_bounds(RESTORE_ID)
                .expect("the unpinned strip leaves its chip");
            let surface = visual
                .debug_bounds(selector("workspace-pane-surface-1".to_string()))
                .expect("the pane surface is laid out");
            assert!(
                chip.size.width < surface.size.width * 0.5,
                "the chip stays compact in the pane's corner: {chip:?} against {surface:?}"
            );
        },
    );
}

#[gpui_kit::test]
fn a_visible_pane_behind_the_focused_one_follows_the_connection(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            visual.update(|window, cx| {
                root.update(cx, |workspace, cx| {
                    workspace.tabs.push(|id| {
                        workspace
                            .factory
                            .open(id, quiet_child(), &workspace.ui.locale, cx)
                    });
                    workspace.select_tab(1, window, cx);
                    workspace.split_tab(2, 1, Edge::Right, window, cx);
                });
            });
            mark_ssh(visual, &root, 1, ssh_options(None));
            let label = selector(format!("{PROGRESS_ID}-1"));
            let focused = selector(format!("{PROGRESS_ID}-2"));
            assert!(!drawn(visual, label));
            assert!(
                !drawn(visual, focused),
                "the local pane behind the split has no SSH strip"
            );
            dispatch(visual, &root, &services, 1, retrying());
            assert!(
                drawn(visual, label),
                "the pane without the keyboard still repaints its strip"
            );
        },
    );
}

fn jump_host(host: &str) -> JumpHostOptions {
    JumpHostOptions {
        host: Some(host.to_string()),
        port: Some(22),
        username: Some("bastion".to_string()),
        password: None,
        auth_method: None,
        private_key_path: None,
        private_key_passphrase: None,
        certificate_path: None,
        profile_id: None,
    }
}

#[gpui_kit::test]
fn jump_host_labels_translate_with_plural_count(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, _services| {
            let mut single_hop = ssh_options(None);
            single_hop.jump_hosts = vec![jump_host("bastion-1.example")];
            mark_ssh(visual, &root, 1, single_hop);
            visual.update(|window, cx| {
                window.render_frame(cx);
                assert!(
                    window.find_by_label("1 jump").visible(),
                    "one jump host formats the singular count label"
                );
                assert!(
                    window.find_by_label("1 jump host route").visible(),
                    "one jump host formats the route badge label"
                );
                assert!(
                    window
                        .try_find_by_label("sessionHeader.jumpCount")
                        .is_none(),
                    "the jump count does not fall back to its raw catalogue key"
                );
                assert!(
                    window
                        .try_find_by_label("sessionHeader.jumpRoute")
                        .is_none(),
                    "the jump route does not fall back to its raw catalogue key"
                );
            });

            let mut two_hops = ssh_options(None);
            two_hops.jump_hosts = vec![
                jump_host("bastion-1.example"),
                jump_host("bastion-2.example"),
            ];
            mark_ssh(visual, &root, 1, two_hops);
            visual.update(|window, cx| {
                window.render_frame(cx);
                assert!(
                    window.find_by_label("2 jumps").visible(),
                    "multiple jump hosts format the plural count label"
                );
                assert!(
                    window.find_by_label("2 jump host route").visible(),
                    "multiple jump hosts format the route badge label"
                );
            });
        },
    );
}
