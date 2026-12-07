//! Route tests for the Appearance page's theme cards, gallery and dialogs.

use super::*;
use crate::theme_setting::cards::{
    CUSTOM_DELETE_PREFIX, CUSTOM_DUPLICATE_PREFIX, CUSTOM_EDIT_PREFIX, CUSTOM_SECTION_ID,
    LIBRARY_CARDS_ID, LIBRARY_STAR_PREFIX, PRESET_RESTORE_PREFIX, PRESETS_TOGGLE_ID,
};
use crate::theme_setting::dialogs::{
    DELETE_CANCEL_ID, DELETE_CONFIRM_ID, DELETE_DIALOG_ID, DUPLICATE_CONFIRM_ID,
    DUPLICATE_DIALOG_ID, DUPLICATE_ERROR_ID,
};
use crate::theme_setting::library::{
    LIBRARY_ALL_ID, LIBRARY_CANCEL_ID, LIBRARY_COPY_ID, LIBRARY_EMPTY_ID, LIBRARY_FAVORITES_ID,
    LIBRARY_OPEN_ID, LIBRARY_ROW_STAR_PREFIX, LIBRARY_SOURCE_ID, row_id,
};
use crate::theme_setting::library_detail::{LIBRARY_DETAIL_STAR_ID, LIBRARY_PREVIEW_ID};
use crate::theme_setting::slot_select::{DARK_SLOT_ID, LIGHT_SLOT_ID};
use crate::theme_setting::{PRESETS, ThemeSettingEvent, ThemeSlot, option_id};
use tterm_core::config::theme_file::ThemeSettings;
use tterm_core::theme::catalog::load_theme_catalog;
use tterm_core::theme::types::CatalogTheme;
use tterm_core::theme::utils::create_custom_theme_from_preset;
use tterm_core::themes::service::CustomThemeUpdates;
use tterm_terminal::theme::OptionalText;

fn bounds(
    visual: &mut VisualTestContext,
    id: String,
) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
    // The debug-selector lookup requires a `'static` id; leaking one test
    // string per assertion keeps generated card ids usable.
    let id: &'static str = Box::leak(id.into_boxed_str());
    visual.debug_bounds(id)
}

fn open_appearance(harness: &mut Harness<'_>) {
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    click(harness.visual, settings_page::SETTINGS_TAB_APPEARANCE_ID);
}

fn catalog_theme(dark: bool) -> &'static CatalogTheme {
    load_theme_catalog()
        .expect("the bundled theme library")
        .iter()
        .find(|theme| theme.is_dark() == dark)
        .expect("the requested tone exists")
}

fn wait_for(harness: &mut Harness<'_>, what: &str, mut condition: impl FnMut(&App) -> bool) {
    wait_until(what, || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            condition(cx)
        })
    });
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
    wait_until("the config save", || {
        harness.visual.run_until_parked();
        harness
            .visual
            .update(|_, cx| !config.read(cx).is_save_pending())
    });
}

fn create_custom(harness: &mut Harness<'_>, name: &str) -> tterm_core::theme::types::CustomTheme {
    let config = harness.config.clone();
    let planned = create_custom_theme_from_preset("light", name, Some("Mine"), 1);
    harness.visual.update(|_, cx| {
        drop(config.update(cx, |state, cx| {
            state.create_custom_themes(vec![planned], cx)
        }));
    });
    wait_custom_idle(harness, &config);
    harness
        .visual
        .update(|_, cx| config.read(cx).custom_themes().last().cloned())
        .expect("the created theme")
}

fn activate(harness: &mut Harness<'_>, theme_id: &str) {
    let config = harness.config.clone();
    harness.visual.update(|_, cx| {
        drop(config.update(cx, |state, cx| {
            state.save_theme_settings(
                ThemeSettings {
                    theme: theme_id.to_string(),
                    follow_system: false,
                    theme_light: "light".to_string(),
                    theme_dark: "default".to_string(),
                },
                cx,
            )
        }));
    });
    wait_save_idle(harness, &config);
}

fn star(harness: &mut Harness<'_>, theme_id: &str) {
    let config = harness.config.clone();
    harness.visual.update(|_, cx| {
        drop(config.update(cx, |state, cx| {
            state.save_favorite_themes(vec![theme_id.to_string()], cx)
        }));
    });
    wait_save_idle(harness, &config);
}

