//! Remote file, transfer, monitoring and session tooling.

pub(in crate::app::window) mod log_library;
pub(in crate::app::window) mod remote_editor_pane;
pub(in crate::app::window) mod remote_editor_tabs;
pub(in crate::app::window) mod server_monitor_panel;
#[cfg(test)]
pub(in crate::app::window) mod server_monitor_tests;
pub(in crate::app::window) mod sftp_panel;
#[cfg(test)]
pub(in crate::app::window) mod transfer_manager_tests;
pub(in crate::app::window) mod transfer_panel;
pub(in crate::app::window) mod transfer_persistence;
pub(in crate::app::window) mod zmodem;
