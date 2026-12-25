//! Copying a tab: automatic naming, numbering and session cloning.

use std::collections::HashSet;

use super::*;
use crate::app::window::tabs::tab_duplicate::{DuplicateTitle, duplicate_title};
use tterm_core::keymap::actions::KeymapActionId;
use tterm_core::session_restore::workspace::{WorkspaceLoad, decode_session, encode_session};

/// The persisted id of every open tab, in bar order.
///
/// The helper also checks the two invariants a save depends on: each card's
/// saved tab carries the id the card holds, and no two cards share one.
fn tab_saved_ids(workspace: &Prototype) -> Vec<String> {
    let ids = workspace
        .tabs
        .ordered()
        .map(|(_, tab)| {
            assert_eq!(
                tab.saved().id,
                tab.saved_id(),
                "the saved tab and its card must name the same id"
            );
            tab.saved_id().to_string()
        })
        .collect::<Vec<_>>();
    assert_eq!(
        ids.iter().collect::<HashSet<_>>().len(),
        ids.len(),
        "the bar holds a persisted id more than once: {ids:?}"
    );
    ids
}

// --- Duplicate ------------------------------------------------------------

#[gpui_kit::test]
fn duplicating_an_un_named_local_tab_keeps_automatic_naming(cx: &mut TestAppContext) {
    let mut harness = harness_with(cx, CommandSpec::Shell);
    let copy = harness
        .update(|workspace, window, cx| workspace.duplicate_tab(1, window, cx))
        .expect("a local tab can be copied");
    assert_eq!(copy, 2);
    harness.update(|workspace, _, _| {
        let source = workspace.tabs.get(1).expect("the source stays");
        let copy = workspace.tabs.get(copy).expect("the copy opens");
        assert_eq!(copy.saved.title, source.saved.title);
        assert_eq!(copy.saved.duplicate_base_title, None);
        assert!(!copy.has_custom_title());
        assert_eq!(workspace.tabs.len(), 2);
        assert_eq!(workspace.splits.card_active_ids(), vec![1, 2]);
    });
}

#[gpui_kit::test]
fn duplicating_a_named_tab_numbers_each_copy(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    harness.update(|workspace, window, cx| {
        workspace.open_tab_rename(1, window, cx);
    });
    harness.set_rename_value("web");
    harness.visual.simulate_keystrokes("enter");
    harness.render();

    let second = harness
        .update(|workspace, window, cx| workspace.duplicate_tab(1, window, cx))
        .expect("the named tab can be copied");
    harness.update(|workspace, _, _| {
        let copy = workspace.tabs.get(second).expect("the copy opens");
        assert_eq!(copy.saved.title, "web-2");
        assert_eq!(copy.saved.duplicate_base_title.as_deref(), Some("web"));
        assert!(copy.has_custom_title());
    });
    let third = harness
        .update(|workspace, window, cx| workspace.duplicate_tab(second, window, cx))
        .expect("the copy can be copied again");
    harness.update(|workspace, _, _| {
        let copy = workspace.tabs.get(third).expect("the copy opens");
        assert_eq!(copy.saved.title, "web-3");
        assert_eq!(copy.saved.duplicate_base_title.as_deref(), Some("web"));
    });
}

#[gpui_kit::test]
fn duplicating_an_ssh_tab_opens_another_ssh_tab(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let ssh = add_ssh_tab(&mut harness);
    let copy = harness
        .update(|workspace, window, cx| workspace.duplicate_tab(ssh, window, cx))
        .expect("an SSH tab can be copied");
    harness.update(|workspace, _, _| {
        let copy = workspace.tabs.get(copy).expect("the copy opens");
        assert_eq!(copy.saved.tab_type, TabType::Ssh);
        // A copy nobody marked automatic is numbered from its name, as Tauri
        // numbers it.
        assert_eq!(copy.saved.title, "Production-2");
        assert_eq!(
            copy.saved.duplicate_base_title.as_deref(),
            Some("Production")
        );
        assert_eq!(
            copy.saved
                .connection
                .as_ref()
                .and_then(|connection| connection.saved_field("profileName"))
                .and_then(serde_json::Value::as_str),
            Some("Production")
        );
    });
}

#[gpui_kit::test]
fn a_copied_local_tab_takes_a_saved_id_of_its_own(cx: &mut TestAppContext) {
    let mut harness = harness_with(cx, CommandSpec::Shell);
    let source_id = harness.read(|workspace, _| {
        workspace
            .tabs
            .get(1)
            .expect("the local tab is open")
            .saved_id()
            .to_string()
    });
    let copy = harness
        .update(|workspace, window, cx| workspace.duplicate_tab(1, window, cx))
        .expect("a local tab can be copied");
    harness.read(|workspace, _| {
        let ids = tab_saved_ids(workspace);
        let copy_id = workspace.tabs.get(copy).expect("the copy opens").saved_id();
        assert_eq!(ids.len(), 2, "the copy joins the bar");
        assert_ne!(
            copy_id, source_id,
            "the copy reused the saved id of the tab it copied"
        );
        assert_eq!(ids, vec![source_id.clone(), copy_id.to_string()]);
    });
}

