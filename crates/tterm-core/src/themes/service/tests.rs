//! CRUD and fallback rules for the typed custom-theme service.

use serde_json::Value;
use tterm_terminal::theme::OptionalText;

use super::{
    CustomThemeUpdates, create_custom_themes, delete_custom_theme_and_fallback_config,
    duplicate_theme, reset_preset_theme, upsert_custom_or_preset_override,
};
use crate::config::theme_file::ThemeSettings;
use crate::theme::catalog::load_theme_catalog;
use crate::theme::definitions::get_preset_theme;
use crate::theme::types::{CustomTheme, NewCustomTheme};
use crate::theme::utils::create_custom_theme_from_preset;

fn new_theme(name: &str) -> NewCustomTheme {
    create_custom_theme_from_preset("ocean", name, Some("A copy"), 100)
}

fn custom_theme(id: &str) -> CustomTheme {
    create_custom_theme_from_preset("ocean", "Mine", Some("Mine"), 100).with_id(id.to_string())
}

#[test]
fn created_themes_get_unique_prefixed_ids() {
    let existing = vec![custom_theme("custom-1-unknown")];
    let now = 1_700_000_000_000;
    let created = create_custom_themes(
        &existing,
        vec![new_theme("First"), new_theme("Second")],
        now,
    );

    assert_eq!(created.len(), 2);
    assert_eq!(created[0].name, "First");
    assert_eq!(created[1].name, "Second");
    assert_eq!(created[0].created_at, Value::from(100));
    let prefix = format!("custom-{now}-");
    for theme in &created {
        assert!(theme.id.starts_with(&prefix), "{}", theme.id);
        assert_eq!(theme.id.len(), prefix.len() + 9, "{}", theme.id);
        assert_ne!(theme.id, existing[0].id);
    }
    assert_ne!(created[0].id, created[1].id);
    assert!(created.iter().all(|theme| theme.is_custom));
}

#[test]
fn a_fresh_call_keeps_ids_unique_within_the_same_millisecond() {
    let now = 1_700_000_000_001;
    let first = create_custom_themes(&[], vec![new_theme("First")], now);
    let second = create_custom_themes(&first, vec![new_theme("Second")], now);
    assert_ne!(first[0].id, second[0].id);
}

#[test]
fn an_update_keeps_the_identity_and_creation_time() {
    let original = custom_theme("custom-1-aaa");
    let updated = upsert_custom_or_preset_override(
        std::slice::from_ref(&original),
        "custom-1-aaa",
        CustomThemeUpdates {
            name: Some("Renamed".to_string()),
            description: Some(OptionalText::Value("New description".to_string())),
            ..CustomThemeUpdates::default()
        },
        50,
    )
    .expect("an existing theme is updated");

    assert_eq!(updated.len(), 1);
    let entry = &updated[0];
    assert_eq!(entry.id, "custom-1-aaa");
    assert_eq!(entry.name, "Renamed");
    assert_eq!(
        entry.description,
        OptionalText::Value("New description".to_string())
    );
    assert_eq!(entry.created_at, original.created_at);
    assert_eq!(entry.updated_at, Value::from(50));
    assert_eq!(entry.colors, original.colors);
    assert_eq!(entry.terminal, original.terminal);
    assert_eq!(entry.base_theme, original.base_theme);
}

#[test]
fn an_update_after_a_database_load_serializes_the_new_colors() {
    let preset = get_preset_theme("ocean").expect("the ocean preset");
    let stored = serde_json::json!({
        "id": "custom-1-aaa",
        "name": "Mine",
        "colors": serde_json::to_value(&preset.colors).expect("the colors serialize"),
        "terminal": serde_json::to_value(&preset.terminal).expect("the palette serializes"),
        "baseTheme": "ocean",
        "isCustom": true,
        "createdAt": 100,
        "updatedAt": 100,
    });
    let themes = crate::theme::custom::normalize_custom_themes(&[stored], 100);
    let mut colors = themes[0].colors.clone();
    colors.background = "0 0% 7%".to_string();
    let mut terminal = themes[0].terminal.clone();
    terminal.background = "#010203".to_string();

    let updated = upsert_custom_or_preset_override(
        &themes,
        "custom-1-aaa",
        CustomThemeUpdates {
            colors: Some(colors),
            terminal: Some(terminal),
            ..CustomThemeUpdates::default()
        },
        200,
    )
    .expect("a theme read from the database is updated");

    let json = serde_json::to_value(&updated[0]).expect("the updated theme serializes");
    assert_eq!(json["colors"]["background"], "0 0% 7%");
    assert_eq!(json["terminal"]["background"], "#010203");
}

#[test]
fn a_preset_id_creates_an_override_with_the_preset_values() {
    let preset = get_preset_theme("ocean").expect("the ocean preset");
    let updated = upsert_custom_or_preset_override(
        &[],
        "ocean",
        CustomThemeUpdates {
            name: Some("Deep".to_string()),
            ..CustomThemeUpdates::default()
        },
        70,
    )
    .expect("a preset id creates an override");

    assert_eq!(updated.len(), 1);
    let entry = &updated[0];
    assert_eq!(entry.id, "ocean");
    assert_eq!(entry.name, "Deep");
    assert_eq!(entry.description, preset.description);
    assert_eq!(entry.colors, preset.colors);
    assert_eq!(entry.terminal, preset.terminal);
    assert_eq!(entry.base_theme, OptionalText::Value("ocean".to_string()));
    assert_eq!(entry.created_at, Value::from(70));
    assert_eq!(entry.updated_at, Value::from(70));
    assert!(entry.is_custom);

    let json = serde_json::to_value(entry).expect("the override serializes");
    assert_eq!(json["baseTheme"], "ocean");
    let keys: Vec<&String> = json
        .as_object()
        .expect("the override is an object")
        .keys()
        .collect();
    assert_eq!(keys.first().map(|key| key.as_str()), Some("id"));
}

