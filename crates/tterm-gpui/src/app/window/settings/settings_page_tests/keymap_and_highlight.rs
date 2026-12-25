//! The Highlighting and Keyboard Shortcuts pages inside the live route.
//!
//! These tests drive the production settings page, the shared configuration
//! and the window's keymap router together: a shortcut recorded in Settings has
//! to route on the next keydown, and a highlight edit has to reach a term
//! view that is already running.

use std::time::{Duration, Instant};

use tterm_core::config::keyword_highlight::KeywordHighlightConfig;
use tterm_core::keymap::actions::KeymapActionId;
use tterm_core::workspace::tab::{Tab, TabConnection, TabType};
use tterm_terminal_view::view::highlight::KeywordHighlightPolicy;

use super::settings_page;
use super::settings_page::tabs::SettingsTab;
use super::*;
use crate::app::window::settings::live_settings::{
    resolve_tab_highlight_policy, tab_highlight_choice,
};

/// A tab whose saved connection turns highlighting off for its own session.
fn tab_with_highlight_set(choice: &str) -> Tab {
    let mut connection = TabConnection::default();
    connection.set_highlight_set(Some(choice.to_string()));
    let mut tab = Tab::new("highlight-tab", "highlight", TabType::Terminal);
    tab.set_connection(Some(connection));
    tab
}

#[test]
fn a_tab_choice_resolves_against_the_saved_highlight_configuration() {
    let enabled = KeywordHighlightConfig::default();
    let disabled = KeywordHighlightConfig {
        enabled: false,
        ..KeywordHighlightConfig::default()
    };

    let off = tab_with_highlight_set("off");
    assert_eq!(tab_highlight_choice(&off), Some("off"));
    assert_eq!(
        resolve_tab_highlight_policy(&enabled, tab_highlight_choice(&off)),
        KeywordHighlightPolicy::default(),
        "a tab that turns highlighting off keeps no set"
    );

    let following = Tab::new("local", "local", TabType::Terminal);
    assert_eq!(tab_highlight_choice(&following), None);
    let policy = resolve_tab_highlight_policy(&enabled, tab_highlight_choice(&following));
    assert!(
        policy.set.is_some(),
        "a tab without a connection follows the default set"
    );
    assert_eq!(
        resolve_tab_highlight_policy(&disabled, tab_highlight_choice(&following)).set,
        None,
        "disabling highlighting turns it off for every tab that follows the default"
    );
}

fn chord_event(chord: &'static str) -> gpui_kit::KeyDownEvent {
    gpui_kit::KeyDownEvent {
        keystroke: gpui_kit::Keystroke::parse(chord).expect("a parseable chord"),
        is_held: false,
        prefer_character_input: false,
    }
}

/// The chord the recorder captures, written in GPUI's own keystroke syntax.
///
/// GPUI joins modifiers with `-`, while the config file stores the resolved
/// chord with `+`, so the recorded value is `mod+alt+y` on every platform.
fn recorded_chord() -> &'static str {
    if cfg!(target_os = "macos") {
        "cmd-alt-y"
    } else {
        "ctrl-alt-y"
    }
}

