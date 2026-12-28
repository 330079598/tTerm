//! Keeps GPUI's reduce motion flag in step with the operating system's
//! setting, so every animation in the app, from the tab badges to the tray
//! crab, stills itself when the user asks the system for less motion.

use std::time::Duration;

use gpui_kit::App;
use tokio::sync::mpsc;
use tterm_platform::native::reduced_motion;

/// How often the system setting is read again. A user who flips it in the
/// system settings sees the app follow within this time.
const POLL: Duration = Duration::from_secs(2);

/// Follows the system setting for as long as the application runs, and runs
/// `after` each time the flag changes, for what reads the flag outside a
/// render.
pub(super) fn follow_system_motion(cx: &mut App, after: impl Fn(&mut App) + 'static) {
    let (readings, mut received) = mpsc::unbounded_channel();
    if let Err(error) = reduced_motion::watch(POLL, move |reading| readings.send(reading).is_ok()) {
        eprintln!("tterm-gpui: {error}");
        return;
    }
    cx.spawn(async move |cx| {
        while let Some(reading) = received.recv().await {
            match reading {
                Ok(reduce) => cx.update(|cx| {
                    cx.set_reduce_motion(reduce);
                    after(cx);
                }),
                Err(error) => {
                    eprintln!(
                        "tterm-gpui: failed to read the system's reduce motion setting: {error}"
                    );
                }
            }
        }
    })
    .detach();
}
