//! The crab's two motions as the keyframe math the drawing reads.
//!
//! Each motion is a set of CSS animations with different periods: the pinch
//! bobs and closes its jaws every 1.2 s while its eyes blink every 4.2 s and
//! the full crab's pupils look around every 6.8 s. The drawing therefore takes
//! one progress value per period and turns them into a single [`Pose`].

use super::super::keyframes::{Easing, Keyframe, key, repeat, sample, sample_pair};
use super::CrabMotion;
use super::geometry::CrabSize;

/// The pinch cycle: the bob, the claw swing and the jaws.
pub(super) const PINCH_SECONDS: f32 = 1.2;
/// The blink period, slower than the pinch so the eyes do not track the claws.
pub(super) const BLINK_SECONDS: f32 = 4.2;
/// The gaze period of the full crab's pupils.
pub(super) const GAZE_SECONDS: f32 = 6.8;
/// One knock: the claw lifts and lands twice, then waits.
pub(super) const KNOCK_SECONDS: f32 = 1.8;
/// The knock plays three times, as the stylesheet's `animation-iteration-count`.
pub(super) const KNOCK_ROUNDS: f32 = 3.0;
/// How far a knocking crab closes its jaws, in degrees.
pub(super) const KNOCK_JAW: f32 = 15.0;

/// The percentages the pinch moves by, from `src/components/Crab/crab.css`.
const BOB: &[Keyframe] = &[
    key(0.0, 0.0, Easing::EaseInOut),
    key(0.5, 1.1, Easing::EaseInOut),
    key(1.0, 0.0, Easing::EaseInOut),
];

/// `crab-swing`: the small crab's whole claw swings, since its jaws are too
/// small to show.
const SWING: &[Keyframe] = &[
    key(0.0, 0.0, Easing::EaseInOut),
    key(0.5, 18.0, Easing::EaseInOut),
    key(1.0, 0.0, Easing::EaseInOut),
];

/// `crab-close-outer`: the upper jaw closes over the lower one.
const CLOSE_OUTER: &[Keyframe] = &[
    key(0.0, 0.0, Easing::EaseInOut),
    key(0.40, 15.0, Easing::EaseInOut),
    key(0.55, 15.0, Easing::EaseInOut),
    key(1.0, 0.0, Easing::EaseInOut),
];

/// `crab-close-inner`: the lower jaw closes under the upper one.
const CLOSE_INNER: &[Keyframe] = &[
    key(0.0, 0.0, Easing::EaseInOut),
    key(0.40, -15.0, Easing::EaseInOut),
    key(0.55, -15.0, Easing::EaseInOut),
    key(1.0, 0.0, Easing::EaseInOut),
];

/// `crab-blink`: a quick squint near the end of the cycle.
const BLINK: &[Keyframe] = &[
    key(0.0, 1.0, Easing::Ease),
    key(0.93, 1.0, Easing::Ease),
    key(0.955, 0.1, Easing::Ease),
    key(1.0, 1.0, Easing::Ease),
];

/// `crab-look`: the pupils rest right of centre, so they look further left.
const LOOK_X: &[Keyframe] = &[
    key(0.0, 0.0, Easing::EaseInOut),
    key(0.12, 0.0, Easing::EaseInOut),
    key(0.24, -2.6, Easing::EaseInOut),
    key(0.38, -2.6, Easing::EaseInOut),
    key(0.56, 1.1, Easing::EaseInOut),
    key(0.70, 1.1, Easing::EaseInOut),
    key(0.88, 0.0, Easing::EaseInOut),
    key(1.0, 0.0, Easing::EaseInOut),
];

const LOOK_Y: &[Keyframe] = &[
    key(0.0, 0.0, Easing::EaseInOut),
    key(0.12, 0.0, Easing::EaseInOut),
    key(0.24, -0.8, Easing::EaseInOut),
    key(0.38, -0.8, Easing::EaseInOut),
    key(0.56, -0.8, Easing::EaseInOut),
    key(0.70, -0.8, Easing::EaseInOut),
    key(0.88, 0.0, Easing::EaseInOut),
    key(1.0, 0.0, Easing::EaseInOut),
];

