//! The logo crab's two motions as the keyframe math the drawing reads.
//!
//! Each motion runs two clocks: the main cycle, which moves the claws, the
//! body, the eye stalks and the cursor, and a slower blink, so the eyes do not
//! track the claws. The drawing takes one progress value per clock and turns
//! them into a single [`Pose`].

use super::super::keyframes::{Easing, Keyframe, key, repeat, sample, wrap};
use super::LogoCrabMotion;

/// One typing cycle: the left claw taps, then the right one.
pub(super) const TYPE_SECONDS: f32 = 1.2;
/// One wave and the pause after it.
pub(super) const WAVE_SECONDS: f32 = 1.6;
/// A waiting crab waves this many times and then rests.
pub(super) const WAVE_ROUNDS: f32 = 3.0;
/// The blink period, slower than either motion.
pub(super) const BLINK_SECONDS: f32 = 4.2;
/// The cursor's blink: 530 ms lit and 530 ms dark, as a terminal draws it.
pub(super) const CURSOR_SECONDS: f32 = 1.06;

/// `tap`: a claw drops to the keys, bounces off and settles, in degrees about
/// the shoulder. A negative angle lowers the claw.
const TAP: &[Keyframe] = &[
    key(0.0, 0.0, Easing::EaseIn),
    key(0.12, -14.0, Easing::EaseOut),
    key(0.26, 3.0, Easing::EaseInOut),
    key(0.38, 0.0, Easing::Linear),
    key(1.0, 0.0, Easing::Linear),
];

/// `tap-jaw`: the outer jaw snaps shut as the claw lands, in degrees.
const TAP_JAW: &[Keyframe] = &[
    key(0.0, 0.0, Easing::EaseIn),
    key(0.10, 56.0, Easing::EaseOut),
    key(0.24, 0.0, Easing::Linear),
    key(1.0, 0.0, Easing::Linear),
];

/// `tap-dip`: the body dips with each tap, in drawing units downwards. It runs
/// twice per typing cycle, once for each claw.
const TAP_DIP: &[Keyframe] = &[
    key(0.0, 0.0, Easing::EaseIn),
    key(0.24, 16.0, Easing::EaseOut),
    key(0.60, 0.0, Easing::Linear),
    key(1.0, 0.0, Easing::Linear),
];

/// `wave`: both claws rise, swing back past rest and settle, in degrees. The
/// right claw mirrors the left, so one angle moves both outwards.
const WAVE: &[Keyframe] = &[
    key(0.0, 0.0, Easing::EaseInOut),
    key(0.09, 16.0, Easing::EaseInOut),
    key(0.19, -5.0, Easing::EaseInOut),
    key(0.29, 9.0, Easing::EaseInOut),
    key(0.39, -2.0, Easing::EaseInOut),
    key(0.50, 0.0, Easing::Linear),
    key(1.0, 0.0, Easing::Linear),
];

/// `wave-snap`: the jaws snap twice while the claws are up.
const WAVE_SNAP: &[Keyframe] = &[
    key(0.0, 0.0, Easing::Linear),
    key(0.04, 0.0, Easing::EaseIn),
    key(0.09, 58.0, Easing::EaseOut),
    key(0.14, 0.0, Easing::EaseIn),
    key(0.20, 58.0, Easing::EaseOut),
    key(0.28, 0.0, Easing::Linear),
    key(1.0, 0.0, Easing::Linear),
];

/// `wave-hop`: the body hops, lands a little low and bounces once more, in
/// drawing units downwards.
const WAVE_HOP: &[Keyframe] = &[
    key(0.0, 0.0, Easing::EaseOut),
    key(0.08, -40.0, Easing::EaseIn),
    key(0.16, 6.0, Easing::EaseOut),
    key(0.25, -14.0, Easing::EaseIn),
    key(0.34, 0.0, Easing::Linear),
    key(1.0, 0.0, Easing::Linear),
];

/// `wave-sway`: the eye stalks lag behind the hop, in degrees about their base.
const WAVE_SWAY: &[Keyframe] = &[
    key(0.0, 0.0, Easing::EaseInOut),
    key(0.11, -8.0, Easing::EaseInOut),
    key(0.21, 6.0, Easing::EaseInOut),
    key(0.31, -3.0, Easing::EaseInOut),
    key(0.41, 1.0, Easing::EaseInOut),
    key(0.50, 0.0, Easing::Linear),
    key(1.0, 0.0, Easing::Linear),
];

/// `blink`: a quick squint near the end of the blink cycle.
const BLINK: &[Keyframe] = &[
    key(0.0, 1.0, Easing::Ease),
    key(0.93, 1.0, Easing::Ease),
    key(0.955, 0.12, Easing::Ease),
    key(1.0, 1.0, Easing::Ease),
];

/// One animation the crab needs: how long its cycle takes and whether it
/// starts over.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Clock {
    pub(super) seconds: f32,
    pub(super) repeats: bool,
}

