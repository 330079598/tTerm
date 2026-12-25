//! The tTerm GPUI client's code, shared by the binary and the examples.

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
pub mod server_monitor;
pub mod settings;
pub mod sftp_drawer;
pub mod startup_unlock;
pub(crate) mod tab_icon_picker;
pub mod transfer_manager;
