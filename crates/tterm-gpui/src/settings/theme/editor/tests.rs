//! The colour tables, the draft the editor starts from and the modal's rules.

use std::collections::BTreeSet;
use std::sync::Arc;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Bounds, Entity, FocusHandle, Modifiers, MouseButton, Pixels, TestAppContext,
    VisualTestContext,
};
use tterm_core::config::AppConfig;
use tterm_core::i18n::language::Language;
use tterm_core::theme::derivation::derive_theme_colors;
use tterm_core::theme::utils::create_custom_theme_from_preset;
use tterm_terminal::theme::{PaletteText, TERMINAL_PALETTE_KEYS, THEME_COLOR_KEYS, ThemeColors};
use tterm_ui::tokens::palette::{DARK, LIGHT};

use super::draft::EditorDraft;
use super::fields::{
    ALL_TERMINAL_FIELDS, ALL_UI_FIELDS, TERMINAL_GROUPS, TerminalColorField, UiColorField,
    tab_fields,
};
use super::state::{ThemeEditor, ThemeEditorStart};
use super::{EDITOR_NAME_ID, EDITOR_SAVE_ID, EditorTab, ThemeEditorMode, ui_field_selector};
use crate::config_state::ConfigState;
use crate::locale::Locale;

fn english() -> Locale {
    Locale::new(Language::En)
}

#[test]
fn every_interface_colour_appears_once_across_the_five_tabs() {
    assert_eq!(ALL_UI_FIELDS.len(), 28);
    assert_eq!(ALL_UI_FIELDS.len(), THEME_COLOR_KEYS.len());
    let tokens: BTreeSet<_> = ALL_UI_FIELDS.iter().map(|field| field.token()).collect();
    assert_eq!(
        tokens,
        THEME_COLOR_KEYS.iter().copied().collect::<BTreeSet<_>>(),
        "the editor offers the persisted interface tokens and no others"
    );

    assert_eq!(tab_fields(EditorTab::Basic).len(), 5);
    assert_eq!(tab_fields(EditorTab::Components).len(), 12);
    assert_eq!(tab_fields(EditorTab::Status).len(), 6);
    assert_eq!(tab_fields(EditorTab::Tabs).len(), 5);
    assert!(tab_fields(EditorTab::Terminal).is_empty());

    let mut seen = BTreeSet::new();
    for tab in EditorTab::ALL {
        for field in tab_fields(tab) {
            assert_eq!(field.tab(), tab, "{} is on the wrong tab", field.token());
            assert!(
                seen.insert(field.token()),
                "{} is offered twice",
                field.token()
            );
        }
    }
    assert_eq!(seen.len(), ALL_UI_FIELDS.len());
}

#[test]
fn the_components_tab_keeps_its_four_sections() {
    let sections: Vec<_> = super::fields::COMPONENT_SECTIONS
        .iter()
        .map(|section| section.fields.len())
        .collect();
    assert_eq!(sections, vec![4, 2, 2, 4]);
    assert_eq!(tab_fields(EditorTab::Components).len(), 12);
}

#[test]
fn every_palette_colour_appears_once_across_the_three_groups() {
    assert_eq!(ALL_TERMINAL_FIELDS.len(), 20);
    let group_sizes: Vec<_> = TERMINAL_GROUPS
        .iter()
        .map(|group| group.fields.len())
        .collect();
    assert_eq!(group_sizes, vec![4, 8, 8]);
    let grouped: Vec<_> = TERMINAL_GROUPS
        .iter()
        .flat_map(|group| group.fields.iter().copied())
        .collect();
    assert_eq!(grouped, ALL_TERMINAL_FIELDS.to_vec());

    let tokens: BTreeSet<_> = ALL_TERMINAL_FIELDS
        .iter()
        .map(|field| field.token())
        .collect();
    assert_eq!(tokens.len(), ALL_TERMINAL_FIELDS.len());
    let persisted: BTreeSet<_> = TERMINAL_PALETTE_KEYS
        .iter()
        .copied()
        .filter(|key| *key != "cursorAccent" && *key != "selectionForeground")
        .collect();
    assert_eq!(
        tokens, persisted,
        "the editor offers the editable palette tokens"
    );
}

