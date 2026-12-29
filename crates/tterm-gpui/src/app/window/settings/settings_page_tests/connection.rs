//! The Connection page over the live settings route.
//!
//! The page saves every control itself, so these scenarios drive the real
//! sidebar, the live search and the shared configuration state instead of
//! calling the editor directly.

use std::time::{Duration, Instant};

use super::*;
use crate::settings::connection::{
    RECONNECT_SWITCH_ID, RECOVERY_SECTION_ID, SECTION_ID, TYPING_SECTION_ID,
};

/// Waits for the configuration snapshot to hold a value once nothing is
/// pending, pumping the executor between reads because the write runs off the
/// UI thread.
fn wait_for_config(
    harness: &mut Harness<'_>,
    what: &str,
    mut done: impl FnMut(&AppConfig) -> bool,
) {
    let config = harness.config.clone();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if harness.visual.update(|_, cx| {
            let state = config.read(cx);
            !state.is_save_pending() && done(state.config())
        }) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        harness.visual.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Opens the route and selects the Connection tab from the sidebar.
fn open_connection_tab(harness: &mut Harness<'_>, root: &Entity<Prototype>) {
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    click(harness.visual, settings_page::SETTINGS_TAB_CONNECTION_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(
            root.read(cx).ui.settings_page.read(cx).active_tab(),
            SettingsTab::Connection
        );
    });
    assert!(
        harness.visual.debug_bounds(SECTION_ID).is_some(),
        "the connection section should render on its tab"
    );
}

#[gpui_kit::test]
fn the_sidebar_lists_connection_before_proxies(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));

    let groups = harness
        .visual
        .debug_bounds(settings_page::SETTINGS_TAB_PROFILE_GROUPS_ID)
        .expect("the Groups tab is listed");
    let connection = harness
        .visual
        .debug_bounds(settings_page::SETTINGS_TAB_CONNECTION_ID)
        .expect("the Connection tab is listed");
    let proxies = harness
        .visual
        .debug_bounds(settings_page::SETTINGS_TAB_PROXIES_ID)
        .expect("the Proxies tab is listed");
    assert!(
        groups.origin.y < connection.origin.y && connection.origin.y < proxies.origin.y,
        "the Workspace group lists Groups above Connection above Proxies"
    );
    for id in [
        settings_page::SETTINGS_TAB_PROFILE_GROUPS_ID,
        settings_page::SETTINGS_TAB_CONNECTION_ID,
        settings_page::SETTINGS_TAB_PROXIES_ID,
        settings_page::SETTINGS_TAB_APPEARANCE_ID,
        settings_page::SETTINGS_TAB_TERMINAL_ID,
        settings_page::SETTINGS_TAB_LOCAL_SHELLS_ID,
        settings_page::SETTINGS_TAB_HIGHLIGHT_ID,
        settings_page::SETTINGS_TAB_NOTIFICATIONS_ID,
        settings_page::SETTINGS_TAB_KEYMAP_ID,
        settings_page::SETTINGS_TAB_LOGGING_ID,
        settings_page::SETTINGS_TAB_DATA_MIGRATION_ID,
        settings_page::SETTINGS_TAB_SECURITY_ID,
        settings_page::SETTINGS_TAB_MCP_ID,
        settings_page::SETTINGS_TAB_GENERAL_ID,
        settings_page::SETTINGS_TAB_UPDATES_ID,
    ] {
        assert!(
            harness.visual.debug_bounds(id).is_some(),
            "{id} is listed in the sidebar"
        );
    }

    harness.visual.update(|_, cx| {
        let page = root.read(cx).ui.settings_page.read(cx);
        let first = page.first_tab();
        assert_eq!(first, SettingsTab::ProfileGroups);
        let mut tab = first;
        let mut count = 0;
        loop {
            count += 1;
            tab = page.next_tab(tab, true);
            if tab == first {
                break;
            }
        }
        assert_eq!(count, 15, "the sidebar lists all fifteen pages once");
    });

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn search_finds_the_connection_settings_and_opens_the_page(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);

    for (query, title) in [
        ("reconnect", "Reconnect attempt limit"),
        ("typing", "Show typing before the server echoes it"),
        ("password prompt", "Advanced: password prompt detection"),
        ("monitor", "Server monitor refresh interval"),
    ] {
        click(harness.visual, settings_page::SETTINGS_SEARCH_FIELD_ID);
        type_search(&mut harness, query);
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let page = root.read(cx).ui.settings_page.read(cx);
            assert!(
                page.result_titles(cx).iter().any(|result| result == title),
                "{query:?} should find {title:?}: {:?}",
                page.result_titles(cx)
            );
        });

        press(harness.visual, "enter");
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let page = root.read(cx).ui.settings_page.read(cx);
            assert_eq!(page.active_tab(), SettingsTab::Connection);
            assert_eq!(page.search_query(), "");
        });
        assert!(
            harness.visual.debug_bounds(SECTION_ID).is_some(),
            "the result should open the connection page"
        );
    }

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn a_connection_switch_saves_through_the_live_route(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    open_connection_tab(&mut harness, &root);
    assert!(
        harness.visual.debug_bounds(RECOVERY_SECTION_ID).is_some(),
        "the recovery card follows the tab"
    );
    assert!(
        harness.visual.debug_bounds(TYPING_SECTION_ID).is_some(),
        "the typing card follows the recovery card"
    );

    click(harness.visual, RECONNECT_SWITCH_ID);
    wait_for_config(&mut harness, "the saved reconnect switch", |config| {
        !config.reconnect_enabled
    });
    click(harness.visual, SETTINGS_CLOSE_BUTTON_ID);
    assert!(!settings_page_visible(harness.visual));
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn escape_keeps_the_connection_page_open_and_close_returns_focus_to_the_terminal(
    cx: &mut TestAppContext,
) {
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    open_connection_tab(&mut harness, &root);

    press(harness.visual, "escape");
    assert!(
        settings_page_visible(harness.visual),
        "Escape never leaves the connection page"
    );
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let workspace = root.read(cx);
        assert!(
            workspace.settings_is_open(),
            "Escape keeps the settings page open"
        );
        assert_eq!(
            workspace.ui.settings_page.read(cx).active_tab(),
            SettingsTab::Connection
        );
    });

    press(harness.visual, &format!("{}-shift-w", modifier()));
    assert!(!settings_page_visible(harness.visual));
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let workspace = root.read(cx);
        assert!(!workspace.settings_is_open());
        let focus = pane_focus(workspace, 1, cx);
        assert!(
            focus.is_focused(window),
            "closing the connection page returns focus to the terminal"
        );
    });

    harness.visual.update(|window, _| window.remove_window());
}
