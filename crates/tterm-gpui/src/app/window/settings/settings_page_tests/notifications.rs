//! The Notifications page over the live settings route.
//!
//! Every control on the page saves as it changes, so these scenarios drive the
//! real sidebar, the live search and the shared configuration state instead of
//! calling the editor directly. The harness installs backends that touch
//! nothing, so no test reads the machine's notifications or agent configs.

use super::*;
use crate::settings::notification::custom_agent_editor::CUSTOM_AGENT_EDITOR_ID;
use crate::settings::notification::{
    BELL_CARD_ID, ENABLED_SWITCH_ID, EVENTS_CARD_ID, OPEN_TERMINAL_SETTINGS_ID,
    SECTION_ID as NOTIFICATIONS_SECTION_ID,
};

/// A configuration that starts in English whatever locale the host reports.
fn english_config() -> AppConfig {
    AppConfig {
        language: "en".to_string(),
        command_marks: false,
        notify_command_finished: true,
        ..AppConfig::default()
    }
}

/// Waits for a condition that a save publishes.
fn wait_for(harness: &mut Harness<'_>, what: &str, mut done: impl FnMut(&App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if harness.visual.update(|_, cx| done(cx)) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        harness.visual.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Opens the route and selects the Notifications tab from the sidebar.
fn open_notifications_tab(harness: &mut Harness<'_>, root: &Entity<Prototype>) {
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    click(harness.visual, settings_page::SETTINGS_TAB_NOTIFICATIONS_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(
            root.read(cx).ui.settings_page.read(cx).active_tab(),
            SettingsTab::Notifications
        );
    });
    assert!(
        harness
            .visual
            .debug_bounds(NOTIFICATIONS_SECTION_ID)
            .is_some(),
        "the Notifications section should render on its tab"
    );
}

#[gpui_kit::test]
fn the_sidebar_lists_notifications_between_highlight_and_keymap(cx: &mut TestAppContext) {
    let harness = harness(cx, english_config());
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));

    let highlight = page_bounds(harness.visual, settings_page::SETTINGS_TAB_HIGHLIGHT_ID);
    let notifications = page_bounds(harness.visual, settings_page::SETTINGS_TAB_NOTIFICATIONS_ID);
    let keymap = page_bounds(harness.visual, settings_page::SETTINGS_TAB_KEYMAP_ID);
    assert_eq!(
        notifications.origin.y,
        highlight.origin.y + gpui_kit::px(34.0),
        "Notifications follows Highlighting"
    );
    assert_eq!(
        keymap.origin.y,
        notifications.origin.y + gpui_kit::px(34.0),
        "Shortcuts follows Notifications"
    );
}

#[gpui_kit::test]
fn the_notifications_tab_renders_its_cards_and_saves_a_switch(cx: &mut TestAppContext) {
    let mut harness = harness(cx, english_config());
    let root = harness.root.clone();
    open_notifications_tab(&mut harness, &root);
    assert!(harness.visual.debug_bounds(ENABLED_SWITCH_ID).is_some());
    assert!(harness.visual.debug_bounds(EVENTS_CARD_ID).is_some());
    assert!(harness.visual.debug_bounds(BELL_CARD_ID).is_some());

    click(harness.visual, ENABLED_SWITCH_ID);
    let config = harness.config.clone();
    wait_for(&mut harness, "the saved announcement switch", move |cx| {
        let state = config.read(cx);
        !state.is_save_pending() && !state.config().notifications_enabled
    });
    // The page reads the same snapshot the writer published.
    harness.visual.update(|_, cx| {
        let setting = root
            .read(cx)
            .ui
            .settings_page
            .read(cx)
            .notification_setting()
            .clone();
        assert!(!setting.read(cx).values(cx).notifications_enabled);
    });
}

