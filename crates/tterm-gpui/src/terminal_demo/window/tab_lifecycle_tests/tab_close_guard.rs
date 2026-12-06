//! Closing panes and cards: the confirmations, the cancel and the last tab.

use super::super::background::Request;
use super::super::split_state::Edge;
use super::super::tab_close_guard::{
    CLOSE_GUARD_CANCEL_ID, CLOSE_GUARD_CONFIRM_ID, CLOSE_GUARD_DIALOG_ID, CloseStage,
};
use super::*;
use tterm_core::events::tunnel::{TunnelState, TunnelStatus};

// --- Close protection ----------------------------------------------------

#[gpui_kit::test]
fn a_split_card_asks_before_it_takes_every_pane(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let second = harness.add_placeholder_tab("Second");
    let _third = harness.add_placeholder_tab("Third");
    harness.update(|workspace, window, cx| {
        workspace.split_tab(second, 1, Edge::Right, window, cx);
    });
    assert!(request_close(
        &mut harness,
        CloseKind::Card,
        vec![1, second]
    ));
    harness.update(|workspace, _, _| {
        assert_eq!(workspace.close_guard_stage(), Some(CloseStage::Split));
        assert_eq!(workspace.tabs.len(), 3, "nothing closes before the answer");
    });
    harness.render();
    assert!(harness.visual.debug_bounds(CLOSE_GUARD_DIALOG_ID).is_some());
    harness.click(CLOSE_GUARD_CANCEL_ID);
    harness.update(|workspace, _, _| {
        assert!(workspace.ui.lifecycle.close.is_none());
        assert_eq!(workspace.tabs.len(), 3);
        assert!(!workspace.has_closed_tabs());
    });
    let active = harness.update(|workspace, _, _| workspace.tabs.active_id());
    assert!(pane_focused(&mut harness, active));

    assert!(request_close(
        &mut harness,
        CloseKind::Card,
        vec![1, second]
    ));
    harness.click(CLOSE_GUARD_CONFIRM_ID);
    harness.update(|workspace, _, _| {
        assert!(workspace.ui.lifecycle.close.is_none());
        assert_eq!(workspace.tabs.len(), 1);
        assert_eq!(workspace.ui.lifecycle.closed.len(), 1);
    });
}

#[gpui_kit::test]
fn an_unsaved_remote_file_asks_before_its_tab_closes(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    harness.add_placeholder_tab("Notes");
    let tab_id = binding_id(&mut harness, 1);
    harness.update(|workspace, _, cx| {
        let drawer = workspace.ui.sftp_drawer.clone().expect("the drawer exists");
        let controller = drawer.read(cx).controller();
        controller.set_loader(idle_loader());
        controller.toggle(&tab_id, Default::default());
        controller.open_dialog(&tab_id, dirty_edit());
        assert_eq!(
            controller.unsaved_remote_edit_count_for_tabs(std::slice::from_ref(&tab_id)),
            1
        );
    });
    assert!(request_close(&mut harness, CloseKind::SinglePane, vec![1]));
    harness.update(|workspace, _, _| {
        assert_eq!(
            workspace.close_guard_stage(),
            Some(CloseStage::UnsavedEdits)
        );
        assert_eq!(workspace.tabs.len(), 2);
    });
    harness.render();
    harness.click(CLOSE_GUARD_CANCEL_ID);
    harness.update(|workspace, _window, cx| {
        assert!(workspace.ui.lifecycle.close.is_none());
        assert_eq!(workspace.tabs.len(), 2, "the tab and its edit stay");
        let drawer = workspace.ui.sftp_drawer.clone().expect("the drawer exists");
        assert_eq!(
            drawer
                .read(cx)
                .unsaved_remote_edit_count_for_tabs(std::slice::from_ref(&tab_id)),
            1
        );
        assert_eq!(
            drawer.read(cx).unsaved_remote_edit_filenames(),
            vec!["app.log".to_string()]
        );
    });

    assert!(request_close(&mut harness, CloseKind::SinglePane, vec![1]));
    harness.click(CLOSE_GUARD_CONFIRM_ID);
    harness.update(|workspace, _, _| {
        assert!(workspace.ui.lifecycle.close.is_none());
        assert_eq!(workspace.tabs.len(), 1);
    });
}

#[gpui_kit::test]
fn an_active_transfer_asks_before_its_tab_closes(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    harness.add_placeholder_tab("Notes");
    let tab_id = binding_id(&mut harness, 1);
    harness.update(|workspace, _, cx| {
        workspace.ui.transfer_manager.update(cx, |manager, cx| {
            assert!(manager.register_download_file(
                "download-1",
                &tab_id,
                "app.log",
                "/home/user/app.log",
                "/tmp/app.log",
                cx
            ));
            assert_eq!(
                manager.active_transfer_count_for_tabs(std::slice::from_ref(&tab_id)),
                1
            );
        });
    });
    assert!(request_close(&mut harness, CloseKind::SinglePane, vec![1]));
    harness.update(|workspace, _, _| {
        assert_eq!(workspace.close_guard_stage(), Some(CloseStage::Transfers));
        assert_eq!(workspace.tabs.len(), 2);
    });
    harness.render();
    harness.click(CLOSE_GUARD_CANCEL_ID);
    harness.update(|workspace, _, _| {
        assert!(workspace.ui.lifecycle.close.is_none());
        assert_eq!(workspace.tabs.len(), 2);
    });

    assert!(request_close(&mut harness, CloseKind::SinglePane, vec![1]));
    harness.click(CLOSE_GUARD_CONFIRM_ID);
    harness.update(|workspace, _, _| {
        assert_eq!(workspace.tabs.len(), 1);
    });
}