#[gpui_kit::test]
fn every_copy_of_a_named_tab_takes_a_fresh_saved_id(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    harness.update(|workspace, window, cx| {
        workspace.open_tab_rename(1, window, cx);
    });
    harness.set_rename_value("web");
    harness.visual.simulate_keystrokes("enter");
    harness.render();

    let second = harness
        .update(|workspace, window, cx| workspace.duplicate_tab(1, window, cx))
        .expect("the named tab can be copied");
    let third = harness
        .update(|workspace, window, cx| workspace.duplicate_tab(second, window, cx))
        .expect("the copy can be copied again");
    harness.read(|workspace, _| {
        let ids = tab_saved_ids(workspace);
        assert_eq!(ids.len(), 3, "both copies join the bar");
        let source_id = workspace.tabs.get(1).expect("the source stays").saved_id();
        let second_id = workspace
            .tabs
            .get(second)
            .expect("the first copy opens")
            .saved_id();
        let third_id = workspace
            .tabs
            .get(third)
            .expect("the second copy opens")
            .saved_id();
        assert_ne!(second_id, source_id, "the first copy reused the source id");
        assert_ne!(third_id, source_id, "the second copy reused the source id");
        assert_ne!(
            third_id, second_id,
            "the second copy reused the first copy id"
        );
    });
}

#[gpui_kit::test]
fn a_copied_ssh_tab_takes_a_saved_id_of_its_own(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let ssh = add_ssh_tab(&mut harness);
    let source_id = harness.read(|workspace, _| {
        workspace
            .tabs
            .get(ssh)
            .expect("the SSH tab is open")
            .saved_id()
            .to_string()
    });
    let copy = harness
        .update(|workspace, window, cx| workspace.duplicate_tab(ssh, window, cx))
        .expect("an SSH tab can be copied");
    harness.read(|workspace, _| {
        let ids = tab_saved_ids(workspace);
        let copy_id = workspace.tabs.get(copy).expect("the copy opens").saved_id();
        assert_eq!(ids.len(), 3, "the copy joins the SSH tab and the local tab");
        assert_ne!(
            copy_id, source_id,
            "the copy reused the saved id of the SSH tab it copied"
        );
    });
}

#[gpui_kit::test]
fn a_duplicated_workspace_saves_and_restores_with_unique_ids(cx: &mut TestAppContext) {
    let mut harness = harness_with(cx, CommandSpec::Shell);
    harness.update(|workspace, window, cx| {
        workspace.open_tab_rename(1, window, cx);
    });
    harness.set_rename_value("web");
    harness.visual.simulate_keystrokes("enter");
    harness.render();

    let second = harness
        .update(|workspace, window, cx| workspace.duplicate_tab(1, window, cx))
        .expect("the named tab can be copied");
    harness
        .update(|workspace, window, cx| workspace.duplicate_tab(second, window, cx))
        .expect("the copy can be copied again");
    let ssh = add_ssh_tab(&mut harness);
    harness
        .update(|workspace, window, cx| workspace.duplicate_tab(ssh, window, cx))
        .expect("an SSH tab can be copied");

    let (open_ids, snapshot) = harness.read(|workspace, cx| {
        (
            tab_saved_ids(workspace),
            workspace
                .workspace_snapshot(cx)
                .expect("a workspace of copies stays savable"),
        )
    });
    assert_eq!(open_ids.len(), 5, "the fixture opens five tabs");
    assert_eq!(snapshot.tabs.len(), open_ids.len());

    match decode_session(encode_session(snapshot, 1)) {
        WorkspaceLoad::Readable { snapshot, can_save } => {
            assert!(can_save, "the copies keep every field the session writes");
            let restored_ids = snapshot
                .tabs
                .iter()
                .map(|tab| tab.id.clone())
                .collect::<Vec<_>>();
            assert_eq!(
                restored_ids, open_ids,
                "the restore must see every copied tab and no repeated id"
            );
        }
        other => panic!("the saved workspace of copies should decode, got {other:?}"),
    }
}

#[gpui_kit::test]
fn the_duplicate_chord_does_not_run_on_a_page(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    harness.update(|workspace, window, cx| workspace.open_settings(window, cx));
    harness.render();
    let chord =
        harness.update(|workspace, _, _| chord(workspace, KeymapActionId::TabsDuplicateActive));
    harness.visual.simulate_keystrokes(&chord);
    harness.render();
    harness.update(|workspace, _, _| {
        assert_eq!(workspace.tabs.len(), 1, "a page has no session to copy");
        assert!(workspace.settings_is_open());
    });
}

#[test]
fn a_copy_numbers_itself_from_the_base_the_source_remembers() {
    let mut named = Tab::new("tab-1", "web", TabType::Terminal);
    named.set_auto_title(None);
    assert_eq!(
        duplicate_title(&named, true, &["web".to_string()]),
        DuplicateTitle {
            title: "web-2".to_string(),
            auto_title: None,
            duplicate_base_title: Some("web".to_string()),
            custom: true,
        }
    );

    let mut second = Tab::new("tab-2", "web-2", TabType::Terminal);
    second.set_auto_title(None);
    second.set_duplicate_base_title(Some("web".to_string()));
    assert_eq!(
        duplicate_title(&second, true, &["web".to_string(), "web-2".to_string()]),
        DuplicateTitle {
            title: "web-3".to_string(),
            auto_title: None,
            duplicate_base_title: Some("web".to_string()),
            custom: true,
        }
    );

    let mut automatic = Tab::new("tab-3", "", TabType::Terminal);
    automatic.set_auto_title(Some(true));
    assert_eq!(
        duplicate_title(&automatic, false, &[]),
        DuplicateTitle {
            title: String::new(),
            auto_title: Some(true),
            duplicate_base_title: None,
            custom: false,
        }
    );
}
