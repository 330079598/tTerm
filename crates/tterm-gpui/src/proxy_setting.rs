//! The proxies settings page: its loaded list, editor draft and service calls.
//!
//! The page is a native front end over the same core proxy services the Tauri
//! commands use. Loading, saving and deleting run on the shared runtime, and
//! the page keeps the last error for each operation so the view can say what
//! to fix. The default proxy is a device setting saved through the live
//! [`crate::config_state::ConfigState`], never through a second config writer.

pub mod actions;
pub mod draft;
pub mod state;
#[cfg(test)]
mod tests;
