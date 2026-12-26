//! Saved and remote connections, their prompts and launch surfaces.

pub(in crate::app::window) mod connection_header;
pub(in crate::app::window) mod connection_notices;
pub(in crate::app::window) mod connection_progress;
pub(in crate::app::window) mod jump_route_popover;
pub(in crate::app::window) mod password_prompt;
pub(in crate::app::window) mod remote_agent_dialog;
pub(in crate::app::window) mod saved_connections;
#[cfg(test)]
pub(in crate::app::window) mod saved_connections_tests;
pub(in crate::app::window) mod serial;
#[cfg(test)]
pub(in crate::app::window) mod serial_tests;
pub(in crate::app::window) mod shell_launcher;
pub(in crate::app) mod ssh_prompts;
/// The Port Forwarding page, its dialogs and its card actions.
pub(in crate::app) mod tunnel_page;
#[cfg(test)]
pub(in crate::app::window) mod tunnel_page_flow_tests;
#[cfg(test)]
pub(in crate::app::window) mod tunnel_page_tests;
