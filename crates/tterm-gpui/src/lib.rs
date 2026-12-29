//! The tTerm GPUI client's code.

mod about_dialog;
pub mod app;
pub mod app_window;
pub mod broadcast;
#[cfg(debug_assertions)]
pub mod check_instance;
#[cfg(not(debug_assertions))]
mod check_instance;
pub mod collapsed_tabs;
pub mod command_composer;
pub mod command_library;
mod config_state;
pub(crate) mod frontend_state;
pub mod locale;
pub mod logs_panel;
/// The GPUI MCP backend, tab snapshot pump and endpoint startup.
pub(crate) mod mcp;
/// `--mcp` helper detection and path resolution before the app starts.
pub mod mcp_cli;
pub mod server_monitor;
pub mod settings;
pub mod sftp_drawer;
pub mod startup_unlock;
pub(crate) mod tab_icon_picker;
pub mod transfer_manager;
