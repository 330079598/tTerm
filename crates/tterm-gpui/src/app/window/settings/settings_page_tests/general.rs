//! The General page over the live settings route.
//!
//! Every control on the page saves as it changes, so these scenarios drive the
//! real sidebar, the live search and the shared configuration state instead of
//! calling the editor directly.

use std::time::{Duration, Instant};

use super::*;
use crate::settings::general::{
    CLOSE_TRAY_ID, LANGUAGE_EN_ID, LANGUAGE_ZH_ID, RESTORE_ALL_SWITCH_ID,
    RESTORE_CONTENT_SWITCH_ID, RESUME_AGENTS_SWITCH_ID, SECTION_ID, SFTP_EXTERNAL_AUTO_ID,
    SFTP_PASTE_UPLOAD_SWITCH_ID, SFTP_START_HOME_ID,
};

/// A configuration that starts in English whatever locale the host reports.
fn english_config() -> AppConfig {
    AppConfig {
        language: "en".to_string(),
        ..AppConfig::default()
    }
}

/// A harness whose window is tall enough to show the whole General page, so a
/// click on a lower control is not clipped by the settings scroll area.
fn tall_harness<'a>(cx: &'a mut TestAppContext) -> Harness<'a> {
    let harness = harness(cx, english_config());
    harness
        .visual
        .simulate_resize(gpui_kit::size(gpui_kit::px(800.0), gpui_kit::px(1_800.0)));
    harness
}

/// Waits for a condition that a save publishes, pumping the executor between
/// reads because the write runs off the UI thread.
fn wait_for(harness: &mut Harness<'_>, what: &str, mut done: impl FnMut(&App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if harness.visual.update(|_, cx| done(cx)) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        harness.visual.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Waits for the configuration snapshot to hold a value once nothing is pending.
fn wait_for_config(
    harness: &mut Harness<'_>,
    what: &str,
    mut done: impl FnMut(&AppConfig) -> bool,
) {
    let config = harness.config.clone();
    wait_for(harness, what, move |cx| {
        let state = config.read(cx);
        !state.is_save_pending() && done(state.config())
    });
}

/// Opens the route and selects the General tab from the sidebar.
fn open_general_tab(harness: &mut Harness<'_>, root: &Entity<Prototype>) {
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    click(harness.visual, settings_page::SETTINGS_TAB_GENERAL_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(
            root.read(cx).ui.settings_page.read(cx).active_tab(),
            SettingsTab::General
        );
    });
    assert!(
        harness.visual.debug_bounds(SECTION_ID).is_some(),
        "the general section should render on its tab"
    );
}

fn page_language(root: &Entity<Prototype>, cx: &App) -> Language {
    root.read(cx).ui.locale.read(cx).language()
}

