//! The confirmation and deletion for clearing the MCP audit log.

use gpui_kit::{AnyElement, Context, Window};
use tterm_core::i18n::keys;
use tterm_core::mcp::audit::store::delete_all;
use tterm_platform::native::run_blocking;
use tterm_ui::components::button::Variant;

use super::McpSetting;
use super::risk_view::{ConfirmationSpec, render_confirmation};
use super::{
    AUDIT_CLEAR_CANCEL_ID, AUDIT_CLEAR_CONFIRM_ID, AUDIT_CLEAR_DIALOG_ID, AUDIT_CLEAR_TRAP_ID,
};

pub(super) fn render(
    page: &mut McpSetting,
    window: &Window,
    cx: &mut Context<McpSetting>,
) -> AnyElement {
    let spec = ConfirmationSpec {
        dialog_id: AUDIT_CLEAR_DIALOG_ID,
        trap_id: AUDIT_CLEAR_TRAP_ID,
        cancel_id: AUDIT_CLEAR_CANCEL_ID,
        confirm_id: AUDIT_CLEAR_CONFIRM_ID,
        scroll_id: "settings-mcp-audit-clear-body-scroll",
        body_id: "settings-mcp-audit-clear-body",
        title: page.text(cx, keys::mcp::AUDIT_CLEAR_TITLE),
        description: page.text(cx, keys::mcp::AUDIT_CLEAR_DESCRIPTION),
        cancel_label: page.text(cx, keys::mcp::RISK_CANCEL),
        confirm_label: page.text(cx, keys::mcp::AUDIT_CLEAR),
        confirm_variant: Variant::Destructive,
        on_cancel: McpSetting::cancel_clear_audit,
        on_confirm: McpSetting::confirm_clear_audit,
    };
    render_confirmation(page, window, spec, cx)
}

impl McpSetting {
    /// Opens the clear-log confirmation instead of deleting immediately.
    pub(crate) fn request_clear_audit(&mut self, cx: &mut Context<Self>) {
        if self.state.saving {
            return;
        }
        self.state.confirm_clear_audit = true;
        cx.notify();
    }

    /// Cancels the clear-log confirmation without touching the audit rows.
    pub(crate) fn cancel_clear_audit(&mut self, cx: &mut Context<Self>) {
        self.state.confirm_clear_audit = false;
        cx.notify();
    }

    /// Deletes the audit log only while the confirmation is open.
    pub(crate) fn confirm_clear_audit(&mut self, cx: &mut Context<Self>) {
        if !self.state.confirm_clear_audit {
            return;
        }
        self.state.confirm_clear_audit = false;
        self.delete_all_audit(cx);
    }

    fn delete_all_audit(&mut self, cx: &mut Context<Self>) {
        let generation = self.generation;
        self.state.audit_clear_error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result =
                run_blocking(|| tterm_core::db::write(|transaction| delete_all(transaction))).await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                match result {
                    Ok(_) => {
                        this.state.audit_clear_error = None;
                        this.state.audit_rows.clear();
                        this.state.audit_total = 0;
                        this.load_audit(cx);
                    }
                    Err(error) => {
                        this.state.audit_clear_error = Some(error);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
}
