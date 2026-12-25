//! Headless tests for the Split panes and Saved layouts groups.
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
use tterm_core::config::panes::{PaneConfig, PaneLayoutTemplate};
use tterm_core::config::window_appearance_file::WindowAppearanceEdit;
use tterm_core::i18n::keys;
use tterm_core::i18n::language::Language;
use tterm_ui::tokens::palette::DARK;

use super::*;
use crate::config_state::window_appearance::WindowAppearanceWriter;

/// A view that renders only the section, so a click finds its selector.
struct Probe {
    setting: Entity<PaneAppearanceSetting>,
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

/// A saved layout with one horizontal split of two panes.
fn template(id: &str, name: &str) -> PaneLayoutTemplate {
    PaneLayoutTemplate {
        id: id.to_string(),
        name: name.to_string(),
        root: serde_json::json!({
            "type": "split",
            "orientation": "horizontal",
            "children": [{"type": "pane"}, {"type": "pane"}],
            "sizes": [0.6, 0.4],
        }),
    }
}

fn config_with_templates(templates: Vec<PaneLayoutTemplate>) -> AppConfig {
    AppConfig {
        language: "en".to_string(),
        panes: PaneConfig {
            templates,
            ..PaneConfig::default()
        },
        ..AppConfig::default()
    }
}

fn editor(
    cx: &mut TestAppContext,
    config: AppConfig,
    writer: WindowAppearanceWriter,
) -> (tokio::runtime::Runtime, Entity<PaneAppearanceSetting>) {
    cx.update(gpui_kit::init);
    cx.executor().allow_parking();
    let runtime = runtime();
    let config =
        cx.new(|_| ConfigState::with_window_appearance_writer(config, runtime.handle(), writer));
    let locale = cx.new(|_| Locale::new(Language::En));
    let setting = cx.new(|cx| PaneAppearanceSetting::new(config, locale, DARK, cx));
    (runtime, setting)
}

fn show(cx: &mut TestAppContext, setting: Entity<PaneAppearanceSetting>) -> &mut VisualTestContext {
    let (_, visual) = cx.add_window_view(|_, _| Probe { setting });
    visual
}

fn render(visual: &mut VisualTestContext) {
    visual.update(|window, cx| window.render_frame(cx));
}

/// Clicks the element a debug selector names, through the pointer path.
///
/// The debug-selector lookup requires a `'static` id; leaking one test string
/// per click keeps the generated option ids usable.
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
    setting: &Entity<PaneAppearanceSetting>,
    selector: &str,
) {
    click_selector(visual, selector);
    wait_until(visual, |cx| !setting.read(cx).is_saving());
}

/// Checks that every debug selector a test generates was laid out.
fn assert_selectors(visual: &mut VisualTestContext, selectors: &[String]) {
    for selector in selectors {
        let selector: &'static str = Box::leak(selector.clone().into_boxed_str());
        assert!(
            visual.debug_bounds(selector).is_some(),
            "{selector} should be laid out"
        );
    }
}

fn recording_writer(writes: Arc<Mutex<Vec<WindowAppearanceEdit>>>) -> WindowAppearanceWriter {
    Arc::new(move |edit| {
        writes
            .lock()
            .expect("pane appearance writes")
            .push(edit.clone());
        Ok(())
    })
}

#[gpui_kit::test]
fn toggling_the_pane_headers_saves_the_switch(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());

    click_and_wait(visual, &setting, PANE_HEADERS_SWITCH_ID);
    let (headers, _, _) = visual.update(|_, cx| setting.read(cx).values_for_test(cx));
    assert!(!headers);
    click_and_wait(visual, &setting, PANE_HEADERS_SWITCH_ID);
    let (headers, _, _) = visual.update(|_, cx| setting.read(cx).values_for_test(cx));
    assert!(headers);

    let edits = writes.lock().expect("pane appearance writes");
    assert_eq!(edits.len(), 2);
    assert_eq!(edits[0].pane_show_headers, Some(false));
    assert_eq!(edits[1].pane_show_headers, Some(true));
}

#[gpui_kit::test]
fn a_custom_dim_percent_stays_listed_and_can_be_changed(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let config = AppConfig {
        language: "en".to_string(),
        panes: PaneConfig {
            dim_inactive_percent: 25,
            ..PaneConfig::default()
        },
        ..AppConfig::default()
    };
    let (_runtime, setting) = editor(cx, config, recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());

    render(visual);
    assert_selectors(
        visual,
        &[0, 15, 25, 30, 45].map(|percent| format!("{DIM_OPTION_PREFIX}{percent}")),
    );

    click_and_wait(visual, &setting, &format!("{DIM_OPTION_PREFIX}15"));
    let (_, dim, _) = visual.update(|_, cx| setting.read(cx).values_for_test(cx));
    assert_eq!(dim, 15);

    let edits = writes.lock().expect("pane appearance writes");
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].pane_dim_inactive_percent, Some(15));
}

