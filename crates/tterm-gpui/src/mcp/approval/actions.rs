//! The window actions the approval dialog's buttons trigger.

use gpui_kit::{Context, Window};
use tterm_core::mcp::ApprovalDecision;

use crate::app::window::Prototype;

/// The window-owned callbacks the approval dialog needs from its host.
pub(crate) trait ApprovalDialogActions: Sized + 'static {
    /// Answers the front approval request with one decision.
    fn answer_mcp_approval(
        &mut self,
        decision: ApprovalDecision,
        window: &mut Window,
        cx: &mut Context<Self>,
    );

    /// Toggles the file-write preview's diff.
    fn toggle_mcp_approval_diff(&mut self, cx: &mut Context<Self>);

    /// Denies every queued approval request.
    fn deny_all_mcp_approvals(&mut self, window: &mut Window, cx: &mut Context<Self>);
}

impl ApprovalDialogActions for Prototype {
    fn answer_mcp_approval(
        &mut self,
        decision: ApprovalDecision,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        Prototype::answer_mcp_approval(self, decision, window, cx);
    }

    fn toggle_mcp_approval_diff(&mut self, cx: &mut Context<Self>) {
        Prototype::toggle_mcp_approval_diff(self, cx);
    }

    fn deny_all_mcp_approvals(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        Prototype::deny_all_mcp_approvals(self, window, cx);
    }
}
