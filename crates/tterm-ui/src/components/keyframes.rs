//! CSS keyframe sampling for the animated marks.
//!
//! The React client animates with stylesheet keyframes; here the same curves
//! are sampled from constants so a motion has one source of truth in both
//! clients. A GPUI animation reports one linear progress value for its whole
//! duration, so each segment between two keyframes applies the timing function
//! CSS would apply there rather than easing the cycle as a whole.

use gpui_kit::base::animation::cubic_bezier;

/// A CSS timing function, as a keyframe segment uses it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Easing {
    /// `linear`.
    Linear,
    /// `ease`, the shorthand's default.
    Ease,
    /// `ease-in`.
    EaseIn,
    /// `ease-out`.
    EaseOut,
    /// `ease-in-out`.
    EaseInOut,
    /// `cubic-bezier(0, 0, 0.2, 1)`, which the tab ripple uses so its circle
    /// jumps away from the mark and drifts as it fades.
    Decelerate,
}

impl Easing {
    /// The eased fraction of a segment for the linear fraction `t` of it.
    pub(super) fn apply(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::Linear => t,
            Self::Ease => cubic_bezier(0.25, 0.1, 0.25, 1.0)(t),
            Self::EaseIn => cubic_bezier(0.42, 0.0, 1.0, 1.0)(t),
            Self::EaseOut => cubic_bezier(0.0, 0.0, 0.58, 1.0)(t),
            Self::EaseInOut => cubic_bezier(0.42, 0.0, 0.58, 1.0)(t),
            Self::Decelerate => cubic_bezier(0.0, 0.0, 0.2, 1.0)(t),
        }
    }
}

/// One point of a CSS keyframe list: where it sits in the cycle and its value.
///
/// The timing function belongs to the segment that starts here, which is how
/// CSS reads `animation-timing-function` on a keyframe.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Keyframe {
    /// The position in the cycle, from `0.0` through `1.0`.
    pub(super) at: f32,
    pub(super) value: f32,
    pub(super) easing: Easing,
}

/// A keyframe in the notation the tables read best.
pub(super) const fn key(at: f32, value: f32, easing: Easing) -> Keyframe {
    Keyframe { at, value, easing }
}

/// The value of a keyframe list at `phase`, a fraction of the cycle.
///
/// A phase outside the list holds the nearest keyframe, and a list that wraps
/// past `1.0` starts over, as a repeating CSS animation does. The list must
/// start at `0.0` and be sorted by `at`.
pub(super) fn sample(keyframes: &[Keyframe], phase: f32) -> f32 {
    let phase = wrap(phase);
    let (Some(first), Some(last)) = (keyframes.first(), keyframes.last()) else {
        return 0.0;
    };
    if phase <= first.at {
        return first.value;
    }
    if phase >= last.at {
        return last.value;
    }
    for pair in keyframes.windows(2) {
        let (from, to) = (pair[0], pair[1]);
        if phase > to.at {
            continue;
        }
        let span = to.at - from.at;
        if span <= 0.0 {
            return to.value;
        }
        let fraction = from.easing.apply((phase - from.at) / span);
        return from.value + (to.value - from.value) * fraction;
    }
    last.value
}

/// The value of two keyframe lists that share their positions.
pub(super) fn sample_pair(
    horizontal: &[Keyframe],
    vertical: &[Keyframe],
    phase: f32,
) -> (f32, f32) {
    (sample(horizontal, phase), sample(vertical, phase))
}

/// `phase` as a fraction of its cycle, guarding the non-finite values a
/// degenerate animation duration would produce.
pub(super) fn wrap(phase: f32) -> f32 {
    if phase.is_finite() {
        phase.rem_euclid(1.0)
    } else {
        0.0
    }
}

/// The phase of a shorter cycle that repeats `rounds` times inside `progress`.
///
/// A phase that lands exactly on a round boundary wraps to the start of the
/// cycle, so a table that plays several rounds in one duration must hold the
/// resting value at both of its ends.
pub(super) fn repeat(progress: f32, rounds: f32) -> f32 {
    wrap(wrap(progress) * rounds)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &[Keyframe] = &[
        key(0.0, 0.0, Easing::Linear),
        key(0.4, 10.0, Easing::Linear),
        key(0.6, 10.0, Easing::Linear),
        key(1.0, 0.0, Easing::Linear),
    ];

    #[test]
    fn samples_between_holds_and_at_the_ends() {
        assert_eq!(sample(TABLE, 0.0), 0.0);
        assert_eq!(sample(TABLE, 0.2), 5.0);
        assert_eq!(sample(TABLE, 0.4), 10.0);
        assert_eq!(sample(TABLE, 0.5), 10.0);
        assert_eq!(sample(TABLE, 0.8), 5.0);
        assert_eq!(sample(TABLE, 1.0), 0.0);
    }

    #[test]
    fn a_phase_outside_the_cycle_wraps() {
        assert!((sample(TABLE, 1.2) - 5.0).abs() < 1e-4);
        assert!((sample(TABLE, -0.8) - 5.0).abs() < 1e-4);
        assert_eq!(sample(TABLE, f32::NAN), 0.0);
        assert_eq!(sample(&[], 0.5), 0.0);
    }

    #[test]
    fn easing_stays_inside_the_unit_interval() {
        for easing in [
            Easing::Linear,
            Easing::Ease,
            Easing::EaseIn,
            Easing::EaseOut,
            Easing::EaseInOut,
            Easing::Decelerate,
        ] {
            assert_eq!(easing.apply(-1.0), 0.0, "{easing:?}");
            assert_eq!(easing.apply(2.0), 1.0, "{easing:?}");
            let middle = easing.apply(0.5);
            assert!((0.0..=1.0).contains(&middle), "{easing:?} gave {middle}");
        }
        // `ease` starts faster than `ease-in-out`, which is what picks them.
        assert!(Easing::Ease.apply(0.25) > Easing::EaseInOut.apply(0.25));
    }

    #[test]
    fn a_segment_uses_the_timing_function_of_its_first_keyframe() {
        let eased = &[
            key(0.0, 0.0, Easing::Ease),
            key(0.5, 1.0, Easing::Linear),
            key(1.0, 0.0, Easing::Linear),
        ];
        let expected = Easing::Ease.apply(0.5);
        assert!((sample(eased, 0.25) - expected).abs() < 1e-6);
        // The second segment is linear, so its midpoint is exactly halfway.
        assert!((sample(eased, 0.75) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn pairs_share_one_phase() {
        let vertical = &[
            key(0.0, 0.0, Easing::Linear),
            key(1.0, -4.0, Easing::Linear),
        ];
        assert_eq!(sample_pair(TABLE, vertical, 0.5), (10.0, -2.0));
    }

    #[test]
    fn repeats_split_a_one_shot_into_equal_rounds() {
        assert!((repeat(0.0, 3.0) - 0.0).abs() < 1e-6);
        assert!((repeat(1.0 / 3.0, 3.0) - 0.0).abs() < 1e-6);
        // A round boundary wraps, so the three-round knock has to end on the
        // same pose it starts from, which the tables do.
        assert_eq!(repeat(1.0, 3.0), 0.0);
        assert!((repeat(1.0 / 6.0, 3.0) - 0.5).abs() < 1e-6);
        assert!((repeat(0.5, 3.0) - 0.5).abs() < 1e-6);
        assert!((repeat(0.25, 2.0) - 0.5).abs() < 1e-6);
    }
}
