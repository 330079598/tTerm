//! The SFTP drawer's state, its per-tab controller and its directory loader.
//!
//! The drawer itself is drawn by the window; this module owns what it shows,
//! where it has been and how a directory request reaches the server. Nothing
//! here touches GPUI, so the state transitions are tested without a window.

pub mod controller;
pub mod loader;
pub mod state;

#[cfg(test)]
mod tests;
