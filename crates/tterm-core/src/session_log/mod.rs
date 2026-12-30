//! Terminal session logs: their files on disk and the screen they replay.

pub mod library;
pub mod replay;
pub mod screen;
pub mod search;
pub mod text_name;
use crate::events::session_log::TerminalLogStatus;
use crate::events::session_log::{LogErrorPayload, LogErrorPhase, SessionLogEvent};
use crate::events::{AppEvent, EventSink};

mod maintenance;
mod manager;
mod naming;
mod plain;
mod retention;
mod rotating;
#[cfg(test)]
mod tests;
mod worker;
mod writer;

use crate::config::AppConfig;
use crate::core::blocking::run_blocking;
use crate::core::session::types::SessionPlan;
use crate::core::state::SessionKind;
use manager::LogManager;
use naming::template_parts;
use retention::Retention;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tterm_platform::open::OpenTargets;

const LOG_FORMAT_RAW: &str = "raw";
const LOG_FORMAT_PLAIN: &str = "plain";
const LOG_FORMAT_BOTH: &str = "both";
const MIN_FILE_SIZE_MB: u32 = 1;
const MAX_FILE_SIZE_MB: u32 = 1024;
const MAX_RETENTION_DAYS: u32 = 3650;
const MAX_TOTAL_SIZE_MB: u32 = 1024 * 1024;
/// Input lines and events wait for the output lines that came before them;
/// past this many, the oldest are written anyway.
const MAX_QUEUED_PLAIN_LINES: usize = 10_000;
/// Old logs are removed at most this often, unless settings change.
const CLEANUP_INTERVAL: Duration = Duration::from_secs(60);

/// Whether a connection's sessions are logged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SessionLogPolicy {
    /// As the logging setting says.
    #[default]
    Default,
    Always,
    Never,
}

impl SessionLogPolicy {
    pub fn from_label(label: Option<&str>) -> Self {
        match label.map(str::trim) {
            Some("always") => Self::Always,
            Some("never") => Self::Never,
            _ => Self::Default,
        }
    }
}

/// Where and how log files are written; changing any of it starts new files.
#[derive(Clone, Debug, PartialEq, Eq)]
struct LogFiles {
    directory: PathBuf,
    format: String,
    name_template: String,
    max_file_size_bytes: u64,
    compress: bool,
    plain_timestamps: bool,
}

impl LogFiles {
    fn wants_raw(&self) -> bool {
        self.format == LOG_FORMAT_RAW || self.format == LOG_FORMAT_BOTH
    }

