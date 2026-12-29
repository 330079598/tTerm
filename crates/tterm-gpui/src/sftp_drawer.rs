//! The SFTP drawer's state, its per-tab controller, the directory loader and
//! entry operations it runs, and the docked view the window draws.
//!
//! The controller owns what each tab shows, where it has been and how a
//! directory request reaches the server. The view reads the active tab's
//! state and never talks to the network itself; the state transitions below
//! the view, including the selection and the dialogs, are pure, so they are
//! tested without a window.

mod actions;
pub mod column_widths;
mod context_menu;
pub mod controller;
mod dialog_actions;
pub mod dialog_state;
pub mod dialogs;
pub mod drag_out;
pub mod edit_state;
pub(crate) mod external_edits_menu;
pub mod external_state;
pub(crate) mod header;
pub mod loader;
pub(crate) mod notices;
mod open_at_path;
pub(crate) mod operations;
pub mod panel;
pub(crate) mod path_bar;
pub(crate) mod resize;
pub(crate) mod row;
pub(crate) mod search_bar;
pub mod search_state;
pub(crate) mod search_status;
pub mod selection;
mod side_buttons;
pub mod state;
pub(crate) mod syntax;
pub(crate) mod table;
mod transfer_actions;
pub mod transfers;

#[cfg(test)]
mod dialog_tests;
#[cfg(test)]
mod extra_state_tests;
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
