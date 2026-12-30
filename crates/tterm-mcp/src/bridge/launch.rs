//! Optional desktop launch when the bridge starts and no endpoint is running.
//!
//! Launching is opt-in through `allowLaunchFromBridge` in `mcp.json`, is tried
//! at most once per bridge process and only spawns the main desktop binary
//! without `--mcp`. A standalone console bridge must never launch itself.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use tterm_core::config::mcp_file::McpSettings;

/// How long the bridge waits for a launched application's endpoint.
pub(super) const LAUNCH_WAIT_TIMEOUT: Duration = Duration::from_secs(5);
/// How often the bridge retries connecting while waiting for the endpoint.
pub(super) const LAUNCH_POLL_INTERVAL: Duration = Duration::from_millis(150);
/// The sibling file recording the desktop executable path.
const DESKTOP_PATH_FILE: &str = "tterm-desktop.path";

/// Whether a failed first connection should launch the desktop application.
pub(super) fn should_launch_from_settings(settings: &McpSettings, already_attempted: bool) -> bool {
    !already_attempted && settings.allow_launch_from_bridge
}

/// Whether the path names a standalone `tterm-mcp` bridge binary.
pub(super) fn is_mcp_bridge_executable(path: &Path) -> bool {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .is_some_and(|stem| {
            let lower = stem.to_lowercase();
            lower == "tterm-mcp" || lower.ends_with("-mcp")
        })
}

/// Resolves the desktop executable to launch from the current executable path.
///
/// A desktop executable is returned unchanged. A standalone bridge consults
/// the recorded desktop path and then sibling desktop names, and fails rather
/// than recursively launching itself.
pub(super) fn resolve_desktop_executable(current_exe: &Path) -> Result<PathBuf, String> {
    if !is_mcp_bridge_executable(current_exe) {
        return Ok(current_exe.to_path_buf());
    }
    let parent = current_exe.parent().ok_or_else(desktop_not_found)?;
    let pointer = parent.join(DESKTOP_PATH_FILE);
    if let Ok(contents) = std::fs::read_to_string(&pointer) {
        let trimmed = contents.trim();
        if !trimmed.is_empty() {
            let candidate = PathBuf::from(trimmed);
            if candidate.is_file() && !is_mcp_bridge_executable(&candidate) {
                return Ok(candidate);
            }
        }
    }
    for name in desktop_executable_names() {
        let candidate = parent.join(name);
        if candidate.is_file() && !is_mcp_bridge_executable(&candidate) {
            return Ok(candidate);
        }
    }
    Err(desktop_not_found())
}

#[cfg(windows)]
fn desktop_executable_names() -> &'static [&'static str] {
    &["tTerm.exe", "tterm-gpui.exe"]
}

#[cfg(not(windows))]
fn desktop_executable_names() -> &'static [&'static str] {
    &["tTerm", "tterm-gpui", "tterm"]
}

fn desktop_not_found() -> String {
    "Could not locate the tTerm desktop executable to launch automatically.".to_string()
}

/// Spawns the desktop application in the background.
pub(super) fn spawn_desktop_app() -> Result<(), String> {
    let current_exe = std::env::current_exe()
        .map_err(|error| format!("Failed to locate the tTerm executable: {error}"))?;
    let executable = resolve_desktop_executable(&current_exe)?;
    Command::new(executable)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Failed to launch tTerm from the bridge: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new() -> Self {
            let id = NEXT_DIR.fetch_add(1, Ordering::SeqCst);
            let path =
                std::env::temp_dir().join(format!("tterm-launch-test-{}-{id}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("create launch test directory");
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    fn bridge_name() -> &'static str {
        if cfg!(windows) {
            "tterm-mcp.exe"
        } else {
            "tterm-mcp"
        }
    }

    fn desktop_name() -> &'static str {
        if cfg!(windows) { "tTerm.exe" } else { "tTerm" }
    }

    fn touch(path: &Path) {
        std::fs::write(path, b"binary").expect("write placeholder file");
    }

    #[test]
    fn desktop_executable_is_returned_unchanged() {
        let path = PathBuf::from("/opt/tTerm");
        let resolved = resolve_desktop_executable(&path).expect("desktop binary resolves");
        assert_eq!(resolved, path);
    }

    #[test]
    fn bridge_reads_the_recorded_desktop_path() {
        let dir = TempDir::new();
        let bridge = dir.path.join(bridge_name());
        touch(&bridge);
        let target = dir.path.join("desktop-target");
        touch(&target);
        let pointer = dir.path.join(DESKTOP_PATH_FILE);
        std::fs::write(&pointer, format!("  {}\n", target.display())).expect("write pointer");
        let resolved = resolve_desktop_executable(&bridge).expect("recorded path resolves");
        assert_eq!(resolved, target);
    }

    #[test]
    fn bridge_probes_a_sibling_desktop_executable() {
        let dir = TempDir::new();
        let bridge = dir.path.join(bridge_name());
        touch(&bridge);
        let desktop = dir.path.join(desktop_name());
        touch(&desktop);
        let pointer = dir.path.join(DESKTOP_PATH_FILE);
        std::fs::write(&pointer, bridge.display().to_string()).expect("write self pointer");
        let resolved = resolve_desktop_executable(&bridge).expect("sibling desktop resolves");
        assert_eq!(resolved, desktop);
    }

    #[test]
    fn bridge_refuses_to_launch_itself_when_no_desktop_exists() {
        let dir = TempDir::new();
        let bridge = dir.path.join(bridge_name());
        touch(&bridge);
        let error = resolve_desktop_executable(&bridge).expect_err("no desktop executable");
        assert_eq!(
            error,
            "Could not locate the tTerm desktop executable to launch automatically."
        );
    }

    #[test]
    fn should_launch_only_when_enabled_and_not_yet_attempted() {
        let mut settings = McpSettings::default();
        assert!(!should_launch_from_settings(&settings, false));
        assert!(!should_launch_from_settings(&settings, true));
        settings.allow_launch_from_bridge = true;
        assert!(should_launch_from_settings(&settings, false));
        assert!(!should_launch_from_settings(&settings, true));
    }
}
