//! The SFTP drawer's state, its per-tab controller, the directory loader and
//! entry operations it runs, and the docked view the window draws.
//!
//! The controller owns what each tab shows, where it has been and how a
//! directory request reaches the server. The view reads the active tab's
//! state and never talks to the network itself; the state transitions below
//! the view, including the selection and the dialogs, are pure, so they are
//! tested without a window.

mod actions;
mod context_menu;
pub mod controller;
mod dialog_actions;
pub mod dialog_state;
pub mod dialogs;
pub(crate) mod header;
pub mod loader;
pub(crate) mod operations;
pub mod panel;
pub(crate) mod path_bar;
pub(crate) mod resize;
pub(crate) mod row;
pub mod selection;
pub mod state;
pub(crate) mod table;
mod transfer_actions;
pub(crate) mod transfer_bar;
pub mod transfers;

#[cfg(test)]
mod dialog_tests;
#[cfg(test)]
mod operations_tests;
#[cfg(test)]
mod selection_tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod transfers_tests;
