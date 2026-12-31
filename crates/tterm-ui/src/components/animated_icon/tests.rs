use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::{
    Context, InteractiveElement as _, IntoElement, Modifiers, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, TestAppContext, Transformation,
    VisualTestContext, Window, black, div, point, px, size,
};

use super::{AnimatedIconExt as _, IconMotion};
use crate::components::icons::COMMAND_CARDS;

mod sweep;

#[test]
fn motion_matches_the_selected_toolbar_and_settings_preview() {
    use crate::components::icons::*;
    use IconMotion::*;

    for (data, expected, ms) in [
        (SETTINGS, Turn(60.), 420),
        (REFRESH_CW, Turn(360.), 620),
        (ROTATE_CCW, Turn(-360.), 620),
        (TRASH_2, Tilt(-10.), 460),
        (KEYBOARD, Shift(0., 1.), 420),
        (DOWNLOAD, Shift(0., 2.), 420),
        (UPLOAD, Shift(0., -2.), 420),
        (EYE, Blink, 240),
        (EYE_OFF, Blink, 240),
        (SERVER, Pulse, 320),
        (COMMAND_CARDS, Pulse, 320),
        (PLUS, GentlePulse, 280),
        (PALETTE, Tilt(-14.), 460),
        (BELL, Ring, 480),
        (SPLIT_DOWN, Shift(0., 1.25), 420),
        (SPLIT_RIGHT, Shift(1.25, 0.), 420),
        (COPY, Shift(1., 1.), 420),
        (PLUG, Shift(0., -1.25), 420),
        (FILE_PEN, Shift(1., -1.), 420),
    ] {
        let motion = IconMotion::for_glyph(data);
        assert_eq!(motion, expected);
        assert_eq!(motion.duration(), Duration::from_millis(ms));
        assert_eq!(motion.transform(1.), Transformation::default());
    }
}

#[test]
fn outward_motion_peaks_early_and_blink_peaks_halfway() {
    use IconMotion::*;

    // The entrance curve reaches 0.5 when its Bézier parameter is 1 − ∛0.5.
    let u = 1.0 - 0.5_f32.cbrt();
    let peak = 0.99 * u * (1. - u).powi(2) + 2.04 * u * u * (1. - u) + u.powi(3);
    for motion in [Shift(0., 1.), Tilt(-10.), Pulse, Blink, Ring] {
        assert_eq!(motion.transform(0.), Transformation::default());
        assert_ne!(motion.transform(peak), motion.transform(0.5));
    }
    assert_eq!(
        Shift(-2., 0.).transform(peak),
        Transformation::translate(point(px(-2.), px(0.)))
    );
    assert_eq!(
        Shift(0., 1.).transform(peak),
        Transformation::translate(point(px(0.), px(1.)))
    );
    assert_eq!(
        Pulse.transform(peak),
        Transformation::scale(size(1.14, 1.14))
    );
    assert_eq!(
        Blink.transform(0.5),
        Transformation::scale(size(1., 1. - 0.82))
    );
    assert_eq!(GentlePulse.transform(0.), Transformation::default());
    assert_eq!(
        GentlePulse.transform(0.5),
        Transformation::scale(size(1.05, 1.05))
    );
    let rotation = |degrees: f32| Transformation::rotate(gpui_kit::radians(degrees.to_radians()));
    assert_eq!(Ring.transform(0.25), rotation(-9.));
    assert_eq!(Ring.transform(0.75), rotation(1.));
    assert_eq!(
        Turn(60.).transform(0.),
        Transformation::rotate(gpui_kit::radians(-60_f32.to_radians()))
    );
}

#[derive(Default, Clone)]
struct Probe {
    disabled: bool,
    renders: Rc<Cell<usize>>,
    clicks: Rc<Cell<usize>>,
}