/// `crab-knock`: the claw lifts above its rest and comes down past it twice.
const KNOCK: &[Keyframe] = &[
    key(0.0, 0.0, Easing::EaseIn),
    key(0.12, 32.0, Easing::EaseIn),
    key(0.21, -6.0, Easing::EaseOut),
    key(0.30, 22.0, Easing::EaseIn),
    key(0.39, -6.0, Easing::EaseOut),
    key(0.52, 0.0, Easing::Linear),
    key(1.0, 0.0, Easing::Linear),
];

/// `crab-hit`: the amber lines flash on each impact and are gone again.
const HIT: &[Keyframe] = &[
    key(0.0, 0.0, Easing::Linear),
    key(0.20, 0.0, Easing::Linear),
    key(0.21, 1.0, Easing::Linear),
    key(0.26, 1.0, Easing::Linear),
    key(0.28, 0.0, Easing::Linear),
    key(0.38, 0.0, Easing::Linear),
    key(0.39, 1.0, Easing::Linear),
    key(0.44, 1.0, Easing::Linear),
    key(0.46, 0.0, Easing::Linear),
    key(1.0, 0.0, Easing::Linear),
];

/// `crab-thud`: the body drops a little on each impact.
const THUD: &[Keyframe] = &[
    key(0.0, 0.0, Easing::Linear),
    key(0.20, 0.0, Easing::Linear),
    key(0.21, 1.1, Easing::Linear),
    key(0.25, 0.0, Easing::Linear),
    key(0.38, 0.0, Easing::Linear),
    key(0.39, 1.1, Easing::Linear),
    key(0.43, 0.0, Easing::Linear),
    key(1.0, 0.0, Easing::Linear),
];

/// One animation the crab needs: how long its cycle takes and whether it
/// starts over.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Clock {
    pub(super) seconds: f32,
    pub(super) repeats: bool,
}

/// The animations `motion` needs at `size`, in the order the drawing reads
/// them: the main cycle, the blink, and the gaze the small crab leaves out.
///
/// A pinch loops for as long as it is on screen. A knock plays three times and
/// then settles, so a crab waiting on an answer stops asking the window for
/// frames; a static one would keep the GPU busy for as long as it sat there.
pub(super) fn clocks(motion: CrabMotion, size: CrabSize) -> [Option<Clock>; 3] {
    let (main, repeats) = match motion {
        CrabMotion::Pinch => (PINCH_SECONDS, true),
        CrabMotion::Knock => (KNOCK_SECONDS * KNOCK_ROUNDS, false),
    };
    [
        Some(Clock {
            seconds: main,
            repeats,
        }),
        Some(Clock {
            seconds: BLINK_SECONDS,
            repeats,
        }),
        (size == CrabSize::Full).then_some(Clock {
            seconds: GAZE_SECONDS,
            repeats,
        }),
    ]
}

/// The progress values one frame of the drawing needs, one per animation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Phases {
    /// The claw, jaw and body cycle.
    pub(super) main: f32,
    /// The eyes' blink cycle.
    pub(super) blink: f32,
    /// The full crab's gaze cycle.
    pub(super) gaze: f32,
}

impl Phases {
    /// The phase of a crab that has not started animating.
    pub(super) const fn rest() -> Self {
        Self {
            main: 0.0,
            blink: 0.0,
            gaze: 0.0,
        }
    }

    /// Stores one animation's progress in its slot.
    pub(super) fn set(&mut self, slot: Slot, progress: f32) {
        match slot {
            Slot::Main => self.main = progress,
            Slot::Blink => self.blink = progress,
            Slot::Gaze => self.gaze = progress,
        }
    }
}

/// Which of the crab's animations a progress value belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Slot {
    Main,
    Blink,
    Gaze,
}

impl Slot {
    /// Every slot, in the order [`clocks`] returns them.
    pub(super) const ALL: [Self; 3] = [Self::Main, Self::Blink, Self::Gaze];

