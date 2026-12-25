//! Headless tests for the Interface and Window groups.
//!
//! Each test drives the real section, clicks a control and waits for the
//! injected writer to answer, because the only write path is the shared
//! [`ConfigState`] save.

use std::sync::{Arc, Condvar, Mutex};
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
fn the_scale_slider_fills_its_row_and_keeps_a_draggable_track(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    visual.simulate_resize(gpui_kit::size(gpui_kit::px(900.0), gpui_kit::px(800.0)));
    render(visual);

    let track_selector: &'static str =
        Box::leak(format!("{UI_SCALE_SLIDER_ID}-track").into_boxed_str());
    let track = visual
        .debug_bounds(track_selector)
        .expect("the interface scale slider track should be laid out");
    let reset = visual
        .debug_bounds(UI_SCALE_RESET_ID)
        .expect("the reset button should be laid out");
    let island_gap_slider = visual
        .debug_bounds(UI_ISLAND_GAP_SLIDER_ID)
        .expect("the island gap slider should be laid out");

    assert!(
        f32::from(track.size.width) > 40.0,
        "the scale track should expand into the available action width, got {:?}",
        track.size.width
    );
    let reset_right = f32::from(reset.origin.x + reset.size.width);
    let other_right = f32::from(island_gap_slider.origin.x + island_gap_slider.size.width);
    assert!(
        (reset_right - other_right).abs() < 1.0,
        "the reset button should align with the right edge of the other rows ({reset_right} vs {other_right})"
    );

    // Clicking the middle of the track should jump directly from 100% to 140%.
    let center = track.center();
    visual.simulate_mouse_down(center, MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_up(center, MouseButton::Left, Modifiers::default());
    render(visual);
    wait_until(visual, |cx| !setting.read(cx).is_saving());
    visual.update(|_, cx| {
        assert_eq!(
            setting.read(cx).config.read(cx).config().ui_scale_percent,
            140
        );
    });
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
    assert_eq!(stepped_value(-1, UI_ISLAND_GAP_RANGE, 6), 0);
    assert_eq!(stepped_value(40, UI_ISLAND_GAP_RANGE, 6), 16);
}

struct ReleaseGate(Arc<(Mutex<bool>, Condvar)>);

impl Drop for ReleaseGate {
    fn drop(&mut self) {
        let (lock, condvar) = &*self.0;
        *lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = true;
        condvar.notify_all();
    }
}

fn wait_for_writes(
    visual: &mut VisualTestContext,
    writes: &Arc<Mutex<Vec<WindowAppearanceEdit>>>,
    count: usize,
) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while writes.lock().expect("window appearance writes").len() < count {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for write {count}"
        );
        visual.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[gpui_kit::test]
fn the_island_gap_row_follows_the_islands_style(cx: &mut TestAppContext) {
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_writer(Arc::new(Mutex::new(Vec::new()))),
    );
    let visual = show(cx, setting.clone());

    render(visual);
    assert!(visual.debug_bounds(UI_ISLAND_GAP_ROW_ID).is_some());
    assert!(visual.debug_bounds(UI_ISLAND_GAP_SLIDER_ID).is_some());

    click_and_wait(visual, &setting, UI_STYLE_CLASSIC_ID);
    render(visual);
    assert!(visual.debug_bounds(UI_ISLAND_GAP_ROW_ID).is_none());

    click_and_wait(visual, &setting, UI_STYLE_ISLANDS_ID);
    render(visual);
    assert!(visual.debug_bounds(UI_ISLAND_GAP_ROW_ID).is_some());
}

#[gpui_kit::test]
fn rapid_island_gap_and_opacity_drags_coalesce_and_preview_live(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let latch = Arc::new((Mutex::new(false), Condvar::new()));
    let release = ReleaseGate(latch.clone());
    let gate = latch.clone();
    let recorded = Arc::clone(&writes);
    let writer: WindowAppearanceWriter = Arc::new(move |edit| {
        let first = {
            let mut writes = recorded
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            writes.push(edit.clone());
            writes.len() == 1
        };
        if first {
            let (lock, condvar) = &*gate;
            let mut open = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            while !*open {
                open = condvar
                    .wait(open)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
        }
        Ok(())
    });
    let mut config = english_config();
    config.window_blur = true;
    let (_runtime, setting) = editor(cx, config, writer);
    setting.update(cx, |setting, cx| setting.set_platform(Platform::MacOs, cx));
    let visual = show(cx, setting.clone());
    render(visual);

    let gap_inc = format!("{UI_ISLAND_GAP_SLIDER_ID}-inc");
    let opacity_inc = format!("{WINDOW_OPACITY_SLIDER_ID}-inc");
    click_selector(visual, &gap_inc);
    wait_for_writes(visual, &writes, 1);

    // The sliders stay draggable while the first write is in flight.
    click_selector(visual, &gap_inc);
    click_selector(visual, &gap_inc);
    click_selector(visual, &opacity_inc);
    visual.update(|_, cx| {
        let setting = setting.read(cx);
        assert_eq!(setting.values(cx).ui_island_gap, 9);
        assert_eq!(setting.values(cx).window_opacity_percent, 75);
        assert_eq!(setting.config.read(cx).config().ui_island_gap, 6);
        assert_eq!(setting.config.read(cx).config().window_opacity_percent, 70);
        assert!(setting.is_saving());
    });
    assert_eq!(
        writes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len(),
        1,
        "the drag edits wait in the coalesced queue"
    );

    drop(release);
    wait_until(visual, |cx| !setting.read(cx).is_saving());
    visual.update(|_, cx| {
        let config = setting.read(cx).config.read(cx).config();
        assert_eq!(config.ui_island_gap, 9);
        assert_eq!(config.window_opacity_percent, 75);
    });
    let edits = writes
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    assert_eq!(edits.len(), 2, "the queued drag lands as one merged write");
    assert_eq!(edits[0].ui_island_gap, Some(7));
    assert_eq!(edits[1].ui_island_gap, Some(9));
    assert_eq!(edits[1].window_opacity_percent, Some(75));
}

#[gpui_kit::test]
fn the_blur_cells_switch_follows_the_blur_and_saves_its_choice(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    setting.update(cx, |setting, cx| setting.set_platform(Platform::MacOs, cx));
    let visual = show(cx, setting.clone());
    visual.simulate_resize(gpui_kit::size(gpui_kit::px(900.0), gpui_kit::px(2000.0)));

    render(visual);
    assert!(
        visual.debug_bounds(WINDOW_BLUR_CELLS_ROW_ID).is_none(),
        "the cell background switch waits for the blur switch"
    );

    click_and_wait(visual, &setting, WINDOW_BLUR_SWITCH_ID);
    render(visual);
    assert!(visual.debug_bounds(WINDOW_BLUR_CELLS_ROW_ID).is_some());
    assert!(visual.debug_bounds(WINDOW_BLUR_CELLS_SWITCH_ID).is_some());
    visual.update(|_, cx| {
        assert!(setting.read(cx).config.read(cx).config().window_blur_cells);
    });

    click_and_wait(visual, &setting, WINDOW_BLUR_CELLS_SWITCH_ID);
    visual.update(|_, cx| {
        assert!(!setting.read(cx).config.read(cx).config().window_blur_cells);
    });
    let edits = writes.lock().expect("window appearance writes");
    assert!(
        edits
            .iter()
            .any(|edit| edit.window_blur_cells == Some(false)),
        "turning the switch off writes the saved choice"
    );
}
