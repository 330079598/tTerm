//! Optional desktop launch when the bridge starts and no endpoint is running.
//!
//! Launching is opt-in through `allowLaunchFromBridge` in `mcp.json`, is tried
//! at most once per bridge process and only spawns the main desktop binary
//! without `--mcp`.

use std::process::{Command, Stdio};
use std::time::Duration;

use tterm_core::config::mcp_file::McpSettings;

/// How long the bridge waits for a launched application's endpoint.
pub(super) const LAUNCH_WAIT_TIMEOUT: Duration = Duration::from_secs(5);
/// How often the bridge retries connecting while waiting for the endpoint.
pub(super) const LAUNCH_POLL_INTERVAL: Duration = Duration::from_millis(150);

/// Whether a failed first connection should launch the desktop application.
pub(super) fn should_launch_from_settings(settings: &McpSettings, already_attempted: bool) -> bool {
    !already_attempted && settings.allow_launch_from_bridge
}

/// Spawns the current executable as the desktop application in the background.
pub(super) fn spawn_desktop_app() -> Result<(), String> {
    let executable = std::env::current_exe()
        .map_err(|error| format!("Failed to locate the tTerm executable: {error}"))?;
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
