//! Shell integration helpers for local and remote shells.

/// Follows local and remote shell directory reports.
pub mod cwd_reports;
/// Command-mark and directory-report scripts for remote shells.
pub mod remote;
/// Per-tab directories and hosts reported by remote shells.
pub mod remote_cwd;
/// A connection's shell integration choice and when a fallback is announced.
pub mod ssh;