impl Render for Probe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.renders.set(self.renders.get() + 1);
        let clicks = self.clicks.clone();
        div().p(px(20.)).child(
            div()
                .id("probe")
                .debug_selector(|| "probe".to_string())
                .flex()
                .items_center()
                .justify_center()
                .size(px(28.))
                .action_icon_if(!self.disabled, COMMAND_CARDS, black(), 16.)
                .on_click(move |_, _, _| clicks.set(clicks.get() + 1)),
        )
    }
}

/// The test window has no display link, so deliver one refresh after the elapsed time.
fn refresh_after(visual: &mut VisualTestContext, elapsed: Duration) -> usize {
    visual.executor().advance_clock(elapsed);
    let callbacks = visual.update(|window, cx| window.simulate_next_frame(cx));
    visual.run_until_parked();
    callbacks
}

fn advance(visual: &mut VisualTestContext, ms: u64) {
    refresh_after(visual, Duration::from_millis(ms));
}

#[gpui_kit::test]
fn hovering_the_padding_plays_once_and_keeps_the_button_clickable(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let probe = Probe::default();
    let (_, visual) = cx.add_window_view(|_, _| probe.clone());
    visual.run_until_parked();
    let bounds = visual.debug_bounds("probe").unwrap();
    let corner = bounds.origin + point(px(1.), px(1.));
    let outside = point(px(2.), px(2.));
    let idle = probe.renders.get();
    advance(visual, 500);
    assert_eq!(probe.renders.get(), idle);
    visual.simulate_mouse_move(corner, None, Modifiers::default());
    let first = probe.renders.get();
    visual.executor().advance_clock(Duration::from_millis(30));
    visual.run_until_parked();
    assert_eq!(
        probe.renders.get(),
        first,
        "no timer wakes before a refresh"
    );
    advance(visual, 30);
    assert!(probe.renders.get() > first);
    assert_eq!(visual.debug_bounds("probe").unwrap(), bounds);
    visual.simulate_click(corner, Modifiers::default());
    assert_eq!(probe.clicks.get(), 1);
    advance(visual, 350);
    let finished = probe.renders.get();
    advance(visual, 500);
    assert_eq!(probe.renders.get(), finished);
    visual.simulate_mouse_move(outside, None, Modifiers::default());
    visual.simulate_mouse_move(bounds.center(), None, Modifiers::default());
    let again = probe.renders.get();
    advance(visual, 30);
    assert!(probe.renders.get() > again);
}

#[gpui_kit::test]
fn reduced_motion_prevents_hover_wakeups(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let probe = Probe::default();
    let (_, visual) = cx.add_window_view(|_, _| probe.clone());
    visual.run_until_parked();
    let center = visual.debug_bounds("probe").unwrap().center();
    visual.simulate_mouse_move(center, None, Modifiers::default());
    let before = probe.renders.get();
    advance(visual, 40);
    assert_eq!(probe.renders.get(), before);
}

#[gpui_kit::test]
fn changing_the_motion_preference_cancels_an_active_play(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let probe = Probe::default();
    let (_, visual) = cx.add_window_view(|_, _| probe.clone());
    visual.run_until_parked();
    let center = visual.debug_bounds("probe").unwrap().center();
    visual.simulate_mouse_move(center, None, Modifiers::default());
    advance(visual, 50);
    for reduced in [true, false] {
        visual.update(|_, cx| cx.set_reduce_motion(reduced));
        visual.run_until_parked();
        let stopped = probe.renders.get();
        advance(visual, 40);
        assert_eq!(probe.renders.get(), stopped, "reduced motion = {reduced}");
    }
}

#[gpui_kit::test]
fn disabled_glyphs_do_not_schedule_frames(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let probe = Probe {
        disabled: true,
        ..Default::default()
    };
    let (_, visual) = cx.add_window_view(|_, _| probe.clone());
    visual.run_until_parked();
    let center = visual.debug_bounds("probe").unwrap().center();
    visual.simulate_mouse_move(center, None, Modifiers::default());
    let before = probe.renders.get();
    advance(visual, 40);
    assert_eq!(probe.renders.get(), before);
}