#[test]
fn a_colour_field_reads_and_writes_only_its_own_token() {
    let mut colors = ThemeColors::dark_default();
    for (index, field) in ALL_UI_FIELDS.iter().enumerate() {
        let before = colors.clone();
        let value = format!("{} 50% 50%", index * 10);
        field.store(&mut colors, value.clone());
        assert_eq!(field.value(&colors), value, "{}", field.token());
        let changed: Vec<_> = ALL_UI_FIELDS
            .iter()
            .filter(|other| other.value(&colors) != other.value(&before))
            .collect();
        assert_eq!(
            changed,
            vec![field],
            "{} moved another token",
            field.token()
        );
    }
}

#[test]
fn a_palette_field_reads_and_writes_only_its_own_token() {
    let mut palette = PaletteText::default();
    for (index, field) in ALL_TERMINAL_FIELDS.iter().enumerate() {
        let before = palette.clone();
        let value = format!("#0000{index:02x}");
        field.store(&mut palette, value.clone());
        assert_eq!(field.value(&palette), value, "{}", field.token());
        let changed: Vec<_> = ALL_TERMINAL_FIELDS
            .iter()
            .filter(|other| other.value(&palette) != other.value(&before))
            .collect();
        assert_eq!(
            changed,
            vec![field],
            "{} moved another token",
            field.token()
        );
    }
}

#[test]
fn an_edit_starts_from_the_saved_theme_or_its_preset_override() {
    let locale = english();
    let draft = EditorDraft::edit("ocean", &[], &locale);
    assert_eq!(
        draft.name, "Ocean",
        "a bare preset keeps its translated name"
    );
    assert_eq!(draft.description, "Deep blue ocean theme");
    let ocean = tterm_core::theme::definitions::get_preset_theme("ocean").expect("ocean");
    assert_eq!(&draft.colors, &ocean.colors);
    assert_eq!(&draft.terminal, &ocean.terminal);

    let custom = create_custom_theme_from_preset("forest", "Mine", Some("Mine desc"), 1)
        .with_id("custom-1".to_string());
    let draft = EditorDraft::edit("custom-1", std::slice::from_ref(&custom), &locale);
    assert_eq!(draft.name, "Mine");
    assert_eq!(draft.description, "Mine desc");
    assert_eq!(draft.colors, custom.colors);
    assert_eq!(draft.terminal, custom.terminal);

    let mut override_theme = custom.clone();
    override_theme.id = "sunset".to_string();
    override_theme.name = "Sunset Mine".to_string();
    let draft = EditorDraft::edit("sunset", &[override_theme.clone()], &locale);
    assert_eq!(draft.name, "Sunset Mine");
    assert_eq!(draft.description, "Mine desc");
    assert_eq!(
        draft.colors, override_theme.colors,
        "the override's colours win"
    );
}

#[test]
fn a_create_names_the_base_theme_it_copies() {
    let locale = english();
    let draft = EditorDraft::create(None, &locale);
    assert_eq!(draft.name, "Custom Default");
    assert_eq!(draft.description, "Based on Default");
    assert_eq!(draft.colors, ThemeColors::dark_default());

    let draft = EditorDraft::create(Some("ocean"), &locale);
    assert_eq!(draft.name, "Custom Ocean");
    assert_eq!(draft.description, "Based on Ocean");
}

struct Fixture<'a> {
    _runtime: tokio::runtime::Runtime,
    _root: Entity<gpui_kit::base::Root>,
    config: Entity<ConfigState>,
    editor: Entity<ThemeEditor>,
    return_focus: FocusHandle,
    visual: &'a mut VisualTestContext,
}

fn open_editor<'a>(cx: &'a mut TestAppContext, mode: ThemeEditorMode) -> Fixture<'a> {
    cx.update(gpui_kit::init);
    cx.executor().allow_parking();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("the test runtime");
    let config = cx.new(|_| {
        ConfigState::with_writer(AppConfig::default(), runtime.handle(), Arc::new(|_| Ok(())))
    });
    let locale = cx.new(|_| english());
    let mut built = None;
    let (root, visual) = cx.add_window_view(|window, cx| {
        let return_focus = cx.focus_handle();
        let start = ThemeEditorStart {
            mode,
            config: config.clone(),
            locale: locale.clone(),
            theme: DARK,
            return_focus: return_focus.clone(),
        };
        let editor = cx.new(|cx| ThemeEditor::new(start, window, cx));
        built = Some((editor.clone(), return_focus));
        gpui_kit::base::Root::new(editor, window, cx)
    });
    let (editor, return_focus) = built.expect("the editor is built with its window");
    Fixture {
        _runtime: runtime,
        _root: root,
        config,
        editor,
        return_focus,
        visual,
    }
}

