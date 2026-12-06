//! The tTerm GPUI client.
//!
//! For now it is a runtime prototype: one window using the shared
//! `AppServices` for a local or saved SSH session. See
//! [`tterm_gpui::terminal_demo`].

fn main() {
    // The installer starts this executable to add or remove its shell command
    // and folder menu before any window, database or single-instance lock
    // exists, exactly as the Tauri client does.
    #[cfg(target_os = "windows")]
    if let Some(code) = tterm_core::system_integration::run_installer_request() {
        std::process::exit(code);
    }
    tterm_gpui::terminal_demo::run();
}
