//! The GPUI terminal runtime prototype.
//!
//! With no arguments it opens the configured local shell through
//! `AppServices`. Positional folders open one tab each in the configured
//! default local shell, starting in that folder and after the restored
//! workspace. `--ssh <saved-profile-id-or-name>` opens a saved connection, and
//! `--exec <program> [args...]` runs a local workload through the same service
//! path as the Tauri client.

pub mod binding;
mod clipboard;
mod command;
mod conpty;
pub mod injection;
mod intents;
pub mod keymap;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub mod native_tray;
mod pipeline;
#[cfg(test)]
mod prompt;
pub(crate) mod runtime;
pub mod session;
#[cfg(test)]
pub(crate) mod test_support;
/// The workspace window.
///
/// Public because the Port Forwarding page keeps its draft, credential and
/// action helpers here, and the page's dialogs and cards call them directly.
pub mod window;

#[cfg(all(feature = "automation", debug_assertions))]
mod automation;

use command::CommandSpec;
use runtime::{GpuiRuntime, Startup};

/// Opens the prototype window and runs until it closes.
pub fn run() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let command = match CommandSpec::from_args(&arguments) {
        Ok(command) => command,
        Err(error) => {
            eprintln!("tterm-gpui: {error}");
            std::process::exit(2);
        }
    };
    let single_instance = command.uses_saved_workspace();
    let GpuiRuntime {
        services,
        events,
        bridge,
        startup_warnings,
        _runtime,
        _instance,
        _client_lock,
    } = match runtime::start(single_instance) {
        Ok(Startup::Forwarded) => return,
        Ok(Startup::Ready(runtime)) => *runtime,
        Ok(Startup::Failed(failure)) => {
            // Startup stopped before any window existed, so the report is the
            // only window this launch shows.
            window::lifecycle::startup_error::run_startup_error_window(failure);
            std::process::exit(1);
        }
        Err(error) => {
            eprintln!("tterm-gpui: {error}");
            window::lifecycle::startup_error::run_startup_error_window(
                runtime::StartupFailure::unexpected(error),
            );
            std::process::exit(1);
        }
    };
    let paths = std::sync::Arc::clone(&services.shared.paths);
    // The window loop takes ownership of the services, so logging keeps its
    // own handle and can still end every open log once the loop returns.
    let session_log = std::sync::Arc::clone(&services.app.session_log);
    window::lifecycle::production::run_window(command, services, events, bridge, startup_warnings);
    tterm_core::session_log::shutdown(&session_log);
    drop(_runtime);
    // Release the client lock before the single-instance lock, so a relaunch
    // of either build can take both again.
    drop(_client_lock);
    // Release the single-instance lock before a relaunch tries to take it.
    drop(_instance);
    if runtime::exit::restart_requested() {
        runtime::exit::clear_restart_request();
        if let Err(error) = runtime::exit::relaunch() {
            eprintln!("tterm-gpui: {error}");
        }
    } else {
        tterm_core::launch_dir::forget_startup_dir(&paths);
    }
}
