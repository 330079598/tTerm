//! The failed local shell alert drawn over a live workspace pane.

use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, MouseButton, TestAppContext};
use tterm_core::config::AppConfig;

use super::{binding, broken_shell, scoped, with_workspace};
use crate::terminal_demo::window::Prototype;
use crate::terminal_demo::window::local_shell_failed_bar::{
    FAILED_BAR_ID, FAILED_EDIT_ID, FAILED_FALLBACK_ID, FAILED_RETRY_ID,
};

/// Renders a frame and reports whether the element was drawn.
fn drawn(visual: &mut gpui_kit::VisualTestContext, selector: &'static str) -> bool {
    visual.update(|window, cx| window.render_frame(cx));
    visual.debug_bounds(selector).is_some()
}

/// Clicks the element with `selector`, which must be on screen.
fn click(visual: &mut gpui_kit::VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is on screen"))
        .center();
    visual.simulate_mouse_down(bounds, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(bounds, MouseButton::Left, Default::default());
    visual.update(|window, cx| window.render_frame(cx));
}

/// Pumps until the tab runs a session, or the deadline passes.
///
/// The fallback starts a real shell on the runtime's thread, so the session
/// arrives on a later pump than the click that asked for it.
fn wait_for_session(
    visual: &mut gpui_kit::VisualTestContext,
    root: &Entity<Prototype>,
    tab_id: usize,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        visual.run_until_parked();
        visual.update(|window, cx| window.render_frame(cx));
        if binding(visual, root, tab_id).session().is_some() {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the fallback shell did not start: {:?}",
            scoped(visual, root, tab_id).start_error()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[gpui_kit::test]
fn the_alert_offers_retry_and_the_default_shell(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        broken_shell(),
        AppConfig::default(),
        |_root, visual, _services| {
            assert!(
                drawn(visual, FAILED_BAR_ID),
                "the failed pane shows its alert"
            );
            assert!(drawn(visual, FAILED_RETRY_ID), "the alert offers Retry");
            assert!(
                drawn(visual, FAILED_FALLBACK_ID),
                "the alert offers the default shell"
            );
            assert!(
                !drawn(visual, FAILED_EDIT_ID),
                "a shell that is not one of the user's has nothing to edit"
            );
        },
    );
}

#[gpui_kit::test]
fn the_fallback_restarts_the_tab_with_a_working_shell(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        broken_shell(),
        AppConfig::default(),
        |root, visual, _services| {
            assert!(drawn(visual, FAILED_FALLBACK_ID));
            click(visual, FAILED_FALLBACK_ID);
            wait_for_session(visual, &root, 1);
            let state = scoped(visual, &root, 1);
            assert!(
                state.start_error().is_none(),
                "the restarted generation started: {:?}",
                state.start_error()
            );
            assert!(
                binding(visual, &root, 1).session().is_some(),
                "the tab now runs the default shell"
            );
            assert!(
                !drawn(visual, FAILED_BAR_ID),
                "a started shell takes the alert away"
            );
        },
    );
}

#[gpui_kit::test]
fn an_ssh_pane_never_shows_the_local_alert(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        super::quiet_child(),
        AppConfig::default(),
        |root, visual, _services| {
            super::mark_ssh(visual, &root, 1, super::ssh_options(None));
            let state = scoped(visual, &root, 1);
            binding(visual, &root, 1).set_start_error(state.session_nonce(), Some("boom".into()));
            visual.update(|window, cx| window.render_frame(cx));
            assert!(
                visual.debug_bounds(FAILED_BAR_ID).is_none(),
                "an SSH pane reports its failures in its own strip"
            );
        },
    );
}