#[gpui_kit::test]
fn the_general_tab_switches_the_language_live_and_back(cx: &mut TestAppContext) {
    let mut harness = tall_harness(cx);
    let root = harness.root.clone();
    open_general_tab(&mut harness, &root);

    click(harness.visual, LANGUAGE_ZH_ID);
    wait_for_config(&mut harness, "the saved Chinese language", |config| {
        config.language == "zh"
    });
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(page_language(&root, cx), Language::Zh);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert_eq!(page.search_placeholder(cx), "搜索设置");
        assert_eq!(
            root.read(cx).settings_text(cx, keys::SETTINGS_TITLE),
            "设置"
        );
        assert_eq!(
            root.read(cx).settings_text(cx, keys::general::SIDEBAR),
            "通用"
        );
    });

    click(harness.visual, LANGUAGE_EN_ID);
    wait_for_config(&mut harness, "the saved English language", |config| {
        config.language == "en"
    });
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(page_language(&root, cx), Language::En);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert_eq!(page.search_placeholder(cx), "Search settings");
        assert_eq!(
            root.read(cx).settings_text(cx, keys::general::SIDEBAR),
            "General"
        );
    });

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn every_general_control_persists_its_value(cx: &mut TestAppContext) {
    let mut harness = tall_harness(cx);
    let root = harness.root.clone();
    let config = harness.config.clone();
    open_general_tab(&mut harness, &root);

    click(harness.visual, SFTP_START_HOME_ID);
    wait_for_config(&mut harness, "the SFTP start directory", |config| {
        config.sftp_start_directory == "home"
    });

    click(harness.visual, SFTP_PASTE_UPLOAD_SWITCH_ID);
    wait_for_config(&mut harness, "the SFTP paste upload switch", |config| {
        config.sftp_paste_upload_enabled
    });

    click(harness.visual, SFTP_EXTERNAL_AUTO_ID);
    wait_for_config(&mut harness, "the external upload mode", |config| {
        config.sftp_external_upload == "auto"
    });

    click(harness.visual, RESTORE_ALL_SWITCH_ID);
    wait_for_config(&mut harness, "the startup restore mode", |config| {
        config.startup_session_restore_mode == "all"
    });

    click(harness.visual, RESTORE_CONTENT_SWITCH_ID);
    wait_for_config(&mut harness, "the restored terminal content", |config| {
        !config.restore_terminal_content
    });

    click(harness.visual, RESUME_AGENTS_SWITCH_ID);
    wait_for_config(&mut harness, "the resumed agent sessions", |config| {
        !config.resume_agent_sessions
    });

    click(harness.visual, CLOSE_TRAY_ID);
    wait_for_config(&mut harness, "the close behavior", |config| {
        config.close_behavior == "tray"
    });

    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let saved = config.read(cx).config();
        assert_eq!(saved.sftp_start_directory, "home");
        assert!(saved.sftp_paste_upload_enabled);
        assert_eq!(saved.sftp_external_upload, "auto");
        assert_eq!(saved.startup_session_restore_mode, "all");
        assert!(!saved.restore_terminal_content);
        assert!(!saved.resume_agent_sessions);
        assert_eq!(saved.close_behavior, "tray");
        assert_eq!(saved.language, "en");
    });

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn search_finds_the_language_entry_in_english_and_chinese(cx: &mut TestAppContext) {
    let mut harness = tall_harness(cx);
    let root = harness.root.clone();
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    harness.visual.update(|_, cx| {
        assert_eq!(
            root.read(cx).ui.settings_page.read(cx).active_tab(),
            SettingsTab::General
        );
    });

    click(harness.visual, settings_page::SETTINGS_SEARCH_FIELD_ID);
    type_search(&mut harness, "language");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert_eq!(
            page.result_titles(cx).first().map(String::as_str),
            Some("Choose Language")
        );
    });
    press(harness.visual, "enter");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert_eq!(page.search_query(), "");
        assert_eq!(page.active_tab(), SettingsTab::General);
    });
    assert!(
        harness.visual.debug_bounds(SECTION_ID).is_some(),
        "the English result should open the general section"
    );

    click(harness.visual, LANGUAGE_ZH_ID);
    wait_for_config(&mut harness, "the saved Chinese language", |config| {
        config.language == "zh"
    });

    // Leaving the page first proves the Chinese result navigates back to it.
    click(harness.visual, settings_page::SETTINGS_TAB_APPEARANCE_ID);
    harness.visual.update(|_, cx| {
        assert_eq!(
            root.read(cx).ui.settings_page.read(cx).active_tab(),
            SettingsTab::Appearance
        );
    });

    click(harness.visual, settings_page::SETTINGS_SEARCH_FIELD_ID);
    type_search(&mut harness, "语言");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert_eq!(
            page.result_titles(cx).first().map(String::as_str),
            Some("选择语言")
        );
    });
    press(harness.visual, "enter");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert_eq!(page.search_query(), "");
        assert_eq!(page.active_tab(), SettingsTab::General);
    });
    assert!(
        harness.visual.debug_bounds(SECTION_ID).is_some(),
        "the Chinese result should open the general section"
    );

    harness.visual.update(|window, _| window.remove_window());
}

/// Types a query, asserts the first result and activates it.
fn search_and_enter(
    harness: &mut Harness<'_>,
    root: &Entity<Prototype>,
    query: &str,
    expected: &str,
) {
    click(harness.visual, settings_page::SETTINGS_SEARCH_FIELD_ID);
    type_search(harness, query);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert_eq!(
            page.result_titles(cx).first().map(String::as_str),
            Some(expected),
            "'{query}' must list '{expected}' first"
        );
    });
    press(harness.visual, "enter");
}

#[gpui_kit::test]
fn search_finds_the_zmodem_and_external_editor_rows_in_english_and_chinese(
    cx: &mut TestAppContext,
) {
    let mut harness = tall_harness(cx);
    let root = harness.root.clone();
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);

    search_and_enter(&mut harness, &root, "zmodem", "ZMODEM");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert_eq!(page.search_query(), "");
        assert_eq!(page.active_tab(), SettingsTab::General);
        let focus = page
            .general_setting()
            .read(cx)
            .zmodem_auto_detect_focus()
            .clone();
        assert!(
            focus.is_focused(window),
            "the ZMODEM result must focus its auto-detect switch"
        );
    });

    search_and_enter(&mut harness, &root, "external editor", "External editor");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert_eq!(page.search_query(), "");
        let focus = page
            .general_setting()
            .read(cx)
            .external_editor_focus()
            .clone();
        assert!(
            focus.is_focused(window),
            "the external editor result must focus its row"
        );
    });

    click(harness.visual, LANGUAGE_ZH_ID);
    wait_for_config(&mut harness, "the saved Chinese language", |config| {
        config.language == "zh"
    });
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert_eq!(page.search_placeholder(cx), "搜索设置");
    });

    search_and_enter(&mut harness, &root, "ZMODEM", "ZMODEM");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert_eq!(page.active_tab(), SettingsTab::General);
        let focus = page
            .general_setting()
            .read(cx)
            .zmodem_auto_detect_focus()
            .clone();
        assert!(focus.is_focused(window));
    });

    search_and_enter(&mut harness, &root, "外部编辑器", "外部编辑器");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert_eq!(page.active_tab(), SettingsTab::General);
        let focus = page
            .general_setting()
            .read(cx)
            .external_editor_focus()
            .clone();
        assert!(focus.is_focused(window));
    });

    harness.visual.update(|window, _| window.remove_window());
}
