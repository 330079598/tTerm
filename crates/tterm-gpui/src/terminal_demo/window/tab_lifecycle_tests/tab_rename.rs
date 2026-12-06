//! Renaming a tab: the dialog, its title precedence and its keys.

use super::super::tab_rename::{RENAME_AUTO_ID, RENAME_CANCEL_ID, RENAME_DIALOG_ID};
use super::*;

// --- Rename ---------------------------------------------------------------

#[gpui_kit::test]
fn renaming_a_local_tab_keeps_its_name_over_the_shells_own_title(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    harness.update(|workspace, window, cx| {
        assert!(workspace.open_tab_rename(1, window, cx));
    });
    harness.render();
    assert!(
        harness.visual.debug_bounds(RENAME_DIALOG_ID).is_some(),
        "the dialog opens on the tab"
    );
    // The field has the keyboard, so typing replaces the prefilled name.
    harness.visual.simulate_input("web");
    harness.visual.simulate_keystrokes("enter");
    harness.render();
    assert!(harness.visual.debug_bounds(RENAME_DIALOG_ID).is_none());

    harness.update(|workspace, window, cx| {
        let tab = workspace.tabs.get(1).expect("the tab stays");
        assert_eq!(tab.saved.title, "web");
        assert_eq!(tab.saved.auto_title, None);
        assert_eq!(tab.saved.duplicate_base_title, None);
        assert!(tab.has_custom_title());
        // The shell reporting its own title no longer replaces the name.
        *tab.program_title.borrow_mut() = Some("vim".to_string());
        assert_eq!(tab.display_title(workspace.ui.locale.read(cx)), "web");
        assert_eq!(workspace.logical_window_title(cx), "web");
        assert!(
            tab.view.read(cx).focus_handle().is_focused(window),
            "the dialog returns the keyboard to the pane"
        );
    });
    harness.render();
    assert_eq!(
        harness.read(|workspace, _| workspace.current_title.clone()),
        "web",
        "the platform window shows the name the user gave the tab"
    );
}

#[gpui_kit::test]
fn use_automatic_name_gives_a_local_tab_its_shell_title_back(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    harness.update(|workspace, window, cx| {
        workspace.open_tab_rename(1, window, cx);
    });
    harness.render();
    harness.visual.simulate_input("web");
    harness.visual.simulate_keystrokes("enter");
    harness.render();

    harness.update(|workspace, window, cx| {
        assert!(workspace.open_tab_rename(1, window, cx));
    });
    harness.render();
    assert!(
        harness.visual.debug_bounds(RENAME_AUTO_ID).is_some(),
        "a named local tab offers automatic naming"
    );
    harness.click(RENAME_AUTO_ID);
    assert!(harness.visual.debug_bounds(RENAME_DIALOG_ID).is_none());

    harness.update(|workspace, _, cx| {
        let tab = workspace.tabs.get(1).expect("the tab stays");
        assert_eq!(tab.saved.title, "");
        assert_eq!(tab.saved.auto_title, Some(true));
        assert_eq!(tab.saved.duplicate_base_title, None);
        assert!(!tab.has_custom_title());
        *tab.program_title.borrow_mut() = Some("vim".to_string());
        assert_eq!(tab.display_title(workspace.ui.locale.read(cx)), "vim");
    });
}

#[gpui_kit::test]
fn an_ssh_tab_offers_no_automatic_name(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let ssh = add_ssh_tab(&mut harness);
    harness.update(|workspace, window, cx| {
        assert!(workspace.open_tab_rename(ssh, window, cx));
    });
    harness.render();
    assert!(harness.visual.debug_bounds(RENAME_DIALOG_ID).is_some());
    assert!(
        harness.visual.debug_bounds(RENAME_AUTO_ID).is_none(),
        "an SSH tab is named after its connection"
    );
    harness.click(RENAME_CANCEL_ID);
    assert!(harness.visual.debug_bounds(RENAME_DIALOG_ID).is_none());

    // Renaming it still outranks the title the shell reports.
    harness.update(|workspace, window, cx| {
        workspace.open_tab_rename(ssh, window, cx);
    });
    harness.set_rename_value("Production SSH");
    harness.visual.simulate_keystrokes("enter");
    harness.render();
    harness.update(|workspace, _, cx| {
        let tab = workspace.tabs.get(ssh).expect("the tab stays");
        assert_eq!(tab.saved.title, "Production SSH");
        assert!(tab.has_custom_title());
        *tab.program_title.borrow_mut() = Some("deploy@example".to_string());
        assert_eq!(
            tab.display_title(workspace.ui.locale.read(cx)),
            "Production SSH"
        );
    });
}

#[gpui_kit::test]
fn an_empty_or_unchanged_name_leaves_the_tab_as_it_was(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    // An empty name is refused: the tab keeps its title and no name of its own.
    harness.update(|workspace, window, cx| {
        workspace.open_tab_rename(1, window, cx);
    });
    harness.set_rename_value("   ");
    harness.visual.simulate_keystrokes("enter");
    harness.render();
    assert!(
        harness.visual.debug_bounds(RENAME_DIALOG_ID).is_none(),
        "an empty name still closes the dialog"
    );
    harness.update(|workspace, _, _| {
        let tab = workspace.tabs.get(1).expect("the tab stays");
        assert_eq!(tab.saved.title, "");
        assert!(!tab.has_custom_title());
    });

    // Submitting the name the dialog opened with changes nothing either.
    harness.update(|workspace, window, cx| {
        workspace.open_tab_rename(1, window, cx);
    });
    harness.render();
    harness.visual.simulate_keystrokes("enter");
    harness.render();
    harness.update(|workspace, _, _| {
        let tab = workspace.tabs.get(1).expect("the tab stays");
        assert_eq!(tab.saved.title, "");
        assert!(!tab.has_custom_title());
    });
}

#[gpui_kit::test]
fn escape_cancels_the_rename_and_returns_the_keyboard_to_the_pane(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    harness.update(|workspace, window, cx| {
        assert!(workspace.open_tab_rename(1, window, cx));
    });
    harness.render();
    assert!(!pane_focused(&mut harness, 1));
    harness.visual.simulate_keystrokes("escape");
    harness.render();
    assert!(harness.visual.debug_bounds(RENAME_DIALOG_ID).is_none());
    harness.update(|workspace, _, _| {
        let tab = workspace.tabs.get(1).expect("the tab stays");
        assert_eq!(tab.saved.title, "");
        assert!(!tab.has_custom_title());
    });
    assert!(pane_focused(&mut harness, 1));
}
