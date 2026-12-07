//! Pure rules for the theme cards and the follow-system slots.

use super::*;

#[test]
fn all_six_presets_have_a_card_and_only_light_is_a_light_theme() {
    assert_eq!(PRESETS.len(), 6);
    assert!(!is_dark("light"));
    for id in ["default", "ocean", "forest", "sunset", "ubuntu"] {
        assert!(is_dark(id), "{id} is a dark preset");
    }
}

#[test]
fn every_slot_has_a_stable_selector_per_preset() {
    assert_eq!(
        option_id(ThemeSlot::Single, "ocean"),
        "settings-theme-option-single-ocean"
    );
    assert_eq!(
        option_id(ThemeSlot::Light, "light"),
        "settings-theme-option-light-light"
    );
    assert_eq!(
        option_id(ThemeSlot::Dark, "forest"),
        "settings-theme-option-dark-forest"
    );
}

#[test]
fn the_builtin_ids_are_the_names_the_config_holds() {
    assert_eq!(
        PRESETS,
        ["default", "light", "ocean", "forest", "sunset", "ubuntu"]
    );
}

#[test]
fn the_library_rows_have_a_stable_selector() {
    assert_eq!(
        super::library::row_id("catalog:Dracula"),
        "settings-theme-library-row-catalog:Dracula"
    );
    assert_eq!(
        super::library::ThemeFilter::Dark.selector(),
        "settings-theme-library-dark"
    );
}

#[test]
fn every_library_entry_is_in_exactly_one_tone_filter() {
    use super::library::{ThemeFilter, visible_themes};
    use tterm_core::theme::catalog::load_theme_catalog;

    let catalog = load_theme_catalog().expect("the bundled theme library");
    let all = visible_themes(catalog, "", ThemeFilter::All, &[]);
    let dark = visible_themes(catalog, "", ThemeFilter::Dark, &[]);
    let light = visible_themes(catalog, "", ThemeFilter::Light, &[]);

    assert_eq!(all.len(), catalog.len());
    assert!(!dark.is_empty(), "the library has dark themes");
    assert!(!light.is_empty(), "the library has light themes");
    assert_eq!(dark.len() + light.len(), all.len());
    assert!(dark.iter().all(|theme| theme.is_dark()));
    assert!(light.iter().all(|theme| !theme.is_dark()));
}

#[test]
fn search_matches_every_word_of_a_name_case_insensitively() {
    use super::library::{ThemeFilter, visible_themes};
    use tterm_core::theme::catalog::load_theme_catalog;

    let catalog = load_theme_catalog().expect("the bundled theme library");
    let sample = catalog.first().expect("a bundled theme");
    let word = sample.name.to_lowercase();
    let matches = visible_themes(catalog, &word.to_uppercase(), ThemeFilter::All, &[]);
    assert!(
        matches.iter().any(|theme| theme.id == sample.id),
        "the name search finds its own theme"
    );
    assert!(
        visible_themes(catalog, "no-such-theme-anywhere", ThemeFilter::All, &[]).is_empty(),
        "an unmatched name leaves an empty list"
    );
}

#[test]
fn library_darkness_uses_the_shared_palette_rule() {
    use tterm_core::theme::catalog::load_theme_catalog;

    let catalog = load_theme_catalog().expect("the bundled theme library");
    let dark = catalog
        .iter()
        .find(|theme| theme.is_dark())
        .expect("a dark library theme");
    let light = catalog
        .iter()
        .find(|theme| !theme.is_dark())
        .expect("a light library theme");

    assert!(theme_is_dark(&dark.id, &[]));
    assert!(!theme_is_dark(&light.id, &[]));
    assert!(theme_is_dark("ocean", &[]));
    assert!(!theme_is_dark("light", &[]));
    assert!(!theme_is_dark("custom-from-tauri", &[]));
}

#[test]
fn the_neutral_presets_are_recommended_and_the_expressive_ones_are_not() {
    use tterm_ui::components::badge::BadgeVariant;

    for id in ["default", "light"] {
        let (key, variant) = cards::preset_tone(id);
        assert_eq!(key, keys::window_appearance::THEME_RECOMMENDED, "{id}");
        assert_eq!(variant, BadgeVariant::Secondary, "{id}");
    }
    for id in ["ocean", "forest", "sunset", "ubuntu"] {
        let (key, variant) = cards::preset_tone(id);
        assert_eq!(key, keys::window_appearance::THEME_EXPRESSIVE, "{id}");
        assert_eq!(variant, BadgeVariant::Outline, "{id}");
    }
}

