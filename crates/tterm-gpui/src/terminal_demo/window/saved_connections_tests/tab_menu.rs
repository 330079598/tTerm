//! The tab strip's Edit Connection row against the real picker and editor.
//!
//! Each test right-clicks a background SSH card, activates the row with a real
//! click, and then checks the form the menu opened and the write it makes.

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Modifiers, MouseButton};
use tterm_core::connections::quick_connect::{
    QuickConnectEndpoint, QuickConnection, build_quick_connect_tab, format_endpoint,
};
use tterm_core::profiles::storage::find_profile;
use tterm_core::workspace::tab::{ConnectionType, Tab, TabConnection, TabType};

use super::*;
use crate::terminal_demo::window::saved_connections::EDITOR_SAVE_ID;
use crate::terminal_demo::window::tab_context_menu::{TabMenuState, TabMenuTarget, actions};

/// A saved SSH tab that never dials, so the menu only needs its saved fields.
fn add_saved_tab(saved: Tab, harness: &mut Harness<'_>) -> usize {
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        root.update(cx, |workspace, cx| {
            let previous = workspace.tabs.active_id();
            let launch = TabLaunch::unsupported(saved, "A test tab with no session.".to_string());
            workspace.tabs.push(|id| {
                workspace
                    .factory
                    .open_launch(id, launch, &workspace.ui.locale, cx)
            });
            let id = workspace.tabs.active_id();
            workspace.splits.open(id);
            workspace.tabs.select(previous);
            id
        })
    })
}

/// A saved profile tab of `profile_id` with the fields the editor loads.
fn profile_tab(saved_id: &str, profile_id: &str, name: &str, port: u32) -> Tab {
    let mut tab = Tab::new(saved_id, name, TabType::Ssh);
    let mut connection = TabConnection::default();
    connection.set_connection_type(Some(ConnectionType::Ssh));
    connection.set_profile_id(Some(profile_id.to_string()));
    connection.set_profile_name(Some(name.to_string()));
    connection.set_host(Some("127.0.0.1".to_string()));
    connection.set_port(Some(port));
    connection.set_username(Some("picker-test".to_string()));
    tab.set_connection(Some(connection));
    tab
}

/// A quick connection tab with no saved profile.
fn quick_connection_tab(saved_id: &str, host: &str, port: u16, username: &str) -> Tab {
    let connection = QuickConnection {
        title: format_endpoint(&QuickConnectEndpoint {
            username: Some(username.to_string()),
            host: host.to_string(),
            port: Some(port),
        }),
        username: username.to_string(),
        host: host.to_string(),
        port,
        private_key_path: None,
        agent_forward: None,
        keepalive_interval_secs: None,
        keepalive_count_max: None,
        jump_hosts: None,
    };
    let mut tab = build_quick_connect_tab(&connection);
    tab.set_id(saved_id.to_string());
    tab
}

/// The row index the open menu shows `action` at.
fn menu_row_index(harness: &mut Harness<'_>, target: usize, action: &str) -> usize {
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        let workspace = root.read(cx);
        let state = TabMenuState::new(workspace, target);
        actions(
            workspace.ui.locale.read(cx),
            TabMenuTarget::Session(target),
            state,
        )
        .iter()
        .position(|row| row.action == action)
        .unwrap_or_else(|| panic!("the tab menu offers {action}"))
    })
}

/// Right-clicks the card of `tab` and clicks its Edit Connection row.
fn open_connection_form(harness: &mut Harness<'_>, tab: usize) {
    let selector: &'static str = Box::leak(format!("session-tab-{tab}").into_boxed_str());
    harness.visual.update(|window, cx| window.render_frame(cx));
    let bounds = harness
        .visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} should be laid out"));
    harness
        .visual
        .simulate_mouse_down(bounds.center(), MouseButton::Right, Modifiers::default());
    harness.visual.update(|window, cx| window.render_frame(cx));
    let index = menu_row_index(harness, tab, "edit-connection");
    let row: &'static str = Box::leak(format!("tab-context-menu-row-{index}").into_boxed_str());
    let row_bounds = harness
        .visual
        .debug_bounds(row)
        .unwrap_or_else(|| panic!("{row} should be laid out"));
    // Click the row itself instead of calling its action.
    harness
        .visual
        .simulate_click(row_bounds.center(), Modifiers::default());
    harness.visual.update(|window, cx| window.render_frame(cx));
}

fn stored_profile(id: &str) -> SavedProfile {
    find_profile(id)
        .expect("read the profile")
        .unwrap_or_else(|| panic!("{id} should be stored"))
}

