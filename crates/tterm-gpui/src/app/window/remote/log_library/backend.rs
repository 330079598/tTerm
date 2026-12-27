//! The services the log library reads and changes, and their real backend.
//!
//! The library never touches the filesystem itself: every read, export,
//! delete and reveal goes through the same `session_log` services the Tauri
//! commands call, on the application runtime.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use tterm_core::connection_context;
use tterm_core::services::AppServices;
use tterm_core::session_log::library::export::AsciicastExportOptions;
use tterm_core::session_log::library::{DeleteReport, LogSession};
use tterm_core::session_log::{self, ExportTerminalLogAsciicastInput, ExportTerminalLogTextInput};

use super::data::LogEntry;

/// A backend operation the library spawns on its own executor.
pub(super) type LogFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send + 'a>>;

/// One session's plain-text preview, with whether its older bytes were dropped.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct TextLoad {
    pub(super) text: String,
    pub(super) truncated: bool,
}

/// Everything the library asks the session log service to do.
pub(super) trait LogLibraryBackend: Send + Sync + 'static {
    /// Every logged session, newest first.
    fn list(&self) -> LogFuture<'_, Vec<LogEntry>>;
    /// Log ids recorded for `tab_id` in the current run, oldest first.
    fn tab_log_ids(&self, tab_id: String) -> LogFuture<'_, Vec<String>>;
    /// One session's plain-text log preview.
    fn load_text(&self, id: String) -> LogFuture<'_, TextLoad>;
    /// One session's raw log as the frames the replay player reads.
    fn load_recording(&self, id: String) -> LogFuture<'_, Vec<u8>>;
    /// Writes one session's raw log as an asciicast file with `options`.
    fn export_asciicast(
        &self,
        id: String,
        path: String,
        options: AsciicastExportOptions,
    ) -> LogFuture<'_, ()>;
    /// Writes one session's whole plain-text log to `path`.
    fn export_text(&self, id: String, path: String) -> LogFuture<'_, ()>;
    /// Deletes every file of one session; a recording session is refused.
    fn delete(&self, id: String) -> LogFuture<'_, ()>;
    /// Deletes every file of the selected sessions, reporting each outcome.
    fn delete_many(&self, ids: Vec<String>) -> LogFuture<'_, DeleteReport>;
    /// Finds sessions whose plain-text body contains `query`.
    fn search_content(&self, query: String) -> LogFuture<'_, Vec<String>>;
    /// Shows one session's file in the system file manager.
    fn reveal(&self, id: String) -> LogFuture<'_, ()>;
}

/// The production backend over the application's shared services.
pub(super) struct LiveLogLibraryBackend {
    services: Arc<AppServices>,
}

impl LiveLogLibraryBackend {
    /// Reads logs through `services` and the runtime they already own.
    pub(super) fn new(services: Arc<AppServices>) -> Self {
        Self { services }
    }

    /// Runs one service call on the application runtime.
    ///
    /// GPUI polls its own executor, which has no Tokio reactor, so the call
    /// has to wait on the runtime that owns the PTYs and the event sink.
    async fn run<T, F>(&self, call: F) -> Result<T, String>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, String>> + Send + 'static,
    {
        self.services
            .shared
            .runtime
            .spawn(call)
            .await
            .map_err(|error| format!("The session log task failed: {error}"))?
    }
}

impl LogLibraryBackend for LiveLogLibraryBackend {
    fn list(&self) -> LogFuture<'_, Vec<LogEntry>> {
        let services = Arc::clone(&self.services);
        let app = connection_context::log(&services);
        Box::pin(async move {
            let sessions = self
                .run(async move { session_log::list_terminal_logs_service(app).await })
                .await?;
            decode_sessions(sessions)
        })
    }

    fn tab_log_ids(&self, tab_id: String) -> LogFuture<'_, Vec<String>> {
        let runtime = self.services.shared.runtime.clone();
        let state = Arc::clone(&self.services.app.session_log);
        Box::pin(async move {
            runtime
                .spawn_blocking(move || {
                    session_log::terminal_log_ids_for_tab_service(state, tab_id)
                })
                .await
                .map_err(|error| format!("The session log task failed: {error}"))?
        })
    }

    fn load_text(&self, id: String) -> LogFuture<'_, TextLoad> {
        let services = Arc::clone(&self.services);
        let app = connection_context::log(&services);
        Box::pin(async move {
            let preview =
                self.run(async move {
                    session_log::load_terminal_log_text_preview_service(app, id).await
                })
                .await?;
            Ok(TextLoad {
                text: String::from_utf8_lossy(&preview.text).into_owned(),
                truncated: preview.truncated,
            })
        })
    }

    fn load_recording(&self, id: String) -> LogFuture<'_, Vec<u8>> {
        let services = Arc::clone(&self.services);
        let app = connection_context::log(&services);
        Box::pin(async move {
            self.run(async move { session_log::load_terminal_log_recording_service(app, id).await })
                .await
        })
    }

    fn export_asciicast(
        &self,
        id: String,
        path: String,
        options: AsciicastExportOptions,
    ) -> LogFuture<'_, ()> {
        let services = Arc::clone(&self.services);
        let app = connection_context::log(&services);
        Box::pin(async move {
            self.run(async move {
                session_log::export_terminal_log_asciicast_service(
                    app,
                    ExportTerminalLogAsciicastInput { id, path, options },
                )
                .await
            })
            .await
        })
    }

    fn export_text(&self, id: String, path: String) -> LogFuture<'_, ()> {
        let services = Arc::clone(&self.services);
        let app = connection_context::log(&services);
        Box::pin(async move {
            self.run(async move {
                session_log::export_terminal_log_text_service(
                    app,
                    ExportTerminalLogTextInput { id, path },
                )
                .await
            })
            .await
        })
    }

    fn delete(&self, id: String) -> LogFuture<'_, ()> {
        let services = Arc::clone(&self.services);
        let app = connection_context::log(&services);
        Box::pin(async move {
            self.run(async move { session_log::delete_terminal_log_service(app, id).await })
                .await
        })
    }

    fn delete_many(&self, ids: Vec<String>) -> LogFuture<'_, DeleteReport> {
        let services = Arc::clone(&self.services);
        let app = connection_context::log(&services);
        Box::pin(async move {
            self.run(async move { session_log::delete_terminal_logs_service(app, ids).await })
                .await
        })
    }

    fn search_content(&self, query: String) -> LogFuture<'_, Vec<String>> {
        let services = Arc::clone(&self.services);
        let app = connection_context::log(&services);
        Box::pin(async move {
            self.run(async move { session_log::search_terminal_logs_service(app, query).await })
                .await
        })
    }

    fn reveal(&self, id: String) -> LogFuture<'_, ()> {
        let services = Arc::clone(&self.services);
        let app = connection_context::log(&services);
        let open = Arc::clone(&services.shared.platform.open);
        Box::pin(async move {
            self.run(async move { session_log::reveal_terminal_log_service(app, open, id).await })
                .await
        })
    }
}

/// Decodes the service's rows into the client's own view type.
///
/// `LogSession` is serialized for the WebView but keeps its fields private to
/// the core crate, so the native client reads the same JSON shape the WebView
/// receives instead of depending on the fields directly.
fn decode_sessions(sessions: Vec<LogSession>) -> Result<Vec<LogEntry>, String> {
    let value = serde_json::to_value(sessions)
        .map_err(|error| format!("The session log list could not be read: {error}"))?;
    serde_json::from_value(value)
        .map_err(|error| format!("The session log list could not be read: {error}"))
}
