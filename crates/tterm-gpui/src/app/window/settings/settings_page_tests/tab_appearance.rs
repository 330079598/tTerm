//! The Tab Appearance section over the live settings route.
//!
//! Every control saves as it changes, so these scenarios drive the real
//! sidebar, the live search and the shared configuration state, and then read
//! the live tab strip to prove an accepted width repaints the window.

use std::time::{Duration, Instant};

use super::*;
use crate::settings::general::LANGUAGE_ZH_ID;
use crate::settings::tab_appearance::{
    ACTIVE_INDICATOR_SWITCH_ID, AGENT_SECTION_ID, AGENT_WAITING_GROUP_ID, AGENT_WORKING_COLOR_ID,
    AGENT_WORKING_GROUP_ID, ICONS_AGENTS_SWITCH_ID, ICONS_SHELLS_LIST_ID, ICONS_SHOW_SWITCH_ID,
    SECTION_ID, STANDARD_WIDTH_INPUT_ID, STYLE_CARDS_ID, STYLE_FLOATING_ID, STYLE_SECTION_ID,
    TOOLTIP_SECTION_ID, TOOLTIP_SWITCH_ID, WIDTH_ADAPTIVE_ID, WIDTH_STANDARD_ID,
};

/// A configuration that starts in English whatever locale the host reports.
fn english_config() -> AppConfig {
    AppConfig {
        language: "en".to_string(),
        ..AppConfig::default()
    }
}

/// A harness whose window shows the theme section, platform window-blur
/// controls and the whole Tab Appearance section below them, so no click is
/// clipped by the scroll area on macOS, Linux or Windows.
fn tall_harness<'a>(cx: &'a mut TestAppContext) -> Harness<'a> {
    let harness = harness(cx, english_config());
    harness
        .visual
        .simulate_resize(gpui_kit::size(gpui_kit::px(1200.0), gpui_kit::px(5600.0)));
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

/// Opens the route and selects the Appearance tab from the sidebar.
fn open_appearance_tab(harness: &mut Harness<'_>, root: &Entity<Prototype>) {
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    click(harness.visual, settings_page::SETTINGS_TAB_APPEARANCE_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(
            root.read(cx).ui.settings_page.read(cx).active_tab(),
            SettingsTab::Appearance
        );
    });
    assert!(
        harness.visual.debug_bounds(SECTION_ID).is_some(),
        "the tab appearance section should render on its tab"
    );
}

/// The rendered width of the first session tab in the live title bar.
fn live_tab_width(harness: &mut Harness<'_>) -> f32 {
    harness.visual.update(|window, cx| window.render_frame(cx));
    let bounds = harness
        .visual
        .debug_bounds("session-tab-1")
        .expect("the first session tab should be laid out");
    bounds.size.width.as_f32()
}

#[gpui_kit::test]
fn tab_width_changes_repaint_the_live_tab_strip(cx: &mut TestAppContext) {
    let mut harness = tall_harness(cx);
    let root = harness.root.clone();
    open_appearance_tab(&mut harness, &root);

    click(harness.visual, WIDTH_STANDARD_ID);
    wait_for_config(&mut harness, "the saved standard width mode", |config| {
        config.tab_width_mode == "standard"
    });
    assert_eq!(
        live_tab_width(&mut harness),
        120.0,
        "the saved standard width should size the live tab"
    );

    click(harness.visual, STANDARD_WIDTH_INPUT_ID);
    replace_focused_text(&mut harness, "160");
    press(harness.visual, "enter");
    wait_for_config(&mut harness, "the saved standard width", |config| {
        config.tab_standard_width == 160
    });
    assert_eq!(
        live_tab_width(&mut harness),
        160.0,
        "the accepted width should resize the live tab without a restart"
    );

    click(harness.visual, WIDTH_ADAPTIVE_ID);
    wait_for_config(&mut harness, "the saved adaptive width mode", |config| {
        config.tab_width_mode == "adaptive"
    });

    harness.visual.update(|window, _| window.remove_window());
}

#[cfg(not(target_os = "macos"))]
#[gpui_kit::test]
fn first_tab_aligns_with_the_left_pane_in_both_window_styles(cx: &mut TestAppContext) {
    for style in ["classic", "islands"] {
        let harness = harness(
            cx,
            AppConfig {
                ui_style: style.into(),
                ..english_config()
            },
        );
        harness.visual.update(|window, cx| window.render_frame(cx));
        let tab = harness
            .visual
            .debug_bounds("session-tab-1")
            .expect("first session tab");
        let pane = harness
            .visual
            .debug_bounds("workspace-pane-1")
            .expect("first pane");
        assert_eq!(tab.origin.x, pane.origin.x, "{style} layout");
        harness.visual.update(|window, _| window.remove_window());
    }
}