    /// The name this slot's element id carries.
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Main => "main",
            Self::Blink => "blink",
            Self::Gaze => "gaze",
        }
    }
}

/// What the motion asks the drawing to do in one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pose {
    /// The downward shift of the whole figure, over its height.
    pub(super) bob: f32,
    /// The claw rotation in degrees, the left side then the right.
    pub(super) claw: [f32; 2],
    /// The upper jaw rotation in degrees, left then right.
    pub(super) jaw_outer: [f32; 2],
    /// The lower jaw rotation in degrees, left then right.
    pub(super) jaw_inner: [f32; 2],
    /// How visible the amber impact lines are.
    pub(super) hit: f32,
    /// The vertical scale of the eyes, which blinks.
    pub(super) blink: f32,
    /// The pupil offset over the drawing's width and height.
    pub(super) gaze: (f32, f32),
}

/// The pose of `motion` at `phases` for a crab of `size`.
pub(super) fn pose(motion: CrabMotion, size: CrabSize, phases: Phases) -> Pose {
    match motion {
        CrabMotion::Pinch => pinch(size, phases),
        CrabMotion::Knock => knock(size, phases),
    }
}

/// The pinch: the body bobs while the claws close and the two sides take
/// turns, as `animation-delay: -0.6s` on the right half does in CSS.
fn pinch(size: CrabSize, phases: Phases) -> Pose {
    let main = phases.main;
    // Half of the 1.2 s cycle, so the right side is at its opening when the
    // left side is at its rest.
    let delayed = (main + 0.5).rem_euclid(1.0);
    let small = size == CrabSize::Small;
    Pose {
        bob: sample(BOB, main) / 100.0,
        claw: if small {
            [sample(SWING, main), sample(SWING, delayed)]
        } else {
            [0.0, 0.0]
        },
        jaw_outer: if small {
            [0.0, 0.0]
        } else {
            [sample(CLOSE_OUTER, main), sample(CLOSE_OUTER, delayed)]
        },
        jaw_inner: if small {
            [0.0, 0.0]
        } else {
            [sample(CLOSE_INNER, main), sample(CLOSE_INNER, delayed)]
        },
        hit: 0.0,
        blink: sample(BLINK, phases.blink),
        gaze: gaze(size, phases.gaze),
    }
}

/// The knock: both claws close into fists, lift and strike twice per round,
/// three rounds in all, and then rest.
fn knock(size: CrabSize, phases: Phases) -> Pose {
    // The three rounds fill the one-shot animation, so its last frame lands on
    // the start of a round, which is the rest pose.
    let cycle = repeat(phases.main, KNOCK_ROUNDS);
    let claw = sample(KNOCK, cycle);
    Pose {
        bob: sample(THUD, cycle) / 100.0,
        claw: [claw, claw],
        jaw_outer: [KNOCK_JAW, KNOCK_JAW],
        jaw_inner: [-KNOCK_JAW, -KNOCK_JAW],
        hit: sample(HIT, cycle),
        blink: sample(BLINK, phases.blink),
        gaze: gaze(size, phases.gaze),
    }
}