#[gpui_kit::test]
fn the_follow_system_slots_list_their_tone_and_report_an_inactive_save(cx: &mut TestAppContext) {
    let config = AppConfig {
        theme_follow_system: true,
        theme_light: "light".to_string(),
        theme_dark: "default".to_string(),
        ..AppConfig::default()
    };
    let mut harness = harness(cx, config);
    let root = harness.root.clone();
    let synced = harness.config.clone();
    open_appearance(&mut harness);
    harness.visual.update(|window, cx| window.render_frame(cx));

    assert!(harness.visual.debug_bounds(LIGHT_SLOT_ID).is_some());
    assert!(harness.visual.debug_bounds(DARK_SLOT_ID).is_some());
    let setting = harness.visual.update(|_, cx| {
        root.read(cx)
            .ui
            .settings_page
            .read(cx)
            .theme_setting_entity()
    });
    let index = harness.visual.update(|_, cx| {
        let choices = setting.read(cx).slot_choices();
        assert!(
            choices.light.iter().any(|option| option.id == "light"),
            "the light slot lists the light preset"
        );
        assert!(
            !choices.light.iter().any(|option| option.id == "ocean"),
            "the light slot does not list a dark preset"
        );
        assert!(
            choices.dark.iter().any(|option| option.id == "default"),
            "the dark slot lists the default preset"
        );
        let saved = choices
            .dark
            .iter()
            .position(|option| option.id == "default");
        assert_eq!(setting.read(cx).slot_selected(ThemeSlot::Dark, cx), saved);
        choices
            .dark
            .iter()
            .position(|option| option.id == "ocean")
            .expect("ocean is a dark preset")
    });

    harness.visual.update(|_, cx| {
        setting.update(cx, |this, cx| {
            this.choose_slot_for_test(ThemeSlot::Dark, index, cx)
        });
    });
    wait_save_idle(&mut harness, &synced);

    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let saved = synced.read(cx).config();
        assert!(saved.theme_follow_system, "Following stays on");
        assert_eq!(saved.theme_dark, "ocean", "the dark slot changed");
        assert_eq!(saved.theme_light, "light", "the light slot is untouched");
        assert_eq!(saved.theme, "default", "the single slot is untouched");
        assert_eq!(
            setting.read(cx).slot_selected(ThemeSlot::Dark, cx),
            Some(index),
            "the dropdown keeps the chosen row"
        );
    });
    wait_until("the inactive-slot toast", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            root.read(cx)
                .ui
                .toast_center
                .read(cx)
                .titles()
                .iter()
                .any(|title| title.contains("dark mode theme"))
        })
    });

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn preset_cards_collapse_expand_and_restore_an_override(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    let config = harness.config.clone();
    open_appearance(&mut harness);
    harness.visual.update(|window, cx| window.render_frame(cx));

    for id in PRESETS {
        assert!(
            bounds(harness.visual, option_id(ThemeSlot::Single, id)).is_some(),
            "{id} should have one card before collapsing"
        );
    }
    let setting = harness.visual.update(|_, cx| {
        root.read(cx)
            .ui
            .settings_page
            .read(cx)
            .theme_setting_entity()
    });

    click(harness.visual, PRESETS_TOGGLE_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    harness.visual.update(|_, cx| {
        assert!(!setting.read(cx).show_all_presets());
        assert_eq!(
            setting.read(cx).visible_preset_ids(cx),
            vec!["default", "light"]
        );
    });
    assert!(bounds(harness.visual, option_id(ThemeSlot::Single, "default")).is_some());
    assert!(bounds(harness.visual, option_id(ThemeSlot::Single, "light")).is_some());
    assert!(
        bounds(harness.visual, option_id(ThemeSlot::Single, "ocean")).is_none(),
        "the collapsed list hides the inactive presets"
    );

    click(harness.visual, PRESETS_TOGGLE_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    harness.visual.update(|_, cx| {
        assert!(setting.read(cx).show_all_presets());
        assert_eq!(setting.read(cx).visible_preset_ids(cx).len(), PRESETS.len());
    });
    assert!(bounds(harness.visual, option_id(ThemeSlot::Single, "ocean")).is_some());

    harness.visual.update(|_, cx| {
        drop(config.update(cx, |state, cx| {
            state.update_custom_theme(
                "ocean".to_string(),
                CustomThemeUpdates {
                    name: Some("Ocean Override".to_string()),
                    description: Some(OptionalText::Value("Mine".to_string())),
                    ..CustomThemeUpdates::default()
                },
                cx,
            )
        }));
    });
    wait_custom_idle(&mut harness, &config);
    harness.visual.update(|window, cx| window.render_frame(cx));
    harness.visual.update(|_, cx| {
        assert_eq!(config.read(cx).preset_overrides().len(), 1);
    });
    let restore = format!("{PRESET_RESTORE_PREFIX}ocean");
    assert!(
        bounds(harness.visual, restore.clone()).is_some(),
        "an override offers Restore preset"
    );

    click_id(harness.visual, &restore);
    wait_custom_idle(&mut harness, &config);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(
            config.read(cx).preset_overrides().is_empty(),
            "Restore preset removes the override"
        );
    });
    assert!(bounds(harness.visual, restore).is_none());

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn a_custom_theme_duplicates_with_a_name_and_deletes_with_a_confirmation(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    let config = harness.config.clone();
    let custom = create_custom(&mut harness, "Mine");
    activate(&mut harness, &custom.id);
    star(&mut harness, &custom.id);
    open_appearance(&mut harness);
    harness.visual.update(|window, cx| window.render_frame(cx));

    assert!(harness.visual.debug_bounds(CUSTOM_SECTION_ID).is_some());
    assert!(
        bounds(
            harness.visual,
            format!("settings-theme-custom-{}", custom.id)
        )
        .is_some()
    );
    let edit = format!("{CUSTOM_EDIT_PREFIX}{}", custom.id);
    assert!(
        bounds(harness.visual, edit).is_some(),
        "a custom card offers Edit"
    );

    let duplicate = format!("{CUSTOM_DUPLICATE_PREFIX}{}", custom.id);
    click_id(harness.visual, &duplicate);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(DUPLICATE_DIALOG_ID).is_some());

    press(harness.visual, &format!("{}-a", modifier()));
    press(harness.visual, "backspace");
    click(harness.visual, DUPLICATE_CONFIRM_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness.visual.debug_bounds(DUPLICATE_ERROR_ID).is_some(),
        "an empty name shows the validation message"
    );
    let page = harness
        .visual
        .update(|_, cx| root.read(cx).ui.settings_page.clone());
    harness.visual.update(|_, cx| {
        assert_eq!(
            page.read(cx).theme_dialog_error(cx).as_deref(),
            Some("Enter a name.")
        );
        assert_eq!(config.read(cx).custom_themes().len(), 1);
    });

    replace_focused_text(&mut harness, "Mine Copy");
    click(harness.visual, DUPLICATE_CONFIRM_ID);
    wait_custom_idle(&mut harness, &config);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness.visual.debug_bounds(DUPLICATE_DIALOG_ID).is_none(),
        "the prompt closes after the copy"
    );
    harness.visual.update(|_, cx| {
        let themes = config.read(cx).custom_themes().to_vec();
        assert_eq!(themes.len(), 2);
        assert!(
            themes
                .iter()
                .any(|theme| theme.name == "Mine Copy" && theme.id != custom.id),
            "the copy keeps the typed name"
        );
    });

    let delete = format!("{CUSTOM_DELETE_PREFIX}{}", custom.id);
    click_id(harness.visual, &delete);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(DELETE_DIALOG_ID).is_some());
    click(harness.visual, DELETE_CANCEL_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(DELETE_DIALOG_ID).is_none());
    harness.visual.update(|_, cx| {
        assert_eq!(
            config.read(cx).custom_themes().len(),
            2,
            "Cancel keeps the theme"
        );
    });

    click_id(harness.visual, &delete);
    harness.visual.update(|window, cx| window.render_frame(cx));
    click(harness.visual, DELETE_CONFIRM_ID);
    wait_custom_idle(&mut harness, &config);
    wait_save_idle(&mut harness, &config);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let saved = config.read(cx).config();
        assert_eq!(
            saved.theme, "default",
            "the deleted theme's slot falls back"
        );
        assert_eq!(saved.theme_light, "light");
        assert!(
            !saved.favorite_themes.contains(&custom.id),
            "the deleted theme leaves the starred list"
        );
        assert_eq!(
            config
                .read(cx)
                .custom_themes()
                .iter()
                .filter(|theme| theme.id == custom.id)
                .count(),
            0
        );
        assert_eq!(
            page.read(cx).theme_settings(cx).theme,
            "default",
            "the page's draft reloads the fallback"
        );
    });
    assert!(harness.visual.debug_bounds(DELETE_DIALOG_ID).is_none());

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn starred_library_themes_show_on_the_page_and_filter_in_the_gallery(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    let config = harness.config.clone();
    let theme = catalog_theme(true);
    open_appearance(&mut harness);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness.visual.debug_bounds(LIBRARY_CARDS_ID).is_none(),
        "an empty starred list hides the library section"
    );

    click(harness.visual, LIBRARY_OPEN_ID);
    wait_for(&mut harness, "the theme library", |cx| {
        root.read(cx)
            .ui
            .settings_page
            .read(cx)
            .theme_library_open(cx)
    });
    click(harness.visual, LIBRARY_FAVORITES_ID);
    wait_for(&mut harness, "the empty favorites filter", |cx| {
        root.read(cx)
            .ui
            .settings_page
            .read(cx)
            .theme_library_filter(cx)
            == crate::theme_setting::library::ThemeFilter::Favorites
            && root
                .read(cx)
                .ui
                .settings_page
                .read(cx)
                .theme_library_ids(cx)
                .is_empty()
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness.visual.debug_bounds(LIBRARY_EMPTY_ID).is_some(),
        "the empty favorites state is shown"
    );

    click(harness.visual, LIBRARY_ALL_ID);
    wait_for(&mut harness, "the unfiltered library", |cx| {
        root.read(cx)
            .ui
            .settings_page
            .read(cx)
            .theme_library_filter(cx)
            == crate::theme_setting::library::ThemeFilter::All
    });
    let star = format!("{LIBRARY_ROW_STAR_PREFIX}{}", theme.id);
    click_id(harness.visual, &star);
    wait_for(&mut harness, "the starred theme", |cx| {
        config.read(cx).config().favorite_themes.contains(&theme.id)
    });
    click(harness.visual, LIBRARY_FAVORITES_ID);
    wait_for(&mut harness, "the favorite row", |cx| {
        root.read(cx)
            .ui
            .settings_page
            .read(cx)
            .theme_library_ids(cx)
            == vec![theme.id.clone()]
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(bounds(harness.visual, row_id(&theme.id)).is_some());

    click(harness.visual, LIBRARY_CANCEL_ID);
    wait_for(&mut harness, "the card list", |cx| {
        !root
            .read(cx)
            .ui
            .settings_page
            .read(cx)
            .theme_library_open(cx)
    });
    assert!(harness.visual.debug_bounds(LIBRARY_CARDS_ID).is_some());
    assert!(bounds(harness.visual, row_id(&theme.id)).is_some());
    let unstar = format!("{LIBRARY_STAR_PREFIX}{}", theme.id);
    click_id(harness.visual, &unstar);
    wait_for(&mut harness, "the unstarred theme", |cx| {
        config.read(cx).config().favorite_themes.is_empty()
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness.visual.debug_bounds(LIBRARY_CARDS_ID).is_none(),
        "unstarring the last theme hides the library section"
    );

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn copying_a_library_theme_applies_it_and_requests_the_editor(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    let config = harness.config.clone();
    let theme = catalog_theme(true);
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let events = std::rc::Rc::clone(&seen);
    let subscription = harness.visual.update(|_, cx| {
        let page = root.read(cx).ui.settings_page.clone();
        let setting = page.read(cx).theme_setting_entity();
        page.update(cx, |_, cx| {
            cx.subscribe(&setting, move |_, _, event: &ThemeSettingEvent, _| {
                events.borrow_mut().push(event.clone());
            })
        })
    });

    open_appearance(&mut harness);
    click(harness.visual, LIBRARY_OPEN_ID);
    click_id(harness.visual, &row_id(&theme.id));
    wait_for(&mut harness, "the library preview", |cx| {
        root.read(cx).ui.theme.id == theme.id
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness.visual.debug_bounds(LIBRARY_PREVIEW_ID).is_some(),
        "the detail panel draws the palette preview"
    );
    assert!(
        harness
            .visual
            .debug_bounds(LIBRARY_DETAIL_STAR_ID)
            .is_some(),
        "the detail header offers the star"
    );
    assert!(harness.visual.debug_bounds(LIBRARY_SOURCE_ID).is_some());

    click(harness.visual, LIBRARY_COPY_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(DUPLICATE_DIALOG_ID).is_some());
    click(harness.visual, DUPLICATE_CONFIRM_ID);
    wait_custom_idle(&mut harness, &config);
    wait_for(&mut harness, "the copied theme applied", |cx| {
        let page = root.read(cx).ui.settings_page.read(cx);
        !page.theme_library_open(cx) && config.read(cx).config().theme != "default"
    });

    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let saved = config.read(cx).config();
        let copy = config
            .read(cx)
            .custom_themes()
            .iter()
            .find(|custom| custom.id == saved.theme)
            .cloned()
            .expect("the applied theme is the copy");
        assert_eq!(copy.name, theme.name, "a library copy keeps its name");
        let events = seen.borrow();
        assert!(
            events.iter().any(|event| matches!(
                event,
                ThemeSettingEvent::OpenEditor { theme_id, create: false } if theme_id == copy.id.as_str()
            )),
            "Copy and edit asks for the editor on the new theme"
        );
    });

    drop(subscription);
    harness.visual.update(|window, _| window.remove_window());
}
