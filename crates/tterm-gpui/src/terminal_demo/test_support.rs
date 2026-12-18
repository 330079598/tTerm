//! Fixtures the window and drawer tests share.
//!
//! Only compiled for tests: the application never links this module.

use super::command::CommandSpec;

/// A local command that stays alive without ever drawing.
///
/// A window test needs a live PTY, but an interactive shell prints its own
/// prompt, which arrives on the shell's schedule, moves the cursor and can
/// overwrite the cell the test reads. A sleeping child gives the same session
/// quietly.
pub(in crate::terminal_demo) fn quiet_child() -> CommandSpec {
    #[cfg(windows)]
    let (program, args) = (
        std::env::var("COMSPEC").unwrap_or_else(|_| r"C:\Windows\System32\cmd.exe".to_string()),
        vec![
            "/Q".to_string(),
            "/C".to_string(),
            "ping -n 60 127.0.0.1 >NUL".to_string(),
        ],
    );
    #[cfg(not(windows))]
    let (program, args) = (
        "/bin/sh".to_string(),
        vec!["-c".to_string(), "sleep 60".to_string()],
    );
    CommandSpec::Program { program, args }
}
