use super::track::{TrackState, advance_state};
use super::*;
use crate::tokens::palette::DARK;
use gpui_kit::{
    Bounds, IntoElement, Keystroke, Modifiers, MouseButton, ParentElement, Pixels, Point, Render,
    TestAppContext, VisualTestContext, Window, point, px,
};
use std::cell::RefCell;
use std::rc::Rc;

fn spec() -> SliderSpec {
    SliderSpec {
        id: "test-slider",
        label: "Interface font scale".into(),
        min: 80,
        max: 200,
        step: 10,
        value: 100,
        disabled: false,
        value_text: "100%".into(),
        theme: DARK,
        typography: UiTypography::default(),
    }
}

fn disabled_spec() -> SliderSpec {
    SliderSpec {
        disabled: true,
        ..spec()
    }
}

fn press(visual: &mut VisualTestContext, key: &'static str) {
    visual.simulate_event(KeyDownEvent {
        keystroke: Keystroke::parse(key).expect("keystroke"),
        is_held: false,
        prefer_character_input: false,
    });
}

fn draw(visual: &mut VisualTestContext) {
    visual.update(|window, cx| window.draw(cx).clear(cx));
}

struct Probe {
    changes: Rc<RefCell<Vec<i32>>>,
    disabled: bool,
}

struct ImmediateProbe {
    changes: Rc<RefCell<Vec<i32>>>,
    value_text: String,
}

impl Render for ImmediateProbe {
    fn render(&mut self, _: &mut Window, _: &mut gpui_kit::Context<Self>) -> impl IntoElement {
        let changes = self.changes.clone();
        let slider_spec = SliderSpec {
            value_text: self.value_text.clone(),
            ..spec()
        };
        div()
            .p(px(20.0))
            .child(immediate_slider(slider_spec, move |value, _, _| {
                changes.borrow_mut().push(value)
            }))
    }
}

impl Render for Probe {
    fn render(&mut self, _: &mut Window, _: &mut gpui_kit::Context<Self>) -> impl IntoElement {
        let changes = self.changes.clone();
        let spec = if self.disabled {
            disabled_spec()
        } else {
            spec()
        };
        div().p(px(20.0)).child(slider(spec, move |value, _, _| {
            changes.borrow_mut().push(value)
        }))
    }
}

fn track_bounds(visual: &mut VisualTestContext) -> Bounds<Pixels> {
    visual
        .debug_bounds("test-slider-track")
        .expect("the track should be laid out")
}

/// A point on the painted rail, which is inset by half a thumb at each end.
fn track_point(bounds: Bounds<Pixels>, ratio: f32, y_offset: f32) -> Point<Pixels> {
    let width = f32::from(bounds.size.width);
    let inset = (THUMB_SIZE / 2.0).min(width / 2.0);
    let rail_left = f32::from(bounds.origin.x) + inset;
    let rail_width = (width - 2.0 * inset).max(1.0);
    let x = rail_left + rail_width * ratio;
    let y = f32::from(bounds.origin.y) + f32::from(bounds.size.height) / 2.0 + y_offset;
    point(px(x), px(y))
}

#[test]
fn immediate_value_updates_skip_the_damping_animation() {
    let dt = 1.0 / 60.0;
    let mut state = TrackState::new(0.0);
    let animating = advance_state(&mut state, 1.0, false, dt, false, false);
    assert!(!animating, "an immediate update should not request a frame");
    assert_eq!(state.visual_ratio, 1.0);

    let mut damped = TrackState::new(0.0);
    let animating = advance_state(&mut damped, 1.0, false, dt, false, true);
    assert!(animating, "a damped update should request the next frame");
    assert!(damped.visual_ratio > 0.0 && damped.visual_ratio < 1.0);
}

#[gpui_kit::test]
fn immediate_slider_renders_and_reports_changes(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let changes = Rc::new(RefCell::new(Vec::new()));
    let recorded = changes.clone();
    let (_, visual) = cx.add_window_view(move |_, _| ImmediateProbe {
        changes: recorded,
        value_text: "100%".into(),
    });
    draw(visual);
    assert!(visual.debug_bounds("test-slider").is_some());

    // The decrement button also focuses the control for keyboard input.
    visual.simulate_click(point(px(32.0), px(32.0)), Modifiers::default());
    assert_eq!(changes.borrow().as_slice(), &[90]);
    press(visual, "right");
    assert_eq!(changes.borrow().as_slice(), &[90, 110]);

    let track = track_bounds(visual);
    visual.simulate_click(track_point(track, 0.5, 0.0), Modifiers::default());
    draw(visual);
    assert_eq!(changes.borrow().as_slice(), &[90, 110, 140]);
}

