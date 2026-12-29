//! The window's MCP approval event handling, focus and keyboard operation.
//!
//! Approval requests are global to the application window, so they are
//! recorded before the tab-scoped event lookup and shown above every page.
//! The dialog itself lives in `crate::mcp::approval`.

use gpui_kit::{AnyElement, Context, KeyDownEvent, Window};
use tterm_core::events::AppEvent;
use tterm_core::events::mcp::{McpApprovalRequest, McpEvent};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_core::mcp::ApprovalDecision;
use tterm_core::notification::{self, NotificationRequest};

use super::Prototype;

impl Prototype {
    /// Records an MCP approval request or its dismissal and reports whether the
    /// dialog queue changed.
    pub(crate) fn record_mcp_approval(
        &mut self,
        event: &AppEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let AppEvent::Mcp(event) = event else {
            return false;
        };
        match event {
            McpEvent::ApprovalRequest(prompt) => {
                let changed = self.mcp_approvals.record(event);
                if changed && !window.is_window_active() {
                    self.notify_mcp_approval(prompt, cx);
                }
                changed
            }
            McpEvent::ApprovalExpired(_) => self.mcp_approvals.record(event),
            McpEvent::SessionRead { tab_id } => {
                self.mark_mcp_tab_read(tab_id, cx);
                true
            }
        }
    }

    /// Focuses Deny when a notification activation finds an approval pending,
    /// so clicking the notification returns to the dialog rather than the pane.
    pub(crate) fn focus_pending_mcp_approval(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(prompt) = self.mcp_approvals.front().cloned() else {
            return false;
        };
        self.prepare_mcp_approval_focus(&prompt, window, cx);
        self.mcp_approvals.modal.deny.focus(window, cx);
        cx.notify();
        true
    }

    /// Shows the first waiting approval request above the workspace.
    pub(crate) fn mcp_approval_prompt(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.mcp_approvals.front().is_none() {
            self.restore_mcp_approval_focus(window, cx);
            return None;
        }
        let prompt = self.mcp_approvals.front()?.clone();
        let queue_len = self.mcp_approvals.len();
        self.prepare_mcp_approval_focus(&prompt, window, cx);
        let theme = self.ui.theme;
        let locale = self.ui.locale.clone();
        Some(crate::mcp::approval::dialog(
            theme,
            &locale,
            &prompt,
            queue_len,
            &self.mcp_approvals.modal,
            window,
            cx,
        ))
    }

