use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    Bounds, Context, Hsla, IntoElement, Pixels, Render, SharedString, TestAppContext, Window,
    point, px, size,
};

use super::spinner::WorkingStyle;
use super::*;

fn primary() -> Hsla {
    Hsla::from(gpui_kit::rgb(0x3b9ae1))
}

fn warning() -> Hsla {
    Hsla::from(gpui_kit::rgb(0xd4a72c))
}

fn badge_id() -> ElementId {
    ElementId::from("badge")
}

fn boxed() -> Bounds<Pixels> {
    Bounds::new(point(px(0.0), px(0.0)), size(px(MARK), px(MARK)))
}

#[test]
fn the_waiting_styles_round_trip_through_their_ids() {
    assert_eq!(WaitingStyle::ALL.len(), 5);
    for style in WaitingStyle::ALL {
        assert_eq!(WaitingStyle::from_id(style.as_str()), style);
    }
    assert_eq!(WaitingStyle::from_id("spinner"), WaitingStyle::Bars);
    let ids: Vec<_> = WaitingStyle::ALL
        .iter()
        .map(|style| style.as_str())
        .collect();
    assert_eq!(ids, ["bars", "ring", "still", "crab", "logo"]);
}

#[test]
fn the_activities_round_trip_through_their_ids() {
    for activity in [AgentActivity::Processing, AgentActivity::Waiting] {
        assert_eq!(AgentActivity::from_id(activity.as_str()), activity);
    }
    assert_eq!(AgentActivity::from_id("idle"), AgentActivity::Processing);
    assert_eq!(AgentActivity::Processing.as_str(), "processing");
    assert_eq!(AgentActivity::Waiting.as_str(), "waiting");
}

#[test]
fn the_picked_colour_wins_and_the_theme_colour_fills_in() {
    let picked = tint(AgentActivity::Processing, "#e5534b", primary(), warning());
    assert!(same_rgb(picked, 0xe5534b));
    // An empty or malformed colour falls back on the activity's theme colour.
    assert_eq!(
        tint(AgentActivity::Processing, "", primary(), warning()),
        primary()
    );
    assert_eq!(
        tint(AgentActivity::Waiting, "", primary(), warning()),
        warning()
    );
    assert_eq!(
        tint(AgentActivity::Waiting, "#zzzzzz", primary(), warning()),
        warning()
    );
}

/// Whether two colours are the same to within one 8-bit step per channel.
fn same_rgb(seen: Hsla, hex: u32) -> bool {
    let seen = gpui_kit::Rgba::from(seen);
    let wanted = gpui_kit::rgb(hex);
    let to_bytes = |value: [f32; 3]| value.map(|channel| (channel * 255.0).round() as u8);
    to_bytes([seen.r, seen.g, seen.b])
        .iter()
        .zip(to_bytes([wanted.r, wanted.g, wanted.b]))
        .all(|(seen, wanted)| seen.abs_diff(wanted) <= 1)
}

#[test]
fn the_bars_are_two_pauses_with_a_gap_between_them() {
    let shapes = waiting_shapes(boxed(), WaitingStyle::Bars, None, warning());
    assert_eq!(shapes.len(), 2);
    let left = shapes[0].bounds();
    let right = shapes[1].bounds();
    assert!((f32::from(left.size.width) - BAR).abs() < 0.01);
    assert!((f32::from(left.size.height) - MARK).abs() < 0.01);
    let gap = f32::from(right.origin.x) - f32::from(left.origin.x) - BAR;
    assert!((gap - BAR_GAP).abs() < 0.01, "gap = {gap}");
}

#[test]
fn the_ring_is_hollow_and_ripples_in_the_middle() {
    let shapes = waiting_shapes(boxed(), WaitingStyle::Ring, Some(0.0), warning());
    assert_eq!(shapes.len(), 2);
    // The ripple starts at 70 % and is gone by the end of its round.
    assert!((shapes[1].color.a - RIPPLE_ALPHA).abs() < 1e-4);
    let faded = waiting_shapes(
        boxed(),
        WaitingStyle::Ring,
        Some(0.9 / RIPPLE_ROUNDS),
        warning(),
    );
    assert!(faded[1].color.a < shapes[1].color.a);
    assert!(faded[1].bounds().size.width > shapes[1].bounds().size.width);
}

#[test]
fn a_finished_ripple_leaves_only_the_mark() {
    for style in [WaitingStyle::Bars, WaitingStyle::Ring] {
        let shapes = waiting_shapes(boxed(), style, Some(1.0), warning());
        assert_eq!(
            shapes.len(),
            if style == WaitingStyle::Ring { 1 } else { 2 }
        );
        for shape in &shapes {
            assert_eq!(shape.color.a, 1.0, "a finished ripple still shows");
        }
    }
}

#[test]
fn the_still_mark_never_ripples() {
    let shapes = waiting_shapes(boxed(), WaitingStyle::Still, None, warning());
    assert_eq!(shapes.len(), 2);
    assert!(shapes.iter().all(|shape| shape.color.a == 1.0));
}

#[test]
fn the_ripple_starts_at_the_same_size_for_bars_and_ring() {
    // The ring's border shrinks its padding box, and CSS grows the ring's
    // inset by the same 2 px, so both ripples start from the same circle.
    for style in [WaitingStyle::Bars, WaitingStyle::Ring] {
        assert!(
            (style.ripple_radius() - (MARK / 2.0 + 1.0)).abs() < 1e-5,
            "{} starts at {}",
            style.as_str(),
            style.ripple_radius()
        );
    }
    assert!(WaitingStyle::Bars.ripples());
    assert!(WaitingStyle::Ring.ripples());
    assert!(!WaitingStyle::Still.ripples());
    assert!(!WaitingStyle::Crab.ripples());
    assert!(!WaitingStyle::Logo.ripples());
}