#[gpui_kit::test]
fn a_long_value_text_expands_past_the_value_column(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let changes = Rc::new(RefCell::new(Vec::new()));
    let recorded = changes.clone();
    let (_, visual) = cx.add_window_view(move |_, _| ImmediateProbe {
        changes: recorded,
        value_text: "1:05:12 / 2:10:00".into(),
    });
    draw(visual);
    let label = visual
        .debug_bounds("test-slider-value")
        .expect("the value label should be laid out");
    let width = f32::from(label.size.width);
    assert!(
        width > VALUE_WIDTH,
        "long value text should expand past {VALUE_WIDTH}px, got {width}px"
    );
}

#[test]
fn ratio_and_steps_follow_the_range() {
    assert_eq!(slider_ratio(80, 80, 200), 0.0);
    assert_eq!(slider_ratio(140, 80, 200), 0.5);
    assert_eq!(slider_ratio(200, 80, 200), 1.0);
    assert_eq!(slider_ratio(0, 80, 200), 0.0);
    assert_eq!(slider_ratio(300, 80, 200), 1.0);
    assert_eq!(slider_ratio(150, 200, 200), 0.0);

    assert_eq!(step_slider_value(100, 1, 80, 200, 10), 110);
    assert_eq!(step_slider_value(100, -1, 80, 200, 10), 90);
    assert_eq!(step_slider_value(200, 1, 80, 200, 10), 200);
    assert_eq!(step_slider_value(80, -1, 80, 200, 10), 80);
    assert_eq!(step_slider_value(95, 1, 80, 200, 10), 105);
}

#[test]
fn a_ratio_maps_to_the_nearest_step() {
    assert_eq!(slider_value_from_ratio(0.0, 80, 200, 10), 80);
    assert_eq!(slider_value_from_ratio(1.0, 80, 200, 10), 200);
    assert_eq!(slider_value_from_ratio(0.5, 80, 200, 10), 140);
    assert_eq!(slider_value_from_ratio(0.53, 80, 200, 10), 140);
    assert_eq!(slider_value_from_ratio(-1.0, 80, 200, 10), 80);
    assert_eq!(slider_value_from_ratio(2.0, 80, 200, 10), 200);
    // A range that does not end on a step stops at the last grid value.
    assert_eq!(slider_value_from_ratio(1.0, 0, 100, 30), 90);
}

#[gpui_kit::test]
fn buttons_and_arrow_keys_report_the_next_value(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let changes = Rc::new(RefCell::new(Vec::new()));
    let recorded = changes.clone();
    let (_, visual) = cx.add_window_view(move |_, _| Probe {
        changes: recorded,
        disabled: false,
    });
    draw(visual);
    assert!(visual.debug_bounds("test-slider").is_some());

    // The decrement button starts at the padded origin and is 24 px wide.
    visual.simulate_click(point(px(32.0), px(32.0)), Modifiers::default());
    assert_eq!(changes.borrow().as_slice(), &[90]);
    // The click focused the control, so the arrow keys reach its handler.
    press(visual, "right");
    press(visual, "left");
    press(visual, "home");
    press(visual, "end");
    assert_eq!(changes.borrow().as_slice(), &[90, 110, 90, 80, 200]);

    draw(visual);
    for selector in [
        "test-slider-dec",
        "test-slider-inc",
        "test-slider-value",
        "test-slider-track",
    ] {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "{selector} should be laid out"
        );
    }
}

#[gpui_kit::test]
fn clicking_the_track_jumps_to_the_matching_step(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let changes = Rc::new(RefCell::new(Vec::new()));
    let recorded = changes.clone();
    let (_, visual) = cx.add_window_view(move |_, _| Probe {
        changes: recorded,
        disabled: false,
    });
    draw(visual);
    let track = track_bounds(visual);

    visual.simulate_click(track_point(track, 0.5, 0.0), Modifiers::default());
    draw(visual);
    assert_eq!(changes.borrow().as_slice(), &[140]);

    let left = point(
        track.origin.x + px(1.0),
        track.origin.y + track.size.height / 2.0,
    );
    visual.simulate_click(left, Modifiers::default());
    draw(visual);
    assert_eq!(changes.borrow().as_slice(), &[140, 80]);

    let right = point(
        track.origin.x + track.size.width - px(1.0),
        track.origin.y + track.size.height / 2.0,
    );
    visual.simulate_click(right, Modifiers::default());
    draw(visual);
    assert_eq!(changes.borrow().as_slice(), &[140, 80, 200]);
}

