//! Main-window options, persistence, appearance bootstrap and chrome.
//!
//! The prototype's [`crate::app::window`] owns only the startup wiring and the
//! root composition. Window geometry and title-bar behavior live here so the
//! tab strip can fill the title-bar slot without changing the window lifecycle.

pub mod chrome;
pub mod config;
pub mod logical_bounds;
pub(crate) mod macos_backdrop;
pub(crate) mod root_surface;
pub mod startup;
pub mod state;
pub mod theme;
pub(crate) mod windows_backdrop;
#[cfg(windows)]
pub(crate) mod windows_coverage;
#[cfg(windows)]
pub(crate) mod windows_paint;

/// The desktop platform this build targets.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Platform {
    MacOs,
    Windows,
    Linux,
}

impl Platform {
    /// The platform of the running build.
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::Linux
        }
    }
}
