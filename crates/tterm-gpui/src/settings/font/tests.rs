//! Headless tests for the Terminal font editor and its preview.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::*;
use gpui_kit::InputEvent as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    IntoElement, Modifiers, MouseButton, Render, ScrollDelta, ScrollEvent, TestAppContext, point,
};
use tterm_core::config::AppConfig;
use tterm_core::config::terminal_font_file::SavedTerminalFont;
use tterm_core::i18n::language::Language;
use tterm_ui::tokens::palette::DARK;

use crate::config_state::{ConfigState, TerminalFontWriter};
use crate::locale::Locale;

struct Probe {
    setting: Entity<FontSetting>,
}

impl Render for Probe {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.setting.update(cx, |setting, cx| setting.section(cx))
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("test runtime")
}

fn editor(
    cx: &mut TestAppContext,
    config: AppConfig,
    writer: TerminalFontWriter,
) -> (tokio::runtime::Runtime, Entity<FontSetting>) {
    cx.update(gpui_kit::init);
    cx.update(|cx| tterm_ui::sync_toolkit_theme(DARK, cx));
    cx.executor().allow_parking();
    let runtime = runtime();
    let config =
        cx.new(|_| ConfigState::with_terminal_font_writer(config, runtime.handle(), writer));
    let locale = cx.new(|_| Locale::new(Language::En));
    let setting = cx.new(|cx| FontSetting::new(config, locale, DARK, cx));
    (runtime, setting)
}

fn show(cx: &mut TestAppContext, setting: Entity<FontSetting>) -> &mut gpui_kit::VisualTestContext {
    let (_, visual) = cx.add_window_view(|_, _| Probe { setting });
    visual
}

fn open(visual: &mut gpui_kit::VisualTestContext, setting: &Entity<FontSetting>) {
    visual.update(|window, cx| {
        setting.update(cx, |setting, cx| setting.open_page(window, cx));
    });
}

/// Activates the test window so GPUI dispatches focus events to the inputs.
fn activate(visual: &mut gpui_kit::VisualTestContext) {
    visual.update(|window, cx| {
        window.activate_window();
        window.render_frame(cx);
    });
    visual.run_until_parked();
}

fn click(visual: &mut gpui_kit::VisualTestContext, id: &'static str) {
    visual.update(|window, cx| window.render_frame(cx));
    let bounds = visual
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} should be laid out"));
    let center = bounds.center();
    visual.simulate_mouse_down(center, MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_up(center, MouseButton::Left, Modifiers::default());
    visual.update(|window, cx| window.render_frame(cx));
}

fn save_echo(attempts: Arc<Mutex<Vec<(String, u16)>>>) -> TerminalFontWriter {
    Arc::new(move |family, size| {
        attempts
            .lock()
            .expect("font attempts")
            .push((family.clone(), size));
        Ok(SavedTerminalFont { family, size })
    })
}