fn bounds(visual: &mut VisualTestContext, id: &str) -> Option<Bounds<Pixels>> {
    let selector: &'static str = Box::leak(id.to_string().into_boxed_str());
    visual.debug_bounds(selector)
}

fn click(visual: &mut VisualTestContext, id: &str) {
    visual.update(|window, cx| window.render_frame(cx));
    let target = bounds(visual, id).unwrap_or_else(|| panic!("{id} should be laid out"));
    let center = target.center();
    visual.simulate_mouse_down(center, MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_up(center, MouseButton::Left, Modifiers::default());
    visual.run_until_parked();
}

fn press(visual: &mut VisualTestContext, chord: &str) {
    visual.update(|window, cx| window.render_frame(cx));
    visual.simulate_keystrokes(chord);
    visual.run_until_parked();
    visual.update(|window, cx| window.render_frame(cx));
}

fn modifier() -> &'static str {
    if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    }
}

fn swatch(field: UiColorField) -> String {
    format!("{}-swatch", ui_field_selector(field))
}

#[gpui_kit::test]
fn generate_and_derive_rebuild_the_other_half_of_the_draft(cx: &mut TestAppContext) {
    let Fixture { editor, visual, .. } = open_editor(
        cx,
        ThemeEditorMode::Create {
            base_theme_id: None,
        },
    );

    let expected = visual.update(|_, cx| {
        editor.update(cx, |editor, _| {
            UiColorField::Background.store(&mut editor.colors, "0 100% 50%".to_string());
        });
        let expected = PaletteText::from_theme_colors(editor.read(cx).colors());
        editor.update(cx, |editor, cx| editor.generate_palette(cx));
        assert_eq!(editor.read(cx).palette(), &expected);
        let row = editor
            .read(cx)
            .ui_picker_entity(UiColorField::Background)
            .expect("the background row");
        let palette_row = editor
            .read(cx)
            .terminal_picker_entity(TerminalColorField::Background)
            .expect("the palette background row");
        assert_eq!(palette_row.read(cx).value(), expected.background);
        assert_eq!(
            row.read(cx).props().id,
            ui_field_selector(UiColorField::Background)
        );
        assert_eq!(
            row.read(cx).props().mode,
            crate::settings::theme::color_picker::ColorValueMode::UiHsl
        );
        expected
    });

    let derived = visual.update(|_, cx| {
        let mut palette = expected;
        palette.background = "#102030".to_string();
        editor.update(cx, |editor, _| editor.terminal = palette.clone());
        editor.update(cx, |editor, cx| editor.derive_colors(cx));
        assert_eq!(editor.read(cx).colors(), &derive_theme_colors(&palette));
        let row = editor
            .read(cx)
            .ui_picker_entity(UiColorField::Background)
            .expect("the background row");
        let derived = editor.read(cx).colors().background.clone();
        assert_eq!(row.read(cx).value(), derived);
        derived
    });
    assert!(
        derived.starts_with(|first: char| first.is_ascii_digit()),
        "a derived interface colour is an HSL token: {derived}"
    );
}

#[gpui_kit::test]
fn a_blank_name_disables_save(cx: &mut TestAppContext) {
    let Fixture {
        config,
        editor,
        visual,
        ..
    } = open_editor(
        cx,
        ThemeEditorMode::Create {
            base_theme_id: None,
        },
    );
    assert!(visual.update(|_, cx| editor.read(cx).can_save()));
    press(visual, &format!("{}-a", modifier()));
    press(visual, "backspace");
    assert!(
        !visual.update(|_, cx| editor.read(cx).can_save()),
        "a blank name cannot be saved"
    );
    click(visual, EDITOR_SAVE_ID);
    assert!(
        visual.update(|_, cx| config.read(cx).custom_themes().is_empty()),
        "the disabled Save writes nothing"
    );
    click(visual, EDITOR_NAME_ID);
    visual.simulate_input("Mine");
    visual.update(|window, cx| window.render_frame(cx));
    assert!(visual.update(|_, cx| editor.read(cx).can_save()));
    assert_eq!(
        visual.update(|_, cx| editor.read(cx).name_text().to_string()),
        "Mine"
    );
}

