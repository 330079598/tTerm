//! Crash reports written when the app panics.
//!
//! A report holds the thread, time, panic message, source location and a
//! backtrace. Reports are written under `<log_dir>/crashes` and the newest
//! ones are kept so a startup failure can still be diagnosed after the window
//! has gone. Nothing here may panic: a panic inside a panic hook aborts the
//! process.

use std::backtrace::Backtrace;
use std::io::Write;
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

/// The folder under the log directory that holds the crash reports.
const CRASH_DIR_NAME: &str = "crashes";
/// How many crash reports are kept; older ones are pruned.
const MAX_CRASH_LOGS: usize = 20;
/// The prefix every crash report file name starts with.
const CRASH_LOG_PREFIX: &str = "crash-";
/// The extension every crash report file name ends with.
const CRASH_LOG_EXTENSION: &str = "log";

/// Where the installed panic hook writes. It is replaced on every
/// [`install_panic_hook`] call, while the hook itself is installed once.
static ACTIVE_LOG_DIR: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
/// Whether the chaining panic hook has already been installed.
static HOOK_INSTALLED: AtomicBool = AtomicBool::new(false);

/// Formats the report the panic hook writes for a live panic.
#[must_use]
pub fn format_panic_report(info: &PanicHookInfo<'_>) -> String {
    let thread = std::thread::current();
    let thread_name = thread.name().unwrap_or("unnamed");
    let message = payload_message(info.payload());
    let location = info.location().map(|location| {
        format!(
            "{}:{}:{}",
            location.file(),
            location.line(),
            location.column()
        )
    });
    format_report(
        &chrono::Utc::now().to_rfc3339(),
        thread_name,
        &message,
        location.as_deref(),
        &Backtrace::force_capture(),
    )
}

/// Lays out one report. Separated from [`format_panic_report`] so tests can
/// format a message and a backtrace without panicking.
fn format_report(
    timestamp: &str,
    thread: &str,
    message: &str,
    location: Option<&str>,
    backtrace: &Backtrace,
) -> String {
    let mut report = String::new();
    report.push_str("tTerm crash report\n");
    report.push_str(&format!("Time: {timestamp}\n"));
    report.push_str(&format!("Thread: {thread}\n"));
    report.push_str(&format!("Message: {message}\n"));
    if let Some(location) = location {
        report.push_str(&format!("Location: {location}\n"));
    }
    report.push_str("\nBacktrace:\n");
    report.push_str(&backtrace.to_string());
    if !report.ends_with('\n') {
        report.push('\n');
    }
    report
}

/// The panic message, also when it was not created from a string slice.
fn payload_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        return (*message).to_string();
    }
    if let Some(message) = payload.downcast_ref::<String>() {
        return message.clone();
    }
    "panic with a payload that is not a string".to_string()
}

/// The folder under `log_dir` that holds the crash reports.
///
/// The About dialog points its crash report button at the same folder, so the
/// location is defined once for both the writer and the reader.
pub fn crash_dir(log_dir: &Path) -> PathBuf {
    log_dir.join(CRASH_DIR_NAME)
}

/// Creates the crash report folder under `log_dir` and returns its path.
///
/// A user may ask for the folder before the first crash wrote a report, so
/// opening it creates the folder instead of relying on [`write_crash_log`].
pub fn ensure_crash_dir(log_dir: &Path) -> Result<PathBuf, String> {
    let directory = crash_dir(log_dir);
    std::fs::create_dir_all(&directory).map_err(|error| {
        format!(
            "Failed to create crash log dir '{}': {error}",
            directory.display()
        )
    })?;
    Ok(directory)
}

/// Writes `report` to a new file in `<log_dir>/crashes` and returns its path.
/// The newest [`MAX_CRASH_LOGS`] reports are kept; older ones are removed.
///
/// Returns an error when the log directory cannot be created or the report
/// cannot be written, so a caller can show the failure.
pub fn write_crash_log(log_dir: &Path, report: &str) -> Result<PathBuf, String> {
    let directory = ensure_crash_dir(log_dir)?;
    let path = next_report_path(&directory, unix_millis()?);
    std::fs::write(&path, report)
        .map_err(|error| format!("Failed to write crash log '{}': {error}", path.display()))?;
    prune_crash_logs(&directory);
    Ok(path)
}

/// A file name for a report written at `stamp`. A suffix is added only when
/// another report already claimed the exact same millisecond.
fn next_report_path(dir: &Path, stamp: u128) -> PathBuf {
    let base = dir.join(format!("{CRASH_LOG_PREFIX}{stamp}.{CRASH_LOG_EXTENSION}"));
    if !base.exists() {
        return base;
    }
    let mut suffix = 1_u64;
    loop {
        let candidate = dir.join(format!(
            "{CRASH_LOG_PREFIX}{stamp}-{suffix}.{CRASH_LOG_EXTENSION}"
        ));
        if !candidate.exists() {
            return candidate;
        }
        suffix += 1;
    }
}

