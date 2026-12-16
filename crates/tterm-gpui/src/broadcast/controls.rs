//! The controls that act on a broadcast.
//!
//! The banner above the source pane is the only surface that says which pane is
//! being broadcast from while its tab is on screen, so it repeats the state of
//! every write: active, paused, or stopped. The panel's bottom section lives
//! here too: the command field in command mode and the Start and Stop controls
//! in live mode. Each surface has its own child module so the source banner can
//! stay independent of the modal's layout.

mod action;
mod banner;
mod command;
mod live;

/// The banner above the source pane.
pub const BROADCAST_CONTROLS_ID: &str = "broadcast-controls";
/// The status line inside the banner, which announces the live state.
pub const BROADCAST_CONTROLS_STATUS_ID: &str = "broadcast-controls-status";
/// The banner's pause button.
pub const BROADCAST_PAUSE_ID: &str = "broadcast-pause";
/// The banner's resume button, which replaces pause while paused.
pub const BROADCAST_RESUME_ID: &str = "broadcast-resume";
/// The banner's stop button.
pub const BROADCAST_STOP_ID: &str = "broadcast-stop";
/// The multiline command field.
pub const BROADCAST_COMMAND_INPUT_ID: &str = "broadcast-command-input";
/// The handle in the command field's bottom-right corner that resizes it.
pub const BROADCAST_COMMAND_RESIZE_ID: &str = "broadcast-command-resize";
/// The Send to N button.
pub const BROADCAST_SEND_ID: &str = "broadcast-send";
/// The Start live broadcast button.
pub const BROADCAST_START_LIVE_ID: &str = "broadcast-start-live";
/// The Stop live broadcast button the panel shows while running.
pub const BROADCAST_STOP_LIVE_ID: &str = "broadcast-stop-live";
/// The live mode's bottom hint or source line.
pub const BROADCAST_LIVE_MESSAGE_ID: &str = "broadcast-live-message";
