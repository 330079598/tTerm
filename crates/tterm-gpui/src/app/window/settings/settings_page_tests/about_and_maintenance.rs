//! The General page's Maintenance rows over the live settings route.
//!
//! The search entries, the About dialog and the Clear Session confirmation all
//! cross the boundary between the settings page and the window that mounts it,
//! so these scenarios drive the real sidebar, the live search and the window's
//! own overlays instead of calling the editor directly.

use super::*;
use crate::about_dialog::{DIALOG_ID as ABOUT_DIALOG_ID, OVERLAY_ID as ABOUT_OVERLAY_ID};
use crate::settings::general::maintenance::{
    CONFIRM_DIALOG_ID, SECTION_ID as MAINTENANCE_SECTION_ID,
};
use crate::settings::general::{GENERAL_ABOUT_BUTTON_ID, GENERAL_CLEAR_SESSION_BUTTON_ID};
use tterm_core::i18n::translate::TranslationKey;

/// A configuration that starts in English whatever locale the host reports.
fn english_config() -> AppConfig {
    AppConfig {
        language: "en".to_string(),
        ..AppConfig::default()
    }
}

/// A harness tall enough to show the whole General page, because the
/// Maintenance section is its last one.
fn tall_harness<'a>(cx: &'a mut TestAppContext) -> Harness<'a> {
    let harness = harness(cx, english_config());
    harness
        .visual
        .simulate_resize(gpui_kit::size(gpui_kit::px(900.0), gpui_kit::px(2_400.0)));
    harness
}

/// Opens Settings and selects the General tab.
fn open_general(harness: &mut Harness<'_>, root: &Entity<Prototype>) {
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    click(harness.visual, settings_page::SETTINGS_TAB_GENERAL_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(
            root.read(cx).ui.settings_page.read(cx).active_tab(),
            SettingsTab::General
        );
    });
}

/// The translated title of one Maintenance row.
fn maintenance_title(
    harness: &mut Harness<'_>,
    root: &Entity<Prototype>,
    key: TranslationKey,
) -> String {
    harness
        .visual
        .update(|_, cx| root.read(cx).settings_text(cx, key))
}

#[gpui_kit::test]
fn search_opens_each_maintenance_row_and_focuses_its_button(cx: &mut TestAppContext) {
    let mut harness = tall_harness(cx);
    let root = harness.root.clone();
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);

    let cases = [
        ("maintenance", keys::about::SETTINGS_MAINTENANCE, true),
        ("clear session", keys::about::SETTINGS_CLEAR_SESSION, true),
        ("about", keys::about::SETTINGS_ABOUT, false),
    ];
    for (query, key, focuses_clear) in cases {
        click(harness.visual, settings_page::SETTINGS_SEARCH_FIELD_ID);
        type_search(&mut harness, query);
        let title = maintenance_title(&mut harness, &root, key);
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let page = root.read(cx).ui.settings_page.read(cx);
            assert_eq!(
                page.result_titles(cx).first(),
                Some(&title),
                "the {query:?} search should list the maintenance row first"
            );
        });

        press(harness.visual, "enter");
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let page = root.read(cx).ui.settings_page.read(cx);
            assert_eq!(page.active_tab(), SettingsTab::General);
            let general = page.general_setting().read(cx);
            let focus = if focuses_clear {
                general.clear_session_focus()
            } else {
                general.about_focus()
            };
            assert!(
                focus.is_focused(window),
                "the {query:?} result should focus the row's button"
            );
        });
        assert!(
            harness
                .visual
                .debug_bounds(MAINTENANCE_SECTION_ID)
                .is_some(),
            "the {query:?} result should show the Maintenance section"
        );
    }

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn the_about_row_opens_the_window_dialog_and_escape_restores_focus(cx: &mut TestAppContext) {
    let mut harness = tall_harness(cx);
    let root = harness.root.clone();
    open_general(&mut harness, &root);

    // Put the keyboard on the row before opening the dialog, so closing it can
    // be proved to give the keyboard back where it came from.
    let about_focus = harness.visual.update(|_, cx| {
        root.read(cx)
            .ui
            .settings_page
            .read(cx)
            .general_setting()
            .read(cx)
            .about_focus()
            .clone()
    });
    harness
        .visual
        .update(|window, cx| about_focus.focus(window, cx));

    click(harness.visual, GENERAL_ABOUT_BUTTON_ID);
    assert!(
        harness
            .visual
            .update(|_, cx| root.read(cx).ui.about_dialog.read(cx).is_open()),
        "the General page's Open button asks the window for its About dialog"
    );
    assert!(
        harness.visual.debug_bounds(ABOUT_DIALOG_ID).is_some(),
        "the window paints the About dialog over the settings page"
    );
    assert!(
        harness
            .visual
            .debug_bounds("about-dialog-licenses")
            .is_none(),
        "this port deliberately has no third-party license list"
    );

    press(harness.visual, "escape");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(!root.read(cx).ui.about_dialog.read(cx).is_open());
        assert!(
            about_focus.is_focused(window),
            "Escape should give the keyboard back to the row"
        );
        assert!(
            root.read(cx).settings_is_open(),
            "closing About must leave Settings open"
        );
    });
    assert!(harness.visual.debug_bounds(ABOUT_OVERLAY_ID).is_none());

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn escape_dismisses_the_clear_session_confirmation_but_keeps_settings_open(
    cx: &mut TestAppContext,
) {
    let mut harness = tall_harness(cx);
    let root = harness.root.clone();
    open_general(&mut harness, &root);

    click(harness.visual, GENERAL_CLEAR_SESSION_BUTTON_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(
            root.read(cx)
                .ui
                .settings_page
                .read(cx)
                .general_setting()
                .read(cx)
                .confirm_open(),
            "the destructive button asks before it deletes anything"
        );
    });
    assert!(
        harness.visual.debug_bounds(CONFIRM_DIALOG_ID).is_some(),
        "the confirmation is mounted above the page's scroll view"
    );

    press(harness.visual, "escape");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(
            !root
                .read(cx)
                .ui
                .settings_page
                .read(cx)
                .general_setting()
                .read(cx)
                .confirm_open(),
            "the first Escape closes only the confirmation"
        );
    });
    assert!(
        settings_page_visible(harness.visual),
        "the first Escape must leave Settings open"
    );
    assert!(harness.visual.debug_bounds(CONFIRM_DIALOG_ID).is_none());

    press(harness.visual, "escape");
    assert!(
        settings_page_visible(harness.visual),
        "Escape never leaves Settings"
    );
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(
            root.read(cx).settings_is_open(),
            "the next Escape keeps Settings open"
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