#[gpui_kit::test]
fn a_split_card_with_a_transfer_asks_both_questions_in_order(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let second = harness.add_placeholder_tab("Second");
    let _third = harness.add_placeholder_tab("Third");
    harness.update(|workspace, window, cx| {
        workspace.split_tab(second, 1, Edge::Right, window, cx);
    });
    let tab_id = binding_id(&mut harness, 1);
    harness.update(|workspace, _, cx| {
        workspace.ui.transfer_manager.update(cx, |manager, cx| {
            manager.register_download_file(
                "download-1",
                &tab_id,
                "app.log",
                "/home/user/app.log",
                "/tmp/app.log",
                cx,
            );
        });
    });
    assert!(request_close(
        &mut harness,
        CloseKind::Card,
        vec![1, second]
    ));
    harness.render();
    // Enter answers the question on screen, as the dialog's button does.
    harness.visual.simulate_keystrokes("enter");
    harness.update(|workspace, _, _| {
        assert_eq!(workspace.close_guard_stage(), Some(CloseStage::Transfers));
        assert_eq!(
            workspace.tabs.len(),
            3,
            "the split answer alone closes nothing"
        );
    });
    // The second answer runs the close the questions protected.
    harness.click(CLOSE_GUARD_CONFIRM_ID);
    harness.update(|workspace, _, _| {
        assert!(workspace.ui.lifecycle.close.is_none());
        assert_eq!(workspace.tabs.len(), 1);
    });
}

#[gpui_kit::test]
fn escape_cancels_a_close_confirmation(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let second = harness.add_placeholder_tab("Second");
    let _third = harness.add_placeholder_tab("Third");
    harness.update(|workspace, window, cx| {
        workspace.split_tab(second, 1, Edge::Right, window, cx);
    });
    assert!(request_close(
        &mut harness,
        CloseKind::Card,
        vec![1, second]
    ));
    harness.render();
    harness.visual.simulate_keystrokes("escape");
    harness.render();
    harness.update(|workspace, _, _| {
        assert!(workspace.ui.lifecycle.close.is_none());
        assert_eq!(workspace.tabs.len(), 3);
        assert!(!workspace.has_closed_tabs());
    });
    let active = harness.update(|workspace, _, _| workspace.tabs.active_id());
    assert!(pane_focused(&mut harness, active));
}

#[gpui_kit::test]
fn the_close_request_names_the_tunnels_that_keep_running(cx: &mut TestAppContext) {
    let mut tunnel_harness = harness(cx);
    let text = tunnel_harness.update(|workspace, _, cx| {
        let mut status = TunnelStatus::stopped("tunnel-1", Default::default());
        status.state = TunnelState::Running;
        workspace.ui.tunnel_page.apply_status(status, cx);
        assert_eq!(workspace.ui.tunnel_page.running_count(cx), 1);
        workspace.handle_close_requested(cx);
        workspace.background_lines(Request::Close, cx)
    });
    assert!(
        text.iter()
            .any(|line| line.contains("port-forwarding tunnel")),
        "the close prompt names the tunnels that keep running: {text:?}"
    );

    // A window with no running tunnel says nothing about them.
    let mut plain_harness = harness(cx);
    let plain =
        plain_harness.update(|workspace, _, cx| workspace.background_lines(Request::Close, cx));
    assert!(
        !plain
            .iter()
            .any(|line| line.contains("port-forwarding tunnel")),
        "nothing runs, so nothing is named: {plain:?}"
    );
}

#[gpui_kit::test]
fn the_last_tab_cannot_be_closed_but_a_split_card_gives_up_one_pane(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    harness.update(|workspace, window, cx| {
        assert!(
            !workspace.request_close_panes(CloseKind::SinglePane, vec![1], window, cx),
            "the window keeps its last session"
        );
        assert_eq!(workspace.tabs.len(), 1);
    });

    // A split card that is all the window holds gives up its pointed pane.
    let second = harness.add_tab();
    harness.update(|workspace, window, cx| {
        workspace.split_tab(second, 1, Edge::Right, window, cx);
        assert!(workspace.close_card(1, window, cx));
        assert_eq!(workspace.tabs.len(), 1);
        assert_eq!(workspace.tabs.active_id(), second);
        assert_eq!(workspace.splits.card_panes(second), vec![second]);
    });
}
