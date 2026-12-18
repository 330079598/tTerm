//! Renaming a tab: the dialog, its title precedence, its icon and its keys.

use tterm_core::workspace::tab_icons::TabIconStyle;

use super::super::tab_rename::{
    RENAME_AUTO_ID, RENAME_CANCEL_ID, RENAME_DIALOG_ID, RENAME_ICON_AREA_ID, RENAME_ICON_PREFIX,
    RENAME_ICON_SHARED_ID,
};
use super::*;

// --- Rename ---------------------------------------------------------------

/// Leaks the debug selector of one icon option, which a lookup needs to be
/// `'static`.
fn icon_option(icon: &str) -> &'static str {
    Box::leak(format!("{RENAME_ICON_PREFIX}-icon-{icon}").into_boxed_str())
}

/// A saved SSH tab of `profile_id`, as the workspace restores it.
fn ssh_profile_tab(saved_id: &str, profile_id: &str) -> Tab {
    let mut tab = Tab::new(saved_id, "Production", TabType::Ssh);
    let mut connection = TabConnection::default();
    connection.set_connection_type(Some(ConnectionType::Ssh));
    connection.set_profile_id(Some(profile_id.to_string()));
    connection.set_profile_name(Some("Production".to_string()));
    connection.set_host(Some("example.com".to_string()));
    connection.set_username(Some("deploy".to_string()));
    tab.set_connection(Some(connection));
    tab
}

/// Opens a saved SSH tab of `profile_id` without ever reaching a server.
fn add_ssh_profile_tab(harness: &mut Harness<'_>, saved_id: &str, profile_id: &str) -> usize {
    harness.update(|workspace, _, cx| {
        let config = workspace.factory.config.read(cx).config().clone();
        let launch = session_workspace::launch::launch_for_tab(
            &ssh_profile_tab(saved_id, profile_id),
            &config,
        );
        workspace.tabs.push(|id| {
            workspace
                .factory
                .open_launch(id, launch, &workspace.ui.locale, cx)
        });
        let id = workspace.tabs.active_id();
        workspace.splits.open(id);
        id
    })
}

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
        assert_eq!(tab.saved.auto_title, Some(false));
        assert_eq!(tab.saved.duplicate_base_title, None);
        assert!(tab.has_custom_title());
        // A title the shell reports over OSC 0/2 never replaces the name.
        if let Ok(mut pending) = tab.title.lock() {
            *pending = Some("vim".to_string());
        }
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
fn renaming_one_of_two_matching_directories_shortens_the_other(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let web = harness.add_placeholder_tab("");
    let api = harness.add_placeholder_tab("");
    harness.update(|workspace, window, cx| {
        workspace.apply_local_cwd(web, "/work/web/src", cx);
        workspace.apply_local_cwd(api, "/work/api/src", cx);
        assert!(workspace.open_tab_rename(api, window, cx));
    });
    harness.render();
    assert_eq!(harness.tab_title(web), "web/src");
    harness.set_rename_value("Backend");
    harness.visual.simulate_keystrokes("enter");
    harness.render();
    assert_eq!(harness.tab_title(api), "Backend");
    assert_eq!(harness.tab_title(web), "src");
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
        let locale = workspace.ui.locale.read(cx);
        let tab = workspace.tabs.get(1).expect("the tab stays");
        assert_eq!(tab.saved.auto_title, Some(true));
        assert_eq!(tab.saved.duplicate_base_title, None);
        assert!(!tab.has_custom_title());
        // The tab follows its shell again: it shows the directory it is in, or
        // the shell's own name until one arrives.
        let shown = tab.display_title(locale);
        assert!(!shown.is_empty(), "an automatic title is never blank");
        assert_ne!(shown, "web");
        // A title the shell reports over OSC 0/2 does not name it either.
        if let Ok(mut pending) = tab.title.lock() {
            *pending = Some("vim".to_string());
        }
        assert_eq!(tab.display_title(locale), shown);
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
        if let Ok(mut pending) = tab.title.lock() {
            *pending = Some("deploy@example".to_string());
        }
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
    let before = harness.tab_title(1);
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
        assert!(!tab.has_custom_title());
    });
    assert_eq!(harness.tab_title(1), before, "the automatic title stays");

    // Submitting the name the dialog opened with changes nothing either.
    let before = harness.tab_title(1);
    harness.update(|workspace, window, cx| {
        workspace.open_tab_rename(1, window, cx);
    });
    harness.render();
    harness.visual.simulate_keystrokes("enter");
    harness.render();
    harness.update(|workspace, _, _| {
        let tab = workspace.tabs.get(1).expect("the tab stays");
        assert!(!tab.has_custom_title());
    });
    assert_eq!(harness.tab_title(1), before);
}

