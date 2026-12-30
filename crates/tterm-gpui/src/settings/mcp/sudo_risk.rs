//! The §9.11 risk confirmation for MCP sudo, globally and per host.

use gpui_kit::{AnyElement, Context, Window};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_core::mcp::grants::resolve_host_grant;
use tterm_ui::components::button::Variant;

use super::McpSetting;
use super::operations::GrantChange;
use super::risk_view::{ConfirmationSpec, render_confirmation};
use super::state::{PendingSudoConfirmation, PolicyToggle};
use super::{SUDO_RISK_CANCEL_ID, SUDO_RISK_CONFIRM_ID, SUDO_RISK_DIALOG_ID};

impl McpSetting {
    /// Handles the global MCP sudo switch, asking for confirmation before enabling.
    pub(crate) fn request_sudo_capability(&mut self, checked: bool, cx: &mut Context<Self>) {
        if self.state.saving {
            return;
        }
        if checked {
            self.state.confirming_sudo_risk = Some(PendingSudoConfirmation::Global);
            cx.notify();
            return;
        }
        self.toggle_policy(PolicyToggle::Sudo, false, cx);
    }

    /// Handles one host's MCP sudo switch, asking for confirmation before enabling.
    pub(crate) fn request_host_sudo(
        &mut self,
        host_id: String,
        host_name: String,
        checked: bool,
        cx: &mut Context<Self>,
    ) {
        if self.state.saving {
            return;
        }
        if checked {
            if self.host_is_protected(&host_id) {
                return;
            }
            self.state.confirming_sudo_risk =
                Some(PendingSudoConfirmation::Host { host_id, host_name });
            cx.notify();
            return;
        }
        self.apply_grant(
            GrantChange::SudoHost {
                id: host_id,
                enabled: false,
            },
            cx,
        );
    }

    /// Applies the pending MCP sudo change after the risk confirmation.
    pub(crate) fn confirm_sudo_risk(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.state.confirming_sudo_risk.take() else {
            return;
        };
        match pending {
            PendingSudoConfirmation::Global => {
                self.toggle_policy(PolicyToggle::Sudo, true, cx);
            }
            PendingSudoConfirmation::Host { host_id, .. } => {
                self.apply_grant(
                    GrantChange::SudoHost {
                        id: host_id,
                        enabled: true,
                    },
                    cx,
                );
            }
            PendingSudoConfirmation::Batch { host_ids, .. } => {
                let changes = host_ids
                    .into_iter()
                    .map(|id| GrantChange::SudoHost { id, enabled: true })
                    .collect();
                self.apply_grant_batch(changes, cx);
            }
        }
    }

    /// Closes the sudo risk confirmation without changing any setting.
    pub(crate) fn cancel_sudo_risk(&mut self, cx: &mut Context<Self>) {
        self.state.confirming_sudo_risk = None;
        cx.notify();
    }

    /// Whether the host is protected directly or through its profile groups.
    pub(super) fn host_is_protected(&self, host_id: &str) -> bool {
        if self
            .state
            .grants
            .protected_hosts
            .iter()
            .any(|member| member == host_id)
        {
            return true;
        }
        let Some(settings) = self.state.settings.as_ref() else {
            return false;
        };
        let Some(host) = self
            .state
            .hosts
            .iter()
            .find(|host| host.summary.id == host_id)
        else {
            return false;
        };
        resolve_host_grant(
            host_id,
            host.group_id.as_deref(),
            &self.state.groups,
            &self.state.grants,
            settings.default_access,
        )
        .protected
    }

    /// The §9.11 risk confirmation for enabling global or host MCP sudo.
    pub(super) fn sudo_risk_dialog(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let description = match self.state.confirming_sudo_risk.clone() {
            Some(PendingSudoConfirmation::Host { host_name, .. }) => self.text_argument(
                cx,
                keys::mcp::SUDO_RISK_HOST_BODY,
                "host",
                ArgumentValue::Text(host_name.as_str()),
            ),
            Some(PendingSudoConfirmation::Batch {
                host_ids,
                skipped_protected,
            }) => {
                let count = host_ids.len().to_string();
                if skipped_protected > 0 {
                    let skipped = skipped_protected.to_string();
                    let arguments = [
                        ("count", ArgumentValue::Text(count.as_str())),
                        ("skipped", ArgumentValue::Text(skipped.as_str())),
                    ];
                    self.translated(
                        cx,
                        TranslationRequest::new(keys::mcp::SUDO_RISK_BATCH_BODY_SKIPPED)
                            .arguments(&arguments),
                    )
                } else {
                    self.text_argument(
                        cx,
                        keys::mcp::SUDO_RISK_BATCH_BODY,
                        "count",
                        ArgumentValue::Text(count.as_str()),
                    )
                }
            }
            Some(PendingSudoConfirmation::Global) | None => {
                self.text(cx, keys::mcp::SUDO_RISK_BODY)
            }
        };
        let spec = ConfirmationSpec {
            dialog_id: SUDO_RISK_DIALOG_ID,
            trap_id: "settings-mcp-sudo-risk-trap",
            cancel_id: SUDO_RISK_CANCEL_ID,
            confirm_id: SUDO_RISK_CONFIRM_ID,
            scroll_id: "settings-mcp-sudo-risk-body-scroll",
            body_id: "settings-mcp-sudo-risk-body",
            title: self.text(cx, keys::mcp::SUDO_RISK_TITLE),
            description,
            cancel_label: self.text(cx, keys::mcp::RISK_CANCEL),
            confirm_label: self.text(cx, keys::mcp::SUDO_RISK_CONFIRM),
            confirm_variant: Variant::Destructive,
            on_cancel: McpSetting::cancel_sudo_risk,
            on_confirm: McpSetting::confirm_sudo_risk,
        };
        render_confirmation(self, window, spec, cx)
    }
}