/// macOS reserves the traffic lights in the title bar, so the strip must not
/// add a second inset in front of the first tab.
#[cfg(target_os = "macos")]
#[gpui_kit::test]
fn first_tab_starts_flush_with_the_macos_traffic_light_inset(cx: &mut TestAppContext) {
    for style in ["classic", "islands"] {
        let harness = harness(
            cx,
            AppConfig {
                ui_style: style.into(),
                ..english_config()
            },
        );
        harness.visual.update(|window, cx| window.render_frame(cx));
        let tab = harness
            .visual
            .debug_bounds("session-tab-1")
            .expect("first session tab");
        assert_eq!(
            tab.origin.x,
            px(crate::app_window::chrome::titlebar::TRAFFIC_LIGHT_INSET),
            "{style} layout"
        );
        harness.visual.update(|window, _| window.remove_window());
    }
}

#[gpui_kit::test]
fn toggling_tab_icons_persists_through_the_appearance_page(cx: &mut TestAppContext) {
    let mut harness = tall_harness(cx);
    let root = harness.root.clone();
    open_appearance_tab(&mut harness, &root);

    click(harness.visual, ICONS_SHOW_SWITCH_ID);
    wait_for_config(&mut harness, "the hidden tab icons", |config| {
        !config.tab_icons.enabled
    });

    click(harness.visual, ICONS_SHOW_SWITCH_ID);
    wait_for_config(&mut harness, "the shown tab icons", |config| {
        config.tab_icons.enabled
    });

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn search_finds_tab_appearance_settings_in_english_and_chinese(cx: &mut TestAppContext) {
    let mut harness = tall_harness(cx);
    let root = harness.root.clone();
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);

    click(harness.visual, settings_page::SETTINGS_SEARCH_FIELD_ID);
    type_search(&mut harness, "Tab width");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(
            root.read(cx)
                .ui
                .settings_page
                .read(cx)
                .result_titles(cx)
                .first()
                .map(String::as_str),
            Some("Tab width")
        );
    });
    press(harness.visual, "enter");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert_eq!(page.search_query(), "");
        assert_eq!(page.active_tab(), SettingsTab::Appearance);
    });
    assert!(
        harness.visual.debug_bounds(SECTION_ID).is_some(),
        "the English result should open the tab appearance section"
    );

    click(harness.visual, settings_page::SETTINGS_TAB_GENERAL_ID);
    click(harness.visual, LANGUAGE_ZH_ID);
    wait_for_config(&mut harness, "the saved Chinese language", |config| {
        config.language == "zh"
    });

    click(harness.visual, settings_page::SETTINGS_SEARCH_FIELD_ID);
    type_search(&mut harness, "标签页图标");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(
            root.read(cx)
                .ui
                .settings_page
                .read(cx)
                .result_titles(cx)
                .first()
                .map(String::as_str),
            Some("标签页图标")
        );
    });
    press(harness.visual, "enter");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(
            root.read(cx).ui.settings_page.read(cx).active_tab(),
            SettingsTab::Appearance
        );
    });
    assert!(
        harness.visual.debug_bounds(SECTION_ID).is_some(),
        "the Chinese result should open the tab appearance section"
    );

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn toggling_the_agent_logo_switch_persists_through_the_appearance_page(cx: &mut TestAppContext) {
    let mut harness = tall_harness(cx);
    let root = harness.root.clone();
    open_appearance_tab(&mut harness, &root);

    click(harness.visual, ICONS_AGENTS_SWITCH_ID);
    wait_for_config(&mut harness, "the hidden agent logos", |config| {
        !config.tab_icons.agents
    });

    click(harness.visual, ICONS_AGENTS_SWITCH_ID);
    wait_for_config(&mut harness, "the shown agent logos", |config| {
        config.tab_icons.agents
    });

    harness.visual.update(|window, _| window.remove_window());
}

/// Whether the element an id names holds the keyboard focus.
fn element_focused(harness: &mut Harness<'_>, id: impl Into<gpui_kit::ElementId>) -> bool {
    let id = id.into();
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        window
            .try_find(id)
            .and_then(|element| element.focused())
            .unwrap_or(false)
    })
}