#[gpui_kit::test]
fn dragging_the_track_emits_steps_and_clamps_outside_bounds(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let changes = Rc::new(RefCell::new(Vec::new()));
    let recorded = changes.clone();
    let (_, visual) = cx.add_window_view(move |_, _| Probe {
        changes: recorded,
        disabled: false,
    });
    draw(visual);
    let track = track_bounds(visual);

    visual.simulate_mouse_down(
        track_point(track, 0.25, 0.0),
        MouseButton::Left,
        Modifiers::default(),
    );
    draw(visual);
    assert_eq!(changes.borrow().as_slice(), &[110]);

    // Moving above the rail and below it still tracks the horizontal position.
    visual.simulate_mouse_move(
        track_point(track, 0.5, -60.0),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    draw(visual);
    assert_eq!(changes.borrow().as_slice(), &[110, 140]);

    visual.simulate_mouse_move(
        track_point(track, 0.75, 60.0),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    draw(visual);
    assert_eq!(changes.borrow().as_slice(), &[110, 140, 170]);

    // Beyond either horizontal edge clamps to the nearest end of the range.
    visual.simulate_mouse_move(
        track_point(track, 1.5, 0.0),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    draw(visual);
    assert_eq!(changes.borrow().as_slice(), &[110, 140, 170, 200]);

    visual.simulate_mouse_move(
        track_point(track, -0.5, 0.0),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    draw(visual);
    assert_eq!(changes.borrow().as_slice(), &[110, 140, 170, 200, 80]);

    visual.simulate_mouse_up(
        track_point(track, -0.5, 0.0),
        MouseButton::Left,
        Modifiers::default(),
    );
    draw(visual);
    let emitted = changes.borrow().len();

    // After release, further pointer movement no longer reports changes.
    visual.simulate_mouse_move(track_point(track, 0.5, 0.0), None, Modifiers::default());
    draw(visual);
    assert_eq!(changes.borrow().len(), emitted);
    assert_eq!(changes.borrow().as_slice(), &[110, 140, 170, 200, 80]);
}

#[gpui_kit::test]
fn the_max_thumb_can_be_grabbed_again_after_release(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let changes = Rc::new(RefCell::new(Vec::new()));
    let recorded = changes.clone();
    let (_, visual) = cx.add_window_view(move |_, _| Probe {
        changes: recorded,
        disabled: false,
    });
    draw(visual);
    let track = track_bounds(visual);

    // Drag past the right edge so the slider clamps to its maximum and release.
    visual.simulate_mouse_down(
        track_point(track, 0.5, 0.0),
        MouseButton::Left,
        Modifiers::default(),
    );
    draw(visual);
    visual.simulate_mouse_move(
        track_point(track, 1.5, 0.0),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    draw(visual);
    visual.simulate_mouse_up(
        track_point(track, 1.5, 0.0),
        MouseButton::Left,
        Modifiers::default(),
    );
    draw(visual);
    assert_eq!(changes.borrow().last().copied(), Some(200));

    // The thumb centre is fully inside the track, so pressing it starts a drag.
    visual.simulate_mouse_down(
        track_point(track, 1.0, 0.0),
        MouseButton::Left,
        Modifiers::default(),
    );
    draw(visual);
    visual.simulate_mouse_move(
        track_point(track, 0.5, 0.0),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    draw(visual);
    assert_eq!(changes.borrow().last().copied(), Some(140));
    visual.simulate_mouse_up(
        track_point(track, 0.5, 0.0),
        MouseButton::Left,
        Modifiers::default(),
    );
    draw(visual);

    // Pressing 4 px right of the maximum thumb centre still lands inside the
    // track bounds, so a fresh drag can move it back left.
    visual.simulate_mouse_down(
        track_point(track, 0.5, 0.0),
        MouseButton::Left,
        Modifiers::default(),
    );
    draw(visual);
    visual.simulate_mouse_move(
        track_point(track, 1.5, 0.0),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    draw(visual);
    visual.simulate_mouse_up(
        track_point(track, 1.5, 0.0),
        MouseButton::Left,
        Modifiers::default(),
    );
    draw(visual);
    let max_thumb = track_point(track, 1.0, 0.0);
    visual.simulate_mouse_down(
        point(max_thumb.x + px(4.0), max_thumb.y),
        MouseButton::Left,
        Modifiers::default(),
    );
    draw(visual);
    visual.simulate_mouse_move(
        track_point(track, 0.25, 0.0),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    draw(visual);
    assert_eq!(changes.borrow().last().copied(), Some(110));
    visual.simulate_mouse_up(
        track_point(track, 0.25, 0.0),
        MouseButton::Left,
        Modifiers::default(),
    );
    draw(visual);
}

#[gpui_kit::test]
fn the_min_thumb_can_be_grabbed_again_after_release(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let changes = Rc::new(RefCell::new(Vec::new()));
    let recorded = changes.clone();
    let (_, visual) = cx.add_window_view(move |_, _| Probe {
        changes: recorded,
        disabled: false,
    });
    draw(visual);
    let track = track_bounds(visual);

    // Drag past the left edge so the slider clamps to its minimum and release.
    visual.simulate_mouse_down(
        track_point(track, 0.5, 0.0),
        MouseButton::Left,
        Modifiers::default(),
    );
    draw(visual);
    visual.simulate_mouse_move(
        track_point(track, -0.5, 0.0),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    draw(visual);
    visual.simulate_mouse_up(
        track_point(track, -0.5, 0.0),
        MouseButton::Left,
        Modifiers::default(),
    );
    draw(visual);
    assert_eq!(changes.borrow().last().copied(), Some(80));

    // The thumb centre is fully inside the track, so pressing it starts a drag.
    visual.simulate_mouse_down(
        track_point(track, 0.0, 0.0),
        MouseButton::Left,
        Modifiers::default(),
    );
    draw(visual);
    visual.simulate_mouse_move(
        track_point(track, 0.5, 0.0),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    draw(visual);
    assert_eq!(changes.borrow().last().copied(), Some(140));
    visual.simulate_mouse_up(
        track_point(track, 0.5, 0.0),
        MouseButton::Left,
        Modifiers::default(),
    );
    draw(visual);

    // Pressing 4 px left of the minimum thumb centre still lands inside the
    // track bounds, so a fresh drag can move it back right.
    visual.simulate_mouse_down(
        track_point(track, 0.5, 0.0),
        MouseButton::Left,
        Modifiers::default(),
    );
    draw(visual);
    visual.simulate_mouse_move(
        track_point(track, -0.5, 0.0),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    draw(visual);
    visual.simulate_mouse_up(
        track_point(track, -0.5, 0.0),
        MouseButton::Left,
        Modifiers::default(),
    );
    draw(visual);
    let min_thumb = track_point(track, 0.0, 0.0);
    visual.simulate_mouse_down(
        point(min_thumb.x - px(4.0), min_thumb.y),
        MouseButton::Left,
        Modifiers::default(),
    );
    draw(visual);
    visual.simulate_mouse_move(
        track_point(track, 0.75, 0.0),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    draw(visual);
    assert_eq!(changes.borrow().last().copied(), Some(170));
    visual.simulate_mouse_up(
        track_point(track, 0.75, 0.0),
        MouseButton::Left,
        Modifiers::default(),
    );
    draw(visual);
}

#[gpui_kit::test]
fn a_disabled_track_ignores_clicks_and_drags(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let changes = Rc::new(RefCell::new(Vec::new()));
    let recorded = changes.clone();
    let (_, visual) = cx.add_window_view(move |_, _| Probe {
        changes: recorded,
        disabled: true,
    });
    draw(visual);
    let track = track_bounds(visual);

    visual.simulate_click(track_point(track, 0.5, 0.0), Modifiers::default());
    draw(visual);
    visual.simulate_mouse_down(
        track_point(track, 0.25, 0.0),
        MouseButton::Left,
        Modifiers::default(),
    );
    draw(visual);
    visual.simulate_mouse_move(
        track_point(track, 0.75, -40.0),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    draw(visual);
    visual.simulate_mouse_up(
        track_point(track, 1.25, 0.0),
        MouseButton::Left,
        Modifiers::default(),
    );
    draw(visual);
    assert!(changes.borrow().is_empty());
}
