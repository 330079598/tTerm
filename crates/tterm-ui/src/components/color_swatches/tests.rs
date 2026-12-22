use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, ElementId, Entity, IntoElement, Render, SharedString,
    TestAppContext, VisualTestContext, Window, div, px,
};

use super::*;
use crate::tokens::palette::{DARK, LIGHT};
use crate::tokens::ui_scale::UiTypography;

/// The presets a test row offers.
fn presets() -> Vec<SharedString> {
    TAB_ICON_COLORS[..3]
        .iter()
        .map(|color| SharedString::from(*color))
        .collect()
}

fn props(value: &str, changes: Rc<RefCell<Vec<String>>>) -> ColorSwatchesProps {
    ColorSwatchesProps {
        id: SharedString::from("colors"),
        value: SharedString::from(value),
        colors: presets(),
        label: SharedString::from("Tab colour"),
        empty_label: SharedString::from("No colour"),
        empty_preview: None,
        custom_label: SharedString::from("Custom colour"),
        on_change: Rc::new(move |color: &str, _: &mut gpui_kit::App| {
            changes.borrow_mut().push(color.to_string())
        }),
        theme: DARK,
        typography: UiTypography::for_scale(100),
    }
}

/// A view that shows one row, so the row can be clicked and typed into.
struct Probe {
    row: Entity<ColorSwatches>,
}

impl Render for Probe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().p(px(20.0)).child(self.row.clone())
    }
}

/// A view that wraps one row in a parent claiming Escape and Enter during the
/// capture phase, the way a modal or page handles them.
struct CaptureProbe {
    row: Entity<ColorSwatches>,
    captured: Rc<RefCell<Vec<String>>>,
}

impl Render for CaptureProbe {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let captured = self.captured.clone();
        div()
            .size_full()
            .capture_key_down(cx.listener(move |_, event: &KeyDownEvent, _, _| {
                captured.borrow_mut().push(event.keystroke.key.clone());
            }))
            .child(self.row.clone())
    }
}

fn harness<'a>(
    cx: &'a mut TestAppContext,
    value: &str,
) -> (
    Entity<ColorSwatches>,
    &'a mut VisualTestContext,
    Rc<RefCell<Vec<String>>>,
) {
    cx.update(gpui_kit::init);
    let changes = Rc::new(RefCell::new(Vec::new()));
    let recorded = changes.clone();
    let value = value.to_string();
    let (probe, visual) = cx.add_window_view(move |_, cx| {
        let row = cx.new(|cx| ColorSwatches::new(props(&value, recorded), cx));
        Probe { row }
    });
    let row = visual.read(|cx| probe.read(cx).row.clone());
    visual.update(|window, cx| window.draw(cx).clear(cx));
    (row, visual, changes)
}

#[test]
fn a_hex_value_reads_back_without_its_hash() {
    assert_eq!(hex_digits("#A371F7"), "a371f7");
    assert_eq!(hex_digits(""), "");
    assert_eq!(hex_digits("#abc"), "");
    assert_eq!(hex_digits("#gggggg"), "");
    assert_eq!(complete_hex("a371f7"), Some("#a371f7".to_string()));
    assert_eq!(complete_hex("a371f"), None);
    assert!(is_complete("123abc"));
    assert!(!is_complete("123abz"));
}

#[test]
fn a_preset_is_not_custom_and_another_colour_is() {
    // The empty choice and every preset belong to the row itself.
    assert_eq!(hex_digits(""), "");
    assert!(!TAB_ICON_COLORS.is_empty());
    assert!(
        TAB_ICON_COLORS
            .iter()
            .all(|color| parse_hex_color(color).is_some())
    );
    assert!(
        TAB_ICON_COLORS
            .iter()
            .all(|color| *color == color.to_lowercase())
    );
}

#[gpui_kit::test]
fn choosing_the_empty_swatch_reports_no_colour(cx: &mut TestAppContext) {
    let (row, visual, changes) = harness(cx, "#3b9ae1");
    visual.update(|window, cx| window.click("colors-empty", cx));
    assert_eq!(changes.borrow().as_slice(), [""]);
    assert_eq!(visual.read(|cx| row.read(cx).value().to_string()), "");
}

