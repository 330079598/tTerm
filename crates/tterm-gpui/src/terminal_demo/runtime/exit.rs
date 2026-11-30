//! Exit requests from the core, routed through the window's close gate.
//!
//! Core quit asks [`ProcessControl`] for a final exit, but the GPUI client
//! must save the workspace and the window layout before the process ends.
//! Ending the process here would skip that gate, so an exit request only
//! tells the window it may quit; the window saves, removes itself, and the
//! application ends afterwards.

use std::sync::Arc;

use tterm_core::events::background::BackgroundEvent;
use tterm_core::events::{AppEvent, EventSink};
use tterm_platform::process::ProcessControl;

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

    fn restart(&self) -> Result<(), String> {
        Err("Restart is not wired to GPUI yet".to_string())
    }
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
    fn restart_remains_explicitly_unsupported() {
        let sink = RecordingEventSink::default();
        let process = GpuiProcess::new(Arc::new(sink.clone()));

        let error = process.restart().expect_err("GPUI cannot restart yet");

        assert!(
            error.contains("not wired to GPUI"),
            "unexpected error: {error}"
        );
        assert!(
            sink.events().is_empty(),
            "restart must not emit quit events"
        );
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
