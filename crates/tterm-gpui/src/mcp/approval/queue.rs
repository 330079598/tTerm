//! The bounded list of approval requests the backend is waiting on.

use std::collections::HashMap;

use tterm_core::prompts::PromptOwner;

/// The maximum number of approval requests waiting at once.
pub(crate) const MAX_PENDING_APPROVALS: usize = 16;

/// The message a call receives when the approval queue is full.
pub(crate) const QUEUE_FULL_MESSAGE: &str = "Too many approvals are already waiting for the user in tTerm. Wait for the user to answer the open dialogs and try again.";

/// One pending approval's connection and prompt owner.
pub(crate) struct PendingApproval {
    /// The connection that made the call.
    pub connection_id: String,
    /// The owner used to cancel the prompt when that connection closes.
    pub owner: PromptOwner,
}

/// A bounded map of request IDs to pending approvals.
#[derive(Default)]
pub(crate) struct PendingApprovalQueue {
    entries: HashMap<String, PendingApproval>,
}

impl PendingApprovalQueue {
    /// Inserts one pending approval or refuses it when the queue is full.
    pub(crate) fn reserve(
        &mut self,
        request_id: String,
        connection_id: String,
        owner: PromptOwner,
    ) -> Result<(), String> {
        if self.entries.len() >= MAX_PENDING_APPROVALS {
            return Err(QUEUE_FULL_MESSAGE.to_string());
        }
        self.entries.insert(
            request_id,
            PendingApproval {
                connection_id,
                owner,
            },
        );
        Ok(())
    }

    /// Removes one request after it was answered or dropped.
    pub(crate) fn remove(&mut self, request_id: &str) {
        self.entries.remove(request_id);
    }

    /// Removes every pending approval, used by disconnect all.
    pub(crate) fn take_all(&mut self) -> Vec<PromptOwner> {
        self.entries.drain().map(|(_, entry)| entry.owner).collect()
    }

    /// Removes every pending approval of a connection that just closed.
    pub(crate) fn take_connection(&mut self, connection_id: &str) -> Vec<PromptOwner> {
        let ids: Vec<String> = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.connection_id == connection_id)
            .map(|(id, _)| id.clone())
            .collect();
        ids.into_iter()
            .filter_map(|id| self.entries.remove(&id))
            .map(|entry| entry.owner)
            .collect()
    }

    /// The number of requests currently waiting.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}