#[gpui_kit::test]
fn search_finds_and_focuses_the_hover_tooltip_switch(cx: &mut TestAppContext) {
    let mut harness = tall_harness(cx);
    let root = harness.root.clone();
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);

    for query in ["Tab tooltip", "Show tooltip on hover"] {
        click(harness.visual, settings_page::SETTINGS_SEARCH_FIELD_ID);
        type_search(&mut harness, query);
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            assert_eq!(
                root.read(cx)
                    .ui
                    .settings_page
                    .read(cx)
                    .result_titles(cx)
                    .first()
                    .map(String::as_str),
                Some(query),
                "{query} must be the first result"
            );
        });
        press(harness.visual, "enter");
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let page = root.read(cx).ui.settings_page.read(cx);
            assert_eq!(page.search_query(), "");
            assert_eq!(page.active_tab(), SettingsTab::Appearance);
        });
        assert!(
            harness.visual.debug_bounds(TOOLTIP_SECTION_ID).is_some(),
            "{query} must open the group that holds the tooltip switch"
        );
        assert!(
            element_focused(&mut harness, TOOLTIP_SWITCH_ID),
            "{query} must focus the tooltip switch"
        );
    }

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn toggling_active_indicator_repaints_the_live_tab_strip(cx: &mut TestAppContext) {
    let mut harness = tall_harness(cx);
    let root = harness.root.clone();
    let settings_indicator = "settings-page-tab-active-indicator";
    let session_indicator = "session-tab-active-indicator-1";

    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness.visual.debug_bounds(session_indicator).is_some(),
        "the active session tab paints the top bar by default"
    );

    open_appearance_tab(&mut harness, &root);
    assert!(
        harness.visual.debug_bounds(settings_indicator).is_some(),
        "the active settings tab paints the top bar by default"
    );

    click(harness.visual, ACTIVE_INDICATOR_SWITCH_ID);
    wait_for_config(&mut harness, "the hidden active tab indicator", |config| {
        !config.tab_active_indicator
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness.visual.debug_bounds(settings_indicator).is_none(),
        "turning off the switch hides the settings tab's top bar"
    );

    click(harness.visual, "session-tab-1");
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness.visual.debug_bounds(session_indicator).is_none(),
        "turning off the switch hides the active session tab's top bar"
    );

    click(harness.visual, SETTINGS_TAB_ID);
    click(harness.visual, STYLE_FLOATING_ID);
    wait_for_config(&mut harness, "the floating tab style", |config| {
        config.tab_style == "floating"
    });
    click(harness.visual, STYLE_CARDS_ID);
    wait_for_config(&mut harness, "the separate cards tab style", |config| {
        config.tab_style == "cards"
    });
    click(harness.visual, ACTIVE_INDICATOR_SWITCH_ID);
    wait_for_config(
        &mut harness,
        "the restored active tab indicator",
        |config| config.tab_active_indicator,
    );
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness.visual.debug_bounds(settings_indicator).is_some(),
        "turning the switch back on restores the settings tab's top bar"
    );

    click(harness.visual, "session-tab-1");
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness.visual.debug_bounds(session_indicator).is_some(),
        "turning the switch back on restores the session tab's top bar"
    );

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn search_finds_and_focuses_the_active_indicator_switch(cx: &mut TestAppContext) {
    let mut harness = tall_harness(cx);
    let root = harness.root.clone();
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);

    click(harness.visual, settings_page::SETTINGS_SEARCH_FIELD_ID);
    type_search(&mut harness, "Show top bar on active tab");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(
            root.read(cx)
                .ui
                .settings_page
                .read(cx)
                .result_titles(cx)
                .first()
                .map(String::as_str),
            Some("Show top bar on active tab"),
        );
    });
    press(harness.visual, "enter");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert_eq!(page.search_query(), "");
        assert_eq!(page.active_tab(), SettingsTab::Appearance);
    });
    assert!(
        harness.visual.debug_bounds(STYLE_SECTION_ID).is_some(),
        "must open the Tab style group that holds the active indicator switch"
    );
    assert!(
        element_focused(&mut harness, ACTIVE_INDICATOR_SWITCH_ID),
        "must focus the active indicator switch"
    );

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn search_finds_the_icon_and_agent_badge_settings(cx: &mut TestAppContext) {
    let mut harness = tall_harness(cx);
    let root = harness.root.clone();
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);

    for (query, group, section) in [
        ("Icons by shell", ICONS_SHELLS_LIST_ID, SECTION_ID),
        ("AI agent badge", AGENT_WORKING_GROUP_ID, AGENT_SECTION_ID),
        (
            "While waiting for you",
            AGENT_WAITING_GROUP_ID,
            AGENT_SECTION_ID,
        ),
    ] {
        click(harness.visual, settings_page::SETTINGS_SEARCH_FIELD_ID);
        type_search(&mut harness, query);
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            assert_eq!(
                root.read(cx)
                    .ui
                    .settings_page
                    .read(cx)
                    .result_titles(cx)
                    .first()
                    .map(String::as_str),
                Some(query),
                "{query} must be the first result"
            );
        });
        press(harness.visual, "enter");
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let page = root.read(cx).ui.settings_page.read(cx);
            assert_eq!(page.search_query(), "");
            assert_eq!(page.active_tab(), SettingsTab::Appearance);
        });
        assert!(
            harness.visual.debug_bounds(section).is_some(),
            "{query} must open the section that holds it"
        );
        assert!(
            element_focused(&mut harness, group),
            "{query} must focus the group it names"
        );
    }

    harness.visual.update(|window, _| window.remove_window());
}

