//! Session launch, pane, input and terminal behaviour.

pub(in crate::app::window) mod context_menu;
pub(in crate::app::window) mod ime_guard;
pub(in crate::app::window) mod keyboard;
pub(in crate::app::window) mod launch;
pub(in crate::app::window) mod launch_dirs;
pub(in crate::app::window) mod link_open;
pub(in crate::app::window) mod local_shell_failed_bar;
pub(in crate::app::window) mod pane_actions;
#[cfg(test)]
pub(in crate::app::window) mod pane_host_tests;
pub(in crate::app::window) mod predictive_echo;
pub(in crate::app::window) mod profile_launch;
pub(in crate::app::window) mod reconnect;
#[cfg(test)]
pub(in crate::app::window) mod reconnect_tests;
pub(in crate::app) mod search;
#[cfg(test)]
pub(in crate::app::window) mod search_workspace_tests;
pub(in crate::app::window) mod session_workspace;
#[cfg(test)]
pub(in crate::app::window) mod split_session_tests;
pub(in crate::app::window) mod split_state;
pub(in crate::app::window) mod split_ui;
pub(in crate::app) mod ssh_tui_field;
pub(in crate::app::window) mod terminal_actions;
#[cfg(test)]
pub(in crate::app::window) mod terminal_actions_tests;
pub(in crate::app::window) mod terminal_font;
#[cfg(test)]
pub(in crate::app::window) mod terminal_font_tests;
