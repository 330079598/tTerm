//! The tTerm GPUI client's code, shared by the binary and the examples.

mod about_dialog;
pub mod app_window;
mod appearance_setting;
pub mod broadcast;
#[cfg(debug_assertions)]
pub mod check_instance;
#[cfg(not(debug_assertions))]
mod check_instance;
mod clipboard_setting;
pub mod collapsed_tabs;
pub mod command_composer;
pub mod command_library;
mod command_marks_setting;
mod config_state;
mod connection_setting;
mod data_migration_setting;
mod font_setting;
pub(crate) mod frontend_state;
mod general_setting;
mod highlight_setting;
mod keymap_setting;
mod local_shells_setting;
pub mod locale;
pub mod logs_panel;
pub mod notification_setting;
mod pane_appearance_setting;
mod profile_groups_setting;
mod proxy_setting;
mod scrollback_setting;
pub mod security_setting;
pub mod server_monitor;
pub mod sftp_drawer;
pub mod startup_unlock;
mod tab_appearance_setting;
pub(crate) mod tab_icon_picker;
pub mod terminal_demo;
mod theme_setting;
pub mod transfer_manager;
pub(crate) mod updates_setting;
mod window_appearance_setting;
