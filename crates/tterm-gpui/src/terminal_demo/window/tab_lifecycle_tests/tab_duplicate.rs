//! Copying a tab: automatic naming, numbering and session cloning.

use super::super::tab_duplicate::{DuplicateTitle, duplicate_title};
use super::*;
use tterm_core::keymap::actions::KeymapActionId;

// --- Duplicate ------------------------------------------------------------

#[gpui_kit::test]
fn duplicating_an_un_named_local_tab_keeps_automatic_naming(cx: &mut TestAppContext) {
    let mut harness = harness_with(cx, local_shell());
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