#[gpui_kit::test]
fn the_draft_previews_before_save_and_cancel_restores_the_saved_values(cx: &mut TestAppContext) {
    let attempts = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(
        cx,
        AppConfig {
            font_family: "Menlo, monospace".to_string(),
            font_size: 14,
            ..AppConfig::default()
        },
        save_echo(Arc::clone(&attempts)),
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    visual.update(|window, cx| {
        setting.update(cx, |setting, cx| {
            setting.set_draft("\"Fira Code\", monospace", "18", window, cx)
        });
    });
    visual.update(|_, cx| {
        let setting = setting.read(cx);
        assert_eq!(setting.preview_family(cx), "Fira Code");
        assert_eq!(setting.preview_size(cx), 18);
        assert!(!setting.saved());
    });
    assert!(attempts.lock().expect("font attempts").is_empty());

    visual.update(|window, cx| {
        setting.update(cx, |setting, cx| setting.cancel(window, cx));
    });
    visual.update(|_, cx| {
        let setting = setting.read(cx);
        assert_eq!(setting.family(cx), "Menlo, monospace");
        assert_eq!(setting.size(cx), "14");
        assert_eq!(setting.preview_size(cx), 14);
    });
    assert!(attempts.lock().expect("font attempts").is_empty());
}

#[gpui_kit::test]
fn saving_publishes_the_values_the_writer_read_back(cx: &mut TestAppContext) {
    let attempts = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(cx, AppConfig::default(), save_echo(Arc::clone(&attempts)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    visual.update(|window, cx| {
        setting.update(cx, |setting, cx| {
            setting.set_draft("\"Fira Code\", monospace", "21", window, cx)
        });
    });
    visual.update(|window, cx| {
        setting.update(cx, |setting, cx| setting.submit(window, cx));
    });
    wait_until(visual, |cx| setting.read(cx).saved());
    visual.update(|_, cx| {
        let config = setting.read(cx).config.read(cx).config();
        assert_eq!(
            (config.font_family.as_str(), config.font_size),
            ("\"Fira Code\", monospace", 21)
        );
        assert_eq!(
            *attempts.lock().expect("font attempts"),
            vec![("\"Fira Code\", monospace".to_string(), 21)]
        );
        assert!(setting.read(cx).error().is_none());
    });
}

#[gpui_kit::test]
fn a_failed_save_keeps_the_draft_and_retry_commits_it(cx: &mut TestAppContext) {
    let attempts = Arc::new(Mutex::new(Vec::new()));
    let failures = Arc::new(AtomicUsize::new(1));
    let remaining = Arc::clone(&failures);
    let recorded = Arc::clone(&attempts);
    let writer: TerminalFontWriter = Arc::new(move |family, size| {
        recorded
            .lock()
            .expect("font attempts")
            .push((family.clone(), size));
        if remaining.fetch_sub(1, Ordering::SeqCst) > 0 {
            Err("disk is full".to_string())
        } else {
            Ok(SavedTerminalFont { family, size })
        }
    });
    let (_runtime, setting) = editor(cx, AppConfig::default(), writer);
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    visual.update(|window, cx| {
        setting.update(cx, |setting, cx| {
            setting.set_draft("Menlo, monospace", "18", window, cx)
        });
    });
    visual.update(|window, cx| {
        setting.update(cx, |setting, cx| setting.submit(window, cx));
    });
    wait_until(visual, |cx| {
        !setting.read(cx).is_saving() && setting.read(cx).error().is_some()
    });
    visual.update(|_, cx| {
        let setting = setting.read(cx);
        assert_eq!(setting.family(cx), "Menlo, monospace");
        assert_eq!(setting.size(cx), "18");
        assert_eq!(setting.error(), Some("disk is full"));
        assert_eq!(
            setting.config.read(cx).config().font_family,
            AppConfig::default().font_family
        );
    });

    visual.update(|window, cx| {
        setting.update(cx, |setting, cx| setting.submit(window, cx));
    });
    wait_until(visual, |cx| setting.read(cx).saved());
    visual.update(|_, cx| {
        assert_eq!(
            setting.read(cx).config.read(cx).config().font_family,
            "Menlo, monospace"
        );
        assert_eq!(attempts.lock().expect("font attempts").len(), 2);
    });
}

#[gpui_kit::test]
fn system_fonts_are_filtered_by_search_and_nerd_fonts_can_be_isolated(cx: &mut TestAppContext) {
    let (_runtime, setting) = editor(
        cx,
        AppConfig::default(),
        save_echo(Arc::new(Mutex::new(Vec::new()))),
    );
    setting.update(cx, |setting, cx| {
        setting.set_system_fonts(vec![
            "Menlo".to_string(),
            "JetBrains Mono Nerd Font".to_string(),
            "Fira Code Nerd Font".to_string(),
        ]);
        cx.notify();
    });
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    visual.update(|window, cx| {
        setting.update(cx, |setting, cx| {
            setting.set_search("fira", window, cx);
        });
    });
    visual.update(|_, cx| {
        assert_eq!(
            setting.read(cx).visible_fonts(cx),
            vec!["Fira Code Nerd Font"]
        );
    });
    visual.update(|window, cx| {
        setting.update(cx, |setting, cx| {
            setting.set_search("", window, cx);
            setting.show_nerd_fonts_only = true;
        });
    });
    visual.update(|_, cx| {
        assert_eq!(
            setting.read(cx).visible_fonts(cx),
            vec!["JetBrains Mono Nerd Font", "Fira Code Nerd Font"]
        );
    });
}

#[gpui_kit::test]
fn the_custom_size_input_matches_the_preset_height_and_alignment(cx: &mut TestAppContext) {
    let (_runtime, setting) = editor(
        cx,
        AppConfig::default(),
        save_echo(Arc::new(Mutex::new(Vec::new()))),
    );
    let visual = show(cx, setting.clone());
    visual.simulate_resize(gpui_kit::size(px(900.0), px(1200.0)));
    open(visual, &setting);
    visual.update(|window, cx| window.render_frame(cx));

    let input = visual
        .debug_bounds(SIZE_INPUT_ID)
        .expect("the custom size input is laid out");
    let preset = visual
        .debug_bounds("settings-font-size-14")
        .expect("the 14 px preset is laid out");
    assert_eq!(input.size.height.as_f32(), 24.0);
    assert_eq!(preset.size.height.as_f32(), 24.0);
    let input_center = input.origin.y.as_f32() + input.size.height.as_f32() / 2.0;
    let preset_center = preset.origin.y.as_f32() + preset.size.height.as_f32() / 2.0;
    assert!(
        (input_center - preset_center).abs() < 0.5,
        "the custom size input should vertically align with the presets"
    );
}

#[gpui_kit::test]
fn the_family_clear_button_empties_the_family_field(cx: &mut TestAppContext) {
    let (_runtime, setting) = editor(
        cx,
        AppConfig {
            font_family: "Menlo, monospace".to_string(),
            ..AppConfig::default()
        },
        save_echo(Arc::new(Mutex::new(Vec::new()))),
    );
    let visual = show(cx, setting.clone());
    visual.simulate_resize(gpui_kit::size(px(900.0), px(1200.0)));
    open(visual, &setting);
    activate(visual);
    visual.update(|window, cx| window.render_frame(cx));

    assert!(
        visual.debug_bounds(FAMILY_CLEAR_ID).is_some(),
        "a saved family shows its clear button"
    );
    click(visual, FAMILY_CLEAR_ID);
    visual.update(|_, cx| {
        assert_eq!(setting.read(cx).family(cx), "");
        assert_eq!(setting.read(cx).error(), None);
        assert!(!setting.read(cx).saved());
    });
    assert!(
        visual.debug_bounds(FAMILY_CLEAR_ID).is_none(),
        "the clear button hides once the field is empty"
    );
}

#[gpui_kit::test]
fn the_search_clear_button_clears_the_query_and_restores_the_font_list(cx: &mut TestAppContext) {
    let (_runtime, setting) = editor(
        cx,
        AppConfig::default(),
        save_echo(Arc::new(Mutex::new(Vec::new()))),
    );
    setting.update(cx, |setting, cx| {
        setting.set_system_fonts(vec![
            "Menlo".to_string(),
            "Fira Code".to_string(),
            "JetBrains Mono".to_string(),
        ]);
        cx.notify();
    });
    let visual = show(cx, setting.clone());
    visual.simulate_resize(gpui_kit::size(px(900.0), px(1200.0)));
    open(visual, &setting);
    activate(visual);
    visual.update(|window, cx| window.render_frame(cx));

    assert!(visual.debug_bounds(SEARCH_INPUT_ID).is_some());
    assert!(
        visual.debug_bounds(SEARCH_CLEAR_ID).is_none(),
        "an empty search should not show a clear button"
    );
    assert!(visual.debug_bounds("settings-font-row-2").is_some());

    click(visual, SEARCH_INPUT_ID);
    visual.simulate_input("fira");
    visual.update(|window, cx| window.render_frame(cx));
    visual.update(|_, cx| {
        assert_eq!(setting.read(cx).search_value(cx), "fira");
        assert_eq!(
            setting.read(cx).visible_fonts(cx),
            vec!["Fira Code".to_string()]
        );
    });
    assert!(
        visual.debug_bounds(SEARCH_CLEAR_ID).is_some(),
        "typing a query should show the clear button"
    );
    assert!(visual.debug_bounds("settings-font-row-1").is_none());

    click(visual, SEARCH_CLEAR_ID);
    visual.update(|_, cx| {
        assert_eq!(setting.read(cx).search_value(cx), "");
        assert_eq!(
            setting.read(cx).visible_fonts(cx),
            vec![
                "Menlo".to_string(),
                "Fira Code".to_string(),
                "JetBrains Mono".to_string()
            ]
        );
    });
    assert!(visual.debug_bounds(SEARCH_CLEAR_ID).is_none());
    assert!(visual.debug_bounds("settings-font-row-2").is_some());
}

#[test]
fn the_custom_size_accepts_only_the_shared_range() {
    assert_eq!(parse_size("14"), Ok(14));
    assert_eq!(parse_size(" 6 "), Ok(6));
    assert_eq!(parse_size("72"), Ok(72));
    assert_eq!(parse_size("5"), Err(keys::FONT_SETTINGS_SIZE_RANGE));
    assert_eq!(parse_size("73"), Err(keys::FONT_SETTINGS_SIZE_RANGE));
    assert_eq!(parse_size(""), Err(keys::FONT_SETTINGS_SIZE_REQUIRED));
    assert_eq!(parse_size("14.5"), Err(keys::FONT_SETTINGS_SIZE_INVALID));
}

#[test]
fn the_spacing_fields_accept_the_react_ranges_and_precision() {
    assert_eq!(parse_line_height("1"), Ok(1.0));
    assert_eq!(parse_line_height("1.236"), Ok(1.24));
    assert_eq!(parse_line_height("2"), Ok(2.0));
    assert_eq!(
        parse_line_height(""),
        Err(keys::FONT_SETTINGS_LINE_HEIGHT_REQUIRED)
    );
    assert_eq!(
        parse_line_height("tall"),
        Err(keys::FONT_SETTINGS_LINE_HEIGHT_INVALID)
    );
    assert_eq!(
        parse_line_height("NaN"),
        Err(keys::FONT_SETTINGS_LINE_HEIGHT_INVALID)
    );
    assert_eq!(
        parse_line_height("0.5"),
        Err(keys::FONT_SETTINGS_LINE_HEIGHT_RANGE)
    );
    assert_eq!(
        parse_line_height("2.01"),
        Err(keys::FONT_SETTINGS_LINE_HEIGHT_RANGE)
    );

    assert_eq!(parse_letter_spacing("-5"), Ok(-5));
    assert_eq!(parse_letter_spacing("0"), Ok(0));
    assert_eq!(parse_letter_spacing("10"), Ok(10));
    assert_eq!(
        parse_letter_spacing(""),
        Err(keys::FONT_SETTINGS_LETTER_SPACING_REQUIRED)
    );
    assert_eq!(
        parse_letter_spacing("1.5"),
        Err(keys::FONT_SETTINGS_LETTER_SPACING_INVALID)
    );
    assert_eq!(
        parse_letter_spacing("-6"),
        Err(keys::FONT_SETTINGS_LETTER_SPACING_RANGE)
    );
    assert_eq!(
        parse_letter_spacing("11"),
        Err(keys::FONT_SETTINGS_LETTER_SPACING_RANGE)
    );
    assert_eq!(
        parse_letter_spacing("1000"),
        Err(keys::FONT_SETTINGS_LETTER_SPACING_RANGE)
    );
}

#[gpui_kit::test]
fn page_values_returns_every_draft_and_focuses_the_invalid_spacing_field(cx: &mut TestAppContext) {
    let (_runtime, setting) = editor(
        cx,
        AppConfig::default(),
        save_echo(Arc::new(Mutex::new(Vec::new()))),
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    visual.update(|window, cx| {
        setting.update(cx, |setting, cx| {
            setting.set_draft("  Fira Code, monospace  ", "18", window, cx);
            setting.set_spacing_draft("1.236", "-3", window, cx);
            assert_eq!(
                setting.page_values(window, cx),
                Some(("Fira Code, monospace".to_string(), 18, 1.24, -3))
            );

            setting.set_spacing_draft("2.5", "0", window, cx);
            assert!(setting.page_values(window, cx).is_none());
            assert_eq!(
                setting.error(),
                Some("Line height must be between 1 and 2.")
            );
            assert!(
                setting
                    .line_height_focus(cx)
                    .is_some_and(|focus| focus.is_focused(window))
            );

            setting.set_spacing_draft("1.25", "11", window, cx);
            assert!(setting.page_values(window, cx).is_none());
            assert_eq!(
                setting.error(),
                Some("Letter spacing must be between -5 and 10 pixels.")
            );
            assert!(
                setting
                    .letter_spacing_focus(cx)
                    .is_some_and(|focus| focus.is_focused(window))
            );
        });
    });
}

#[gpui_kit::test]
fn page_save_result_shows_status_and_restores_the_saved_draft(cx: &mut TestAppContext) {
    let attempts = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(
        cx,
        AppConfig {
            font_family: "Menlo, monospace".to_string(),
            font_size: 14,
            terminal_line_height: 1.2,
            terminal_letter_spacing: 1,
            ..AppConfig::default()
        },
        save_echo(Arc::clone(&attempts)),
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    visual.update(|window, cx| {
        setting.update(cx, |setting, cx| {
            setting.set_draft("\"Fira Code\", monospace", "18", window, cx);
            setting.set_spacing_draft("1.8", "4", window, cx);
            setting.page_save_result(Err("disk is full".to_string()), window, cx);
            assert_eq!(setting.error(), Some("disk is full"));
            assert!(!setting.saved());
            assert_eq!(setting.family(cx), "\"Fira Code\", monospace");
            assert_eq!(setting.line_height(cx), "1.8");
        });
        window.render_frame(cx);
    });
    assert!(visual.debug_bounds(ERROR_ID).is_some());
    assert!(visual.debug_bounds(SAVED_ID).is_none());

    visual.update(|window, cx| {
        setting.update(cx, |setting, cx| {
            setting.page_save_result(Ok(()), window, cx);
            assert!(setting.error().is_none());
            assert!(setting.saved());
            assert_eq!(setting.family(cx), "Menlo, monospace");
            assert_eq!(setting.size(cx), "14");
            assert_eq!(setting.line_height(cx), "1.2");
            assert_eq!(setting.letter_spacing(cx), "1");
        });
        window.render_frame(cx);
    });
    assert!(visual.debug_bounds(ERROR_ID).is_none());
    assert!(visual.debug_bounds(SAVED_ID).is_some());
    assert!(attempts.lock().expect("font attempts").is_empty());
}

#[gpui_kit::test]
fn enter_emits_the_page_submit_event_instead_of_writing_the_font(cx: &mut TestAppContext) {
    let attempts = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(cx, AppConfig::default(), save_echo(Arc::clone(&attempts)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    let submits = Arc::new(AtomicUsize::new(0));
    let recorded = Arc::clone(&submits);
    visual.update(|_, cx| {
        cx.subscribe(&setting, move |_, _: &FontPageSubmit, _| {
            recorded.fetch_add(1, Ordering::SeqCst);
        })
        .detach();
    });
    visual.update(|window, cx| {
        setting.update(cx, |setting, cx| setting.focus_family(window, cx));
        window.render_frame(cx);
    });
    visual.simulate_keystrokes("enter");
    assert_eq!(submits.load(Ordering::SeqCst), 1);
    assert!(attempts.lock().expect("font attempts").is_empty());
}

#[gpui_kit::test]
fn the_preview_follows_line_height_and_letter_spacing(cx: &mut TestAppContext) {
    let (_runtime, setting) = editor(
        cx,
        AppConfig {
            font_family: "Menlo, monospace".to_string(),
            font_size: 20,
            ..AppConfig::default()
        },
        save_echo(Arc::new(Mutex::new(Vec::new()))),
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    visual.update(|window, cx| {
        setting.update(cx, |setting, cx| {
            setting.set_spacing_draft("1", "0", window, cx);
        });
        window.render_frame(cx);
    });
    let compact = visual
        .debug_bounds(PREVIEW_ID)
        .expect("the preview box is rendered")
        .size
        .height
        .as_f32();
    let nerd_height = visual
        .debug_bounds(NERD_PREVIEW_ID)
        .expect("the Nerd Font preview is rendered")
        .size
        .height
        .as_f32();
    assert!(visual.debug_bounds(PREVIEW_TEXT_ID).is_some());
    assert!(visual.debug_bounds(PREVIEW_SPACED_ID).is_none());

    visual.update(|window, cx| {
        setting.update(cx, |setting, cx| {
            setting.set_spacing_draft("2", "4", window, cx);
        });
        window.render_frame(cx);
    });
    let tall = visual
        .debug_bounds(PREVIEW_ID)
        .expect("the preview box is rendered")
        .size
        .height
        .as_f32();
    assert!(tall > compact);
    assert!(visual.debug_bounds(PREVIEW_TEXT_ID).is_none());
    assert!(visual.debug_bounds(PREVIEW_SPACED_ID).is_some());
    assert_eq!(
        visual
            .debug_bounds(NERD_PREVIEW_ID)
            .expect("the Nerd Font preview is rendered")
            .size
            .height
            .as_f32(),
        nerd_height,
        "the Nerd Font preview keeps its fixed line height"
    );

    visual.update(|window, cx| {
        setting.update(cx, |setting, cx| {
            setting.set_spacing_draft("1", "-5", window, cx);
        });
        window.render_frame(cx);
    });
    assert!(
        visual.debug_bounds(PREVIEW_SPACED_ID).is_some(),
        "negative spacing uses the shaped-glyph canvas too"
    );
}

fn wait_until(
    visual: &mut gpui_kit::VisualTestContext,
    mut condition: impl FnMut(&gpui_kit::App) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if visual.update(|_, cx| condition(cx)) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for the save");
        visual.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Test access to the draft and the picker state.
impl FontSetting {
    pub(crate) fn family(&self, cx: &App) -> String {
        self.family_value(cx)
    }

    pub(crate) fn size(&self, cx: &App) -> String {
        self.size_value(cx)
    }

    pub(crate) fn line_height(&self, cx: &App) -> String {
        self.line_height_value(cx)
    }

    pub(crate) fn letter_spacing(&self, cx: &App) -> String {
        self.letter_spacing_value(cx)
    }

    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub(crate) fn is_saving(&self) -> bool {
        self.saving
    }

    pub(crate) fn saved(&self) -> bool {
        self.saved
    }

    pub(crate) fn system_fonts(&self) -> &[String] {
        self.system_fonts.as_deref().unwrap_or(&[])
    }

    pub(crate) fn family_focus(&self, cx: &App) -> Option<FocusHandle> {
        self.family_input
            .as_ref()
            .map(|input| input.read(cx).presentation().focus_handle().clone())
    }

    pub(crate) fn size_focus(&self, cx: &App) -> Option<FocusHandle> {
        self.size_input
            .as_ref()
            .map(|input| input.read(cx).presentation().focus_handle().clone())
    }

    pub(crate) fn line_height_focus(&self, cx: &App) -> Option<FocusHandle> {
        self.line_height_input
            .as_ref()
            .map(|input| input.read(cx).presentation().focus_handle().clone())
    }

    pub(crate) fn letter_spacing_focus(&self, cx: &App) -> Option<FocusHandle> {
        self.letter_spacing_input
            .as_ref()
            .map(|input| input.read(cx).presentation().focus_handle().clone())
    }

    pub(crate) fn family_placeholder(&self, cx: &App) -> String {
        self.family_input
            .as_ref()
            .map(|input| input.read(cx).presentation().placeholder().to_string())
            .unwrap_or_default()
    }

    pub(crate) fn set_draft(
        &mut self,
        family: &str,
        size: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(input) = &self.family_input {
            input.update(cx, |state, cx| state.set_value(family, window, cx));
        }
        if let Some(input) = &self.size_input {
            input.update(cx, |state, cx| state.set_value(size, window, cx));
        }
        self.error = None;
        self.saved = false;
        cx.notify();
    }

    pub(crate) fn set_spacing_draft(
        &mut self,
        line_height: &str,
        letter_spacing: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(input) = &self.line_height_input {
            input.update(cx, |state, cx| state.set_value(line_height, window, cx));
        }
        if let Some(input) = &self.letter_spacing_input {
            input.update(cx, |state, cx| state.set_value(letter_spacing, window, cx));
        }
        self.error = None;
        self.saved = false;
        cx.notify();
    }

    pub(crate) fn set_search(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = &self.font_search_input {
            input.update(cx, |state, cx| state.set_value(text, window, cx));
        }
        cx.notify();
    }

    pub(crate) fn font_list_scroll_offset(&self) -> f32 {
        self.font_list_scroll
            .0
            .borrow()
            .base_handle
            .offset()
            .y
            .as_f32()
    }
}

#[gpui_kit::test]
fn font_list_virtualizes_large_system_font_lists(cx: &mut TestAppContext) {
    let (_runtime, setting) = editor(
        cx,
        AppConfig::default(),
        save_echo(Arc::new(Mutex::new(Vec::new()))),
    );
    let fonts: Vec<String> = (0..500).map(|index| format!("Font {index:03}")).collect();
    setting.update(cx, |setting, cx| {
        setting.set_system_fonts(fonts);
        cx.notify();
    });
    let visual = show(cx, setting.clone());
    visual.simulate_resize(gpui_kit::size(px(800.0), px(1200.0)));
    open(visual, &setting);
    visual.update(|window, cx| window.render_frame(cx));

    assert!(visual.debug_bounds(FONT_LIST_ID).is_some());
    assert!(
        visual.debug_bounds("settings-font-row-0").is_some(),
        "the first visible font row should render"
    );
    assert!(
        visual.debug_bounds("settings-font-row-499").is_none(),
        "off-screen font rows should not be built or shaped on the first frame"
    );

    visual.update(|window, cx| {
        setting.update(cx, |setting, cx| setting.set_search("Font 499", window, cx));
        window.render_frame(cx);
    });
    assert!(
        visual.debug_bounds("settings-font-row-0").is_some(),
        "filtering should surface the matching row at index 0"
    );
}

fn visible_font_rows(visual: &mut gpui_kit::VisualTestContext) -> Vec<usize> {
    (0..40)
        .filter(|index| {
            let selector: &'static str =
                Box::leak(format!("{FONT_ROW_PREFIX}{index}").into_boxed_str());
            visual.debug_bounds(selector).is_some()
        })
        .collect()
}

fn scroll_font_list(visual: &mut gpui_kit::VisualTestContext, delta: ScrollDelta) {
    let center = visual
        .debug_bounds(FONT_LIST_ID)
        .expect("the font list is laid out")
        .center();
    visual.update(|window, cx| {
        window.dispatch_event(
            ScrollEvent {
                position: center,
                delta,
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
        window.render_frame(cx);
    });
}

fn font_list_offset(setting: &FontSetting) -> f32 {
    setting.font_list_scroll_offset()
}

fn drag_font_list_scrollbar(visual: &mut gpui_kit::VisualTestContext, delta_y: f32) {
    let list = visual
        .debug_bounds(FONT_LIST_ID)
        .expect("the font list is laid out");
    let start = point(
        list.origin.x + list.size.width - px(13.0),
        list.origin.y + px(20.0),
    );
    let end = start + point(px(0.0), px(delta_y));
    visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    visual.update(|window, cx| window.render_frame(cx));
    visual.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
    visual.update(|window, cx| window.render_frame(cx));
    visual.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    visual.update(|window, cx| window.render_frame(cx));
}

#[gpui_kit::test]
fn mouse_wheel_scrolls_the_font_list_and_scrolls_back_to_the_first_row(cx: &mut TestAppContext) {
    let (_runtime, setting) = editor(
        cx,
        AppConfig::default(),
        save_echo(Arc::new(Mutex::new(Vec::new()))),
    );
    let fonts: Vec<String> = (0..200).map(|index| format!("Font {index:03}")).collect();
    setting.update(cx, |setting, cx| {
        setting.set_system_fonts(fonts);
        cx.notify();
    });
    let visual = show(cx, setting.clone());
    visual.simulate_resize(gpui_kit::size(px(800.0), px(1200.0)));
    open(visual, &setting);
    visual.update(|window, cx| window.render_frame(cx));

    let initial_offset = visual.update(|_, cx| font_list_offset(setting.read(cx)));
    assert_eq!(initial_offset, 0.0);
    let initial_rows = visible_font_rows(visual);
    assert_eq!(initial_rows.first(), Some(&0));
    assert!(!initial_rows.contains(&30), "{initial_rows:?}");
    let initial_last = *initial_rows.last().expect("the first rows are visible");

    scroll_font_list(visual, ScrollDelta::Lines(point(0.0, -3.0)));
    let after_lines = visual.update(|_, cx| font_list_offset(setting.read(cx)));
    assert!(
        after_lines < 0.0,
        "wheel lines should scroll the font list, offset={after_lines}"
    );
    let line_rows = visible_font_rows(visual);
    assert!(!line_rows.contains(&0), "{line_rows:?}");
    assert!(
        line_rows.iter().any(|index| *index > initial_last),
        "later rows should appear after wheel lines, before={initial_rows:?}, after={line_rows:?}"
    );

    scroll_font_list(visual, ScrollDelta::Pixels(point(px(0.0), px(-100.0))));
    let after_pixels = visual.update(|_, cx| font_list_offset(setting.read(cx)));
    assert!(
        after_pixels < after_lines - 50.0,
        "pixel wheel deltas should scroll further, before={after_lines}, after={after_pixels}"
    );
    assert!(!visible_font_rows(visual).contains(&0));

    scroll_font_list(visual, ScrollDelta::Pixels(point(px(0.0), px(1000.0))));
    let restored = visual.update(|_, cx| font_list_offset(setting.read(cx)));
    assert_eq!(restored, 0.0);
    assert!(visible_font_rows(visual).contains(&0));
}

#[gpui_kit::test]
fn dragging_the_font_list_scrollbar_scrolls_the_list(cx: &mut TestAppContext) {
    let (_runtime, setting) = editor(
        cx,
        AppConfig::default(),
        save_echo(Arc::new(Mutex::new(Vec::new()))),
    );
    let fonts: Vec<String> = (0..200).map(|index| format!("Font {index:03}")).collect();
    setting.update(cx, |setting, cx| {
        setting.set_system_fonts(fonts);
        cx.notify();
    });
    let visual = show(cx, setting.clone());
    visual.simulate_resize(gpui_kit::size(px(800.0), px(1200.0)));
    open(visual, &setting);
    visual.update(|window, cx| window.render_frame(cx));

    assert_eq!(
        visual.update(|_, cx| font_list_offset(setting.read(cx))),
        0.0
    );
    let initial_rows = visible_font_rows(visual);
    drag_font_list_scrollbar(visual, 5.0);
    assert!(
        visual.update(|_, cx| font_list_offset(setting.read(cx))) < 0.0,
        "dragging the scrollbar thumb must scroll the font list"
    );
    let rows = visible_font_rows(visual);
    assert!(!rows.contains(&0), "row 0 should scroll out: {rows:?}");
    assert!(
        rows.iter()
            .any(|index| *index > *initial_rows.last().expect("rows visible")),
        "later rows should appear: before={initial_rows:?}, after={rows:?}"
    );
}

#[gpui_kit::test]
fn dragging_a_short_font_list_scrollbar_does_not_scroll(cx: &mut TestAppContext) {
    let (_runtime, setting) = editor(
        cx,
        AppConfig::default(),
        save_echo(Arc::new(Mutex::new(Vec::new()))),
    );
    setting.update(cx, |setting, cx| {
        setting.set_system_fonts(vec![
            "Menlo".to_string(),
            "Fira Code".to_string(),
            "JetBrains Mono".to_string(),
        ]);
        cx.notify();
    });
    let visual = show(cx, setting.clone());
    visual.simulate_resize(gpui_kit::size(px(800.0), px(1200.0)));
    open(visual, &setting);
    visual.update(|window, cx| window.render_frame(cx));

    drag_font_list_scrollbar(visual, 40.0);
    assert_eq!(
        visual.update(|_, cx| font_list_offset(setting.read(cx))),
        0.0,
        "a short font list has no thumb to drag"
    );
    assert!(visible_font_rows(visual).contains(&0));
}

#[gpui_kit::test]
fn a_short_font_list_is_not_scrollable(cx: &mut TestAppContext) {
    let (_runtime, setting) = editor(
        cx,
        AppConfig::default(),
        save_echo(Arc::new(Mutex::new(Vec::new()))),
    );
    setting.update(cx, |setting, cx| {
        setting.set_system_fonts(vec![
            "Menlo".to_string(),
            "Fira Code".to_string(),
            "JetBrains Mono".to_string(),
        ]);
        cx.notify();
    });
    let visual = show(cx, setting.clone());
    visual.simulate_resize(gpui_kit::size(px(800.0), px(1200.0)));
    open(visual, &setting);
    visual.update(|window, cx| window.render_frame(cx));
    let scrollable = visual.update(|_, cx| setting.read(cx).font_list_scroll.is_scrollable());
    assert!(!scrollable);
}

#[cfg(target_os = "windows")]
#[test]
fn windows_system_fonts_all_resolve_in_directwrite() {
    let fonts = tterm_core::fonts::list_fonts_sync();
    assert!(!fonts.is_empty(), "Windows should list installed fonts");
    let platform = gpui_kit::platform::current_platform(false);
    let text_system = platform.text_system();
    let misses: Vec<&str> = fonts
        .iter()
        .filter(|name| {
            text_system
                .font_id(&gpui_kit::font((*name).clone()))
                .is_err()
        })
        .map(String::as_str)
        .collect();
    assert!(
        misses.is_empty(),
        "every enumerated Windows font should resolve in DirectWrite without triggering refreshes, misses={misses:?}"
    );
}
