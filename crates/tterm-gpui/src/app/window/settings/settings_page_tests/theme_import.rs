//! Route tests for the Appearance page's theme import modal.
//!
//! The dialog is the reference importer: a pasted or picked theme file is
//! parsed live, previewed, and every scheme is saved in one batch. These tests
//! drive it through the page, the same way a user does.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui_kit::ClipboardItem;

use super::*;
use crate::settings::theme::cards::IMPORT_ID as THEME_IMPORT_OPEN_ID;
use crate::settings::theme::import_dialog::{
    IMPORT_CANCEL_ID, IMPORT_CHOOSE_FILE_ID, IMPORT_CONFIRM_ID, IMPORT_DIALOG_ID, IMPORT_ERROR_ID,
    IMPORT_FILE_NAME_ID, IMPORT_NAME_ID, IMPORT_ROW_PREFIX, IMPORT_TEXT_ID,
};
use tterm_core::theme::types::CustomTheme;

const GHOSTTY: &str = "\
palette = 0=#000000\n\
palette = 1=#cd3131\n\
palette = 2=#0dbc79\n\
palette = 3=#e5e510\n\
palette = 4=#2472c8\n\
palette = 5=#bc3fbc\n\
palette = 6=#11a8cd\n\
palette = 7=#e5e5e5\n\
palette = 8=#666666\n\
palette = 9=#f14c4c\n\
palette = 10=#23d18b\n\
palette = 11=#f5f543\n\
palette = 12=#3b8eea\n\
palette = 13=#d670d6\n\
palette = 14=#29b8db\n\
palette = 15=#ffffff\n\
background = #1e1e1e\n\
foreground = #cccccc";

const WINDOWS_SETTINGS: &str = r##"{
  // Comments and trailing commas are allowed here.
  "profiles": { "defaults": { "font": { "face": "Cascadia // Code" } } },
  "schemes": [
    {"name":"One","background":"#1E1E1E","foreground":"#CCCCCC","cursorColor":"#AEAFAD","black":"#000000","brightBlack":"#666666","red":"#cd3131","brightRed":"#f14c4c","green":"#0dbc79","brightGreen":"#23d18b","yellow":"#e5e510","brightYellow":"#f5f543","blue":"#2472c8","brightBlue":"#3b8eea","purple":"#bc3fbc","brightPurple":"#d670d6","cyan":"#11a8cd","brightCyan":"#29b8db","white":"#e5e5e5","brightWhite":"#ffffff"},
    { "name": "Broken", "background": "#000000" },
    {"name":"Two","background":"#1E1E1E","foreground":"#CCCCCC","cursorColor":"#AEAFAD","black":"#000000","brightBlack":"#666666","red":"#cd3131","brightRed":"#f14c4c","green":"#0dbc79","brightGreen":"#23d18b","yellow":"#e5e510","brightYellow":"#f5f543","blue":"#2472c8","brightBlue":"#3b8eea","purple":"#bc3fbc","brightPurple":"#d670d6","cyan":"#11a8cd","brightCyan":"#29b8db","white":"#e5e5e5","brightWhite":"#ffffff"},
  ],
}"##;

fn bounds(
    visual: &mut VisualTestContext,
    id: String,
) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
    // The debug-selector lookup requires a `'static` id; leaking one test
    // string per assertion keeps generated row ids usable.
    let id: &'static str = Box::leak(id.into_boxed_str());
    visual.debug_bounds(id)
}

fn open_appearance(harness: &mut Harness<'_>) {
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    click(harness.visual, settings_page::SETTINGS_TAB_APPEARANCE_ID);
}

fn dialog_visible(harness: &mut Harness<'_>) -> bool {
    harness.visual.update(|window, cx| window.render_frame(cx));
    harness.visual.debug_bounds(IMPORT_DIALOG_ID).is_some()
}

fn import_open(harness: &mut Harness<'_>, root: &Entity<Prototype>) -> bool {
    harness.visual.update(|_, cx| {
        root.read(cx)
            .ui
            .settings_page
            .read(cx)
            .theme_import_open(cx)
    })
}

fn paste(harness: &mut Harness<'_>, text: &str) {
    harness.visual.update(|_, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
    });
    press(harness.visual, &format!("{}-v", modifier()));
}

