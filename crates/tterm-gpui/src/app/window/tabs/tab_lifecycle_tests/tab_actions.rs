//! Moving a pane into a card of its own and the per-tab transfer counts.

use super::*;
use crate::app::window::remote::remote_editor_tabs::FrontTab;
use crate::app::window::session::split_state::Edge;

// --- Move pane to a new tab ----------------------------------------------

#[gpui_kit::test]
fn moving_a_pane_out_keeps_its_live_session_and_a_lone_pane_only_nudges(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let second = harness.add_tab();
    harness.update(|workspace, window, cx| {
        workspace.split_tab(second, 1, Edge::Right, window, cx);
        assert!(workspace.splits.is_split(1));
    });
    let (first_session, second_session) = harness.update(|workspace, _, _| {
        let session = |id| {
            workspace
                .tabs
                .get(id)
                .and_then(|entry| entry.binding.clone())
                .and_then(|binding| binding.session())
                .expect("the pane runs a session")
        };
        (session(1), session(second))
    });
    harness.update(|workspace, window, cx| {
        assert!(workspace.move_pane_to_new_tab(1, window, cx));
        assert_eq!(workspace.tabs.active_id(), 1);
        assert_eq!(workspace.splits.card_panes(1), vec![1]);
        assert_eq!(workspace.splits.card_panes(second), vec![second]);
        let session = |id| {
            workspace
                .tabs
                .get(id)
                .and_then(|entry| entry.binding.clone())
                .and_then(|binding| binding.session())
                .expect("the pane runs a session")
        };
        assert!(Arc::ptr_eq(&first_session, &session(1)));
        assert!(
            Arc::ptr_eq(&second_session, &session(second)),
            "moving a pane never restarts its session"
        );
    });
    // A pane that is already alone has nowhere to move.
    harness.update(|workspace, window, cx| {
        assert!(!workspace.move_pane_to_new_tab(1, window, cx));
        assert_eq!(
            workspace.nudge.map(|(tab, _)| tab),
            Some(FrontTab::Session(1)),
            "the shortcut flashes the card"
        );
    });
    assert!(pane_focused(&mut harness, 1));
}

#[gpui_kit::test]
fn the_transfer_count_counts_a_batch_once_and_ignores_the_tabs_it_does_not_own(
    cx: &mut TestAppContext,
) {
    let mut harness = harness(cx);
    let tab_id = binding_id(&mut harness, 1);
    let other = "gpui-other".to_string();
    harness.update(|workspace, _, cx| {
        workspace.ui.transfer_manager.update(cx, |manager, cx| {
            assert!(manager.register_download_batch(
                crate::transfer_manager::store::DownloadBatchRegistration {
                    id: "batch-1".to_string(),
                    tab_id: tab_id.clone(),
                    display_name: "logs".to_string(),
                    remote_paths: vec!["/home/user/app.log".to_string()],
                    local_parent_path: "/tmp".to_string(),
                    conflict_policy: None,
                },
                cx,
            ));
            assert!(manager.handle_sftp_event(
                &tterm_core::events::sftp::SftpEvent::DownloadItemStart {
                    tab_id: tab_id.clone(),
                    payload: tterm_core::events::sftp::download::DownloadItemStartEvent {
                        transfer_id: "file-1".to_string(),
                        batch_id: "batch-1".to_string(),
                        file_name: "app.log".to_string(),
                        file_size: 10,
                        local_path: "/tmp/app.log".to_string(),
                        remote_path: "/home/user/app.log".to_string(),
                    },
                },
                cx,
            ));
            manager.register_download_file(
                "download-2",
                &other,
                "notes.txt",
                "/home/user/notes.txt",
                "/tmp/notes.txt",
                cx,
            );
        });
    });
    harness.update(|workspace, _, cx| {
        let manager = workspace.ui.transfer_manager.read(cx);
        assert_eq!(
            manager.active_transfer_count_for_tabs(std::slice::from_ref(&tab_id)),
            1,
            "a batch and the file it holds are one progress entry"
        );
        assert_eq!(
            manager.active_transfer_count_for_tabs(std::slice::from_ref(&other)),
            1
        );
        assert_eq!(
            manager.active_transfer_count_for_tabs(&[tab_id.clone(), other]),
            2
        );
        assert_eq!(manager.active_transfer_count_for_tabs(&[]), 0);
    });
}
