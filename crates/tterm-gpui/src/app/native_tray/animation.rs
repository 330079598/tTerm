//! Which frame of the logo crab the tray shows, and when it needs the next.
//!
//! The tray follows the most urgent agent across every tab: the crab waves
//! while one waits on the user and types while one works. A wave plays its
//! three rounds and then rests, as the tab badge does, so a question left
//! unanswered for hours does not keep redrawing the icon; typing loops for as
//! long as an agent works.

use std::time::{Duration, Instant};

use tterm_core::workspace::tab_attention::AgentActivity;
use tterm_ui::components::logo_crab::{
    LogoCrabLayout, LogoCrabMotion, LogoCrabStill, logo_crab_duration,
};

/// The Windows notification area fits the entire bitmap into a small square.
#[cfg(windows)]
pub(super) const LAYOUT: LogoCrabLayout = LogoCrabLayout::SQUARE;
#[cfg(not(windows))]
pub(super) const LAYOUT: LogoCrabLayout = LogoCrabLayout::WIDE;

/// How often a playing animation redraws the tray icon. Every frame hands the
/// system a new bitmap, so the rate is kept low; at the tray's size it still
/// reads as smooth motion.
pub(super) const FRAME: Duration = Duration::from_millis(80);

/// Whether the tray crab's eyes have pupils. Without them its eyes read as two
/// antennae, and like the crab on a tab it stands tall enough in pixels for
/// them to stay visible holes.
pub(super) const PUPILS: bool = true;

/// The tray crab's animation state.
pub(super) struct TrayAnimation {
    /// Whether the user's setting lets the tray animate.
    enabled: bool,
    activity: Option<AgentActivity>,
    /// When the motion shown now started.
    started: Instant,
}

impl TrayAnimation {
    /// A resting crab that animates once an agent gets busy.
    pub(super) fn new(now: Instant) -> Self {
        Self {
            enabled: true,
            activity: None,
            started: now,
        }
    }

    /// Follows what the agents do now. Returns whether the icon must be
    /// redrawn because the crab's motion changed.
    pub(super) fn set_activity(&mut self, activity: Option<AgentActivity>, now: Instant) -> bool {
        let before = self.motion();
        self.activity = activity;
        self.restart_if_changed(before, now)
    }

    /// Turns the animation on or off. Returns whether the icon must be
    /// redrawn because the crab's motion changed.
    pub(super) fn set_enabled(&mut self, enabled: bool, now: Instant) -> bool {
        let before = self.motion();
        self.enabled = enabled;
        self.restart_if_changed(before, now)
    }

    /// The frame to draw at `now`.
    pub(super) fn still(&self, now: Instant) -> LogoCrabStill {
        match self.motion() {
            Some(motion) => LAYOUT.still(motion, self.elapsed(now), PUPILS),
            None => LAYOUT.rest(PUPILS),
        }
    }

    /// How long until the next frame is due, or `None` while the crab is
    /// still: no agent is busy, the setting is off, or a wave has finished.
    pub(super) fn next_frame(&self, now: Instant) -> Option<Duration> {
        let motion = self.motion()?;
        match logo_crab_duration(motion) {
            Some(duration) if self.elapsed(now) >= duration => None,
            _ => Some(FRAME),
        }
    }

    fn motion(&self) -> Option<LogoCrabMotion> {
        if !self.enabled {
            return None;
        }
        match self.activity? {
            AgentActivity::Waiting => Some(LogoCrabMotion::Wave),
            AgentActivity::Processing => Some(LogoCrabMotion::Type),
        }
    }

    fn restart_if_changed(&mut self, before: Option<LogoCrabMotion>, now: Instant) -> bool {
        if self.motion() == before {
            return false;
        }
        self.started = now;
        true
    }

    fn elapsed(&self, now: Instant) -> f32 {
        now.saturating_duration_since(self.started).as_secs_f32()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(start: Instant, seconds: f32) -> Instant {
        start + Duration::from_secs_f32(seconds)
    }

    #[test]
    fn a_resting_crab_asks_for_no_frames() {
        let start = Instant::now();
        let animation = TrayAnimation::new(start);
        assert_eq!(animation.next_frame(start), None);
        assert_eq!(animation.still(start), LAYOUT.rest(PUPILS));
    }

    #[test]
    fn typing_loops_while_an_agent_works() {
        let start = Instant::now();
        let mut animation = TrayAnimation::new(start);
        assert!(animation.set_activity(Some(AgentActivity::Processing), start));
        assert_eq!(animation.next_frame(at(start, 600.0)), Some(FRAME));
        assert_ne!(animation.still(at(start, 0.12)), LAYOUT.rest(PUPILS));
        // The same activity again keeps the loop where it is.
        assert!(!animation.set_activity(Some(AgentActivity::Processing), at(start, 1.0)));
    }

    #[test]
    fn a_wave_plays_out_and_then_rests() {
        let start = Instant::now();
        let mut animation = TrayAnimation::new(start);
        animation.set_activity(Some(AgentActivity::Waiting), start);
        assert_eq!(animation.next_frame(at(start, 1.0)), Some(FRAME));
        let end = logo_crab_duration(LogoCrabMotion::Wave).unwrap_or_default();
        assert_eq!(animation.next_frame(at(start, end)), None);
        assert_eq!(animation.still(at(start, end)), LAYOUT.rest(PUPILS));
    }

    #[test]
    fn a_new_motion_starts_from_its_beginning() {
        let start = Instant::now();
        let mut animation = TrayAnimation::new(start);
        animation.set_activity(Some(AgentActivity::Processing), start);
        let switched = at(start, 30.0);
        assert!(animation.set_activity(Some(AgentActivity::Waiting), switched));
        assert_eq!(
            animation.still(at(switched, 0.5)),
            LAYOUT.still(LogoCrabMotion::Wave, 0.5, PUPILS)
        );
    }

    #[test]
    fn turning_the_setting_off_stills_the_crab() {
        let start = Instant::now();
        let mut animation = TrayAnimation::new(start);
        animation.set_activity(Some(AgentActivity::Processing), start);
        assert!(animation.set_enabled(false, start));
        assert_eq!(animation.next_frame(start), None);
        assert_eq!(animation.still(at(start, 0.12)), LAYOUT.rest(PUPILS));
        assert!(!animation.set_activity(Some(AgentActivity::Waiting), start));
        assert!(animation.set_enabled(true, start));
        assert_eq!(animation.next_frame(start), Some(FRAME));
    }
}
