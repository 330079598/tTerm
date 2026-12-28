//! Whether the tray icon is installed where the user can see it.
//!
//! macOS and Windows know as soon as the icon is created. Linux only learns it
//! from a D-Bus check that runs on a worker thread and answers later, by which
//! time the icon may have been removed again. Every change therefore bumps a
//! generation, and a late answer only counts if nothing changed since the
//! check started.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// The icon's presence and the generation of the last change to it.
#[derive(Default)]
pub(super) struct Presence {
    present: AtomicBool,
    generation: Mutex<u64>,
}

impl Presence {
    /// Whether the icon is installed and shown.
    pub(super) fn is_present(&self) -> bool {
        self.present.load(Ordering::SeqCst)
    }

    /// Records a change the caller knows for certain, which outdates every
    /// check still running.
    pub(super) fn set(&self, present: bool) {
        let mut generation = self.lock();
        *generation += 1;
        self.present.store(present, Ordering::SeqCst);
    }

    /// The generation a check that starts now has to match when it answers.
    #[cfg(any(target_os = "linux", test))]
    pub(super) fn generation(&self) -> u64 {
        *self.lock()
    }

    /// Records a check's answer, unless the presence changed after the check
    /// started.
    #[cfg(any(target_os = "linux", test))]
    pub(super) fn confirm(&self, started: u64, present: bool) {
        let generation = self.lock();
        if *generation == started {
            self.present.store(present, Ordering::SeqCst);
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, u64> {
        self.generation
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::Presence;

    #[test]
    fn a_check_answers_for_the_generation_it_started_in() {
        let presence = Presence::default();
        let started = presence.generation();
        presence.confirm(started, true);
        assert!(presence.is_present());
    }

    #[test]
    fn a_removal_outdates_a_check_still_running() {
        let presence = Presence::default();
        let started = presence.generation();
        presence.set(false);
        presence.confirm(started, true);
        assert!(!presence.is_present(), "the late answer must not revive it");
    }
}