fn tab_connection_id(harness: &Harness<'_>, tab: usize) -> Option<String> {
    let root = &harness.root;
    harness.visual.read(|cx| {
        root.read(cx)
            .tabs
            .get(tab)
            .and_then(|entry| entry.saved.connection.as_ref())
            .and_then(|connection| connection.profile_id.clone())
    })
}

#[gpui_kit::test]
fn editing_a_background_tab_updates_its_own_profile_and_saves(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let target = "menu-edit-target";
    let other = "menu-edit-other";
    seed_profile(target, "Menu Edit Target", 2222);
    seed_profile(other, "Menu Edit Other", 3333);

    let target_tab = add_saved_tab(
        profile_tab("tab-menu-target", target, "Menu Edit Target", 2222),
        &mut harness,
    );
    let other_tab = add_saved_tab(
        profile_tab("tab-menu-other", other, "Menu Edit Other", 3333),
        &mut harness,
    );
    harness.visual.update(|window, cx| {
        let root = harness.root.clone();
        root.update(cx, |workspace, cx| {
            workspace.select_tab(other_tab, window, cx);
        });
    });
    assert_eq!(
        tab_connection_id(&harness, other_tab).as_deref(),
        Some(other)
    );

    open_connection_form(&mut harness, target_tab);
    let root = harness.root.clone();
    pump_until(harness.visual, "the clicked profile's editor", {
        let root = root.clone();
        move |cx| {
            let picker = picker(&root, cx);
            picker.editor_id_for_test() == Some(target)
                && picker
                    .editor_values_for_test(cx)
                    .is_some_and(|values| values.name == "Menu Edit Target")
        }
    });
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(picker.editor_is_open());
        assert_eq!(picker.editor_id_for_test(), Some(target));
        let values = picker.editor_values_for_test(cx).expect("editor values");
        assert_eq!(values.name, "Menu Edit Target");
        assert_eq!(values.host, "127.0.0.1");
        assert_eq!(values.port, "2222");
        assert_eq!(values.username, "picker-test");
        assert!(picker.editor_name_focused_for_test(window, cx));
    });

    // The name field has the keyboard, so typing appends to the loaded name.
    harness.visual.simulate_input(" Renamed");
    click(harness.visual, EDITOR_SAVE_ID);
    pump_until(harness.visual, "the edit to save", {
        let root = root.clone();
        move |cx| !picker(&root, cx).editor_is_open()
    });
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        let submitted = picker.submitted_editor_draft_for_test().expect("draft");
        assert_eq!(submitted.id.as_deref(), Some(target));
        assert_eq!(submitted.name, "Menu Edit Target Renamed");
    });

    let saved = stored_profile(target);
    assert_eq!(saved.name, "Menu Edit Target Renamed");
    assert_eq!(saved.port, Some(2222));
    assert_eq!(stored_profile(other).name, "Menu Edit Other");
    assert_eq!(
        tab_connection_id(&harness, other_tab).as_deref(),
        Some(other),
        "the active tab still points at its own profile"
    );
    harness.visual.update(|window, cx| {
        let root = harness.root.clone();
        assert_eq!(root.read(cx).tabs.active_id(), other_tab);
        window.remove_window();
    });
}

#[gpui_kit::test]
fn a_quick_tab_opens_the_save_form_with_its_endpoint(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let other = "menu-save-other";
    seed_profile(other, "Menu Save Other", 3333);
    let other_tab = add_saved_tab(
        profile_tab("tab-menu-save-other", other, "Menu Save Other", 3333),
        &mut harness,
    );
    let quick_card = add_saved_tab(
        quick_connection_tab("tab-menu-quick", "quick.example", 2201, "deploy"),
        &mut harness,
    );
    let other_connection = tab_connection_id(&harness, other_tab);
    harness.visual.update(|window, cx| {
        let root = harness.root.clone();
        root.update(cx, |workspace, cx| {
            workspace.select_tab(other_tab, window, cx);
        });
    });

    open_connection_form(&mut harness, quick_card);
    let root = harness.root.clone();
    pump_until(harness.visual, "the quick connection form", {
        let root = root.clone();
        move |cx| {
            let picker = picker(&root, cx);
            picker.editor_is_open()
                && picker
                    .editor_values_for_test(cx)
                    .is_some_and(|values| !values.host.is_empty())
        }
    });
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(picker.editor_id_for_test(), None, "it saves a new profile");
        let values = picker.editor_values_for_test(cx).expect("editor values");
        assert_eq!(values.name, "deploy@quick.example:2201");
        assert_eq!(values.host, "quick.example");
        assert_eq!(values.port, "2201");
        assert_eq!(values.username, "deploy");
        assert_eq!(
            other_connection.as_deref(),
            Some(other),
            "the other tab is not the form's source"
        );
        assert_eq!(root.read(cx).tabs.active_id(), other_tab);
        window.remove_window();
    });
}
