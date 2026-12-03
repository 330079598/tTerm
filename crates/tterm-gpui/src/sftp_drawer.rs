//! The SFTP drawer's state, its per-tab controller, its directory loader and
//! the docked view the window draws.
//!
//! The controller owns what each tab shows, where it has been and how a
//! directory request reaches the server. The view reads the active tab's
//! state and never talks to the network itself; the state transitions below
//! the view are pure, so they are tested without a window.

mod actions;
pub mod controller;
pub(crate) mod header;
pub mod loader;
pub mod panel;
pub(crate) mod path_bar;
pub(crate) mod resize;
pub(crate) mod row;
pub mod state;
pub(crate) mod table;

#[cfg(test)]
mod tests;