#[gpui_kit::test]
fn deleting_a_saved_layout_keeps_the_others(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let config = config_with_templates(vec![template("ops", "Ops"), template("dev", "Dev")]);
    let (_runtime, setting) = editor(cx, config, recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());

    render(visual);
    assert_selectors(
        visual,
        &[
            format!("{TEMPLATE_ROW_PREFIX}ops"),
            format!("{TEMPLATE_ROW_PREFIX}dev"),
        ],
    );
    assert!(visual.debug_bounds(TEMPLATES_EMPTY_ID).is_none());

    click_and_wait(visual, &setting, &format!("{TEMPLATE_DELETE_PREFIX}ops"));
    render(visual);
    assert!(
        visual
            .debug_bounds("settings-appearance-layout-template-dev")
            .is_some()
    );
    let (_, _, templates) = visual.update(|_, cx| setting.read(cx).values_for_test(cx));
    assert_eq!(templates, vec!["dev".to_string()]);

    let edits = writes.lock().expect("pane appearance writes");
    assert_eq!(edits.len(), 1);
    let saved = edits[0]
        .pane_templates
        .as_ref()
        .expect("the edit holds the remaining layouts");
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].id, "dev");
}

#[gpui_kit::test]
fn an_empty_saved_layouts_group_shows_the_empty_state(cx: &mut TestAppContext) {
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_writer(Arc::new(Mutex::new(Vec::new()))),
    );
    let visual = show(cx, setting.clone());

    render(visual);
    assert!(visual.debug_bounds(TEMPLATES_SECTION_ID).is_some());
    assert!(visual.debug_bounds(TEMPLATES_EMPTY_ID).is_some());
}

#[gpui_kit::test]
fn a_failed_delete_shows_its_message_and_keeps_the_layout(cx: &mut TestAppContext) {
    let writer: WindowAppearanceWriter = Arc::new(|_| Err("disk is full".to_string()));
    let config = config_with_templates(vec![template("ops", "Ops")]);
    let (_runtime, setting) = editor(cx, config, writer);
    let visual = show(cx, setting.clone());

    click_and_wait(visual, &setting, &format!("{TEMPLATE_DELETE_PREFIX}ops"));
    render(visual);
    assert!(visual.debug_bounds(ERROR_ID).is_some());
    let (_, _, templates) = visual.update(|_, cx| setting.read(cx).values_for_test(cx));
    assert_eq!(templates, vec!["ops".to_string()]);
    visual.update(|_, cx| {
        assert_eq!(setting.read(cx).error(), Some("disk is full"));
    });
}

#[gpui_kit::test]
fn the_saved_layout_labels_use_the_catalogue_plural_and_argument(cx: &mut TestAppContext) {
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_writer(Arc::new(Mutex::new(Vec::new()))),
    );
    let (detail, delete) = cx.update(|app| {
        let setting = setting.read(app);
        (
            setting.text_count(app, keys::LAYOUT_TEMPLATES_PANE_COUNT, 2),
            setting.text_argument(app, keys::LAYOUT_TEMPLATES_DELETE, "name", "Ops"),
        )
    });
    assert_eq!(detail, "2 panes");
    assert_eq!(delete, "Delete layout Ops");
}

#[test]
fn a_custom_dim_percent_sits_between_its_neighbours() {
    assert_eq!(dim_options(0), vec![0, 15, 30, 45]);
    assert_eq!(dim_options(30), vec![0, 15, 30, 45]);
    assert_eq!(dim_options(25), vec![0, 15, 25, 30, 45]);
    assert_eq!(dim_options(5), vec![0, 5, 15, 30, 45]);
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
        setting.update(cx, |setting, cx| {
            setting.set_theme(tterm_ui::tokens::palette::LIGHT, cx)
        });
    });
    render(visual);
    assert!(visual.debug_bounds(PANES_SECTION_ID).is_some());
    assert!(visual.debug_bounds(DIM_INACTIVE_ROW_ID).is_some());
    let (headers, dim, _) = visual.update(|_, cx| setting.read(cx).values_for_test(cx));
    assert!(headers);
    assert_eq!(dim, 0);
}
