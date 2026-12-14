//! The SSH strip's progress label over a live workspace window.

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Hsla, Rgba as GpuiRgba, TestAppContext};
use tterm_core::config::AppConfig;
use tterm_core::events::AppEvent;
use tterm_core::events::ssh::SshConnectionProgressPayload;
use tterm_core::workspace::tab::TabConnection;
use tterm_terminal::palette::Rgba;
use tterm_ui::tokens::gpui::hsla;

use super::{dispatch, local_shell, mark_ssh, progress, selector, ssh_options, with_workspace};
use crate::terminal_demo::window::connection_header::{
    DETAIL_ID, PROGRESS_ID, RESTORE_ID, UNPIN_ID,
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

#[gpui_kit::test]
fn a_connection_theme_paints_the_strip_with_the_tab_palette(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        local_shell(),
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
                let background = terminal_hsla(palette.background);
                let foreground = terminal_hsla(palette.foreground);

                let opaque = workspace.connection_header_palette(tab, 1.0, cx);
                assert_eq!(
                    opaque.background, background,
                    "the strip takes the connection theme's terminal background"
                );
                assert_eq!(
                    opaque.foreground, foreground,
                    "the strip takes the connection theme's terminal foreground"
                );
                for alpha in [0.35, 0.75] {
                    let translucent = workspace.connection_header_palette(tab, alpha, cx);
                    assert_eq!(
                        translucent.background,
                        background.alpha(alpha),
                        "the pane alpha applies to the strip background without changing its hue"
                    );
                }
                let window_background = hsla(workspace.ui.theme.colors.background, 1.0);
                assert_ne!(
                    opaque.background, window_background,
                    "the strip follows the connection theme, not the window theme"
                );
            });
        },
    );
}

#[gpui_kit::test]
fn the_strip_shows_the_progress_label_while_a_connection_opens(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        local_shell(),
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
        local_shell(),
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
        local_shell(),
        AppConfig::default(),
        |root, visual, services| {
            visual.update(|window, cx| {
                root.update(cx, |workspace, cx| {
                    workspace.tabs.push(|id| {
                        workspace
                            .factory
                            .open(id, local_shell(), &workspace.ui.locale, cx)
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