/// The clocks `motion` needs, in the order of [`Slot::ALL`].
///
/// Typing loops for as long as it is on screen. A wave plays three times and
/// then settles, so a crab waiting on an answer stops asking the window for
/// frames.
pub(super) fn clocks(motion: LogoCrabMotion) -> [Clock; 2] {
    let (main, repeats) = match motion {
        LogoCrabMotion::Type => (TYPE_SECONDS, true),
        LogoCrabMotion::Wave => (WAVE_SECONDS * WAVE_ROUNDS, false),
    };
    [
        Clock {
            seconds: main,
            repeats,
        },
        Clock {
            seconds: BLINK_SECONDS,
            repeats,
        },
    ]
}

/// How long `motion` plays before it settles, or `None` when it loops.
pub(super) fn duration(motion: LogoCrabMotion) -> Option<f32> {
    clocks(motion)
        .into_iter()
        .try_fold(0.0_f32, |longest, clock| {
            (!clock.repeats).then_some(longest.max(clock.seconds))
        })
}

/// The progress of every clock `seconds` after `motion` started: a looping
/// clock starts over and a one-shot clock holds its last frame.
pub(super) fn phases_at(motion: LogoCrabMotion, seconds: f32) -> Phases {
    let mut phases = Phases::rest();
    for (slot, clock) in Slot::ALL.into_iter().zip(clocks(motion)) {
        let progress = seconds.max(0.0) / clock.seconds;
        phases.set(
            slot,
            if clock.repeats {
                wrap(progress)
            } else {
                progress.min(1.0)
            },
        );
    }
    phases
}

/// Which of the crab's clocks a progress value belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Slot {
    Main,
    Blink,
}

impl Slot {
    /// Every slot, in the order [`clocks`] returns them.
    pub(super) const ALL: [Self; 2] = [Self::Main, Self::Blink];

    /// The name this slot's element id carries.
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Main => "main",
            Self::Blink => "blink",
        }
    }
}

/// The progress of each clock in one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Phases {
    pub(super) main: f32,
    pub(super) blink: f32,
}

impl Phases {
    /// The phase of a crab that has not started animating.
    pub(super) const fn rest() -> Self {
        Self {
            main: 0.0,
            blink: 0.0,
        }
    }

    /// Stores one clock's progress in its slot.
    pub(super) fn set(&mut self, slot: Slot, progress: f32) {
        match slot {
            Slot::Main => self.main = progress,
            Slot::Blink => self.blink = progress,
        }
    }
}

/// What the motion asks the drawing to do in one frame. Every pair is the left
/// side and then the right, which the drawing mirrors.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pose {
    /// The downward shift of the whole figure, in drawing units.
    pub(super) bob: f32,
    /// The arm rotation about the shoulder in degrees; positive raises it.
    pub(super) arm: [f32; 2],
    /// The outer jaw rotation in degrees; positive closes it.
    pub(super) jaw: [f32; 2],
    /// The eye stalk rotation about its base in degrees.
    pub(super) sway: [f32; 2],
    /// The vertical scale of the eyes, which blinks.
    pub(super) blink: f32,
    /// Whether the cursor of the prompt is lit.
    pub(super) cursor: bool,
}

/// The pose of `motion` at `phases`.
pub(super) fn pose(motion: LogoCrabMotion, phases: Phases) -> Pose {
    match motion {
        LogoCrabMotion::Type => typing(phases),
        LogoCrabMotion::Wave => waving(phases),
    }
}

/// Typing: the claws tap half a cycle apart, the body dips with every tap and
/// the cursor blinks once per cycle.
fn typing(phases: Phases) -> Pose {
    let left = wrap(phases.main);
    let right = wrap(phases.main + 0.5);
    Pose {
        bob: sample(TAP_DIP, repeat(phases.main, 2.0)),
        arm: [sample(TAP, left), sample(TAP, right)],
        jaw: [sample(TAP_JAW, left), sample(TAP_JAW, right)],
        sway: [0.0, 0.0],
        blink: sample(BLINK, phases.blink),
        cursor: left < 0.5,
    }
}

/// Waving: three rounds of a raised, snapping wave, and then rest with the
/// cursor lit.
fn waving(phases: Phases) -> Pose {
    // The three rounds fill the one-shot animation, so its last frame lands on
    // the start of a round, which is the rest pose.
    let round = repeat(phases.main, WAVE_ROUNDS);
    let wave = sample(WAVE, round);
    let snap = sample(WAVE_SNAP, round);
    let sway = sample(WAVE_SWAY, round);
    let elapsed = phases.main * WAVE_SECONDS * WAVE_ROUNDS;
    Pose {
        bob: sample(WAVE_HOP, round),
        arm: [wave, wave],
        jaw: [snap, snap],
        sway: [sway, sway],
        blink: sample(BLINK, phases.blink),
        cursor: phases.main >= 1.0 || wrap(elapsed / CURSOR_SECONDS) < 0.5,
    }
}
