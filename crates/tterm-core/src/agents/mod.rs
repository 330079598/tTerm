//! AI coding agents that tTerm recognizes, hooks into and tracks.
//!
//! The modules cover recognizing an agent from its command line, installing
//! hooks and plugins that report through OSC 777, tracking the reported status
//! and resume sessions, and validating user-defined agents.

/// Recognizing the agent a shell command line starts.
pub mod command;
/// User-defined AI coding agents, their validation and the settings shape
/// shared by the config file, backups and sync.
pub mod custom;
/// Hooks and plugins installed into AI coding agents so they report what they do.
pub mod integration;
/// Agent status reports and the tracker that follows them.
pub mod status;