#[gpui_kit::test]
fn editing_a_colour_row_updates_the_draft(cx: &mut TestAppContext) {
    let Fixture { editor, visual, .. } = open_editor(
        cx,
        ThemeEditorMode::Create {
            base_theme_id: None,
        },
    );
    let input = format!(
        "{}-token-input",
        ui_field_selector(UiColorField::Background)
    );
    click(visual, &input);
    press(visual, &format!("{}-a", modifier()));
    visual.simulate_input("10 20% 30%");
    visual.update(|window, cx| window.render_frame(cx));
    assert_eq!(
        visual.update(|_, cx| editor.read(cx).colors().background.clone()),
        "10 20% 30%",
        "the row commits into the editor's draft"
    );
    assert_eq!(
        visual.update(|_, cx| editor.read(cx).name_text().to_string()),
        "Custom Default",
        "editing a colour leaves the metadata alone"
    );
}

#[gpui_kit::test]
fn escape_closes_the_open_picker_before_the_editor(cx: &mut TestAppContext) {
    let Fixture {
        config,
        editor,
        return_focus,
        visual,
        ..
    } = open_editor(
        cx,
        ThemeEditorMode::Create {
            base_theme_id: None,
        },
    );

    click(visual, &swatch(UiColorField::Background));
    assert_eq!(
        visual.update(|_, cx| editor.read(cx).open_picker_count(cx)),
        1
    );
    click(visual, &swatch(UiColorField::Foreground));
    assert_eq!(
        visual.update(|_, cx| editor.read(cx).open_picker_count(cx)),
        1,
        "opening a second picker closes the first"
    );
    let background_open = visual.update(|_, cx| {
        editor
            .read(cx)
            .ui_picker_entity(UiColorField::Background)
            .expect("the background row")
            .read(cx)
            .is_open()
    });
    assert!(!background_open, "the first picker is the one that closed");

    press(visual, "escape");
    assert_eq!(
        visual.update(|_, cx| editor.read(cx).open_picker_count(cx)),
        0
    );
    visual.update(|window, _| {
        assert!(
            !return_focus.is_focused(window),
            "the picker's Escape does not close the editor"
        );
    });

    press(visual, "escape");
    visual.update(|window, _| {
        assert!(
            return_focus.is_focused(window),
            "closing the editor hands the keyboard back"
        );
    });
    assert!(
        visual.update(|_, cx| config.read(cx).custom_themes().is_empty()),
        "closing the editor writes nothing"
    );
}

#[gpui_kit::test]
fn the_editor_opens_on_the_requested_tab_and_mode(cx: &mut TestAppContext) {
    let Fixture { editor, visual, .. } = open_editor(
        cx,
        ThemeEditorMode::Edit {
            theme_id: "ocean".to_string(),
        },
    );
    visual.update(|_, cx| {
        let editor = editor.read(cx);
        assert_eq!(editor.tab(), EditorTab::Basic);
        assert_eq!(
            editor.mode_for_test(),
            &ThemeEditorMode::Edit {
                theme_id: "ocean".to_string()
            }
        );
        assert_eq!(editor.name_text(), "Ocean");
        assert!(editor.description_text().starts_with("Deep blue"));
    });
    visual.update(|window, cx| window.render_frame(cx));
    let selector = EditorTab::Components.selector();
    click(visual, &selector);
    assert_eq!(
        visual.update(|_, cx| editor.read(cx).tab()),
        EditorTab::Components
    );
}

#[gpui_kit::test]
fn set_theme_keeps_the_modal_palette_opaque_under_window_blur(cx: &mut TestAppContext) {
    let Fixture { editor, visual, .. } = open_editor(
        cx,
        ThemeEditorMode::Create {
            base_theme_id: None,
        },
    );
    visual.update(|_, cx| {
        editor.update(cx, |editor, cx| {
            editor.set_theme(LIGHT.with_card_alpha(0.35), cx);
        });
    });
    assert_eq!(
        visual.update(|_, cx| editor.read(cx).page_theme),
        LIGHT.with_card_alpha(1.0)
    );
}
