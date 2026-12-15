//! The Tauri commands for the saved tabs and their scrollback; the state
//! itself lives in [`tterm_core::session_restore`].

pub(crate) mod collapsed;
pub(crate) mod commands;
pub(crate) mod scrollback_commands;
