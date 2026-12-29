//! The MCP approval dialog, its queue, display escaping and tests.

mod dialog;
mod escape;
mod model;
mod queue;
mod state;
#[cfg(test)]
mod tests;

pub(crate) use dialog::dialog;
pub(crate) use model::action_summary;
pub(crate) use queue::PendingApprovalQueue;
pub(crate) use state::McpApprovalState;