/// Removes the oldest reports while more than [`MAX_CRASH_LOGS`] remain.
/// Pruning is best effort: failing to remove an old report must not hide the
/// report that was just written.
fn prune_crash_logs(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut reports: Vec<(u128, PathBuf)> = entries
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let path = entry.path();
            let stamp = crash_report_stamp(&path)?;
            Some((stamp, path))
        })
        .collect();
    if reports.len() <= MAX_CRASH_LOGS {
        return;
    }
    reports.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));
    let remove_count = reports.len() - MAX_CRASH_LOGS;
    for (_, path) in reports.into_iter().take(remove_count) {
        let _ = std::fs::remove_file(path);
    }
}

/// The unix-millisecond stamp in a `crash-<stamp>[-<suffix>].log` file name.
fn crash_report_stamp(path: &Path) -> Option<u128> {
    let name = path.file_name()?.to_str()?;
    let rest = name.strip_prefix(CRASH_LOG_PREFIX)?;
    let rest = rest.strip_suffix(CRASH_LOG_EXTENSION)?;
    let stamp = rest.strip_suffix('.')?.split('-').next()?;
    if stamp.is_empty() || !stamp.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    stamp.parse().ok()
}

/// The current time in unix milliseconds, or an error when the clock is set
/// before the epoch.
fn unix_millis() -> Result<u128, String> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .map_err(|error| format!("System clock is before the Unix epoch: {error}"))
}

/// Installs the crash-log panic hook, or only moves where it writes when
/// called again.
///
/// The hook runs the previous hook first, then writes the report and prints
/// the saved path, or the write error, to stderr. The hook is never nested:
/// the first call installs it and later calls replace the active directory.
pub fn install_panic_hook(log_dir: PathBuf) {
    let active = ACTIVE_LOG_DIR.get_or_init(|| Mutex::new(None));
    match active.lock() {
        Ok(mut slot) => *slot = Some(log_dir),
        Err(poisoned) => *poisoned.into_inner() = Some(log_dir),
    }
    if HOOK_INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        previous(info);
        let Some(log_dir) = active_log_dir() else {
            return;
        };
        let report = format_panic_report(info);
        let line = match write_crash_log(&log_dir, &report) {
            Ok(path) => format!("Crash log saved to {}", path.display()),
            Err(error) => format!("Failed to save the crash log: {error}"),
        };
        let _ = writeln!(std::io::stderr(), "{line}");
    }));
}