    /// Consumes keys while the approval dialog is open. Escape denies, Tab
    /// cycles choices, and Cmd/Ctrl+Enter allows once; plain Enter never allows.
    pub(crate) fn mcp_approval_modal_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(prompt) = self.mcp_approvals.front().cloned() else {
            return false;
        };
        let allow_shortcut = if cfg!(target_os = "macos") {
            event.keystroke.modifiers.platform
        } else {
            event.keystroke.modifiers.control
        };
        match event.keystroke.key.as_str() {
            "escape" => self.answer_mcp_approval(ApprovalDecision::Deny, window, cx),
            "enter" if allow_shortcut => {
                self.answer_mcp_approval(ApprovalDecision::AllowOnce, window, cx)
            }
            "tab" => {
                self.cycle_mcp_approval_focus(&prompt, event.keystroke.modifiers.shift, window, cx)
            }
            _ => {}
        }
        window.prevent_default();
        cx.stop_propagation();
        true
    }

    /// Sends one decision to the broker and moves to the next queued request.
    pub(crate) fn answer_mcp_approval(
        &mut self,
        decision: ApprovalDecision,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(prompt) = self.mcp_approvals.front().cloned() else {
            return;
        };
        self.mcp_approvals.expire(&prompt.request_id);
        let broker = self.ssh_prompts.broker();
        if let Err(error) = broker.reply_mcp_approval(&prompt.request_id, decision) {
            eprintln!(
                "tterm-gpui: failed to answer the MCP approval prompt {}: {error}",
                prompt.request_id
            );
        }
        if self.mcp_approvals.is_empty() {
            self.restore_mcp_approval_focus(window, cx);
        }
        cx.notify();
    }

    /// Expands or collapses the file-write diff in the approval dialog.
    pub(crate) fn toggle_mcp_approval_diff(&mut self, cx: &mut Context<Self>) {
        self.mcp_approvals.modal.diff_expanded = !self.mcp_approvals.modal.diff_expanded;
        cx.notify();
    }

    /// Denies every approval request currently waiting in the dialog queue.
    pub(crate) fn deny_all_mcp_approvals(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompts = self.mcp_approvals.take_all();
        let broker = self.ssh_prompts.broker();
        for prompt in prompts {
            if let Err(error) =
                broker.reply_mcp_approval(&prompt.request_id, ApprovalDecision::Deny)
            {
                eprintln!(
                    "tterm-gpui: failed to deny the MCP approval prompt {}: {error}",
                    prompt.request_id
                );
            }
        }
        self.restore_mcp_approval_focus(window, cx);
        cx.notify();
    }

    fn prepare_mcp_approval_focus(
        &mut self,
        prompt: &McpApprovalRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let modal = &mut self.mcp_approvals.modal;
        if !modal.initialized {
            modal.initialized = true;
            modal.restore = window.focused(cx);
        }
        if modal.request_id.as_deref() == Some(prompt.request_id.as_str()) {
            return;
        }
        modal.request_id = Some(prompt.request_id.clone());
        modal.diff_expanded = false;
        // Denying is the safe answer, so every new request starts there.
        modal.deny.focus(window, cx);
    }

    fn restore_mcp_approval_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.mcp_approvals.modal.initialized {
            return;
        }
        self.mcp_approvals.modal.initialized = false;
        self.mcp_approvals.modal.request_id = None;
        let restore = self.mcp_approvals.modal.restore.take();
        self.restore_prompt_focus(restore, window, cx);
    }

    fn cycle_mcp_approval_focus(
        &mut self,
        prompt: &McpApprovalRequest,
        backwards: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let modal = &self.mcp_approvals.modal;
        let mut controls = vec![&modal.deny, &modal.allow_once];
        if prompt.temporary_grant_eligible {
            controls.push(&modal.allow_ten_minutes);
            controls.push(&modal.allow_fifteen_minutes);
        }
        controls.push(&modal.deny_all);
        let current = controls.iter().position(|handle| handle.is_focused(window));
        let next = match (current, backwards) {
            (Some(0), true) | (None, true) => controls.len() - 1,
            (Some(index), true) => index - 1,
            (Some(index), false) => (index + 1) % controls.len(),
            (None, false) => 0,
        };
        controls[next].focus(window, cx);
    }

    fn notify_mcp_approval(&self, prompt: &McpApprovalRequest, cx: &mut Context<Self>) {
        let services = self.factory.sessions.services();
        let locale = self.ui.locale.read(cx);
        let action = crate::mcp::approval::action_summary(locale, prompt);
        let title = locale
            .text(keys::mcp::APPROVAL_NOTIFICATION_TITLE)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate an MCP approval notification: {error}");
                keys::mcp::APPROVAL_NOTIFICATION_TITLE.as_str().to_string()
            });
        let arguments = [("action", ArgumentValue::Text(&action))];
        let body = locale
            .translate(
                TranslationRequest::new(keys::mcp::APPROVAL_NOTIFICATION_BODY)
                    .arguments(&arguments),
            )
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate an MCP approval notification: {error}");
                action.clone()
            });
        let runtime = services.shared.runtime.clone();
        runtime.spawn(async move {
            let request = NotificationRequest {
                title,
                subtitle: None,
                body,
                tab_id: None,
                sound: false,
            };
            if let Err(error) =
                notification::show(services.shared.platform.notifications.as_ref(), request).await
            {
                eprintln!("tterm-gpui: failed to show an MCP approval notification: {error}");
            }
        });
    }
}