#[gpui_kit::test]
fn choosing_a_preset_reports_that_preset(cx: &mut TestAppContext) {
    let (row, visual, changes) = harness(cx, "");
    visual.update(|window, cx| window.click("colors-#4caf7a", cx));
    assert_eq!(changes.borrow().as_slice(), ["#4caf7a"]);
    assert_eq!(
        visual.read(|cx| row.read(cx).value().to_string()),
        "#4caf7a"
    );
}

#[gpui_kit::test]
fn the_custom_swatch_opens_the_hex_field(cx: &mut TestAppContext) {
    let (row, visual, _) = harness(cx, "");
    assert!(!visual.read(|cx| row.read(cx).hex_open()));
    visual.update(|window, cx| window.click("colors-custom", cx));
    assert!(visual.read(|cx| row.read(cx).hex_open()));
    // Clicking it again closes the field without changing the value.
    visual.update(|window, cx| window.click("colors-custom", cx));
    assert!(!visual.read(|cx| row.read(cx).hex_open()));
}

#[gpui_kit::test]
fn typing_six_digits_and_enter_reports_a_custom_colour(cx: &mut TestAppContext) {
    let (row, visual, changes) = harness(cx, "");
    visual.update(|window, cx| window.click("colors-custom", cx));
    for key in ["a", "b", "c", "1", "2", "3"] {
        visual.update(|window, cx| window.press(key, cx));
    }
    assert_eq!(
        visual.read(|cx| row.read(cx).hex_text().to_string()),
        "abc123"
    );
    visual.update(|window, cx| window.press("enter", cx));
    assert_eq!(changes.borrow().as_slice(), ["#abc123"]);
    assert_eq!(
        visual.read(|cx| row.read(cx).value().to_string()),
        "#abc123"
    );
    assert!(!visual.read(|cx| row.read(cx).hex_open()));
}

#[gpui_kit::test]
fn the_hex_field_ignores_other_keys_and_takes_six_digits(cx: &mut TestAppContext) {
    let (row, visual, changes) = harness(cx, "");
    visual.update(|window, cx| window.click("colors-custom", cx));
    visual.update(|window, cx| window.press("z", cx));
    visual.update(|window, cx| window.press("space", cx));
    assert_eq!(visual.read(|cx| row.read(cx).hex_text().to_string()), "");
    for key in ["1", "2", "3", "4", "5", "6", "7"] {
        visual.update(|window, cx| window.press(key, cx));
    }
    // The seventh digit does not fit into a `#rrggbb` value.
    assert_eq!(
        visual.read(|cx| row.read(cx).hex_text().to_string()),
        "123456"
    );
    // Enter on an incomplete value keeps the field open and reports nothing.
    visual.update(|window, cx| window.press("backspace", cx));
    visual.update(|window, cx| window.press("enter", cx));
    assert!(visual.read(|cx| row.read(cx).hex_open()));
    assert!(changes.borrow().is_empty());
}

#[gpui_kit::test]
fn escape_closes_the_hex_field_without_reporting(cx: &mut TestAppContext) {
    let (row, visual, changes) = harness(cx, "#3b9ae1");
    visual.update(|window, cx| window.click("colors-custom", cx));
    for key in ["1", "2", "3", "4", "5", "6"] {
        visual.update(|window, cx| window.press(key, cx));
    }
    visual.update(|window, cx| window.press("escape", cx));
    assert!(!visual.read(|cx| row.read(cx).hex_open()));
    assert!(changes.borrow().is_empty());
}