/// Renders a frame until the assertion in `done` holds, because both pages save
/// through the shared asynchronous configuration writer.
fn wait_for_page(
    harness: &mut Harness<'_>,
    what: &str,
    mut done: impl FnMut(&App, &Prototype) -> bool,
) {
    let root = harness.root.clone();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        harness.visual.update(|window, cx| window.render_frame(cx));
        let ready = harness.visual.update(|_, cx| done(cx, root.read(cx)));
        if ready {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        harness.visual.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Whether the saved keymap holds exactly `chords` for `tabs.next` once nothing
/// is pending.
fn saved_tabs_next(workspace: &Prototype, cx: &App, chords: &[&str]) -> bool {
    let state = workspace.factory.config.read(cx);
    let expected = chords
        .iter()
        .map(|chord| (*chord).to_string())
        .collect::<Vec<_>>();
    !state.is_save_pending()
        && state
            .config()
            .keymap
            .bindings
            .get("tabs.next")
            .cloned()
            .flatten()
            == Some(expected)
}

/// Whether the saved highlight configuration holds `enabled` once nothing is
/// pending.
fn saved_highlight_enabled(workspace: &Prototype, cx: &App, enabled: bool) -> bool {
    let state = workspace.factory.config.read(cx);
    !state.is_save_pending() && state.config().keyword_highlight.enabled == enabled
}

fn redraw_requests(harness: &mut Harness<'_>, root: &Entity<Prototype>, id: usize) -> u64 {
    harness.visual.update(|_, cx| {
        root.read(cx)
            .tabs
            .get(id)
            .expect("the tab exists")
            .view
            .read(cx)
            .stats()
            .redraw_requests
    })
}

#[gpui_kit::test]
fn the_sidebar_lists_both_pages_and_search_opens_them(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);

    // The Experience group keeps the reference order: Local Shells, then
    // Highlighting, then Keyboard shortcuts, then the Data group.
    let local_shells = page_bounds(harness.visual, settings_page::SETTINGS_TAB_LOCAL_SHELLS_ID);
    let highlight = page_bounds(harness.visual, settings_page::SETTINGS_TAB_HIGHLIGHT_ID);
    let keymap = page_bounds(harness.visual, settings_page::SETTINGS_TAB_KEYMAP_ID);
    let data_migration = page_bounds(
        harness.visual,
        settings_page::SETTINGS_TAB_DATA_MIGRATION_ID,
    );
    assert!(
        local_shells.origin.y < highlight.origin.y
            && highlight.origin.y < keymap.origin.y
            && keymap.origin.y < data_migration.origin.y,
        "the two pages sit between Local Shells and Data Migration"
    );

    click(harness.visual, settings_page::SETTINGS_TAB_HIGHLIGHT_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(
            root.read(cx).ui.settings_page.read(cx).active_tab(),
            SettingsTab::Highlight
        );
    });
    page_bounds(
        harness.visual,
        crate::settings::highlight::HIGHLIGHT_SECTION_ID,
    );

    click(harness.visual, settings_page::SETTINGS_TAB_KEYMAP_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(
            root.read(cx).ui.settings_page.read(cx).active_tab(),
            SettingsTab::Keymap
        );
    });
    page_bounds(harness.visual, crate::settings::keymap::KEYMAP_SECTION_ID);

    // Searching the page's own label lists the page and opens it.
    click(harness.visual, settings_page::SETTINGS_SEARCH_FIELD_ID);
    type_search(&mut harness, "highlighting");
    harness.visual.update(|window, cx| {
        let page = root.read(cx).ui.settings_page.read(cx);
        assert!(
            page.result_titles(cx)
                .iter()
                .any(|title| title == "Highlighting"),
            "the Highlighting page is searchable: {:?}",
            page.result_titles(cx)
        );
        window.render_frame(cx);
    });
    press(harness.visual, "enter");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(root.read(cx).settings_is_open());
        assert_eq!(
            root.read(cx).ui.settings_page.read(cx).active_tab(),
            SettingsTab::Highlight
        );
    });
    page_bounds(
        harness.visual,
        crate::settings::highlight::HIGHLIGHT_SECTION_ID,
    );

    click(harness.visual, settings_page::SETTINGS_SEARCH_FIELD_ID);
    type_search(&mut harness, "keyboard shortcuts");
    harness.visual.update(|window, cx| {
        let page = root.read(cx).ui.settings_page.read(cx);
        assert!(
            page.result_titles(cx)
                .iter()
                .any(|title| title == "Keyboard shortcuts"),
            "the Keyboard shortcuts page is searchable: {:?}",
            page.result_titles(cx)
        );
        window.render_frame(cx);
    });
    press(harness.visual, "enter");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(root.read(cx).settings_is_open());
        assert_eq!(
            root.read(cx).ui.settings_page.read(cx).active_tab(),
            SettingsTab::Keymap
        );
    });
    page_bounds(harness.visual, crate::settings::keymap::KEYMAP_SECTION_ID);

    // The search also names the individual Highlighting settings.
    click(harness.visual, settings_page::SETTINGS_SEARCH_FIELD_ID);
    type_search(&mut harness, "highlight keywords");
    harness.visual.update(|window, cx| {
        let page = root.read(cx).ui.settings_page.read(cx);
        assert_eq!(
            page.result_titles(cx),
            vec!["Highlight keywords".to_string()],
            "the enable switch is searchable by its own title"
        );
        window.render_frame(cx);
    });

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn a_recorded_shortcut_suppresses_actions_and_routes_immediately(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    harness
        .visual
        .simulate_resize(gpui_kit::size(px(900.0), px(1400.0)));
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    click(harness.visual, settings_page::SETTINGS_TAB_KEYMAP_ID);

    // Record a chord for the next-tab action.
    let recorded = recorded_chord();
    let record_next = crate::settings::keymap::record_id(KeymapActionId::TabsNext);
    click_id(harness.visual, &record_next);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let workspace = root.read(cx);
        assert!(workspace.ui.settings_page.read(cx).is_recording_keymap(cx));
        assert!(
            workspace.factory.keymap.is_suppressed(),
            "the render pass mirrors the recorder into the router"
        );
        assert_eq!(
            workspace.factory.keymap.action_for(&chord_event(recorded)),
            None,
            "a suppressed router resolves no chord"
        );
    });

    press(harness.visual, recorded);
    wait_for_page(
        &mut harness,
        "the recorded shortcut to save",
        |cx, workspace| saved_tabs_next(workspace, cx, &["mod+alt+y"]),
    );
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let workspace = root.read(cx);
        assert!(!workspace.ui.settings_page.read(cx).is_recording_keymap(cx));
        assert!(!workspace.factory.keymap.is_suppressed());
        assert_eq!(
            workspace.factory.keymap.action_for(&chord_event(recorded)),
            Some(KeymapActionId::TabsNext),
            "the accepted edit reaches the mounted router without a restart"
        );
        assert_eq!(workspace.tabs.active_id(), 1);
        assert!(workspace.settings_is_open());
    });

    // The new chord dispatches immediately: `tabs.next` leaves Settings for
    // the first session card.
    press(harness.visual, recorded);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(!root.read(cx).settings_is_open());
        assert_eq!(root.read(cx).tabs.active_id(), 1);
    });

    // A second recorder owns the keyboard, so the chord it conflicts on runs
    // no action and the page stays in front.
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    let record_new_tab = crate::settings::keymap::record_id(KeymapActionId::WorkspaceNewTab);
    click_id(harness.visual, &record_new_tab);
    press(harness.visual, recorded);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let workspace = root.read(cx);
        assert!(workspace.ui.settings_page.read(cx).is_recording_keymap(cx));
        assert!(workspace.factory.keymap.is_suppressed());
        assert!(workspace.settings_is_open());
        assert_eq!(
            workspace.tabs.active_id(),
            1,
            "the recorded chord reached the recorder, not the tab switch"
        );
    });

    press(harness.visual, "escape");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let workspace = root.read(cx);
        assert!(workspace.settings_is_open());
        assert!(!workspace.ui.settings_page.read(cx).is_recording_keymap(cx));
        assert!(!workspace.factory.keymap.is_suppressed());
        assert_eq!(
            workspace.factory.keymap.action_for(&chord_event(recorded)),
            Some(KeymapActionId::TabsNext),
            "a refused conflict leaves the saved keymap alone"
        );
    });

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn a_highlight_edit_reaches_an_open_view_without_restarting_it(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    let first = Rc::clone(&harness.first);
    let first_model = Arc::clone(&harness.first_model);
    let second_model = Arc::clone(&harness.second_model);

    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    click(harness.visual, settings_page::SETTINGS_TAB_HIGHLIGHT_ID);
    page_bounds(
        harness.visual,
        crate::settings::highlight::HIGHLIGHT_SECTION_ID,
    );
    let first_before = redraw_requests(&mut harness, &root, 1);
    let second_before = redraw_requests(&mut harness, &root, 2);

    click(
        harness.visual,
        crate::settings::highlight::HIGHLIGHT_ENABLED_SWITCH_ID,
    );
    wait_for_page(
        &mut harness,
        "the highlight switch to save",
        |cx, workspace| saved_highlight_enabled(workspace, cx, false),
    );
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let workspace = root.read(cx);
        for (id, before) in [(1, first_before), (2, second_before)] {
            let view = workspace.tabs.get(id).expect("the tab").view.read(cx);
            assert!(
                view.stats().redraw_requests > before,
                "pane {id} recompiled its rules when the setting changed"
            );
        }
        assert!(
            Rc::ptr_eq(&first, &tab_binding(workspace, 1)),
            "the tab kept its live session"
        );
        assert!(
            Arc::ptr_eq(
                &first_model,
                &first.session().expect("first session").model()
            ),
            "the first terminal model was not recreated"
        );
        assert!(
            Arc::ptr_eq(
                &second_model,
                &tab_binding(workspace, 2)
                    .session()
                    .expect("second session")
                    .model()
            ),
            "the second terminal model was not recreated"
        );
        assert!(workspace.settings_is_open());
    });

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn escape_closes_a_highlight_dialog_but_keeps_settings_open(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    harness
        .visual
        .simulate_resize(gpui_kit::size(px(900.0), px(1600.0)));
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    click(harness.visual, settings_page::SETTINGS_TAB_HIGHLIGHT_ID);
    click(
        harness.visual,
        crate::settings::highlight::HIGHLIGHT_NEW_SET_ID,
    );

    press(harness.visual, "escape");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(
            root.read(cx).settings_is_open(),
            "the first Escape closed the dialog, not the page"
        );
        let page = root.read(cx).ui.settings_page.clone();
        assert!(
            !page.update(cx, |page, cx| page.dismiss_highlight_dialog(window, cx)),
            "no dialog is left open"
        );
    });
    page_bounds(
        harness.visual,
        crate::settings::highlight::HIGHLIGHT_SECTION_ID,
    );

    press(harness.visual, "escape");
    assert!(
        settings_page_visible(harness.visual),
        "the second Escape still keeps the settings page open"
    );
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(
            root.read(cx).settings_is_open(),
            "Escape never leaves the page"
        );
    });

    press(harness.visual, &format!("{}-shift-w", modifier()));
    assert!(!settings_page_visible(harness.visual));
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let workspace = root.read(cx);
        assert!(!workspace.settings_is_open());
        assert!(
            pane_focus(workspace, 1, cx).is_focused(window),
            "closing Settings returns focus to the final pane"
        );
    });

    harness.visual.update(|window, _| window.remove_window());
}