/// The pupil offset, which the small crab leaves out: its gaze would move a
/// fraction of a pixel and only blur the pupils.
fn gaze(size: CrabSize, phase: f32) -> (f32, f32) {
    if size == CrabSize::Small {
        return (0.0, 0.0);
    }
    let (x, y) = sample_pair(LOOK_X, LOOK_Y, phase);
    (x / 100.0, y / 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phases(main: f32, blink: f32, gaze: f32) -> Phases {
        Phases { main, blink, gaze }
    }

    #[test]
    fn a_pinch_bobs_and_takes_its_sides_in_turns() {
        // The right side runs half a cycle ahead, so a pinch is never
        // symmetric: when the left claw starts to close, the right one has
        // already been closed and is opening.
        let opening = pose(CrabMotion::Pinch, CrabSize::Full, Phases::rest());
        assert_eq!(opening.bob, 0.0);
        assert_eq!(opening.claw, [0.0, 0.0]);
        assert_eq!(opening.blink, 1.0);
        assert_eq!(opening.jaw_outer[0], 0.0);
        assert!((opening.jaw_outer[1] - 15.0).abs() < 1e-4);
        assert!((opening.jaw_inner[1] + 15.0).abs() < 1e-4);

        let halfway = pose(CrabMotion::Pinch, CrabSize::Full, phases(0.5, 0.0, 0.0));
        assert!((halfway.bob - 0.011).abs() < 1e-6);
        // 50 % of the cycle is inside the 40..55 % hold, where the left jaw is
        // fully closed while the right one rests.
        assert!((halfway.jaw_outer[0] - 15.0).abs() < 1e-4);
        assert!((halfway.jaw_inner[0] + 15.0).abs() < 1e-4);
        assert_eq!(halfway.jaw_outer[1], 0.0);
        assert_eq!(halfway.jaw_inner[1], 0.0);
    }

    #[test]
    fn the_two_pinch_sides_are_half_a_cycle_apart() {
        let quarter = pose(CrabMotion::Pinch, CrabSize::Full, phases(0.25, 0.0, 0.0));
        let three_quarters = pose(CrabMotion::Pinch, CrabSize::Full, phases(0.75, 0.0, 0.0));
        assert!((quarter.jaw_outer[0] - three_quarters.jaw_outer[1]).abs() < 1e-4);
        assert!((quarter.jaw_outer[1] - three_quarters.jaw_outer[0]).abs() < 1e-4);
        // Halfway between the two, the left jaw is already opening again
        // while the right one has not started closing.
        assert!(quarter.jaw_outer[0] > 0.0);
        assert!(quarter.jaw_outer[1] > 0.0);
    }

    #[test]
    fn a_small_crab_swings_its_claws_instead_of_closing_its_jaws() {
        let middle = pose(CrabMotion::Pinch, CrabSize::Small, phases(0.5, 0.0, 0.0));
        assert!((middle.claw[0] - 18.0).abs() < 1e-4);
        assert_eq!(middle.jaw_outer, [0.0, 0.0]);
        assert_eq!(middle.gaze, (0.0, 0.0));
    }

    #[test]
    fn the_eyes_blink_near_the_end_of_their_own_cycle() {
        let open = pose(CrabMotion::Pinch, CrabSize::Full, phases(0.0, 0.0, 0.0));
        assert_eq!(open.blink, 1.0);
        let shut = pose(CrabMotion::Pinch, CrabSize::Full, phases(0.0, 0.955, 0.0));
        assert!((shut.blink - 0.1).abs() < 1e-4);
        let almost = pose(CrabMotion::Pinch, CrabSize::Full, phases(0.0, 0.93, 0.0));
        assert_eq!(almost.blink, 1.0);
    }

    #[test]
    fn the_full_gaze_moves_left_then_right_then_back() {
        let left = pose(CrabMotion::Pinch, CrabSize::Full, phases(0.0, 0.0, 0.30));
        assert!((left.gaze.0 + 0.026).abs() < 1e-5);
        assert!((left.gaze.1 + 0.008).abs() < 1e-5);
        let right = pose(CrabMotion::Pinch, CrabSize::Full, phases(0.0, 0.0, 0.60));
        assert!((right.gaze.0 - 0.011).abs() < 1e-5);
        let resting = pose(CrabMotion::Pinch, CrabSize::Full, phases(0.0, 0.0, 0.0));
        assert_eq!(resting.gaze, (0.0, 0.0));
    }

    #[test]
    fn a_knock_closes_its_jaws_and_rests_at_either_end() {
        let start = pose(CrabMotion::Knock, CrabSize::Full, Phases::rest());
        assert_eq!(start.claw, [0.0, 0.0]);
        assert_eq!(start.jaw_outer, [KNOCK_JAW, KNOCK_JAW]);
        assert_eq!(start.jaw_inner, [-KNOCK_JAW, -KNOCK_JAW]);
        // The finished one-shot reports 1.0, which lands back on a round's
        // start: no claw raised, no impact lines, no thud.
        let finished = pose(CrabMotion::Knock, CrabSize::Full, phases(1.0, 1.0, 1.0));
        assert_eq!(finished.bob, 0.0);
        assert_eq!(finished.hit, 0.0);
        assert_eq!(finished.claw, [0.0, 0.0]);
    }

    #[test]
    fn a_knock_lifts_above_rest_and_strikes_past_it() {
        // 12 % of the first round is the top of the first lift.
        let lifted = pose(
            CrabMotion::Knock,
            CrabSize::Full,
            phases(0.12 / 3.0, 0.0, 0.0),
        );
        assert!((lifted.claw[0] - 32.0).abs() < 1e-3);
        assert_eq!(lifted.claw[0], lifted.claw[1]);
        // 21 % is the impact, where the claw is below its rest and the amber
        // lines are lit.
        let impact = pose(
            CrabMotion::Knock,
            CrabSize::Full,
            phases(0.21 / 3.0, 0.0, 0.0),
        );
        assert!((impact.claw[0] + 6.0).abs() < 1e-3);
        assert!(impact.hit > 0.9);
        assert!(impact.bob > 0.0);
        // Each round repeats: the second round is the same pose.
        let second = pose(
            CrabMotion::Knock,
            CrabSize::Full,
            phases(1.0 / 3.0 + 0.12 / 3.0, 0.0, 0.0),
        );
        assert!((second.claw[0] - lifted.claw[0]).abs() < 1e-3);
    }

    #[test]
    fn a_knock_holds_its_jaws_closed_through_every_round() {
        for step in 0..12 {
            let phase = step as f32 / 12.0;
            let pose = pose(CrabMotion::Knock, CrabSize::Full, phases(phase, 0.0, 0.0));
            assert_eq!(pose.jaw_outer, [KNOCK_JAW, KNOCK_JAW]);
        }
    }

    /// Compares a clock against the stylsheet's seconds within f32 precision.
    fn assert_clock(clock: Option<Clock>, seconds: f32, repeats: bool) {
        let clock = clock.unwrap_or_else(|| panic!("no clock for {seconds}s"));
        assert!((clock.seconds - seconds).abs() < 1e-5, "{clock:?}");
        assert_eq!(clock.repeats, repeats);
    }

    #[test]
    fn the_clocks_match_the_stylesheet() {
        let [main, blink, gaze] = clocks(CrabMotion::Pinch, CrabSize::Full);
        assert_clock(main, PINCH_SECONDS, true);
        assert_clock(blink, BLINK_SECONDS, true);
        assert_clock(gaze, GAZE_SECONDS, true);

        // A waiting crab stops asking for frames after three knocks.
        let [main, blink, gaze] = clocks(CrabMotion::Knock, CrabSize::Full);
        assert_clock(main, 5.4, false);
        assert_clock(blink, BLINK_SECONDS, false);
        assert_clock(gaze, GAZE_SECONDS, false);

        // The small crab has no gaze to animate.
        let [_, _, gaze] = clocks(CrabMotion::Pinch, CrabSize::Small);
        assert_eq!(gaze, None);
    }

    #[test]
    fn each_slot_writes_only_its_own_phase() {
        for slot in Slot::ALL {
            let mut phases = Phases::rest();
            phases.set(slot, 0.5);
            let written = match slot {
                Slot::Main => Phases {
                    main: 0.5,
                    ..Phases::rest()
                },
                Slot::Blink => Phases {
                    blink: 0.5,
                    ..Phases::rest()
                },
                Slot::Gaze => Phases {
                    gaze: 0.5,
                    ..Phases::rest()
                },
            };
            assert_eq!(phases, written);
        }
        let names: Vec<_> = Slot::ALL.iter().map(|slot| slot.name()).collect();
        assert_eq!(names, ["main", "blink", "gaze"]);
    }
}