/// Whether the generated element id is on screen in the last rendered frame.
fn shown(harness: &mut Harness<'_>, id: &str) -> bool {
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        window.try_find(id.to_string()).is_some()
    })
}

/// Clicks a generated element id that has no static debug selector.
fn click_generated(harness: &mut Harness<'_>, id: &str) {
    harness
        .visual
        .update(|window, cx| window.click(id.to_string(), cx));
    harness.visual.update(|window, cx| window.render_frame(cx));
}

#[gpui_kit::test]
fn a_colour_typed_into_the_badge_picker_is_saved(cx: &mut TestAppContext) {
    cx.update(tterm_ui::init);
    let mut harness = tall_harness(cx);
    let root = harness.root.clone();
    open_appearance_tab(&mut harness, &root);

    click_generated(&mut harness, &format!("{AGENT_WORKING_COLOR_ID}-custom"));
    assert!(
        shown(&mut harness, &format!("{AGENT_WORKING_COLOR_ID}-picker")),
        "the custom swatch opens the picker"
    );
    replace_focused_text(&mut harness, "#ff6600");
    press(harness.visual, "enter");
    wait_for_config(&mut harness, "the typed working colour", |config| {
        config.tab_agent_indicator.working_color == "#ff6600"
    });
    assert!(
        !shown(&mut harness, &format!("{AGENT_WORKING_COLOR_ID}-picker")),
        "Enter closes the picker"
    );
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(root.read(cx).settings_is_open());
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn escape_closes_a_focused_hex_popover_without_leaving_the_page(cx: &mut TestAppContext) {
    cx.update(tterm_ui::init);
    let mut harness = tall_harness(cx);
    let root = harness.root.clone();
    open_appearance_tab(&mut harness, &root);

    let custom = format!("{AGENT_WORKING_COLOR_ID}-custom");
    let hex = format!("{AGENT_WORKING_COLOR_ID}-hex");
    click_generated(&mut harness, &custom);
    assert!(
        shown(&mut harness, &hex),
        "the custom swatch opens the hex field"
    );

    // Opening the field focused it, so its own Escape binding closes the
    // popover before the settings route sees the key.
    press(harness.visual, "escape");
    assert!(
        !shown(&mut harness, &hex),
        "the first Escape closes the hex field"
    );
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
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

#[gpui_kit::test]
fn escape_closes_a_blurred_hex_popover_without_leaving_the_page(cx: &mut TestAppContext) {
    cx.update(tterm_ui::init);
    let mut harness = tall_harness(cx);
    let root = harness.root.clone();
    open_appearance_tab(&mut harness, &root);

    let custom = format!("{AGENT_WORKING_COLOR_ID}-custom");
    let hex = format!("{AGENT_WORKING_COLOR_ID}-hex");
    click_generated(&mut harness, &custom);
    assert!(
        shown(&mut harness, &hex),
        "the custom swatch opens the hex field"
    );

    // Move focus off the hex field onto the settings page so the key reaches
    // the page's Escape route instead of the swatch's own binding.
    harness.visual.update(|window, cx| {
        let page = root.read(cx).ui.settings_page.clone();
        page.update(cx, |page, cx| page.focus(window, cx));
        window.render_frame(cx);
    });
    assert!(
        shown(&mut harness, &hex),
        "moving focus off the field keeps the popover open"
    );

    press(harness.visual, "escape");
    assert!(
        !shown(&mut harness, &hex),
        "the page's Escape fallback closes the hex field"
    );
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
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
