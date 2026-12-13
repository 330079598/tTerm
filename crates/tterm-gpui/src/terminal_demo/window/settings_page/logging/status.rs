//! Reading the running log manager's status and opening its directory.
//!
//! Both reach outside the page — the manager behind a lock and the system file
//! manager — so they sit behind [`LoggingBackend`]. The status read blocks, so
//! it runs on the shared runtime's blocking pool and never on the UI thread.
//! The retry and the directory opener move real files, so they are spawned on
//! that runtime too: GPUI has no Tokio reactor, and awaiting a service that
//! calls `spawn_blocking` on its executor would panic. A window without
//! services answers with no status at all, which the page renders as its saved
//! choices with nothing to report.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;

use tterm_core::events::session_log::TerminalLogStatus;
use tterm_core::services::AppServices;
use tterm_core::session_log::{self, LogContext, SessionLogState};
use tterm_platform::open::OpenTargets;

/// The log manager's status; `None` means this window has no manager to ask.
pub(crate) type StatusFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Option<TerminalLogStatus>, String>> + Send + 'a>>;

/// Opening the log directory in the system file manager.
pub(crate) type OpenDirectoryFuture<'a> =
    Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>>;

/// The log manager and the system side of the page.
pub(crate) trait LoggingBackend: Send + Sync + 'static {
    /// Reads what the manager is doing and runs its pending maintenance.
    fn status(&self) -> StatusFuture<'_>;

    /// Re-reads the saved settings and starts the manager again, which is how
    /// the page recovers from a log error it reported.
    fn retry(&self) -> StatusFuture<'_>;

    /// Shows the log directory in the system file manager.
    fn open_directory(&self, directory: PathBuf) -> OpenDirectoryFuture<'_>;
}

/// The backend over the running services, which owns the log manager.
pub(crate) struct LiveLoggingBackend {
    runtime: tokio::runtime::Handle,
    log: LogContext,
    state: Arc<SessionLogState>,
    open: Arc<dyn OpenTargets>,
}

impl LiveLoggingBackend {
    /// Wraps the services the application started with.
    pub(crate) fn new(services: &Arc<AppServices>) -> Self {
        Self {
            runtime: services.shared.runtime.clone(),
            log: tterm_core::connection_context::log(services),
            state: Arc::clone(&services.app.session_log),
            open: Arc::clone(&services.shared.platform.open),
        }
    }

    /// The log manager this backend applies a saved edit to.
    pub(crate) fn log_context(&self) -> LogContext {
        self.log.clone()
    }
}

#[cfg(test)]
impl LiveLoggingBackend {
    /// Builds the backend over an explicit runtime and manager, so a test can
    /// run the real services without starting the application's services.
    pub(crate) fn for_test(
        runtime: tokio::runtime::Handle,
        log: LogContext,
        open: Arc<dyn OpenTargets>,
    ) -> Self {
        Self {
            runtime,
            state: Arc::clone(&log.state),
            log,
            open,
        }
    }
}

impl LoggingBackend for LiveLoggingBackend {
    fn status(&self) -> StatusFuture<'_> {
        let log = self.log.clone();
        let state = Arc::clone(&self.state);
        let runtime = self.runtime.clone();
        Box::pin(async move {
            let (sender, receiver) = tokio::sync::oneshot::channel();
            runtime.spawn_blocking(move || {
                let _ = sender.send(session_log::get_terminal_log_status_service(log, state));
            });
            let status = receiver
                .await
                .map_err(|_| STATUS_READER_STOPPED.to_string())??;
            Ok(Some(status))
        })
    }

    fn retry(&self) -> StatusFuture<'_> {
        let log = self.log.clone();
        let runtime = self.runtime.clone();
        Box::pin(async move {
            // The service does blocking file work behind async calls, so it
            // runs on the shared runtime; GPUI's executor has no reactor to
            // hand its blocking pool.
            let status = runtime
                .spawn(session_log::retry_terminal_logging_service(log))
                .await
                .map_err(|_| STATUS_READER_STOPPED.to_string())??;
            Ok(Some(status))
        })
    }

    fn open_directory(&self, _directory: PathBuf) -> OpenDirectoryFuture<'_> {
        let log = self.log.clone();
        let open = Arc::clone(&self.open);
        let runtime = self.runtime.clone();
        Box::pin(async move {
            // The service reads the saved directory and creates it if it is
            // missing, so the row opens a folder that exists.
            runtime
                .spawn(session_log::open_terminal_log_directory_service(log, open))
                .await
                .map_err(|_| OPEN_DIRECTORY_STOPPED.to_string())??;
            Ok(())
        })
    }
}

/// The backend of a window that started without services.
pub(crate) struct OfflineLoggingBackend;

impl LoggingBackend for OfflineLoggingBackend {
    fn status(&self) -> StatusFuture<'_> {
        Box::pin(async { Ok(None) })
    }

    fn retry(&self) -> StatusFuture<'_> {
        Box::pin(async { Ok(None) })
    }

    fn open_directory(&self, _directory: PathBuf) -> OpenDirectoryFuture<'_> {
        Box::pin(async { Err(OPEN_UNAVAILABLE.to_string()) })
    }
}

/// Why the status could not be read.
pub(crate) const STATUS_READER_STOPPED: &str =
    "The log status reader stopped before it reported a result.";

/// Why the directory could not be opened by its background task.
pub(crate) const OPEN_DIRECTORY_STOPPED: &str =
    "The log directory opener stopped before it reported a result.";

/// Why a directory cannot be opened without services.
pub(crate) const OPEN_UNAVAILABLE: &str =
    "Opening the log directory is unavailable in this preview.";

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui_kit::test]
    async fn the_offline_backend_reports_no_status(_cx: &mut gpui_kit::TestAppContext) {
        let backend = OfflineLoggingBackend;
        assert_eq!(backend.status().await, Ok(None));
        assert_eq!(backend.retry().await, Ok(None));
        assert_eq!(
            backend.open_directory(PathBuf::from("logs")).await.err(),
            Some(OPEN_UNAVAILABLE.to_string())
        );
    }
}