#[test]
fn an_unknown_id_is_neither_updated_nor_created() {
    assert_eq!(
        upsert_custom_or_preset_override(&[], "missing", CustomThemeUpdates::default(), 10),
        None
    );
}

#[test]
fn a_delete_resets_every_slot_that_named_it_and_keeps_other_themes() {
    let settings = ThemeSettings {
        theme: "custom-a".to_string(),
        follow_system: true,
        theme_light: "custom-a".to_string(),
        theme_dark: "custom-a".to_string(),
    };
    let result = delete_custom_theme_and_fallback_config(
        &[custom_theme("custom-a"), custom_theme("custom-b")],
        "custom-a",
        &settings,
        &[
            "custom-a".to_string(),
            "ocean".to_string(),
            "custom-b".to_string(),
        ],
    );

    assert_eq!(result.themes.len(), 1);
    assert_eq!(result.themes[0].id, "custom-b");
    assert_eq!(result.settings.theme, "default");
    assert_eq!(result.settings.theme_light, "light");
    assert_eq!(result.settings.theme_dark, "default");
    assert!(result.settings.follow_system);
    assert_eq!(result.favorite_themes, ["ocean", "custom-b"]);
}

#[test]
fn a_delete_leaves_slots_that_named_another_theme_alone() {
    let settings = ThemeSettings {
        theme: "custom-b".to_string(),
        follow_system: false,
        theme_light: "light".to_string(),
        theme_dark: "custom-a".to_string(),
    };
    let result = delete_custom_theme_and_fallback_config(
        &[custom_theme("custom-a"), custom_theme("custom-b")],
        "custom-a",
        &settings,
        &[],
    );

    assert_eq!(result.settings.theme, "custom-b");
    assert_eq!(result.settings.theme_light, "light");
    assert_eq!(result.settings.theme_dark, "default");
}

#[test]
fn a_reset_removes_only_the_override() {
    let themes = vec![
        custom_theme("ocean"),
        custom_theme("custom-a"),
        custom_theme("light"),
    ];
    let reset = reset_preset_theme(&themes, "ocean");
    assert_eq!(
        reset
            .iter()
            .map(|theme| theme.id.as_str())
            .collect::<Vec<_>>(),
        ["custom-a", "light"]
    );
    assert_eq!(reset_preset_theme(&reset, "ocean").len(), 2);
}

#[test]
fn a_catalog_theme_is_copied_with_its_derived_colors() {
    let catalog = load_theme_catalog()
        .expect("the bundled catalog")
        .iter()
        .find(|theme| theme.is_dark())
        .expect("a dark library theme");
    let themes = duplicate_theme(&[], &catalog.id, "Library copy", 200);

    assert_eq!(themes.len(), 1);
    let copy = &themes[0];
    assert_eq!(copy.name, "Library copy");
    assert_eq!(
        copy.description,
        OptionalText::Value(format!("Based on {}", catalog.name))
    );
    assert_eq!(copy.colors, *catalog.colors());
    assert_eq!(copy.terminal, *catalog.terminal());
    assert_eq!(copy.base_theme, OptionalText::Value(catalog.id.clone()));
    assert!(copy.id.starts_with("custom-200-"));
    assert_eq!(copy.created_at, Value::from(200));
}

#[test]
fn a_custom_theme_is_copied_with_its_base_and_description() {
    let source = custom_theme("custom-1-aaa");
    let themes = duplicate_theme(std::slice::from_ref(&source), "custom-1-aaa", "Copy", 300);

    assert_eq!(themes.len(), 2);
    let copy = &themes[1];
    assert_eq!(copy.name, "Copy");
    assert_eq!(copy.description, source.description);
    assert_eq!(copy.colors, source.colors);
    assert_eq!(copy.terminal, source.terminal);
    assert_eq!(copy.base_theme, source.base_theme);
    assert_ne!(copy.id, source.id);
}

#[test]
fn a_preset_theme_is_copied_from_its_resolved_definition() {
    let preset = get_preset_theme("forest").expect("the forest preset");
    let themes = duplicate_theme(&[], "forest", "Forest copy", 400);

    assert_eq!(themes.len(), 1);
    let copy = &themes[0];
    assert_eq!(copy.name, "Forest copy");
    assert_eq!(
        copy.description,
        OptionalText::Value("Based on forest".to_string())
    );
    assert_eq!(copy.colors, preset.colors);
    assert_eq!(copy.terminal, preset.terminal);
    assert_eq!(copy.base_theme, OptionalText::Value("forest".to_string()));
}

#[test]
fn an_unknown_theme_is_copied_from_the_default_colors() {
    let default = get_preset_theme("default").expect("the default preset");
    let themes = duplicate_theme(&[], "missing", "Missing copy", 500);

    assert_eq!(themes.len(), 1);
    let copy = &themes[0];
    assert_eq!(
        copy.description,
        OptionalText::Value("Based on missing".to_string())
    );
    assert_eq!(copy.colors, default.colors);
    assert_eq!(copy.base_theme, OptionalText::Value("missing".to_string()));
}
