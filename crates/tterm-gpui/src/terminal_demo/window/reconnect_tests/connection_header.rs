//! The SSH strip's progress label over a live workspace window.

use gpui_kit::TestAppContext;
use gpui_kit::test::TestWindowExt as _;
use tterm_core::config::AppConfig;
use tterm_core::events::AppEvent;
use tterm_core::events::ssh::SshConnectionProgressPayload;

use super::{dispatch, local_shell, mark_ssh, progress, selector, ssh_options, with_workspace};
use crate::terminal_demo::window::connection_header::{DETAIL_ID, PROGRESS_ID};
use crate::terminal_demo::window::split_state::Edge;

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