#[test]
fn every_preset_has_its_own_description() {
    let mut seen = Vec::new();
    for id in PRESETS {
        let key = description_key(id);
        assert!(key.as_str().starts_with("theme."), "{id}");
        assert!(key.as_str().ends_with("Desc"), "{id}");
        assert!(!seen.contains(&key), "{id} reuses a description");
        seen.push(key);
    }
}

#[test]
fn the_favorites_filter_matches_only_the_starred_themes() {
    use super::library::{ThemeFilter, visible_themes};
    use tterm_core::theme::catalog::load_theme_catalog;

    let catalog = load_theme_catalog().expect("the bundled theme library");
    let first = catalog.first().expect("a bundled theme");
    let second = catalog.get(1).expect("a second bundled theme");
    let favorites = vec![first.id.clone(), second.id.clone()];
    let visible = visible_themes(catalog, "", ThemeFilter::Favorites, &favorites);

    assert_eq!(visible.len(), 2);
    assert!(visible.iter().any(|theme| theme.id == first.id));
    assert!(visible.iter().any(|theme| theme.id == second.id));
    assert!(
        visible_themes(catalog, "", ThemeFilter::Favorites, &[]).is_empty(),
        "no stars means an empty favorites list"
    );
    assert_eq!(
        ThemeFilter::Favorites.selector(),
        super::library::LIBRARY_FAVORITES_ID
    );
}

#[test]
fn a_save_to_the_inactive_slot_still_names_its_appearance() {
    use super::slot_select::{SlotOption, SlotOptions, prepend_missing, selected_index, signature};

    let mut options = vec![SlotOption {
        id: "light".to_string(),
        name: "Light".to_string(),
    }];
    prepend_missing(&mut options, "light", "Light".to_string());
    assert_eq!(options.len(), 1, "the saved value is not listed twice");
    prepend_missing(&mut options, "catalog:Dracula", "Dracula".to_string());
    assert_eq!(options[0].id, "catalog:Dracula");
    assert_eq!(selected_index(&options, "light"), 1);
    assert_eq!(selected_index(&options, "missing"), 0);

    let lists = SlotOptions {
        light: options,
        dark: Vec::new(),
    };
    let base = signature(&lists, 0, 0);
    assert_eq!(base, signature(&lists, 0, 0));
    assert_ne!(base, signature(&lists, 1, 0));
    let mut renamed = lists.clone();
    renamed.light[0].name = "Mine".to_string();
    assert_ne!(base, signature(&renamed, 0, 0));
}

#[test]
fn the_card_and_dialog_actions_have_stable_selectors() {
    use super::cards;
    use super::dialogs;

    assert_eq!(
        format!("{}{}", cards::CUSTOM_DELETE_PREFIX, "mine"),
        "settings-theme-custom-delete-mine"
    );
    assert_eq!(
        format!("{}{}", cards::PRESET_RESTORE_PREFIX, "ocean"),
        "settings-theme-preset-restore-ocean"
    );
    assert_eq!(
        format!("{}{}", cards::LIBRARY_STAR_PREFIX, "catalog:Dracula"),
        "settings-theme-library-star-catalog:Dracula"
    );
    assert_eq!(
        format!(
            "{}{}",
            super::library::LIBRARY_ROW_STAR_PREFIX,
            "catalog:Dracula"
        ),
        "settings-theme-library-row-star-catalog:Dracula"
    );
    assert_eq!(
        dialogs::DUPLICATE_DIALOG_ID,
        "settings-theme-duplicate-dialog"
    );
    assert_eq!(dialogs::DELETE_DIALOG_ID, "settings-theme-delete-dialog");
    assert_eq!(cards::PRESETS_TOGGLE_ID, "settings-theme-presets-toggle");
}

#[test]
fn a_palette_colour_falls_back_when_the_value_is_missing() {
    use super::palette_preview::{hsl_color, palette_color};
    use tterm_ui::tokens::color::Hsl;

    let fallback = Hsl::new(200.0, 50.0, 40.0);
    assert_eq!(
        palette_color("", fallback),
        tterm_ui::tokens::gpui::hsla(fallback, 1.0)
    );
    assert_eq!(
        palette_color("#ff0000", fallback),
        tterm_ui::tokens::gpui::hsla(Hsl::new(0.0, 100.0, 50.0), 1.0)
    );
    assert_eq!(hsl_color("210 40% 20%"), Hsl::new(210.0, 40.0, 20.0));
    assert_eq!(hsl_color("not a colour"), Hsl::new(0.0, 0.0, 0.0));
}