fn wait_dialog(
    visual: &mut VisualTestContext,
    what: &str,
    mut check: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        visual.update(|window, cx| window.render_frame(cx));
        if check(visual) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        visual.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn wait_custom_idle(harness: &mut Harness<'_>, config: &Entity<ConfigState>) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let idle = harness
            .visual
            .update(|_, cx| !config.read(cx).is_custom_themes_pending());
        if idle {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the custom theme store"
        );
        harness.visual.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn wait_save_idle(harness: &mut Harness<'_>, config: &Entity<ConfigState>) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let idle = harness
            .visual
            .update(|_, cx| !config.read(cx).is_save_pending());
        if idle {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the theme save"
        );
        harness.visual.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[gpui_kit::test]
fn a_pasted_ghostty_theme_is_named_saved_applied_and_closes_the_modal(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    let config = harness.config.clone();
    open_appearance(&mut harness);

    click(harness.visual, THEME_IMPORT_OPEN_ID);
    assert!(dialog_visible(&mut harness), "Import theme opens the modal");
    assert!(
        bounds(harness.visual, IMPORT_TEXT_ID.to_string()).is_some(),
        "the dialog shows its paste field"
    );

    paste(&mut harness, GHOSTTY);
    let dialog = harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let page = root.read(cx).ui.settings_page.read(cx);
        page.theme_import(cx).expect("the import dialog is open")
    });
    harness.visual.update(|_, cx| {
        let dialog = dialog.read(cx);
        assert_eq!(dialog.scheme_names(), vec!["Imported theme".to_string()]);
        assert!(dialog.can_import(), "a valid single scheme enables Import");
    });
    assert!(
        bounds(harness.visual, IMPORT_NAME_ID.to_string()).is_some(),
        "a single-scheme file offers the Name field"
    );

    click(harness.visual, IMPORT_NAME_ID);
    replace_focused_text(&mut harness, "Mine");
    harness.visual.update(|_, cx| {
        assert!(
            dialog.read(cx).can_import(),
            "a non-blank name enables Import"
        );
    });

    click(harness.visual, IMPORT_CONFIRM_ID);
    wait_custom_idle(&mut harness, &config);
    wait_save_idle(&mut harness, &config);

    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(
            !root
                .read(cx)
                .ui
                .settings_page
                .read(cx)
                .theme_import_open(cx),
            "the import closes the modal"
        );
        let created = custom_by_name_in(config.read(cx).custom_themes(), "Mine")
            .expect("the pasted theme is saved");
        assert_eq!(
            created.description.as_str(),
            Some("Imported from Ghostty"),
            "the description names the format"
        );
        assert_eq!(created.terminal.background, "#1e1e1e");
        assert_eq!(config.read(cx).config().theme, created.id);
        assert_eq!(
            root.read(cx).ui.theme.colors.background,
            crate::settings::theme::palette_preview::hsl_color(&created.colors.background),
            "the window repaints with the imported theme"
        );
        assert!(
            root.read(cx)
                .ui
                .settings_page
                .read(cx)
                .theme_focus(cx)
                .is_focused(window),
            "closing gives the keyboard back to the page"
        );
    });
    wait_until("the imported toast", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            root.read(cx)
                .ui
                .toast_center
                .read(cx)
                .titles()
                .iter()
                .any(|title| title.contains("Imported 1 theme"))
        })
    });
    let created = harness
        .visual
        .update(|_, cx| config.read(cx).custom_themes()[0].id.clone());
    assert!(
        bounds(harness.visual, format!("settings-theme-custom-{created}")).is_some(),
        "the imported theme is listed in Custom Themes"
    );

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn a_multi_scheme_windows_file_selection_previews_and_imports_every_scheme(
    cx: &mut TestAppContext,
) {
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    let config = harness.config.clone();
    open_appearance(&mut harness);

    click(harness.visual, THEME_IMPORT_OPEN_ID);
    assert!(dialog_visible(&mut harness));
    paste(&mut harness, WINDOWS_SETTINGS);

    let dialog = harness.visual.update(|window, cx| {
        window.render_frame(cx);
        root.read(cx)
            .ui
            .settings_page
            .read(cx)
            .theme_import(cx)
            .expect("the import dialog is open")
    });
    harness.visual.update(|_, cx| {
        let dialog = dialog.read(cx);
        assert_eq!(
            dialog.scheme_names(),
            vec!["One".to_string(), "Two".to_string()],
            "the broken entry is skipped, like the reference importer"
        );
        assert_eq!(dialog.previewed_name().as_deref(), Some("One"));
    });
    assert!(
        bounds(harness.visual, format!("{IMPORT_ROW_PREFIX}0")).is_some(),
        "every scheme has a selectable row"
    );
    assert!(
        bounds(harness.visual, IMPORT_NAME_ID.to_string()).is_none(),
        "a multi-scheme file shows no single Name field"
    );

    click_id(harness.visual, &format!("{IMPORT_ROW_PREFIX}1"));
    harness.visual.update(|_, cx| {
        assert_eq!(
            dialog.read(cx).previewed_name().as_deref(),
            Some("Two"),
            "clicking a row previews that scheme"
        );
    });

    click(harness.visual, IMPORT_CONFIRM_ID);
    wait_custom_idle(&mut harness, &config);
    wait_save_idle(&mut harness, &config);

    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(
            !root
                .read(cx)
                .ui
                .settings_page
                .read(cx)
                .theme_import_open(cx),
            "the import closes the modal"
        );
        let saved = config.read(cx).custom_themes();
        assert_eq!(saved.len(), 2, "both schemes are saved in one batch");
        assert_eq!(saved[0].name, "One");
        assert_eq!(saved[1].name, "Two");
        assert_eq!(
            saved[0].description.as_str(),
            Some("Imported from Windows Terminal")
        );
        assert_eq!(
            config.read(cx).config().theme,
            saved[0].id,
            "the first imported theme is applied"
        );
    });
    wait_until("the imported toast", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            root.read(cx)
                .ui
                .toast_center
                .read(cx)
                .titles()
                .iter()
                .any(|title| title.contains("Imported 2 themes"))
        })
    });
    let ids = harness
        .visual
        .update(|_, cx| config.read(cx).custom_themes().to_vec());
    for theme in ids {
        assert!(
            bounds(
                harness.visual,
                format!("settings-theme-custom-{}", theme.id)
            )
            .is_some(),
            "{} is listed in Custom Themes",
            theme.name
        );
    }

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn invalid_pasted_text_shows_the_error_and_keeps_import_disabled(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    let config = harness.config.clone();
    open_appearance(&mut harness);

    click(harness.visual, THEME_IMPORT_OPEN_ID);
    assert!(dialog_visible(&mut harness));
    paste(&mut harness, "hello world");

    let dialog = harness.visual.update(|window, cx| {
        window.render_frame(cx);
        root.read(cx)
            .ui
            .settings_page
            .read(cx)
            .theme_import(cx)
            .expect("the import dialog is open")
    });
    harness.visual.update(|_, cx| {
        assert!(
            !dialog.read(cx).can_import(),
            "unreadable text keeps Import disabled"
        );
    });
    assert!(
        bounds(harness.visual, IMPORT_ERROR_ID.to_string()).is_some(),
        "the reference error banner is shown"
    );

    click(harness.visual, IMPORT_CONFIRM_ID);
    let saved = harness
        .visual
        .update(|_, cx| config.read(cx).custom_themes().is_empty());
    assert!(saved, "a disabled Import writes nothing");

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn escape_and_cancel_close_the_import_without_saving(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    let config = harness.config.clone();
    open_appearance(&mut harness);

    click(harness.visual, THEME_IMPORT_OPEN_ID);
    assert!(dialog_visible(&mut harness));
    paste(&mut harness, GHOSTTY);
    harness.visual.update(|_, cx| {
        assert!(
            config.read(cx).custom_themes().is_empty(),
            "parsing writes nothing"
        );
    });
    press(harness.visual, "escape");
    assert!(!dialog_visible(&mut harness), "Escape closes the import");
    assert!(!import_open(&mut harness, &root));
    harness.visual.update(|_, cx| {
        assert!(
            config.read(cx).custom_themes().is_empty(),
            "Escape writes nothing"
        );
    });

    click(harness.visual, THEME_IMPORT_OPEN_ID);
    assert!(dialog_visible(&mut harness));
    paste(&mut harness, GHOSTTY);
    click(harness.visual, IMPORT_CANCEL_ID);
    assert!(!dialog_visible(&mut harness), "Cancel closes the import");
    harness.visual.update(|_, cx| {
        assert!(
            config.read(cx).custom_themes().is_empty(),
            "Cancel writes nothing"
        );
    });

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn a_dark_import_is_stored_in_the_dark_slot_while_following_the_system(cx: &mut TestAppContext) {
    let mut harness = harness(
        cx,
        AppConfig {
            theme_follow_system: true,
            ..AppConfig::default()
        },
    );
    let root = harness.root.clone();
    let config = harness.config.clone();
    open_appearance(&mut harness);

    click(harness.visual, THEME_IMPORT_OPEN_ID);
    paste(&mut harness, GHOSTTY);
    click(harness.visual, IMPORT_CONFIRM_ID);
    wait_custom_idle(&mut harness, &config);
    wait_save_idle(&mut harness, &config);

    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let saved = config.read(cx).config();
        let created = config
            .read(cx)
            .custom_themes()
            .first()
            .cloned()
            .expect("the theme is saved");
        assert!(saved.theme_follow_system, "Following stays on");
        assert_eq!(
            saved.theme_dark, created.id,
            "a dark theme is stored in the dark slot"
        );
        assert_eq!(
            saved.theme_light,
            AppConfig::default().theme_light,
            "the light slot is untouched"
        );
        assert_eq!(
            root.read(cx)
                .ui
                .settings_page
                .read(cx)
                .theme_setting_entity()
                .read(cx)
                .draft()
                .theme_dark,
            created.id
        );
    });

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn the_file_picker_loads_a_theme_explains_a_cancel_and_reports_a_bad_file(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    let directory = tempfile::tempdir().expect("a temporary directory");
    let theme = directory.path().join("Picked Ghostty");
    std::fs::write(&theme, GHOSTTY).expect("the fixture is written");
    open_appearance(&mut harness);

    click(harness.visual, THEME_IMPORT_OPEN_ID);
    click(harness.visual, IMPORT_CHOOSE_FILE_ID);
    assert!(
        harness.visual.did_prompt_for_paths(),
        "Choose file opens the platform picker"
    );
    harness.visual.simulate_path_prompt_response(|options| {
        assert!(options.files, "a theme is a file");
        assert!(!options.directories, "a theme is not a directory");
        assert!(!options.multiple, "one import reads one file");
        None
    });
    wait_dialog(harness.visual, "the cancelled pick", |visual| {
        let dialog =
            visual.update(|_, cx| root.read(cx).ui.settings_page.read(cx).theme_import(cx));
        dialog.is_none_or(|dialog| visual.update(|_, cx| !dialog.read(cx).is_picking()))
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        bounds(harness.visual, IMPORT_FILE_NAME_ID.to_string()).is_none(),
        "a cancelled pick leaves the field blank"
    );
    assert!(
        dialog_visible(&mut harness),
        "a cancelled pick keeps the modal"
    );

    click(harness.visual, IMPORT_CHOOSE_FILE_ID);
    harness
        .visual
        .simulate_path_prompt_response(|_| Some(vec![theme.clone()]));
    wait_dialog(harness.visual, "the picked theme", |visual| {
        let dialog =
            visual.update(|_, cx| root.read(cx).ui.settings_page.read(cx).theme_import(cx));
        dialog.is_some_and(|dialog| {
            visual.update(|_, cx| dialog.read(cx).picked_file_name() == Some("Picked Ghostty"))
        })
    });
    let dialog = harness
        .visual
        .update(|_, cx| root.read(cx).ui.settings_page.read(cx).theme_import(cx))
        .expect("the import dialog is open");
    harness.visual.update(|_, cx| {
        let dialog = dialog.read(cx);
        assert_eq!(dialog.scheme_names(), vec!["Picked Ghostty".to_string()]);
        assert!(dialog.can_import(), "the picked theme enables Import");
    });
    assert!(
        bounds(harness.visual, IMPORT_FILE_NAME_ID.to_string()).is_some(),
        "the picked file's name is shown"
    );

    let missing: PathBuf = directory.path().join("gone.json");
    click(harness.visual, IMPORT_CHOOSE_FILE_ID);
    harness
        .visual
        .simulate_path_prompt_response(|_| Some(vec![missing]));
    wait_dialog(harness.visual, "the unreadable file error", |visual| {
        visual.debug_bounds(IMPORT_ERROR_ID).is_some()
    });

    harness.visual.update(|window, _| window.remove_window());
}

/// Finds one saved theme by name in a borrow the caller already holds.
fn custom_by_name_in<'a>(themes: &'a [CustomTheme], name: &str) -> Option<&'a CustomTheme> {
    themes.iter().find(|theme| theme.name == name)
}
