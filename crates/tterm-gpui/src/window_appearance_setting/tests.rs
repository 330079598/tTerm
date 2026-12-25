//! Headless tests for the Interface and Window groups.
//!
//! Each test drives the real section, clicks a control and waits for the
//! injected writer to answer, because the only write path is the shared
//! [`ConfigState`] save.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    App, IntoElement, Modifiers, MouseButton, Render, TestAppContext, VisualTestContext, Window,
};
use tterm_core::config::AppConfig;
use tterm_core::config::limits::{WINDOW_BLUR_RADIUS_RANGE, WINDOW_OPACITY_PERCENT_RANGE};
use tterm_core::config::window_appearance_file::WindowAppearanceEdit;
use tterm_core::i18n::language::Language;
use tterm_ui::tokens::palette::{DARK, LIGHT};

use super::*;
use crate::config_state::window_appearance::WindowAppearanceWriter;

/// A view that renders only the section, so a click finds its selector.
struct Probe {
    setting: Entity<WindowAppearanceSetting>,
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

/// The saved values every test starts from, independent of the host locale.
fn english_config() -> AppConfig {
    AppConfig {
        language: "en".to_string(),
        ..AppConfig::default()
    }
}

fn editor(
    cx: &mut TestAppContext,
    config: AppConfig,
    writer: WindowAppearanceWriter,
) -> (tokio::runtime::Runtime, Entity<WindowAppearanceSetting>) {
    cx.update(gpui_kit::init);
    cx.executor().allow_parking();
    let runtime = runtime();
    let config =
        cx.new(|_| ConfigState::with_window_appearance_writer(config, runtime.handle(), writer));
    let locale = cx.new(|_| Locale::new(Language::En));
    let setting = cx.new(|cx| WindowAppearanceSetting::new(config, locale, DARK, cx));
    (runtime, setting)
}

fn show(
    cx: &mut TestAppContext,
    setting: Entity<WindowAppearanceSetting>,
) -> &mut VisualTestContext {
    let (_, visual) = cx.add_window_view(|_, _| Probe { setting });
    visual
}

fn render(visual: &mut VisualTestContext) {
    visual.update(|window, cx| window.render_frame(cx));
}

/// Clicks the element a debug selector names, through the pointer path.
///
/// The debug-selector lookup requires a `'static` id; leaking one test string
/// per click keeps the generated slider ids usable.
fn click_selector(visual: &mut VisualTestContext, selector: &str) {
    let selector: &'static str = Box::leak(selector.to_string().into_boxed_str());
    render(visual);
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} should be laid out"));
    let center = bounds.center();
    visual.simulate_mouse_down(center, MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_up(center, MouseButton::Left, Modifiers::default());
    render(visual);
}

fn wait_until(visual: &mut VisualTestContext, mut condition: impl FnMut(&App) -> bool) {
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

/// Clicks a control and waits for the write it starts to report back.
fn click_and_wait(
    visual: &mut VisualTestContext,
    setting: &Entity<WindowAppearanceSetting>,
    selector: &str,
) {
    click_selector(visual, selector);
    wait_until(visual, |cx| !setting.read(cx).is_saving());
}

fn recording_writer(writes: Arc<Mutex<Vec<WindowAppearanceEdit>>>) -> WindowAppearanceWriter {
    Arc::new(move |edit| {
        writes
            .lock()
            .expect("window appearance writes")
            .push(edit.clone());
        Ok(())
    })
}

#[gpui_kit::test]
fn the_scale_slider_steps_by_ten_and_reset_returns_to_one_hundred(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());

    let increment = format!("{UI_SCALE_SLIDER_ID}-inc");
    click_and_wait(visual, &setting, &increment);
    let scale = visual.update(|_, cx| setting.read(cx).config.read(cx).config().ui_scale_percent);
    assert_eq!(scale, 110);
    click_and_wait(visual, &setting, &increment);
    let scale = visual.update(|_, cx| setting.read(cx).config.read(cx).config().ui_scale_percent);
    assert_eq!(scale, 120);

    click_and_wait(visual, &setting, UI_SCALE_RESET_ID);
    visual.update(|_, cx| {
        assert_eq!(
            setting.read(cx).config.read(cx).config().ui_scale_percent,
            100
        );
        assert!(setting.read(cx).error().is_none());
    });

    let edits = writes.lock().expect("window appearance writes");
    assert_eq!(edits.len(), 3);
    assert_eq!(edits[0].ui_scale_percent, Some(110));
    assert_eq!(edits[1].ui_scale_percent, Some(120));
    assert_eq!(edits[2].ui_scale_percent, Some(100));
}

#[gpui_kit::test]
fn choosing_classic_then_islands_saves_each_style(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());

