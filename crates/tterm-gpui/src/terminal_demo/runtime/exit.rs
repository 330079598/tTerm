//! Exit requests from the core, routed through the window's close gate.
//!
//! Core quit asks [`ProcessControl`] for a final exit, but the GPUI client
//! must save the workspace and the window layout before the process ends.
//! Ending the process here would skip that gate, so an exit request only
//! tells the window it may quit; the window saves, removes itself, and the
//! application ends afterwards.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tterm_core::events::background::BackgroundEvent;
use tterm_core::events::{AppEvent, EventSink};
use tterm_platform::process::ProcessControl;

/// Set while the user asked for a restart; the clean exit must then relaunch
/// instead of forgetting the startup folder marker.
static RESTART_REQUESTED: AtomicBool = AtomicBool::new(false);

/// Turns each exit request into one quit event for the GPUI window.
pub(super) struct GpuiProcess {
    events: Arc<dyn EventSink>,
}

impl GpuiProcess {
    pub(super) fn new(events: Arc<dyn EventSink>) -> Self {
        Self { events }
    }
}

impl ProcessControl for GpuiProcess {
    /// Asks the window to run its close gate. The window ends the process
    /// once the workspace and geometry writes finish, so this never exits
    /// the process itself.
    fn exit(&self, _code: i32) -> Result<(), String> {
        self.events
            .emit(AppEvent::Background(BackgroundEvent::WillQuit))
            .map_err(|error| format!("The GPUI window could not be asked to close: {error}"))
    }

    /// Records the restart and asks the window to save and close. The new
    /// process starts after this one releases the single-instance lock, so a
    /// restart cannot be forwarded back to the instance that is quitting.
    fn restart(&self) -> Result<(), String> {
        RESTART_REQUESTED.store(true, Ordering::SeqCst);
        self.events
            .emit(AppEvent::Background(BackgroundEvent::WillQuit))
            .map_err(|error| format!("The GPUI window could not be asked to restart: {error}"))
    }
}

/// Whether the clean exit path must relaunch instead of forgetting the startup
/// folder marker.
pub(crate) fn restart_requested() -> bool {
    RESTART_REQUESTED.load(Ordering::SeqCst)
}

/// Relaunches this executable with the command line it was started with.
///
/// Called after the window closes and the single-instance lock is released,
/// so the new process becomes the primary instance.
pub(crate) fn relaunch() -> Result<(), String> {
    let executable = std::env::current_exe()
        .map_err(|error| format!("Failed to find the executable to restart: {error}"))?;
    let mut command = std::process::Command::new(executable);
    command.args(std::env::args_os().skip(1));
    if let Ok(directory) = std::env::current_dir() {
        command.current_dir(directory);
    }
    command
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Failed to restart tTerm: {error}"))
}

/// Clears the restart marker after a relaunch attempt, including a failed one.
pub(crate) fn clear_restart_request() {
    RESTART_REQUESTED.store(false, Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tterm_core::background::exit_guard::{self, ExitGuardState};
    use tterm_core::background::quit::QuitContext;
    use tterm_core::events::background::BackgroundEvent;
    use tterm_core::events::recording::RecordingEventSink;
    use tterm_core::events::{AppEvent, EventSink};
    use tterm_platform::process::ProcessControl;

    use super::GpuiProcess;
    use crate::terminal_demo::runtime::test_runtime;

    struct ClosedSink;

    impl EventSink for ClosedSink {
        fn emit(&self, _: AppEvent) -> Result<(), String> {
            Err("The GPUI event loop has closed".to_string())
        }
    }

    #[test]
    fn an_exit_request_only_asks_the_window_to_quit() {
        let sink = RecordingEventSink::default();
        let process = GpuiProcess::new(Arc::new(sink.clone()));

        process
            .exit(0)
            .expect("the window accepts the quit request");

        assert_eq!(
            sink.events(),
            vec![AppEvent::Background(BackgroundEvent::WillQuit)],
            "an exit request must not end the test process or send anything else"
        );
    }

    #[test]
    fn a_closed_event_channel_reports_a_readable_error() {
        let process = GpuiProcess::new(Arc::new(ClosedSink));

        let error = process
            .exit(0)
            .expect_err("the request cannot be delivered");

        assert!(
            error.contains("could not be asked to close")
                && error.contains("event loop has closed"),
            "the error must say what failed and why: {error}"
        );
    }

    #[test]
    fn restart_asks_the_window_to_quit_and_remembers_the_relaunch() {
        let sink = RecordingEventSink::default();
        let process = GpuiProcess::new(Arc::new(sink.clone()));

        process.restart().expect("GPUI can restart now");

        assert!(
            super::restart_requested(),
            "the clean exit must relaunch instead of forgetting the folder marker"
        );
        assert_eq!(
            sink.events(),
            vec![AppEvent::Background(BackgroundEvent::WillQuit)],
            "restart must run the graceful shutdown exactly once"
        );
        super::clear_restart_request();
        assert!(!super::restart_requested());
    }

    /// The runtime disables the core's own quit wait so the core cannot emit a
    /// second `WillQuit` or delay the process exit. With that wiring in place,
    /// quitting through the core reaches [`GpuiProcess`] synchronously and the
    /// core's own sink stays silent.
    #[test]
    fn the_core_quit_delegates_to_the_window_without_its_own_save_wait() {
        let runtime = test_runtime();
        let services = runtime.services.clone();
        let core_sink = RecordingEventSink::default();
        let process_sink = RecordingEventSink::default();
        let context = QuitContext {
            state: services.app.quit.clone(),
            events: Arc::new(core_sink.clone()),
            process: Arc::new(GpuiProcess::new(Arc::new(process_sink.clone()))),
            runtime: runtime._runtime.handle().clone(),
        };

        exit_guard::confirm(&ExitGuardState::default(), &context);

        assert!(
            core_sink.events().is_empty(),
            "the core ran its own save wait instead of delegating the quit"
        );
        assert_eq!(
            process_sink.events(),
            vec![AppEvent::Background(BackgroundEvent::WillQuit)],
            "the core quit must reach the window exactly once"
        );
    }
}
