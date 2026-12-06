//! The tTerm GPUI client's code, shared by the binary and the examples.

pub mod app_window;
// Nothing outside the tests mounts the dialog yet: the settings page and the
// window that owns it gain the About menu entry and the settings row in the
// same change. The marker removes itself once that lands.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the window mounts the About dialog with its menu entry in Wave 3"
    )
)]
mod about_dialog;
mod appearance_setting;
pub mod broadcast;
#[cfg(debug_assertions)]
pub mod check_instance;
#[cfg(not(debug_assertions))]
mod check_instance;
mod clipboard_setting;
pub mod command_composer;
pub mod command_library;
mod command_marks_setting;
mod config_state;
mod connection_setting;
mod data_migration_setting;
mod font_setting;
mod general_setting;
mod highlight_setting;
mod keymap_setting;
mod local_shells_setting;
pub mod locale;
pub mod notification_setting;
mod pane_appearance_setting;
mod profile_groups_setting;
mod proxy_setting;
mod scrollback_setting;
pub mod security_setting;
pub mod server_monitor;
pub mod sftp_drawer;
mod tab_appearance_setting;
pub mod terminal_demo;
mod theme_setting;
pub mod transfer_manager;
mod window_appearance_setting;