/// The directory the installed hook writes to, if any.
fn active_log_dir() -> Option<PathBuf> {
    let active = ACTIVE_LOG_DIR.get()?;
    let guard = match active.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    guard.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!("tterm-crash-{label}-{}", uuid::Uuid::new_v4()))
    }

    #[test]
    fn a_report_holds_the_time_thread_message_location_and_backtrace() {
        let report = format_report(
            "2026-01-02T03:04:05+00:00",
            "main",
            "the database could not be opened",
            Some("src/main.rs:7:9"),
            &Backtrace::force_capture(),
        );

        assert!(report.starts_with("tTerm crash report\n"));
        assert!(report.contains("Time: 2026-01-02T03:04:05+00:00"));
        assert!(report.contains("Thread: main"));
        assert!(report.contains("Message: the database could not be opened"));
        assert!(report.contains("Location: src/main.rs:7:9"));
        assert!(report.contains("Backtrace:"));
        assert!(report.ends_with('\n'));
    }

    #[test]
    fn a_report_without_a_location_omits_the_location_line() {
        let report = format_report(
            "2026-01-02T03:04:05+00:00",
            "worker",
            "failed",
            None,
            &Backtrace::force_capture(),
        );

        assert!(report.contains("Thread: worker"));
        assert!(!report.contains("Location:"));
    }

    #[test]
    fn both_string_payloads_and_other_payloads_have_a_message() {
        let borrowed: &(dyn std::any::Any + Send) = &"borrowed message";
        assert_eq!(payload_message(borrowed), "borrowed message");

        let owned_message = "owned message".to_string();
        let owned: &(dyn std::any::Any + Send) = &owned_message;
        assert_eq!(payload_message(owned), "owned message");

        let number: &(dyn std::any::Any + Send) = &7_u8;
        assert_eq!(
            payload_message(number),
            "panic with a payload that is not a string"
        );
    }

    #[test]
    fn a_crash_log_lands_in_the_crashes_folder() {
        let root = temp_dir("write");
        let path = write_crash_log(&root, "report body").expect("write the crash log");

        assert_eq!(path.parent().map(Path::to_path_buf), Some(crash_dir(&root)));
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .expect("a report file name");
        assert!(name.starts_with(CRASH_LOG_PREFIX));
        assert!(name.ends_with(".log"));
        assert_eq!(
            std::fs::read_to_string(&path).expect("read the crash log"),
            "report body"
        );
        std::fs::remove_dir_all(root).expect("clean up");
    }

    #[test]
    fn the_crash_folder_is_created_before_the_first_report() {
        let root = temp_dir("ensure");

        let directory = ensure_crash_dir(&root).expect("create the crash folder");

        assert_eq!(directory, crash_dir(&root));
        assert!(directory.is_dir());
        assert_eq!(
            std::fs::read_dir(&directory).expect("list").count(),
            0,
            "the first click opens an empty folder instead of failing"
        );
        // A second click must reuse the folder it already made.
        assert_eq!(
            ensure_crash_dir(&root).expect("reuse the crash folder"),
            directory
        );
        std::fs::remove_dir_all(root).expect("clean up");
    }

    #[test]
    fn a_crash_folder_cannot_be_made_under_a_log_file() {
        let root = temp_dir("ensure-invalid");
        std::fs::create_dir_all(&root).expect("create the test folder");
        let file = root.join("logs");
        std::fs::write(&file, "not a directory").expect("write the blocking file");

        let error = ensure_crash_dir(&file).expect_err("a file cannot hold the crash folder");

        assert!(error.contains("Failed to create crash log dir"), "{error}");
        std::fs::remove_dir_all(root).expect("clean up");
    }

    #[test]
    fn a_second_report_in_the_same_millisecond_gets_a_suffix() {
        let root = temp_dir("collision");
        let dir = root.join(CRASH_DIR_NAME);
        std::fs::create_dir_all(&dir).expect("create the crash folder");
        std::fs::write(dir.join("crash-42.log"), "first").expect("write the first report");

        assert_eq!(next_report_path(&dir, 42), dir.join("crash-42-1.log"));
        std::fs::write(dir.join("crash-42-1.log"), "second").expect("write the second report");
        assert_eq!(next_report_path(&dir, 42), dir.join("crash-42-2.log"));
        assert_eq!(next_report_path(&dir, 43), dir.join("crash-43.log"));
        std::fs::remove_dir_all(root).expect("clean up");
    }

    #[test]
    fn reports_beyond_the_limit_lose_the_oldest_ones() {
        let root = temp_dir("prune");
        let dir = root.join(CRASH_DIR_NAME);
        std::fs::create_dir_all(&dir).expect("create the crash folder");
        for stamp in 1..=25_u128 {
            std::fs::write(dir.join(format!("crash-{stamp}.log")), "old")
                .expect("write an old report");
        }

        let path = write_crash_log(&root, "newest").expect("write the newest report");

        let names: Vec<String> = std::fs::read_dir(&dir)
            .expect("list the crash folder")
            .map(|entry| {
                entry
                    .expect("a directory entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(names.len(), MAX_CRASH_LOGS);
        assert!(names.contains(&"crash-25.log".to_string()));
        assert!(
            names.contains(
                &path
                    .file_name()
                    .expect("the new report name")
                    .to_string_lossy()
                    .into_owned()
            )
        );
        for stamp in 1..=6 {
            assert!(
                !names.contains(&format!("crash-{stamp}.log")),
                "crash-{stamp}.log should have been pruned"
            );
        }
        std::fs::remove_dir_all(root).expect("clean up");
    }

    #[test]
    fn pruning_ignores_files_that_are_not_reports() {
        let root = temp_dir("prune-others");
        let dir = root.join(CRASH_DIR_NAME);
        std::fs::create_dir_all(&dir).expect("create the crash folder");
        std::fs::write(dir.join("notes.txt"), "keep").expect("write another file");
        for stamp in 1..=21_u128 {
            std::fs::write(dir.join(format!("crash-{stamp}.log")), "old")
                .expect("write an old report");
        }

        prune_crash_logs(&dir);

        assert!(dir.join("notes.txt").exists());
        let reports = std::fs::read_dir(&dir)
            .expect("list the crash folder")
            .filter_map(|entry| entry.ok())
            .filter(|entry| crash_report_stamp(&entry.path()).is_some())
            .count();
        assert_eq!(reports, MAX_CRASH_LOGS);
        assert!(!dir.join("crash-1.log").exists());
        assert!(dir.join("crash-21.log").exists());
        std::fs::remove_dir_all(root).expect("clean up");
    }

    #[test]
    fn an_invalid_log_dir_returns_an_error_instead_of_panicking() {
        let root = temp_dir("invalid");
        std::fs::create_dir_all(&root).expect("create the test folder");
        let file = root.join("logs");
        std::fs::write(&file, "not a directory").expect("write the blocking file");

        let error =
            write_crash_log(&file, "report").expect_err("a file cannot hold a crash folder");

        assert!(error.contains("Failed to create crash log dir"), "{error}");
        assert_eq!(
            std::fs::read_to_string(&file).expect("read the blocking file"),
            "not a directory"
        );
        std::fs::remove_dir_all(root).expect("clean up");
    }
}
