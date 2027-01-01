//! The tTerm GPUI client entry point.
//!
//! It answers the helper invocations that must finish before any window or
//! database exists, then hands the process to
//! [`tterm_gpui::app`].

// An installed release build must not open a console window beside its own
// window, while debug builds keep the console so `eprintln!` diagnostics stay
// visible. The ConPTY console-reset helper and the installer request still work
// either way, because they attach to the console they target instead of needing
// one of their own.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Resetting a ConPTY's console starts this executable as a short-lived
    // helper, so it must answer before any window, database or lock exists.
    #[cfg(target_os = "windows")]
    if let Some(code) = tterm_core::terminal::console_reset::run_helper_if_requested() {
        std::process::exit(code);
    }
    // Starting the desktop runtime during uninstall would recreate the MCP bridge.
    #[cfg(windows)]
    if std::env::args_os().skip(1).eq(["--uninstall-mcp"]) {
        if let Err(error) = tterm_core::mcp::setup::uninstall_mcp() {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }
    // The installer starts this executable to add or remove its shell command
    // and folder menu before any window, database or single-instance lock
    // exists.
    #[cfg(target_os = "windows")]
    if let Some(code) = tterm_core::system_integration::run_installer_request() {
        std::process::exit(code);
    }
    // An agent's hook starts this executable to report over OSC 777, so it
    // must answer before any window, database or single-instance lock exists.
    if let Some(code) = tterm_core::agents::integration::cli_report::run_helper_if_requested() {
        std::process::exit(code);
    }
    // An agent starts this executable as its MCP stdio bridge, so it must
    // answer before any window, database or single-instance lock exists.
    if let Some(code) = tterm_gpui::mcp_cli::run_helper_if_requested() {
        std::process::exit(code);
    }
    tterm_gpui::app::run();
}