#[gpui_kit::test]
fn escape_cancels_the_rename_and_returns_the_keyboard_to_the_pane(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let before = harness.tab_title(1);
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
        assert!(!tab.has_custom_title());
    });
    assert_eq!(harness.tab_title(1), before);
    assert!(pane_focused(&mut harness, 1));
}

// --- Icons ----------------------------------------------------------------

#[gpui_kit::test]
fn the_rename_dialog_shows_the_icon_picker_while_icons_are_on(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    harness.update(|workspace, window, cx| {
        assert!(workspace.open_tab_rename(1, window, cx));
    });
    harness.render();
    assert!(
        harness.visual.debug_bounds(RENAME_ICON_AREA_ID).is_some(),
        "a terminal tab with icons on offers its icon"
    );
    assert!(
        harness
            .visual
            .debug_bounds(icon_option("database"))
            .is_some()
    );
    assert!(
        harness.visual.debug_bounds(RENAME_ICON_SHARED_ID).is_none(),
        "a local tab shares its icon with nobody"
    );
}

#[gpui_kit::test]
fn the_rename_dialog_hides_the_icon_picker_while_icons_are_off(cx: &mut TestAppContext) {
    let mut config = AppConfig::default();
    config.tab_icons.enabled = false;
    let mut harness = harness_with_config(cx, quiet_child(), config);
    harness.update(|workspace, window, cx| {
        assert!(workspace.open_tab_rename(1, window, cx));
    });
    harness.render();
    assert!(harness.visual.debug_bounds(RENAME_DIALOG_ID).is_some());
    assert!(harness.visual.debug_bounds(RENAME_ICON_AREA_ID).is_none());
    assert!(
        harness
            .visual
            .debug_bounds(icon_option("database"))
            .is_none()
    );
}

#[gpui_kit::test]
fn picking_an_icon_and_confirming_writes_it_even_when_the_name_stays(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let before = harness.update(|workspace, _, _| {
        workspace
            .tabs
            .get(1)
            .expect("the tab stays")
            .saved
            .title
            .clone()
    });
    harness.update(|workspace, window, cx| {
        assert!(workspace.open_tab_rename(1, window, cx));
    });
    harness.render();
    harness.click(icon_option("database"));
    harness.visual.simulate_keystrokes("enter");
    harness.render();
    assert!(harness.visual.debug_bounds(RENAME_DIALOG_ID).is_none());
    harness.update(|workspace, _, _| {
        let tab = workspace.tabs.get(1).expect("the tab stays");
        assert_eq!(
            tab.saved.icon_style,
            Some(TabIconStyle {
                icon: Some("database".to_string()),
                color: None,
            }),
            "the icon lands without a new name"
        );
        assert_eq!(tab.saved.title, before, "the name is untouched");
        assert!(!tab.has_custom_title());
    });
}

#[gpui_kit::test]
fn canceling_the_rename_keeps_the_icon_the_tab_had(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    harness.update(|workspace, window, cx| {
        assert!(workspace.open_tab_rename(1, window, cx));
    });
    harness.render();
    harness.click(icon_option("database"));
    harness.visual.simulate_keystrokes("escape");
    harness.render();
    assert!(harness.visual.debug_bounds(RENAME_DIALOG_ID).is_none());
    harness.update(|workspace, _, _| {
        let tab = workspace.tabs.get(1).expect("the tab stays");
        assert_eq!(
            tab.saved.icon_style, None,
            "a cancelled pick writes nothing"
        );
    });
}

#[gpui_kit::test]
fn an_icon_picked_in_the_rename_dialog_reaches_every_tab_of_its_connection(
    cx: &mut TestAppContext,
) {
    let mut harness = harness(cx);
    let first = add_ssh_profile_tab(&mut harness, "ssh-tab-1", "profile-1");
    let second = add_ssh_profile_tab(&mut harness, "ssh-tab-2", "profile-1");
    let other = add_ssh_profile_tab(&mut harness, "ssh-tab-3", "profile-2");
    harness.update(|workspace, window, cx| {
        assert!(workspace.open_tab_rename(first, window, cx));
    });
    harness.render();
    assert!(
        harness.visual.debug_bounds(RENAME_ICON_SHARED_ID).is_some(),
        "a saved connection's tabs say they share the icon"
    );
    harness.click(icon_option("database"));
    harness.visual.simulate_keystrokes("enter");
    harness.render();
    let expected = TabIconStyle {
        icon: Some("database".to_string()),
        color: None,
    };
    harness.update(|workspace, _, _| {
        for tab in [first, second] {
            let saved = &workspace.tabs.get(tab).expect("the tab stays").saved;
            assert_eq!(saved.icon_style, Some(expected.clone()), "tab {tab}");
        }
        assert_eq!(
            workspace
                .tabs
                .get(other)
                .expect("the tab stays")
                .saved
                .icon_style,
            None,
            "another connection keeps its own icon"
        );
    });
}
