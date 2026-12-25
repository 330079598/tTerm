//! Behaviour tests for the Window Appearance and Pane Appearance writer.

use std::fs;
use std::path::PathBuf;

use serde_json::{Value, json};

use super::*;
use crate::config::panes::PaneConfig;

fn temp_path() -> PathBuf {
    std::env::temp_dir().join(format!("config-{}.json", uuid::Uuid::new_v4()))
}

fn seeded(config: &AppConfig) -> (PathBuf, String) {
    let path = temp_path();
    let content = serde_json::to_string_pretty(config).expect("config serializes");
    fs::write(&path, &content).expect("seed config");
    (path, content)
}

fn template(id: &str, name: &str) -> PaneLayoutTemplate {
    PaneLayoutTemplate {
        id: id.to_string(),
        name: name.to_string(),
        root: json!({
            "type": "split",
            "orientation": "vertical",
            "children": [{"type": "pane"}, {"type": "pane"}],
            "sizes": [0.5, 0.5]
        }),
    }
}

fn all_fields() -> WindowAppearanceEdit {
    WindowAppearanceEdit {
        ui_scale_percent: Some(110),
        ui_style: Some("classic".to_string()),
        ui_island_gap: Some(10),
        window_blur: Some(true),
        window_blur_material: Some("mica".to_string()),
        window_blur_radius: Some(24),
        window_opacity_percent: Some(80),
        window_blur_cells: Some(false),
        pane_show_headers: Some(false),
        pane_dim_inactive_percent: Some(15),
        pane_templates: Some(vec![template("ops", "Ops")]),
    }
}

fn read(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).expect("read config")).expect("parse config")
}

