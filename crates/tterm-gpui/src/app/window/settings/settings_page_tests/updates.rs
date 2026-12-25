//! The Updates page over the live settings route.
//!
//! These scenarios drive the real sidebar and the live search, so the page is
//! found the way a person finds it, and check that the updater state the
//! window forwards reaches the cards.

use tterm_core::updater::state::{UpdateChannel, UpdateState, UpdateStatus};

use super::*;
use crate::settings::updates::{CHANNEL_CARD_ID, FREQUENCY_SELECT_ID, MANUAL_CARD_ID, SECTION_ID};

/// One updater state the window could forward to the page.
fn update_state(status: UpdateStatus) -> UpdateState {
    UpdateState {
        status,
        channel: UpdateChannel::Stable,
        current_version: "1.2.3".to_string(),
        latest_version: Some("1.3.0".to_string()),
        notes: Some("- Faster".to_string()),
        error: None,
        error_code: None,
        downloaded_bytes: 0,
        total_bytes: None,
        can_retry: false,
    }
}

#[gpui_kit::test]
fn the_sidebar_lists_updates_after_general(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);

    let general = page_bounds(harness.visual, settings_page::SETTINGS_TAB_GENERAL_ID);
    let updates = page_bounds(harness.visual, settings_page::SETTINGS_TAB_UPDATES_ID);
    assert_eq!(
        updates.origin.y,
        general.origin.y + gpui_kit::px(34.0),
        "the Updates tab follows General in the Application group"
    );
    assert_eq!(
        updates.origin.x, general.origin.x,
        "both Application tabs share the sidebar's left edge"
    );

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn the_updates_settings_are_searchable_and_open_the_page(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);

    // The shared index matches whole words, so the background download row is
    // found by the words its title and description carry.
    for (query, title) in [
        ("update channel", "Update channel"),
        ("check frequency", "Automatic check frequency"),
        (
            "download updates in background",
            "Download updates in background",
        ),
        ("manual update check", "Manual update check"),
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
            assert_eq!(page.active_tab(), SettingsTab::Updates);
            assert_eq!(page.search_query(), "");
        });
        assert!(
            harness.visual.debug_bounds(SECTION_ID).is_some(),
            "the result should open the updates page"
        );
    }

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn the_window_forwards_its_updater_state_to_the_cards(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    click(harness.visual, settings_page::SETTINGS_TAB_UPDATES_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));

    assert!(harness.visual.debug_bounds(CHANNEL_CARD_ID).is_some());
    assert!(harness.visual.debug_bounds(MANUAL_CARD_ID).is_some());

    // The window can open the page on one tab directly, which a background
    // update event needs.
    harness.visual.update(|window, cx| {
        let page = root.read(cx).ui.settings_page.clone();
        page.update(cx, |page, cx| {
            page.open_tab(SettingsTab::Updates, window, cx);
        });
    });
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(
            root.read(cx).ui.settings_page.read(cx).active_tab(),
            SettingsTab::Updates
        );
    });

    harness.visual.update(|_, cx| {
        let page = root.read(cx).ui.settings_page.clone();
        page.update(cx, |page, cx| {
            page.set_update_state(update_state(UpdateStatus::Available), cx);
            page.set_last_update_check_at(Some(1_700_000_000_000), cx);
        });
    });
    harness.visual.update(|window, cx| window.render_frame(cx));

    let (status, last_checked) = harness.visual.update(|_, cx| {
        let page = root.read(cx).ui.settings_page.read(cx);
        let setting = page.updates_setting().read(cx);
        (
            setting.update_state().map(|state| state.status),
            setting.last_update_check_at(),
        )
    });
    assert_eq!(status, Some(UpdateStatus::Available));
    assert_eq!(last_checked, Some(1_700_000_000_000));

    harness.visual.update(|window, _| window.remove_window());
}

/// Whether the frequency dropdown's list is open.
fn frequency_open(root: &Entity<Prototype>, cx: &App) -> bool {
    root.read(cx)
        .ui
        .settings_page
        .read(cx)
        .updates_setting()
        .read(cx)
        .frequency_select()
        .expect("the frequency dropdown exists")
        .read(cx)
        .is_open()
}

#[gpui_kit::test]
fn escape_closes_the_frequency_dropdown_without_leaving_the_page(cx: &mut TestAppContext) {
    cx.update(tterm_ui::init);
    let harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    click(harness.visual, settings_page::SETTINGS_TAB_UPDATES_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(
            root.read(cx).ui.settings_page.read(cx).active_tab(),
            SettingsTab::Updates
        );
    });
    assert!(harness.visual.debug_bounds(SECTION_ID).is_some());

    click(harness.visual, FREQUENCY_SELECT_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(
            frequency_open(&root, cx),
            "clicking the frequency control opens its dropdown"
        );
        assert!(root.read(cx).settings_is_open());
    });

    press(harness.visual, "escape");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(
            !frequency_open(&root, cx),
            "the first Escape closes the dropdown"
        );
        assert!(
            root.read(cx).settings_is_open(),
            "the first Escape leaves the settings page open"
        );
    });
    assert!(settings_page_visible(harness.visual));

    press(harness.visual, "escape");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(
            root.read(cx).settings_is_open(),
            "the second Escape keeps the settings page open"
        );
        assert!(root.read(cx).settings_tab_is_open());
        assert!(
            !frequency_open(&root, cx),
            "the dropdown stays closed after the second Escape"
        );
    });
    assert!(settings_page_visible(harness.visual));

    press(harness.visual, &format!("{}-shift-w", modifier()));
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(
            !root.read(cx).settings_is_open(),
            "the close chord leaves the settings page"
        );
        assert!(!root.read(cx).settings_tab_is_open());
    });
    assert!(!settings_page_visible(harness.visual));
    harness.visual.update(|window, _| window.remove_window());
}