/// A window that draws one badge.
struct BadgeProbe {
    activity: AgentActivity,
    working_style: WorkingStyle,
    waiting_style: WaitingStyle,
    replay_nonce: u64,
}

impl Render for BadgeProbe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        tab_agent_badge(TabAgentBadgeProps {
            id: badge_id(),
            activity: self.activity,
            working_style: self.working_style,
            waiting_style: self.waiting_style,
            color: "",
            primary_color: primary(),
            warning_color: warning(),
            label: SharedString::from("agent waiting"),
            replay_nonce: self.replay_nonce,
        })
    }
}

/// The frames a badge schedules on its first render.
fn first_frame(cx: &mut TestAppContext, probe: BadgeProbe) -> usize {
    let (_, visual) = cx.add_window_view(move |_, _| probe);
    visual.update(|window, cx| window.render_frame(cx));
    visual.update(|window, cx| window.simulate_next_frame(cx))
}

/// The frames a badge schedules once `seconds` have passed.
fn frames_after(cx: &mut TestAppContext, probe: BadgeProbe, seconds: u64) -> usize {
    let (_, visual) = cx.add_window_view(move |_, _| probe);
    visual.update(|window, cx| window.render_frame(cx));
    visual.update(|_, cx| {
        cx.background_executor()
            .advance_clock(std::time::Duration::from_secs(seconds))
    });
    // Drain what the running animation asked for, then ask again.
    visual.update(|window, cx| window.render_frame(cx));
    visual.update(|window, cx| window.simulate_next_frame(cx));
    visual.update(|window, cx| window.render_frame(cx));
    visual.update(|window, cx| window.simulate_next_frame(cx))
}

#[gpui_kit::test]
fn every_working_style_animates_on_a_processing_badge(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    for style in WorkingStyle::ALL {
        let frames = first_frame(
            cx,
            BadgeProbe {
                activity: AgentActivity::Processing,
                working_style: style,
                waiting_style: WaitingStyle::Bars,
                replay_nonce: 0,
            },
        );
        assert!(frames > 0, "{} scheduled nothing", style.as_str());
    }
}

#[gpui_kit::test]
fn every_waiting_style_renders_and_the_still_one_holds(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    for style in WaitingStyle::ALL {
        let probe = BadgeProbe {
            activity: AgentActivity::Waiting,
            working_style: WorkingStyle::Ring,
            waiting_style: style,
            replay_nonce: 0,
        };
        let frames = first_frame(cx, probe);
        if style == WaitingStyle::Still {
            assert_eq!(frames, 0, "a still badge scheduled a frame");
        } else {
            assert!(frames > 0, "{} scheduled nothing", style.as_str());
        }
    }
}

#[gpui_kit::test]
fn a_waiting_badge_ripples_three_times_and_then_stops(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    for style in [WaitingStyle::Bars, WaitingStyle::Ring] {
        // The three ripples take 4.2 s in all, so one second in still runs.
        let early = frames_after(
            cx,
            BadgeProbe {
                activity: AgentActivity::Waiting,
                working_style: WorkingStyle::Ring,
                waiting_style: style,
                replay_nonce: 0,
            },
            1,
        );
        assert!(early > 0, "{} stopped early", style.as_str());
        let probe = BadgeProbe {
            activity: AgentActivity::Waiting,
            working_style: WorkingStyle::Ring,
            waiting_style: style,
            replay_nonce: 0,
        };
        assert_eq!(
            frames_after(cx, probe, 6),
            0,
            "a finished {} keeps drawing",
            style.as_str()
        );
    }
}

#[gpui_kit::test]
fn a_waiting_crab_plays_three_rounds_and_then_stops(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    // The knocking crab and the logo's waving crab both settle.
    for style in [WaitingStyle::Crab, WaitingStyle::Logo] {
        let probe = BadgeProbe {
            activity: AgentActivity::Waiting,
            working_style: WorkingStyle::Ring,
            waiting_style: style,
            replay_nonce: 0,
        };
        assert!(first_frame(cx, probe) > 0, "{} never moved", style.as_str());
        let probe = BadgeProbe {
            activity: AgentActivity::Waiting,
            working_style: WorkingStyle::Ring,
            waiting_style: style,
            replay_nonce: 0,
        };
        assert_eq!(
            frames_after(cx, probe, 9),
            0,
            "a finished {} keeps drawing",
            style.as_str()
        );
    }
}

#[gpui_kit::test]
fn the_replay_counter_restarts_the_waiting_animation(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let probe = BadgeProbe {
        activity: AgentActivity::Waiting,
        working_style: WorkingStyle::Ring,
        waiting_style: WaitingStyle::Bars,
        replay_nonce: 0,
    };
    assert_eq!(frames_after(cx, probe, 6), 0);
    // The settings page bumps the counter when the style or colour changes, so
    // the ripple plays again from the start.
    let replayed = BadgeProbe {
        activity: AgentActivity::Waiting,
        working_style: WorkingStyle::Ring,
        waiting_style: WaitingStyle::Bars,
        replay_nonce: 1,
    };
    assert!(first_frame(cx, replayed) > 0);
}

#[gpui_kit::test]
fn a_waiting_badge_under_reduced_motion_is_still(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    for style in WaitingStyle::ALL {
        let frames = first_frame(
            cx,
            BadgeProbe {
                activity: AgentActivity::Waiting,
                working_style: WorkingStyle::Ring,
                waiting_style: style,
                replay_nonce: 0,
            },
        );
        assert_eq!(frames, 0, "{} still animated", style.as_str());
    }
}
