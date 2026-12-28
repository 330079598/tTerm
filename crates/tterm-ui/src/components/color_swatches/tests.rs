use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyElement, AppContext as _, Bounds, Context, ElementId, Entity, IntoElement, KeyDownEvent,
    Modifiers, MouseButton, Pixels, Point, Render, SharedString, TestAppContext, VisualTestContext,
    Window, div, point, px,
};

use super::*;
use crate::components::hsl_area::hex_of_hsl;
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
        picker_labels: ColorPickerLabels {
            hue: SharedString::from("Hue"),
            saturation_lightness: SharedString::from("Saturation and lightness"),
            cancel: SharedString::from("Cancel"),
            done: SharedString::from("Done"),
        },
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
    cx.update(crate::init);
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
fn a_preset_is_not_custom_and_another_colour_is() {
    // The empty choice and every preset belong to the row itself.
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

/// Whether the row's picker panel is open.
fn picker_open(visual: &mut VisualTestContext, row: &Entity<ColorSwatches>) -> bool {
    visual.read(|cx| row.read(cx).picker_open())
}

/// The colour the open picker shows.
fn draft(visual: &mut VisualTestContext, row: &Entity<ColorSwatches>) -> Option<String> {
    visual.read(|cx| row.read(cx).picker_draft().map(str::to_string))
}

/// Selects everything in the focused hex field and replaces it with `text`
/// the way typing or a paste does.
fn retype(visual: &mut VisualTestContext, text: &str) {
    visual.update(|window, cx| window.press("secondary-a", cx));
    visual.update(|window, cx| window.input(text, cx));
}

/// The laid-out bounds of a picker surface by its debug selector.
fn surface(visual: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    visual.update(|window, cx| window.render_frame(cx));
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} should be laid out"))
}

/// Clicks the middle of a picker surface.
fn click_middle(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = surface(visual, selector);
    visual.simulate_click(bounds.center(), Modifiers::default());
    visual.update(|window, cx| window.render_frame(cx));
}

/// Presses on the middle of a picker surface, drags to `to` and lets go.
fn drag_from_middle(visual: &mut VisualTestContext, selector: &'static str, to: Point<Pixels>) {
    let bounds = surface(visual, selector);
    let none = Modifiers::default();
    visual.simulate_mouse_down(bounds.center(), MouseButton::Left, none);
    visual.simulate_mouse_move(to, Some(MouseButton::Left), none);
    visual.simulate_mouse_up(to, MouseButton::Left, none);
    visual.update(|window, cx| window.render_frame(cx));
}

#[gpui_kit::test]
fn the_custom_swatch_opens_the_picker_on_the_current_colour(cx: &mut TestAppContext) {
    let (row, visual, changes) = harness(cx, "#123456");
    assert!(!picker_open(visual, &row));
    visual.update(|window, cx| window.click("colors-custom", cx));
    assert!(picker_open(visual, &row));
    assert_eq!(draft(visual, &row).as_deref(), Some("#123456"));
    // Clicking it again closes the picker without changing the value.
    visual.update(|window, cx| window.click("colors-custom", cx));
    assert!(!picker_open(visual, &row));
    assert!(changes.borrow().is_empty());
    assert_eq!(
        visual.read(|cx| row.read(cx).value().to_string()),
        "#123456"
    );
}

#[gpui_kit::test]
fn the_picker_starts_from_the_first_preset_without_a_colour(cx: &mut TestAppContext) {
    let (row, visual, _) = harness(cx, "");
    visual.update(|window, cx| window.click("colors-custom", cx));
    assert_eq!(draft(visual, &row).as_deref(), Some("#3b9ae1"));
}

#[gpui_kit::test]
fn typing_a_colour_and_enter_reports_it(cx: &mut TestAppContext) {
    let (row, visual, changes) = harness(cx, "");
    visual.update(|window, cx| window.click("colors-custom", cx));
    retype(visual, "#ABC123");
    assert_eq!(draft(visual, &row).as_deref(), Some("#abc123"));
    assert!(changes.borrow().is_empty(), "typing alone reports nothing");
    visual.update(|window, cx| window.press("enter", cx));
    assert_eq!(changes.borrow().as_slice(), ["#abc123"]);
    assert_eq!(
        visual.read(|cx| row.read(cx).value().to_string()),
        "#abc123"
    );
    assert!(!picker_open(visual, &row));
}

#[gpui_kit::test]
fn a_pasted_colour_without_its_hash_is_accepted(cx: &mut TestAppContext) {
    let (row, visual, changes) = harness(cx, "");
    visual.update(|window, cx| window.click("colors-custom", cx));
    retype(visual, "f60");
    assert_eq!(draft(visual, &row).as_deref(), Some("#ff6600"));
    visual.update(|window, cx| window.click("colors-done", cx));
    assert_eq!(changes.borrow().as_slice(), ["#ff6600"]);
}

