//! The MCP approval dialog, its queue, display escaping and tests.

mod actions;
mod dialog;
mod diff;
pub(crate) mod escape;
mod model;
mod queue;
mod session;
mod state;
#[cfg(test)]
mod tests;
mod transfer_preview;
mod tunnel;
mod write_preview;

pub(crate) use dialog::dialog;
pub(crate) use model::action_summary;
pub(crate) use queue::PendingApprovalQueue;
pub(crate) use state::McpApprovalState;