    render(visual);
    assert!(visual.debug_bounds(UI_STYLE_CLASSIC_ID).is_some());
    assert!(visual.debug_bounds(UI_STYLE_ISLANDS_ID).is_some());
    visual.update(|_, cx| {
        assert_eq!(
            setting.read(cx).config.read(cx).config().ui_style,
            "islands"
        );
    });

    click_and_wait(visual, &setting, UI_STYLE_CLASSIC_ID);
    visual.update(|_, cx| {
        assert_eq!(
            setting.read(cx).config.read(cx).config().ui_style,
            "classic"
        );
    });
    click_and_wait(visual, &setting, UI_STYLE_ISLANDS_ID);
    visual.update(|_, cx| {
        assert_eq!(
            setting.read(cx).config.read(cx).config().ui_style,
            "islands"
        );
    });

    let edits = writes.lock().expect("window appearance writes");
    assert_eq!(edits.len(), 2);
    assert_eq!(edits[0].ui_style.as_deref(), Some("classic"));
    assert_eq!(edits[1].ui_style.as_deref(), Some("islands"));
}

#[gpui_kit::test]
fn macos_blur_reveals_the_radius_and_opacity_sliders(cx: &mut TestAppContext) {
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_writer(Arc::new(Mutex::new(Vec::new()))),
    );
    setting.update(cx, |setting, cx| setting.set_platform(Platform::MacOs, cx));
    let visual = show(cx, setting.clone());

    render(visual);
    assert!(visual.debug_bounds(WINDOW_SECTION_ID).is_some());
    assert!(
        visual.debug_bounds(WINDOW_BLUR_RADIUS_ROW_ID).is_none(),
        "the radius waits for the blur switch"
    );

    click_and_wait(visual, &setting, WINDOW_BLUR_SWITCH_ID);
    render(visual);
    assert!(visual.debug_bounds(WINDOW_BLUR_RADIUS_ROW_ID).is_some());
    assert!(visual.debug_bounds(WINDOW_OPACITY_ROW_ID).is_some());
    assert!(
        visual.debug_bounds(WINDOW_BLUR_MATERIAL_ROW_ID).is_none(),
        "macOS has no backdrop material"
    );
    visual.update(|_, cx| {
        assert!(setting.read(cx).config.read(cx).config().window_blur);
    });

    let increment = format!("{WINDOW_BLUR_RADIUS_SLIDER_ID}-inc");
    click_and_wait(visual, &setting, &increment);
    visual.update(|_, cx| {
        assert_eq!(
            setting.read(cx).config.read(cx).config().window_blur_radius,
            AppConfig::default().window_blur_radius + 1
        );
    });
}

#[gpui_kit::test]
fn windows_blur_reveals_the_material_choice_and_saves_mica(cx: &mut TestAppContext) {
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_writer(Arc::new(Mutex::new(Vec::new()))),
    );
    setting.update(cx, |setting, cx| {
        setting.set_platform(Platform::Windows, cx)
    });
    let visual = show(cx, setting.clone());

    click_and_wait(visual, &setting, WINDOW_BLUR_SWITCH_ID);
    render(visual);
    assert!(visual.debug_bounds(WINDOW_BLUR_MATERIAL_ROW_ID).is_some());
    assert!(visual.debug_bounds(WINDOW_OPACITY_ROW_ID).is_some());
    assert!(
        visual.debug_bounds(WINDOW_BLUR_RADIUS_ROW_ID).is_none(),
        "only macOS has a blur radius"
    );

    click_and_wait(visual, &setting, WINDOW_BLUR_MATERIAL_MICA_ID);
    visual.update(|_, cx| {
        assert_eq!(
            setting
                .read(cx)
                .config
                .read(cx)
                .config()
                .window_blur_material,
            "mica"
        );
    });
}