#[gpui_kit::test]
fn hex_actions_outrank_the_parent_capture_key_down(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.update(crate::init);
    let changes = Rc::new(RefCell::new(Vec::new()));
    let recorded = changes.clone();
    let (probe, visual) = cx.add_window_view(move |_, cx| {
        let row = cx.new(|cx| ColorSwatches::new(props("#3b9ae1", recorded), cx));
        CaptureProbe {
            row,
            captured: Rc::new(RefCell::new(Vec::new())),
        }
    });
    let row = visual.read(|cx| probe.read(cx).row.clone());
    let captured = visual.read(|cx| probe.read(cx).captured.clone());
    visual.update(|window, cx| window.draw(cx).clear(cx));

    visual.update(|window, cx| window.click("colors-custom", cx));
    assert!(visual.read(|cx| row.read(cx).hex_open()));
    visual.update(|window, cx| window.press("escape", cx));
    assert!(!visual.read(|cx| row.read(cx).hex_open()));
    assert!(changes.borrow().is_empty());
    assert!(
        captured.borrow().is_empty(),
        "escape must not reach the parent capture listener: {:?}",
        *captured.borrow()
    );

    visual.update(|window, cx| window.click("colors-custom", cx));
    visual.update(|window, cx| window.press("enter", cx));
    assert_eq!(changes.borrow().as_slice(), ["#3b9ae1"]);
    assert_eq!(
        visual.read(|cx| row.read(cx).value().to_string()),
        "#3b9ae1"
    );
    assert!(!visual.read(|cx| row.read(cx).hex_open()));
    assert!(
        captured.borrow().is_empty(),
        "enter must not reach the parent capture listener: {:?}",
        *captured.borrow()
    );
}

#[gpui_kit::test]
fn a_custom_value_shows_as_custom_and_syncs(cx: &mut TestAppContext) {
    let (row, visual, _) = harness(cx, "#123456");
    assert!(visual.read(|cx| row.read(cx).is_custom()));
    visual.update(|_, cx| {
        row.update(cx, |row, cx| row.set_value("#4caf7a", cx));
    });
    assert!(!visual.read(|cx| row.read(cx).is_custom()));
    assert_eq!(
        visual.read(|cx| row.read(cx).value().to_string()),
        "#4caf7a"
    );
    // The presets are never custom, and neither is the empty choice.
    visual.update(|_, cx| {
        row.update(cx, |row, cx| row.set_value("", cx));
    });
    assert!(!visual.read(|cx| row.read(cx).is_custom()));
}

#[gpui_kit::test]
fn the_row_draws_every_swatch(cx: &mut TestAppContext) {
    let (_, visual, _) = harness(cx, "#2bb3a3");
    for id in [
        ElementId::from("colors-empty"),
        ElementId::from("colors-#3b9ae1"),
        ElementId::from("colors-#2bb3a3"),
        ElementId::from("colors-#4caf7a"),
        ElementId::from("colors-custom"),
    ] {
        visual.update(|window, cx| window.render_frame(cx));
        assert!(
            visual
                .update(|window, _| window.try_find(id.clone()))
                .is_some(),
            "{id:?} is missing"
        );
    }
}

#[gpui_kit::test]
fn the_row_follows_the_theme(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let changes = Rc::new(RefCell::new(Vec::new()));
    let (probe, visual) = cx.add_window_view(move |_, cx| {
        let mut light = props("", changes);
        light.theme = LIGHT;
        let row = cx.new(|cx| ColorSwatches::new(light, cx));
        Probe { row }
    });
    visual.update(|window, cx| window.draw(cx).clear(cx));
    let shown = visual.read(|cx| probe.read(cx).row.read(cx).value().to_string());
    assert!(shown.is_empty());
}

/// A preview element the empty swatch can carry, which is what the settings
/// page passes for its crossed-out mark.
fn preview() -> AnyElement {
    div().into_any_element()
}

#[gpui_kit::test]
fn the_empty_swatch_shows_the_callers_preview(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let changes = Rc::new(RefCell::new(Vec::new()));
    let (probe, visual) = cx.add_window_view(move |_, cx| {
        let mut row = props("", changes);
        row.empty_preview = Some(Rc::new(preview));
        let row = cx.new(|cx| ColorSwatches::new(row, cx));
        Probe { row }
    });
    visual.update(|window, cx| window.draw(cx).clear(cx));
    let shown = visual.read(|cx| probe.read(cx).row.read(cx).value().to_string());
    assert!(shown.is_empty());
    visual.update(|window, cx| window.click("colors-empty", cx));
    let shown = visual.read(|cx| probe.read(cx).row.read(cx).value().to_string());
    assert!(shown.is_empty());
}