    fn wants_plain(&self) -> bool {
        self.format == LOG_FORMAT_PLAIN || self.format == LOG_FORMAT_BOTH
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct LogConfig {
    /// Log sessions whose connection does not say otherwise.
    record_by_default: bool,
    record_input: bool,
    files: LogFiles,
    retention: Retention,
}

impl LogConfig {
    fn from_app_config(config: &AppConfig) -> Result<Self, String> {
        let format = match config.terminal_log_format.as_str() {
            LOG_FORMAT_RAW | LOG_FORMAT_PLAIN | LOG_FORMAT_BOTH => {
                config.terminal_log_format.clone()
            }
            _ => return Err("Unsupported terminal log format".to_string()),
        };
        let name_template = config.terminal_log_name_template.trim();
        if name_template.is_empty() {
            return Err("Terminal log file name cannot be empty".to_string());
        }
        if name_template.chars().count() > 180 {
            return Err("Terminal log file name is too long".to_string());
        }
        if template_parts(name_template).count() > crate::session_log::library::MAX_FOLDER_DEPTH + 1
        {
            return Err(format!(
                "Terminal log file name can have at most {} folders",
                crate::session_log::library::MAX_FOLDER_DEPTH
            ));
        }

        let size_mb = config
            .terminal_log_max_file_size_mb
            .clamp(MIN_FILE_SIZE_MB, MAX_FILE_SIZE_MB);
        let directory = if config.terminal_log_directory.trim().is_empty() {
            crate::config::paths::get_config_path()?.join("logs")
        } else {
            PathBuf::from(config.terminal_log_directory.trim())
        };

        Ok(Self {
            record_by_default: config.terminal_log_enabled,
            record_input: config.terminal_log_record_input,
            files: LogFiles {
                directory,
                format,
                name_template: name_template.to_string(),
                max_file_size_bytes: u64::from(size_mb) * 1024 * 1024,
                compress: config.terminal_log_compress,
                plain_timestamps: config.terminal_log_plain_timestamps,
            },
            retention: Retention {
                max_age_days: config.terminal_log_retention_days.min(MAX_RETENTION_DAYS),
                max_total_bytes: u64::from(config.terminal_log_max_total_mb.min(MAX_TOTAL_SIZE_MB))
                    * 1024
                    * 1024,
            },
        })
    }

    /// Whether a session is logged: what the user chose for its tab, else
    /// what its connection says, else the default.
    fn records(&self, policy: SessionLogPolicy, manual: Option<bool>) -> bool {
        manual.unwrap_or(match policy {
            SessionLogPolicy::Always => true,
            SessionLogPolicy::Never => false,
            SessionLogPolicy::Default => self.record_by_default,
        })
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SessionMetadata {
    tab_id: String,
    session_nonce: u32,
    session_type: String,
    profile: String,
    host: String,
    port: u16,
    username: String,
    started_at_ms: u64,
}

impl SessionMetadata {
    fn new(tab_id: &str, session_nonce: u32, plan: &SessionPlan) -> Self {
        Self {
            tab_id: tab_id.to_string(),
            session_nonce,
            session_type: match plan.kind {
                SessionKind::Terminal => "local",
                SessionKind::Ssh => "ssh",
                SessionKind::Serial => "serial",
            }
            .to_string(),
            profile: plan.profile_name.clone(),
            host: plan.host.clone().unwrap_or_else(|| "local".to_string()),
            port: plan.port,
            username: plan.username.clone().unwrap_or_default(),
            started_at_ms: now_unix_ms(),
        }
    }
}

#[derive(Default)]
pub struct SessionLogState {
    manager: Mutex<LogManager>,
    /// Some session is being logged; lets output skip the manager lock when
    /// none is.
    active: AtomicBool,
    /// What the log directory takes on disk, as last measured.
    disk_usage: AtomicU64,
    last_cleanup: Mutex<Option<Instant>>,
    force_cleanup: AtomicBool,
    maintenance_running: AtomicBool,
    maintenance_again: AtomicBool,
    /// The log directory last checked for interrupted compression.
    recovered_directory: Mutex<Option<PathBuf>>,
}

/// Session logging dependencies captured before spawning readers and writers.
#[derive(Clone)]
pub struct LogContext {
    pub state: Arc<SessionLogState>,
    pub events: Arc<dyn EventSink>,
}

/// Writers keep a weak state reference so the log manager cannot own itself.
#[derive(Clone)]
pub(super) struct WeakLogContext {
    state: std::sync::Weak<SessionLogState>,
    events: Arc<dyn EventSink>,
}

impl LogContext {
    pub(super) fn downgrade(&self) -> WeakLogContext {
        WeakLogContext {
            state: Arc::downgrade(&self.state),
            events: self.events.clone(),
        }
    }
}

impl WeakLogContext {
    fn upgrade(&self) -> Option<LogContext> {
        Some(LogContext {
            state: self.state.upgrade()?,
            events: self.events.clone(),
        })
    }
}

pub fn start_session(
    app: &LogContext,
    tab_id: &str,
    session_nonce: u32,
    plan: &SessionPlan,
    rows: u16,
    cols: u16,
) {
    app.state
        .start_session(app, tab_id, session_nonce, plan, rows, cols);
}
pub fn record_input(app: &LogContext, tab_id: &str, data: &[u8]) {
    app.state.record_bytes(app, tab_id, "input", data);
}
pub(crate) fn record_output(app: &LogContext, tab_id: &str, data: &[u8]) {
    app.state.record_bytes(app, tab_id, "output", data);
}
pub fn record_resize(app: &LogContext, tab_id: &str, rows: u16, cols: u16) {
    app.state.resize(tab_id, rows, cols);
}
pub fn record_credential_injection(app: &LogContext, tab_id: &str) {
    app.state.record_event(
        app,
        tab_id,
        "credential_injected",
        serde_json::json!({ "redacted": true }),
    );
}
pub fn end_session(app: &LogContext, tab_id: &str) {
    app.state.end_session(app, tab_id);
}
/// Ends every log, writing out what they still hold; tTerm is quitting.
pub fn shutdown(state: &SessionLogState) {
    state.shutdown();
}

pub fn get_terminal_log_status_service(
    app: crate::session_log::LogContext,
    state: Arc<SessionLogState>,
) -> Result<TerminalLogStatus, String> {
    state.schedule_maintenance(&app, false);
    state.status()
}

pub fn terminal_log_ids_for_tab_service(
    state: Arc<SessionLogState>,
    tab_id: String,
) -> Result<Vec<String>, String> {
    Ok(state
        .lock_manager()?
        .logged
        .get(&tab_id)
        .cloned()
        .unwrap_or_default())
}

pub struct SetTerminalLogRecordingInput {
    pub tab_id: String,
    pub recording: bool,
}

pub async fn set_terminal_log_recording_service(
    app: crate::session_log::LogContext,
    arguments: SetTerminalLogRecordingInput,
) -> Result<TerminalLogStatus, String> {
    let SetTerminalLogRecordingInput { tab_id, recording } = arguments;

    run_blocking(move || app.state.set_recording(&app, &tab_id, recording)).await
}

pub async fn list_terminal_logs_service(
    app: crate::session_log::LogContext,
) -> Result<Vec<crate::session_log::library::LogSession>, String> {
    let (directory, _, in_use) = app.state.directory_state()?;
    run_blocking(move || crate::session_log::library::list(&directory, &in_use)).await
}

pub async fn load_terminal_log_recording_service(
    app: crate::session_log::LogContext,
    id: String,
) -> Result<Vec<u8>, String> {
    let (directory, _, _) = app.state.directory_state()?;
    run_blocking(move || {
        app.state.flush_log(&id);
        crate::session_log::library::load_recording(&directory, &id)
    })
    .await
}

pub async fn load_terminal_log_text_service(
    app: crate::session_log::LogContext,
    id: String,
) -> Result<Vec<u8>, String> {
    let (directory, _, _) = app.state.directory_state()?;
    run_blocking(move || {
        app.state.flush_log(&id);
        crate::session_log::library::load_text(&directory, &id)
    })
    .await
}

#[derive(Default)]
pub struct ExportTerminalLogAsciicastInput {
    pub id: String,
    pub path: String,
    pub options: crate::session_log::library::export::AsciicastExportOptions,
}

pub async fn export_terminal_log_asciicast_service(
    app: crate::session_log::LogContext,
    arguments: ExportTerminalLogAsciicastInput,
) -> Result<(), String> {
    let ExportTerminalLogAsciicastInput { id, path, options } = arguments;

    let (directory, _, _) = app.state.directory_state()?;
    run_blocking(move || {
        app.state.flush_log(&id);
        crate::session_log::library::export::export_asciicast_with_options(
            &directory,
            &id,
            Path::new(&path),
            &options,
        )
    })
    .await
}

pub struct ExportTerminalLogTextInput {
    pub id: String,
    pub path: String,
}

pub async fn export_terminal_log_text_service(
    app: crate::session_log::LogContext,
    arguments: ExportTerminalLogTextInput,
) -> Result<(), String> {
    let ExportTerminalLogTextInput { id, path } = arguments;
    let (directory, _, _) = app.state.directory_state()?;
    run_blocking(move || {
        app.state.flush_log(&id);
        crate::session_log::library::export::export_text(&directory, &id, Path::new(&path))
    })
    .await
}

pub async fn load_terminal_log_text_preview_service(
    app: crate::session_log::LogContext,
    id: String,
) -> Result<crate::session_log::library::export::TextPreview, String> {
    let (directory, _, _) = app.state.directory_state()?;
    run_blocking(move || {
        app.state.flush_log(&id);
        crate::session_log::library::export::load_text_preview(&directory, &id)
    })
    .await
}

pub async fn delete_terminal_log_service(
    app: crate::session_log::LogContext,
    id: String,
) -> Result<(), String> {
    let state = &app.state;
    let (directory, _, in_use) = state.directory_state()?;
    run_blocking(move || crate::session_log::library::delete(&directory, &id, &in_use)).await?;
    state.schedule_maintenance(&app, false);
    Ok(())
}

pub async fn delete_terminal_logs_service(
    app: crate::session_log::LogContext,
    ids: Vec<String>,
) -> Result<crate::session_log::library::DeleteReport, String> {
    let state = &app.state;
    let (directory, _, in_use) = state.directory_state()?;
    let report = run_blocking(move || {
        Ok(crate::session_log::library::delete_many(
            &directory, &ids, &in_use,
        ))
    })
    .await?;
    state.schedule_maintenance(&app, false);
    Ok(report)
}

pub async fn search_terminal_logs_service(
    app: crate::session_log::LogContext,
    query: String,
) -> Result<Vec<String>, String> {
    let (directory, _, _) = app.state.directory_state()?;
    run_blocking(move || crate::session_log::library::export::search_content(&directory, &query))
        .await
}

pub async fn reveal_terminal_log_service(
    app: crate::session_log::LogContext,
    open: std::sync::Arc<dyn OpenTargets>,
    id: String,
) -> Result<(), String> {
    let (directory, _, _) = app.state.directory_state()?;
    let path =
        run_blocking(move || crate::session_log::library::first_file(&directory, &id)).await?;
    open.reveal(path)
        .await
        .map_err(|error| format!("Failed to show terminal log: {error}"))
}

pub struct SaveTerminalContentsInput {
    pub path: String,
    pub contents: String,
}

pub async fn save_terminal_contents_service(
    arguments: SaveTerminalContentsInput,
) -> Result<(), String> {
    let SaveTerminalContentsInput { path, contents } = arguments;

    run_blocking(move || {
        fs::write(&path, contents).map_err(|error| format!("Failed to save '{path}': {error}"))
    })
    .await
}

pub async fn open_terminal_log_directory_service(
    app: crate::session_log::LogContext,
    open: std::sync::Arc<dyn OpenTargets>,
) -> Result<(), String> {
    let configured = app
        .state
        .lock_manager()?
        .config
        .as_ref()
        .map(|config| config.files.directory.clone());
    let directory = run_blocking(move || {
        let directory = configured.unwrap_or(crate::config::paths::get_config_path()?.join("logs"));
        fs::create_dir_all(&directory)
            .map_err(|error| format!("Failed to create terminal log directory: {error}"))?;
        Ok(directory)
    })
    .await?;
    open.open_file(directory)
        .await
        .map_err(|error| format!("Failed to open terminal log directory: {error}"))
}

pub async fn retry_terminal_logging_service(
    app: crate::session_log::LogContext,
) -> Result<TerminalLogStatus, String> {
    run_blocking(move || {
        let state = &app.state;
        let config = crate::config::load_config_file()?;
        {
            let mut manager = state.lock_manager()?;
            manager.config = None;
        }
        state.apply_config(&app, &config)?;
        state.status()
    })
    .await
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64
}

fn emit_error(app: &LogContext, tab_id: &str, message: &str) {
    let _ = app.events.emit(AppEvent::SessionLog(SessionLogEvent::Error(
        LogErrorPayload {
            tab_id: Some(tab_id.to_string()),
            message: message.to_string(),
            phase: None,
        },
    )));
}

/// A session's log could not start; the session runs without one.
fn emit_start_error(app: &LogContext, tab_id: &str, message: &str) {
    let _ = app.events.emit(AppEvent::SessionLog(SessionLogEvent::Error(
        LogErrorPayload {
            tab_id: Some(tab_id.to_string()),
            message: message.to_string(),
            phase: Some(LogErrorPhase::Start),
        },
    )));
}

fn emit_status(app: &LogContext, state: &SessionLogState) {
    if let Ok(status) = state.status() {
        let _ = app
            .events
            .emit(AppEvent::SessionLog(SessionLogEvent::Status(status)));
    }
}

#[cfg(test)]
#[path = "../session_log_legacy_tests.rs"]
mod legacy_contract_tests;