#[gpui_kit::test]
fn enter_on_an_incomplete_colour_keeps_the_picker_open(cx: &mut TestAppContext) {
    let (row, visual, changes) = harness(cx, "#3b9ae1");
    visual.update(|window, cx| window.click("colors-custom", cx));
    retype(visual, "#12z");
    visual.update(|window, cx| window.press("enter", cx));
    assert!(picker_open(visual, &row));
    assert!(changes.borrow().is_empty());
    // The preview keeps the last complete colour.
    assert_eq!(draft(visual, &row).as_deref(), Some("#3b9ae1"));
}

#[gpui_kit::test]
fn clicking_the_plane_picks_saturation_and_lightness_and_done_reports_once(
    cx: &mut TestAppContext,
) {
    let (row, visual, changes) = harness(cx, "#ff0000");
    visual.update(|window, cx| window.click("colors-custom", cx));
    click_middle(visual, "colors-plane");
    let picked = draft(visual, &row).expect("the picker stays open");
    // The middle of the plane is half saturation at half lightness, and the
    // hue stays red.
    assert_eq!(picked, hex_of_hsl([0, 50, 50]));
    assert!(changes.borrow().is_empty(), "picking alone reports nothing");
    visual.update(|window, cx| window.click("colors-done", cx));
    assert_eq!(changes.borrow().as_slice(), [picked.as_str()]);
    assert!(!picker_open(visual, &row));
}

#[gpui_kit::test]
fn dragging_past_the_plane_clamps_to_its_corners(cx: &mut TestAppContext) {
    let (row, visual, _) = harness(cx, "#ff0000");
    visual.update(|window, cx| window.click("colors-custom", cx));
    let plane = surface(visual, "colors-plane");
    let far = plane.bottom_right() + point(px(80.0), px(80.0));
    drag_from_middle(visual, "colors-plane", far);
    // Full saturation at no lightness is black, whatever the hue.
    assert_eq!(draft(visual, &row).as_deref(), Some("#000000"));
    drag_from_middle(
        visual,
        "colors-plane",
        plane.origin - point(px(80.0), px(80.0)),
    );
    assert_eq!(draft(visual, &row).as_deref(), Some("#ffffff"));
}

#[gpui_kit::test]
fn the_hue_strip_turns_the_hue_and_keeps_the_plane_position(cx: &mut TestAppContext) {
    let (row, visual, _) = harness(cx, "#ff0000");
    visual.update(|window, cx| window.click("colors-custom", cx));
    click_middle(visual, "colors-hue");
    assert_eq!(
        draft(visual, &row).as_deref(),
        Some(hex_of_hsl([180, 100, 50]).as_str())
    );
}

#[gpui_kit::test]
fn arrow_keys_nudge_the_focused_plane_and_strip(cx: &mut TestAppContext) {
    let (row, visual, _) = harness(cx, "#ff0000");
    visual.update(|window, cx| window.click("colors-custom", cx));
    click_middle(visual, "colors-plane");
    visual.update(|window, cx| window.press("right", cx));
    visual.update(|window, cx| window.press("shift-up", cx));
    assert_eq!(
        draft(visual, &row).as_deref(),
        Some(hex_of_hsl([0, 51, 60]).as_str())
    );
    click_middle(visual, "colors-hue");
    visual.update(|window, cx| window.press("left", cx));
    assert_eq!(
        draft(visual, &row).as_deref(),
        Some(hex_of_hsl([179, 51, 60]).as_str())
    );
}

#[gpui_kit::test]
fn cancel_closes_the_picker_without_reporting(cx: &mut TestAppContext) {
    let (row, visual, changes) = harness(cx, "#ff0000");
    visual.update(|window, cx| window.click("colors-custom", cx));
    click_middle(visual, "colors-plane");
    assert_ne!(draft(visual, &row).as_deref(), Some("#ff0000"));
    visual.update(|window, cx| window.click("colors-cancel", cx));
    assert!(!picker_open(visual, &row));
    assert!(changes.borrow().is_empty());
    assert_eq!(
        visual.read(|cx| row.read(cx).value().to_string()),
        "#ff0000"
    );
}

#[gpui_kit::test]
fn escape_closes_the_picker_without_reporting(cx: &mut TestAppContext) {
    let (row, visual, changes) = harness(cx, "#3b9ae1");
    visual.update(|window, cx| window.click("colors-custom", cx));
    retype(visual, "#123456");
    visual.update(|window, cx| window.press("escape", cx));
    assert!(!picker_open(visual, &row));
    assert!(changes.borrow().is_empty());
}

#[gpui_kit::test]
fn picker_actions_outrank_the_parent_capture_key_down(cx: &mut TestAppContext) {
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
    assert!(visual.read(|cx| row.read(cx).picker_open()));
    visual.update(|window, cx| window.press("escape", cx));
    assert!(!visual.read(|cx| row.read(cx).picker_open()));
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
    assert!(!visual.read(|cx| row.read(cx).picker_open()));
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
