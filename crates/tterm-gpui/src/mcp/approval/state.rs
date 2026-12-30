//! The approval dialog queue and its focus handles.

use std::collections::VecDeque;

use gpui_kit::{Context, FocusHandle};
use tterm_core::events::mcp::{McpApprovalRequest, McpEvent};

/// The dialogs and focus handles of the MCP approval prompt.
pub(crate) struct McpApprovalModal {
    /// The dialog bounds the tab cycle.
    pub(crate) dialog: FocusHandle,
    /// Deny is the safe default focus.
    pub(crate) deny: FocusHandle,
    /// Allow only this call.
    pub(crate) allow_once: FocusHandle,
    /// Allow this host and class for ten minutes.
    pub(crate) allow_ten_minutes: FocusHandle,
    /// Allow this host and class for fifteen minutes.
    pub(crate) allow_fifteen_minutes: FocusHandle,
    /// Deny every queued request.
    pub(crate) deny_all: FocusHandle,
    /// The focus that belonged to the workspace before the first request.
    pub(crate) restore: Option<FocusHandle>,
    /// The request whose default focus is already in place.
    pub(crate) request_id: Option<String>,
    /// Whether the dialog already captured the workspace focus.
    pub(crate) initialized: bool,
    /// Whether the file-write diff section is expanded.
    pub(crate) diff_expanded: bool,
}

impl McpApprovalModal {
    /// Creates the modal's focus handles for the given host entity.
    pub(crate) fn new<T>(cx: &mut Context<T>) -> Self {
        Self {
            dialog: cx.focus_handle().tab_stop(false),
            deny: cx.focus_handle().tab_stop(true),
            allow_once: cx.focus_handle().tab_stop(true),
            allow_ten_minutes: cx.focus_handle().tab_stop(true),
            allow_fifteen_minutes: cx.focus_handle().tab_stop(true),
            deny_all: cx.focus_handle().tab_stop(true),
            restore: None,
            request_id: None,
            initialized: false,
            diff_expanded: false,
        }
    }
}

/// Approval requests waiting for the window, oldest first.
pub(crate) struct McpApprovalState {
    queue: VecDeque<McpApprovalRequest>,
    /// The dialog focus handles.
    pub(crate) modal: McpApprovalModal,
}

impl McpApprovalState {
    /// Creates an empty approval queue with focus handles.
    pub(crate) fn new(cx: &mut Context<crate::app::window::Prototype>) -> Self {
        Self {
            queue: VecDeque::new(),
            modal: McpApprovalModal::new(cx),
        }
    }

    /// Records a request or its dismissal and returns whether the queue changed.
    pub(crate) fn record(&mut self, event: &McpEvent) -> bool {
        match event {
            McpEvent::ApprovalRequest(prompt) => {
                if self
                    .queue
                    .iter()
                    .any(|queued| queued.request_id == prompt.request_id)
                {
                    return false;
                }
                self.queue.push_back(prompt.as_ref().clone());
                true
            }
            McpEvent::ApprovalExpired(request_id) => self.expire(request_id),
            McpEvent::SessionRead { .. } => false,
        }
    }

    /// Drops the request with this ID because it was answered or stopped waiting.
    pub(crate) fn expire(&mut self, request_id: &str) -> bool {
        let before = self.queue.len();
        self.queue.retain(|queued| queued.request_id != request_id);
        self.queue.len() != before
    }

    /// The request the dialog shows.
    pub(crate) fn front(&self) -> Option<&McpApprovalRequest> {
        self.queue.front()
    }

    /// The number of requests still waiting.
    pub(crate) fn len(&self) -> usize {
        self.queue.len()
    }

    /// Whether no request is waiting.
    pub(crate) fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// Removes every waiting request, for Deny all.
    pub(crate) fn take_all(&mut self) -> Vec<McpApprovalRequest> {
        self.queue.drain(..).collect()
    }
}