#[gpui_kit::test]
fn search_finds_the_notification_settings(cx: &mut TestAppContext) {
    let mut harness = harness(cx, english_config());
    let root = harness.root.clone();
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);

    type_search(&mut harness, "toasts at once");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert_eq!(page.result_titles(cx), vec!["Toasts at once".to_string()]);
    });

    press(harness.visual, "enter");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(
            root.read(cx).ui.settings_page.read(cx).active_tab(),
            SettingsTab::Notifications
        );
        assert_eq!(root.read(cx).ui.settings_page.read(cx).search_query(), "");
    });
}

#[gpui_kit::test]
fn search_finds_the_system_integration_settings(cx: &mut TestAppContext) {
    if !cfg!(any(target_os = "macos", target_os = "windows")) {
        // The section only exists where the platform offers it.
        return;
    }
    let mut harness = harness(cx, english_config());
    let root = harness.root.clone();
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);

    type_search(&mut harness, "system integration");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert!(
            page.result_titles(cx)
                .contains(&"System integration".to_string()),
            "the General page should list the System integration entry"
        );
    });

    press(harness.visual, "enter");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(
            root.read(cx).ui.settings_page.read(cx).active_tab(),
            SettingsTab::General
        );
    });
}

#[gpui_kit::test]
fn the_open_final_settings_link_switches_to_the_final_tab(cx: &mut TestAppContext) {
    let mut harness = harness(cx, english_config());
    harness
        .visual
        .simulate_resize(gpui_kit::size(gpui_kit::px(800.0), gpui_kit::px(1400.0)));
    let root = harness.root.clone();
    open_notifications_tab(&mut harness, &root);
    assert!(
        harness
            .visual
            .debug_bounds(OPEN_TERMINAL_SETTINGS_ID)
            .is_some(),
        "local shells cannot mark commands in this configuration"
    );

    click(harness.visual, OPEN_TERMINAL_SETTINGS_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(
            root.read(cx).ui.settings_page.read(cx).active_tab(),
            SettingsTab::Terminal
        );
    });
}

#[gpui_kit::test]
fn escape_from_the_notifications_tab_keeps_settings_open_and_close_returns_focus(
    cx: &mut TestAppContext,
) {
    let mut harness = harness(cx, english_config());
    let root = harness.root.clone();
    open_notifications_tab(&mut harness, &root);

    press(harness.visual, "escape");
    assert!(
        settings_page_visible(harness.visual),
        "Escape keeps the notifications tab visible"
    );
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let workspace = root.read(cx);
        assert!(workspace.settings_is_open());
        assert_eq!(
            workspace.ui.settings_page.read(cx).active_tab(),
            SettingsTab::Notifications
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
}

#[gpui_kit::test]
fn escape_closes_the_custom_agent_editor_but_keeps_the_settings_page_open(cx: &mut TestAppContext) {
    let mut harness = harness(cx, english_config());
    let root = harness.root.clone();
    open_notifications_tab(&mut harness, &root);

    harness.visual.update(|window, cx| {
        let setting = root
            .read(cx)
            .ui
            .settings_page
            .read(cx)
            .notification_setting()
            .clone();
        setting.update(cx, |setting, cx| setting.open_add_custom_agent(window, cx));
        window.render_frame(cx);
        assert!(
            setting.read(cx).custom_agent_editor().is_some(),
            "opening the Add custom agent flow mounts its inline editor"
        );
        assert!(root.read(cx).settings_is_open());
    });
    assert!(
        harness
            .visual
            .debug_bounds(CUSTOM_AGENT_EDITOR_ID)
            .is_some(),
        "the custom agent editor should be laid out"
    );

    press(harness.visual, "escape");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert!(
            page.notification_setting()
                .read(cx)
                .custom_agent_editor()
                .is_none(),
            "the first Escape closes the custom agent editor"
        );
        assert!(
            root.read(cx).settings_is_open(),
            "the first Escape keeps the settings page open"
        );
    });
    assert!(settings_page_visible(harness.visual));
    assert!(
        harness
            .visual
            .debug_bounds(CUSTOM_AGENT_EDITOR_ID)
            .is_none(),
        "the custom agent editor should no longer be laid out"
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
            "Escape never leaves the settings page"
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
