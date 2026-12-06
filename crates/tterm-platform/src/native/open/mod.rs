//! Native application discovery and explicit-program opening.
//!
//! [`url::NativeOpenTargets`] is the adapter the GPUI client injects: it
//! delegates URL, file and reveal requests to [`url`], explicit-program
//! requests to [`launch`], and the macOS application library to `apps`.
#[cfg(target_os = "macos")]
pub mod apps;
pub mod launch;
pub mod url;