#[gpui_kit::test]
fn linux_shows_the_blur_group_without_the_platform_specific_rows(cx: &mut TestAppContext) {
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_writer(Arc::new(Mutex::new(Vec::new()))),
    );
    setting.update(cx, |setting, cx| setting.set_platform(Platform::Linux, cx));
    let visual = show(cx, setting.clone());

    render(visual);
    assert!(visual.debug_bounds(INTERFACE_SECTION_ID).is_some());
    assert!(
        visual.debug_bounds(WINDOW_SECTION_ID).is_some(),
        "Linux keeps the Window group so a synchronized blur can be turned off"
    );
    assert!(
        visual.debug_bounds(WINDOW_OPACITY_ROW_ID).is_none(),
        "the opacity follows the blur switch"
    );

    click_and_wait(visual, &setting, WINDOW_BLUR_SWITCH_ID);
    render(visual);
    assert!(visual.debug_bounds(WINDOW_OPACITY_ROW_ID).is_some());
    assert!(
        visual.debug_bounds(WINDOW_BLUR_MATERIAL_ROW_ID).is_none(),
        "only Windows has a backdrop material"
    );
    assert!(
        visual.debug_bounds(WINDOW_BLUR_RADIUS_ROW_ID).is_none(),
        "only macOS has a blur radius"
    );
    visual.update(|_, cx| {
        assert!(setting.read(cx).config.read(cx).config().window_blur);
    });
}

#[gpui_kit::test]
fn a_failed_write_shows_its_message_and_keeps_the_saved_style(cx: &mut TestAppContext) {
    let writer: WindowAppearanceWriter = Arc::new(|_| Err("disk is full".to_string()));
    let (_runtime, setting) = editor(cx, english_config(), writer);
    let visual = show(cx, setting.clone());

    click_and_wait(visual, &setting, UI_STYLE_CLASSIC_ID);
    render(visual);
    assert!(visual.debug_bounds(ERROR_ID).is_some());
    visual.update(|_, cx| {
        assert_eq!(setting.read(cx).error(), Some("disk is full"));
        assert_eq!(
            setting.read(cx).config.read(cx).config().ui_style,
            "islands"
        );
    });
}

#[gpui_kit::test]
fn a_new_palette_repaints_the_groups_without_touching_the_saved_values(cx: &mut TestAppContext) {
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_writer(Arc::new(Mutex::new(Vec::new()))),
    );
    let visual = show(cx, setting.clone());

    visual.update(|_, cx| {
        setting.update(cx, |setting, cx| setting.set_theme(LIGHT, cx));
    });
    render(visual);
    assert!(visual.debug_bounds(INTERFACE_SECTION_ID).is_some());
    assert!(visual.debug_bounds(UI_SCALE_ROW_ID).is_some());
    visual.update(|_, cx| {
        assert_eq!(
            setting.read(cx).config.read(cx).config().ui_scale_percent,
            100
        );
    });
}

#[test]
fn a_slider_value_stays_inside_its_range() {
    assert_eq!(stepped_value(-5, WINDOW_BLUR_RADIUS_RANGE, 20), 1);
    assert_eq!(stepped_value(500, WINDOW_BLUR_RADIUS_RANGE, 20), 60);
    assert_eq!(stepped_value(21, WINDOW_BLUR_RADIUS_RANGE, 20), 21);
    assert_eq!(stepped_value(0, WINDOW_OPACITY_PERCENT_RANGE, 70), 30);
    assert_eq!(stepped_value(100, WINDOW_OPACITY_PERCENT_RANGE, 70), 95);
}
