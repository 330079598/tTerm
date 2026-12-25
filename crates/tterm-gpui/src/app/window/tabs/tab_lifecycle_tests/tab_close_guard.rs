//! Closing panes and cards: the confirmations, the cancel and the last tab.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::*;
use crate::app::window::lifecycle::background::Request;
use crate::app::window::session::split_state::Edge;
use crate::app::window::tabs::tab_close_guard::{
    CLOSE_GUARD_CANCEL_ID, CLOSE_GUARD_CONFIRM_ID, CLOSE_GUARD_DIALOG_ID, CloseStage,
};
use crate::sftp_drawer::controller::edit::{RemoteFileEditorLoad, RemoteFileEditorSave};
use crate::sftp_drawer::edit_state::{LoadedRemoteFile, SavedFileVersion};
use crate::sftp_drawer::operations::extra::{
    SftpOpenFileForEditRequest, SftpSaveEditedFileRequest,
};
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::events::tunnel::{TunnelState, TunnelStatus};
use tterm_core::sftp::entry::SftpDirectoryEntry;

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
                "close-guard-download-single",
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
                "close-guard-download-split",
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

    drop(tunnel_harness);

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

// --- Remote editor tabs ---------------------------------------------------

const WAIT: Duration = Duration::from_secs(20);

/// The load and the save a remote editor tab runs, answered from memory.
fn editor_operations() -> (RemoteFileEditorLoad, RemoteFileEditorSave) {
    let load: RemoteFileEditorLoad = Arc::new(|request: SftpOpenFileForEditRequest| {
        let name = request
            .path
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_owned();
        Box::pin(async move {
            Ok(LoadedRemoteFile {
                path: request.path,
                file_name: name,
                content: "saved\n".to_string(),
                modified_at: Some(1_700_000_000_000),
                size: 6,
            })
        })
    });
    let save: RemoteFileEditorSave = Arc::new(|request: SftpSaveEditedFileRequest| {
        Box::pin(async move {
            Ok(SavedFileVersion {
                modified_at: Some(1_700_000_000_001),
                size: request.content.len() as u64,
            })
        })
    });
    (load, save)
}

/// Waits for the remote editor tab in front to take its file.
fn wait_for_remote_editor(harness: &mut Harness<'_>) {
    let deadline = Instant::now() + WAIT;
    loop {
        let loaded = harness.update(|workspace, _, cx| {
            workspace
                .remote_editors
                .active()
                .is_some_and(|entry| !entry.view.read(cx).is_loading())
        });
        if loaded {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the remote editor's file"
        );
        harness.visual.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    harness.render();
}

/// Opens `path` in a remote editor tab from the session `tab_id`, then types
/// into it so the close guard has an unsaved file to count.
fn open_dirty_remote_editor(harness: &mut Harness<'_>, tab_id: &str, path: &str) {
    let entry = SftpDirectoryEntry {
        name: path.rsplit('/').next().unwrap_or_default().to_owned(),
        path: path.to_owned(),
        is_dir: false,
        is_symlink: false,
        size: Some(6),
        modified_at: Some(1_700_000_000_000),
        permissions: Some("-rw-r--r--".to_string()),
        mode: Some(0o644),
        owner: Some("user".to_string()),
        group: Some("staff".to_string()),
    };
    harness.update(|workspace, window, cx| {
        let drawer = workspace.ui.sftp_drawer.clone().expect("the drawer exists");
        let controller = drawer.read(cx).controller();
        let (load, save) = editor_operations();
        controller.set_editor_operations(load, save);
        let operations = controller.editor_operations();
        assert!(workspace.open_remote_editor_tab(
            tab_id,
            &PtyConnectionOptions::default(),
            &entry,
            operations,
            window,
            cx,
        ));
    });
    wait_for_remote_editor(harness);

    // Typing through the editor's own input is what a person's keys do, so
    // the tab carries the same unsaved marker.
    harness.visual.simulate_input("unsaved");
    harness.render();
    assert!(
        harness.update(|workspace, _, cx| {
            workspace
                .remote_editors
                .active()
                .is_some_and(|entry| entry.view.read(cx).is_dirty())
        }),
        "the editor tab holds text the server does not have"
    );
}

#[gpui_kit::test]
fn a_dirty_remote_editor_tab_raises_the_unsaved_close_guard(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let second = harness.add_placeholder_tab("Second");
    let tab_id = binding_id(&mut harness, 1);
    open_dirty_remote_editor(&mut harness, &tab_id, "/home/user/app.log");

    assert!(request_close(&mut harness, CloseKind::SinglePane, vec![1]));
    harness.update(|workspace, _, _| {
        assert_eq!(
            workspace.close_guard_stage(),
            Some(CloseStage::UnsavedEdits),
            "the editor tab's unsaved text is a close blocker"
        );
        assert_eq!(workspace.close_guard_unsaved_count(), Some(1));
        assert_eq!(workspace.tabs.len(), 2, "nothing closes before the answer");
    });
    harness.click(CLOSE_GUARD_CANCEL_ID);
    harness.update(|workspace, _, _| {
        assert!(workspace.ui.lifecycle.close.is_none());
        assert_eq!(
            workspace.remote_editors.len(),
            1,
            "cancelling keeps the editor tab open"
        );
    });

    // The drawer's own dialog for the same file is the same file, so a batch
    // close that reaches both places counts it once.
    harness.update(|workspace, _, cx| {
        let drawer = workspace.ui.sftp_drawer.clone().expect("the drawer exists");
        let controller = drawer.read(cx).controller();
        controller.set_loader(idle_loader());
        controller.toggle(&tab_id, Default::default());
        controller.open_dialog(&tab_id, dirty_edit());
    });
    assert!(request_close(
        &mut harness,
        CloseKind::Batch,
        vec![1, second]
    ));
    harness.update(|workspace, _, _| {
        assert_eq!(
            workspace.close_guard_stage(),
            Some(CloseStage::UnsavedEdits)
        );
        assert_eq!(
            workspace.close_guard_unsaved_count(),
            Some(1),
            "a file open in both the drawer dialog and an editor tab counts once"
        );
    });
    harness.click(CLOSE_GUARD_CANCEL_ID);
    harness.update(|workspace, _, _| {
        assert!(workspace.ui.lifecycle.close.is_none());
        assert_eq!(workspace.tabs.len(), 2);
        assert_eq!(workspace.remote_editors.len(), 1);
    });
}