#[test]
fn a_missing_config_gets_a_complete_first_file() {
    let path = temp_path();

    save_at(&path, &all_fields()).expect("first save");

    let fields: Fields = serde_json::from_str(&fs::read_to_string(&path).expect("read config"))
        .expect("parse config fields");
    assert_eq!(fields["ui_scale_percent"].get(), "110");
    assert_eq!(fields["ui_style"].get(), r#""classic""#);
    assert_eq!(fields["ui_island_gap"].get(), "10");
    assert_eq!(fields["window_blur"].get(), "true");
    assert_eq!(fields["window_blur_material"].get(), r#""mica""#);
    assert_eq!(fields["window_blur_radius"].get(), "24");
    assert_eq!(fields["window_opacity_percent"].get(), "80");
    assert_eq!(fields["window_blur_cells"].get(), "false");
    let reloaded = crate::config::load_config_at(&path).expect("reload config");
    assert_eq!(reloaded.ui_scale_percent, 110);
    assert_eq!(reloaded.ui_style, "classic");
    assert_eq!(reloaded.ui_island_gap, 10);
    assert!(reloaded.window_blur);
    assert_eq!(reloaded.window_blur_material, "mica");
    assert_eq!(reloaded.window_blur_radius, 24);
    assert_eq!(reloaded.window_opacity_percent, 80);
    assert!(!reloaded.window_blur_cells);
    assert!(!reloaded.panes.show_headers);
    assert_eq!(reloaded.panes.dim_inactive_percent, 15);
    assert_eq!(reloaded.panes.templates.len(), 1);
    assert_eq!(reloaded.panes.templates[0].id, "ops");
    assert_eq!(reloaded.panes.templates[0].root["sizes"], json!([0.5, 0.5]));
    assert_eq!(reloaded.theme, AppConfig::default().theme);
    assert_eq!(reloaded.font_size, AppConfig::default().font_size);
    fs::remove_file(path).expect("remove config");
}

#[test]
fn saving_in_a_config_directory_writes_its_config_file() {
    let dir = std::env::temp_dir().join(format!("config-{}", uuid::Uuid::new_v4()));

    save_window_appearance_in(&dir, &all_fields()).expect("save in directory");

    let reloaded = crate::config::load_config_at(&dir.join("config.json")).expect("reload config");
    assert_eq!(reloaded.ui_scale_percent, 110);
    assert_eq!(reloaded.ui_style, "classic");
    assert_eq!(reloaded.window_blur_material, "mica");
    assert_eq!(reloaded.panes.templates.len(), 1);
    fs::remove_dir_all(dir).expect("remove config directory");
}

#[test]
fn window_blur_cells_can_be_turned_off_and_back_on() {
    let (path, _) = seeded(&AppConfig::default());

    save_at(
        &path,
        &WindowAppearanceEdit {
            window_blur_cells: Some(false),
            ..WindowAppearanceEdit::default()
        },
    )
    .expect("turn off blur cells");
    assert!(
        !crate::config::load_config_at(&path)
            .expect("reload config")
            .window_blur_cells
    );

    save_at(
        &path,
        &WindowAppearanceEdit {
            window_blur_cells: Some(true),
            ..WindowAppearanceEdit::default()
        },
    )
    .expect("turn on blur cells");
    assert!(
        crate::config::load_config_at(&path)
            .expect("reload config")
            .window_blur_cells
    );
    fs::remove_file(path).expect("remove config");
}

#[test]
fn saving_keeps_unrelated_unknown_and_nested_settings() {
    let (path, content) = seeded(&AppConfig {
        font_size: 23,
        panes: PaneConfig {
            show_headers: false,
            dim_inactive_percent: 15,
            templates: vec![template("keep", "Keep")],
        },
        ..AppConfig::default()
    });
    let raw = r#"{"precision":123456789012345678901234567890,"exponent":1.2300e+45}"#;
    let extended = content
        .replacen('{', &format!(r#"{{"future":{raw},"#), 1)
        .replacen(
            "\"panes\": {",
            "\"panes\": {\"future_pane_setting\":{\"keep\":[1,2,3]},\"future_pane_number\":1.2300e+45,",
            1,
        );
    fs::write(&path, &extended).expect("extend config");
    let seeded_templates = read(&path)["panes"]["templates"].clone();

    save_at(
        &path,
        &WindowAppearanceEdit {
            ui_style: Some("islands".to_string()),
            window_blur: Some(true),
            pane_show_headers: Some(true),
            pane_dim_inactive_percent: Some(30),
            ..WindowAppearanceEdit::default()
        },
    )
    .expect("window appearance save");

    let saved = fs::read_to_string(&path).expect("read config");
    let fields: Fields = serde_json::from_str(&saved).expect("parse config fields");
    assert_eq!(fields["future"].get(), raw);
    let panes: PaneFields = serde_json::from_str(fields["panes"].get()).expect("parse pane fields");
    assert_eq!(panes["future_pane_number"].get(), "1.2300e+45");
    assert_eq!(panes["future_pane_setting"].get(), r#"{"keep":[1,2,3]}"#);
    let reloaded = crate::config::load_config_at(&path).expect("reload config");
    assert_eq!(reloaded.ui_style, "islands");
    assert!(reloaded.window_blur);
    assert!(reloaded.panes.show_headers);
    assert_eq!(reloaded.panes.dim_inactive_percent, 30);
    assert_eq!(reloaded.font_size, 23);
    assert_eq!(
        reloaded.window_blur_material,
        AppConfig::default().window_blur_material
    );
    assert_eq!(reloaded.panes.templates.len(), 1);
    assert_eq!(reloaded.panes.templates[0].id, "keep");
    assert_eq!(
        read(&path)["panes"]["templates"],
        seeded_templates,
        "the saved layouts stay as the file had them"
    );
    fs::remove_file(path).expect("remove config");
}

#[test]
fn an_unknown_ui_style_is_refused_without_touching_the_file() {
    let (path, content) = seeded(&AppConfig::default());

    let error = save_at(
        &path,
        &WindowAppearanceEdit {
            ui_style: Some("floating".to_string()),
            window_blur: Some(true),
            pane_show_headers: Some(false),
            ..WindowAppearanceEdit::default()
        },
    )
    .expect_err("an unknown interface style is refused");

    assert!(error.contains("floating"), "{error}");
    assert!(error.contains("'classic' or 'islands'"), "{error}");
    assert_eq!(fs::read_to_string(&path).expect("read config"), content);
    fs::remove_file(path).expect("remove config");
}

#[test]
fn an_unknown_blur_material_is_refused_without_touching_the_file() {
    let (path, content) = seeded(&AppConfig::default());

    let error = save_at(
        &path,
        &WindowAppearanceEdit {
            window_blur_material: Some("vibrancy".to_string()),
            window_blur_radius: Some(30),
            ..WindowAppearanceEdit::default()
        },
    )
    .expect_err("an unknown blur material is refused");

    assert!(error.contains("vibrancy"), "{error}");
    assert!(error.contains("'acrylic' or 'mica'"), "{error}");
    assert_eq!(fs::read_to_string(&path).expect("read config"), content);
    fs::remove_file(path).expect("remove config");
}

#[test]
fn choices_are_stored_with_the_case_and_spacing_of_their_choice() {
    let (path, _) = seeded(&AppConfig::default());

    save_at(
        &path,
        &WindowAppearanceEdit {
            ui_style: Some("  Islands ".to_string()),
            window_blur_material: Some(" MICA ".to_string()),
            ..WindowAppearanceEdit::default()
        },
    )
    .expect("mixed-case choices");

    let reloaded = crate::config::load_config_at(&path).expect("reload config");
    assert_eq!(reloaded.ui_style, "islands");
    assert_eq!(reloaded.window_blur_material, "mica");
    assert_eq!(
        reloaded.ui_scale_percent,
        AppConfig::default().ui_scale_percent
    );
    fs::remove_file(path).expect("remove config");
}

#[test]
fn values_outside_the_accepted_ranges_are_clamped_or_rounded() {
    let scales = [
        (0, 80),
        (79, 80),
        (84, 80),
        (85, 90),
        (94, 90),
        (95, 100),
        (200, 200),
        (300, 200),
        (u16::MAX, 200),
    ];
    for (requested, expected) in scales {
        let mut config = AppConfig::default();
        WindowAppearanceEdit {
            ui_scale_percent: Some(requested),
            ..WindowAppearanceEdit::default()
        }
        .apply_to_config(&mut config)
        .expect("scale applies");
        assert_eq!(config.ui_scale_percent, expected, "scale {requested}");

        let (path, _) = seeded(&AppConfig::default());
        save_at(
            &path,
            &WindowAppearanceEdit {
                ui_scale_percent: Some(requested),
                ..WindowAppearanceEdit::default()
            },
        )
        .expect("scale save");
        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert_eq!(reloaded.ui_scale_percent, expected, "scale {requested}");
        fs::remove_file(path).expect("remove config");
    }

    let radii = [(0, 1), (1, 1), (20, 20), (60, 60), (61, 60), (u8::MAX, 60)];
    for (requested, expected) in radii {
        assert_eq!(clamp_window_blur_radius(requested), expected);
    }

    let gaps = [(0, 0), (6, 6), (16, 16), (17, 16), (u8::MAX, 16)];
    for (requested, expected) in gaps {
        assert_eq!(clamp_ui_island_gap(requested), expected);
    }

    for (requested, expected) in [(0, 0), (10, 10), (40, 16), (u8::MAX, 16)] {
        let mut config = AppConfig::default();
        WindowAppearanceEdit {
            ui_island_gap: Some(requested),
            ..WindowAppearanceEdit::default()
        }
        .apply_to_config(&mut config)
        .expect("island gap applies");
        assert_eq!(config.ui_island_gap, expected, "gap {requested}");

        let (path, _) = seeded(&AppConfig::default());
        save_at(
            &path,
            &WindowAppearanceEdit {
                ui_island_gap: Some(requested),
                ..WindowAppearanceEdit::default()
            },
        )
        .expect("island gap save");
        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert_eq!(reloaded.ui_island_gap, expected, "gap {requested}");
        fs::remove_file(path).expect("remove config");
    }

    let opacities = [
        (0, 30),
        (30, 30),
        (70, 70),
        (95, 95),
        (96, 95),
        (u8::MAX, 95),
    ];
    for (requested, expected) in opacities {
        assert_eq!(clamp_window_opacity_percent(requested), expected);
    }

    let dimmings = [
        (0, 0),
        (15, 15),
        (45, 45),
        (60, 60),
        (61, 60),
        (u8::MAX, 60),
    ];
    for (requested, expected) in dimmings {
        assert_eq!(clamp_pane_dim_inactive_percent(requested), expected);
    }
}

#[test]
fn an_invalid_layout_is_refused_without_touching_the_file() {
    let (path, content) = seeded(&AppConfig::default());
    let single_pane = PaneLayoutTemplate {
        id: "single".to_string(),
        name: "Single".to_string(),
        root: json!({"type": "pane"}),
    };
    for invalid in [
        vec![template("", "No id")],
        vec![template("builtin:rows-2", "Reserved")],
        vec![template("same", "First"), template("same", "Second")],
        vec![single_pane],
    ] {
        assert!(
            save_at(
                &path,
                &WindowAppearanceEdit {
                    pane_templates: Some(invalid),
                    pane_show_headers: Some(false),
                    ..WindowAppearanceEdit::default()
                },
            )
            .is_err()
        );
        assert_eq!(fs::read_to_string(&path).expect("read config"), content);
    }
    fs::remove_file(path).expect("remove config");
}

#[test]
fn saving_an_empty_layout_list_deletes_the_saved_layouts() {
    let (path, content) = seeded(&AppConfig {
        panes: PaneConfig {
            show_headers: false,
            dim_inactive_percent: 15,
            templates: vec![template("first", "First"), template("second", "Second")],
        },
        ..AppConfig::default()
    });
    let extended = content.replacen(
        "\"panes\": {",
        r#""panes": {"future_pane_setting":{"keep":[1,2,3]},"#,
        1,
    );
    fs::write(&path, &extended).expect("extend config");

    save_at(
        &path,
        &WindowAppearanceEdit {
            pane_templates: Some(Vec::new()),
            ..WindowAppearanceEdit::default()
        },
    )
    .expect("delete layouts");

    let reloaded = crate::config::load_config_at(&path).expect("reload config");
    assert!(reloaded.panes.templates.is_empty());
    assert!(!reloaded.panes.show_headers);
    assert_eq!(reloaded.panes.dim_inactive_percent, 15);
    assert_eq!(
        read(&path)["panes"]["future_pane_setting"],
        json!({"keep": [1, 2, 3]})
    );
    fs::remove_file(path).expect("remove config");
}

#[test]
fn an_unreadable_config_is_not_overwritten_with_defaults() {
    let path = temp_path();
    for damaged in ["{", "[]", "null", r#"{"theme":false}"#, r#"{"panes":[]}"#] {
        fs::write(&path, damaged).expect("damaged config");
        assert!(save_at(&path, &all_fields()).is_err());
        assert_eq!(fs::read_to_string(&path).expect("read config"), damaged);
    }
    fs::remove_file(path).expect("remove config");
}

#[test]
fn an_edit_that_sets_no_field_leaves_the_config_alone() {
    let mut config = AppConfig {
        font_size: 19,
        ..AppConfig::default()
    };
    let before = serde_json::to_value(&config).expect("serialize config");

    assert!(WindowAppearanceEdit::default().is_empty());
    WindowAppearanceEdit::default()
        .apply_to_config(&mut config)
        .expect("empty edit");

    assert_eq!(
        serde_json::to_value(&config).expect("serialize config"),
        before
    );
}

#[test]
fn a_refused_choice_applies_no_other_field() {
    for edit in [
        WindowAppearanceEdit {
            ui_style: Some("floating".to_string()),
            window_blur: Some(true),
            ..WindowAppearanceEdit::default()
        },
        WindowAppearanceEdit {
            window_blur_material: Some("vibrancy".to_string()),
            window_blur_radius: Some(40),
            ..WindowAppearanceEdit::default()
        },
        WindowAppearanceEdit {
            pane_templates: Some(vec![template("builtin:rows-2", "Reserved")]),
            pane_show_headers: Some(false),
            ..WindowAppearanceEdit::default()
        },
    ] {
        let mut config = AppConfig::default();
        let before = serde_json::to_value(&config).expect("serialize config");

        assert!(edit.apply_to_config(&mut config).is_err());

        assert_eq!(
            serde_json::to_value(&config).expect("serialize config"),
            before
        );
    }
}
