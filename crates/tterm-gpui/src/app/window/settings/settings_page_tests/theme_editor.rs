//! Route tests for the Appearance page's theme editor modal.

use super::*;
use crate::settings::theme::cards::{
    CREATE_ID, CUSTOM_EDIT_PREFIX, PRESET_EDIT_PREFIX, PRESET_RESTORE_PREFIX,
};
use crate::settings::theme::editor::{
    EDITOR_CANCEL_ID, EDITOR_DIALOG_ID, EDITOR_SAVE_ID, UiColorField, ui_field_selector,
};
use tterm_core::config::theme_file::ThemeSettings;
use tterm_core::theme::types::CustomTheme;
use tterm_core::theme::utils::create_custom_theme_from_preset;
use tterm_ui::tokens::color::Hsl;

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

fn create_custom(harness: &mut Harness<'_>, name: &str) -> CustomTheme {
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

fn type_name(harness: &mut Harness<'_>, name: &str) {
    press(harness.visual, &format!("{}-a", modifier()));
    harness.visual.simulate_input(name);
    harness.visual.update(|window, cx| window.render_frame(cx));
}

fn change_color(harness: &mut Harness<'_>, field: UiColorField, token: &str) {
    let input = format!("{}-token-input", ui_field_selector(field));
    click_id(harness.visual, &input);
    press(harness.visual, &format!("{}-a", modifier()));
    harness.visual.simulate_input(token);
    harness.visual.update(|window, cx| window.render_frame(cx));
}

fn editor_visible(harness: &mut Harness<'_>) -> bool {
    harness.visual.update(|window, cx| window.render_frame(cx));
    harness.visual.debug_bounds(EDITOR_DIALOG_ID).is_some()
}

fn page_editor_open(harness: &mut Harness<'_>, root: &Entity<Prototype>) -> bool {
    harness.visual.update(|_, cx| {
        root.read(cx)
            .ui
            .settings_page
            .read(cx)
            .theme_editor_open(cx)
    })
}

#[gpui_kit::test]
fn creating_a_theme_saves_it_lists_it_and_applies_it(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    let config = harness.config.clone();
    open_appearance(&mut harness);

    click(harness.visual, CREATE_ID);
    assert!(
        editor_visible(&mut harness),
        "Create New Theme opens the editor"
    );
    assert_eq!(
        harness
            .visual
            .update(|_, cx| config.read(cx).custom_themes().len()),
        0
    );

    type_name(&mut harness, "Mine");
    change_color(&mut harness, UiColorField::Background, "0 100% 50%");
    click(harness.visual, EDITOR_SAVE_ID);
    wait_custom_idle(&mut harness, &config);
    wait_save_idle(&mut harness, &config);

    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert!(!page.theme_editor_open(cx), "Save closes the editor");
        let created = config
            .read(cx)
            .custom_themes()
            .iter()
            .find(|theme| theme.name == "Mine")
            .cloned()
            .expect("the new theme is saved");
        assert_eq!(created.colors.background, "0 100% 50%");
        assert_eq!(
            config.read(cx).config().theme,
            created.id,
            "a theme created in the editor is applied"
        );
        assert_eq!(
            root.read(cx).ui.theme.colors.background,
            Hsl::new(0.0, 100.0, 50.0),
            "the window repaints with the created theme"
        );
    });
    let created = harness
        .visual
        .update(|_, cx| config.read(cx).custom_themes()[0].id.clone());
    assert!(
        bounds(harness.visual, format!("settings-theme-custom-{created}")).is_some(),
        "the new theme is listed in Custom Themes"
    );

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn editing_a_preset_saves_an_override_and_offers_restore(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    let config = harness.config.clone();
    let restore = format!("{PRESET_RESTORE_PREFIX}ocean");
    open_appearance(&mut harness);
    assert!(
        bounds(harness.visual, restore.clone()).is_none(),
        "a bare preset offers no Restore"
    );

    click_id(harness.visual, &format!("{PRESET_EDIT_PREFIX}ocean"));
    assert!(editor_visible(&mut harness), "Edit opens the editor");
    type_name(&mut harness, "Ocean Mine");
    click(harness.visual, EDITOR_SAVE_ID);
    wait_custom_idle(&mut harness, &config);

    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert!(!page.theme_editor_open(cx), "Save closes the editor");
        let overrides = config.read(cx).preset_overrides();
        assert_eq!(overrides.len(), 1);
        assert_eq!(overrides[0].id, "ocean");
        assert_eq!(overrides[0].name, "Ocean Mine");
        assert!(
            config
                .read(cx)
                .custom_themes()
                .iter()
                .all(|theme| theme.id != "custom-"),
            "editing a preset does not create a separate custom theme"
        );
    });
    assert!(
        bounds(harness.visual, restore).is_some(),
        "a saved override reveals Restore Preset"
    );

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn editing_an_active_custom_theme_repaints_the_window(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    let config = harness.config.clone();
    let custom = create_custom(&mut harness, "Mine");
    activate(&mut harness, &custom.id);
    open_appearance(&mut harness);

    click_id(
        harness.visual,
        &format!("{CUSTOM_EDIT_PREFIX}{}", custom.id),
    );
    assert!(editor_visible(&mut harness), "Edit opens the saved theme");
    change_color(&mut harness, UiColorField::Background, "140 50% 20%");
    click(harness.visual, EDITOR_SAVE_ID);
    wait_custom_idle(&mut harness, &config);

    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let saved = config
            .read(cx)
            .custom_themes()
            .iter()
            .find(|theme| theme.id == custom.id)
            .cloned()
            .expect("the edited theme is still saved");
        assert_eq!(saved.colors.background, "140 50% 20%");
        assert_eq!(
            root.read(cx).ui.theme.colors.background,
            Hsl::new(140.0, 50.0, 20.0),
            "editing the active theme repaints the window"
        );
        assert!(
            !root
                .read(cx)
                .ui
                .settings_page
                .read(cx)
                .theme_editor_open(cx)
        );
    });

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn cancel_and_escape_close_the_editor_without_saving(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    let config = harness.config.clone();
    open_appearance(&mut harness);

    click(harness.visual, CREATE_ID);
    assert!(editor_visible(&mut harness));
    type_name(&mut harness, "Discarded");
    click(harness.visual, EDITOR_CANCEL_ID);
    assert!(!editor_visible(&mut harness), "Cancel closes the editor");
    assert!(!page_editor_open(&mut harness, &root));
    assert!(
        harness
            .visual
            .update(|_, cx| config.read(cx).custom_themes().is_empty()),
        "Cancel writes nothing"
    );

    click(harness.visual, CREATE_ID);
    assert!(editor_visible(&mut harness));
    type_name(&mut harness, "Discarded Again");
    press(harness.visual, "escape");
    assert!(!editor_visible(&mut harness), "Escape closes the editor");
    assert!(!page_editor_open(&mut harness, &root));
    assert!(
        harness
            .visual
            .update(|_, cx| config.read(cx).custom_themes().is_empty()),
        "Escape writes nothing"
    );

    harness.visual.update(|window, _| window.remove_window());
}
