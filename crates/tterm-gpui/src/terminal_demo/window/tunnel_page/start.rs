//! Starting and stopping a rule, including a start that needs secrets.
//!
//! A start can ask in several rounds: the first call carries no credentials
//! and the dialog collects them, and a later call may re-ask only the wrong
//! passphrase. Each round's answers are carried forward, so the user types
//! each secret once.

use gpui_kit::{Context, Window};
use tterm_core::i18n::keys;
use tterm_core::tunnel::credentials::{StartOutcome, TunnelCredentials};
use tterm_core::tunnel::types::TunnelRule;

use super::actions;
use super::credentials::{CredentialFlowState, TunnelCredentialsModalState};
use super::view::TunnelPageView;

impl TunnelPageView {
    /// Starts a stopped rule, or stops one that is starting, running or
    /// reconnecting.
    pub(super) fn toggle_rule(
        &mut self,
        rule: TunnelRule,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.actions.is_none() || self.busy_rule_id.is_some() {
            return;
        }
        let active = self
            .rule_state(&rule.id, cx)
            .is_some_and(|state| state.is_active());
        if active {
            self.stop_rule(rule, cx);
        } else {
            self.begin_start(rule, TunnelCredentials::default(), window, cx);
        }
    }

    fn stop_rule(&mut self, rule: TunnelRule, cx: &mut Context<Self>) {
        let Some(actions) = self.actions.clone() else {
            return;
        };
        self.busy_rule_id = Some(rule.id.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = actions::stop_tunnel(&actions.services, rule.id).await;
            let _ = this.update(cx, |this, cx| this.finish_stop(result, cx));
        })
        .detach();
    }

    fn finish_stop(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        self.busy_rule_id = None;
        if let Err(error) = result {
            let message = self.failure(keys::tunnels::STOP_FAILED, &error, cx);
            self.action_error = Some(message);
        }
        self.refresh(cx);
        cx.notify();
    }

    /// Starts `rule` with `credentials` and keeps the answers for a retry.
    pub(super) fn begin_start(
        &mut self,
        rule: TunnelRule,
        credentials: TunnelCredentials,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(actions) = self.actions.clone() else {
            return;
        };
        if self.busy_rule_id.is_some() {
            return;
        }
        self.busy_rule_id = Some(rule.id.clone());
        self.action_error = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let id = rule.id.clone();
            let result = actions::start_tunnel(&actions.services, id, credentials.clone()).await;
            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| {
                    this.finish_start(rule, credentials, result, window, cx);
                });
            });
        })
        .detach();
    }

    fn finish_start(
        &mut self,
        rule: TunnelRule,
        submitted: TunnelCredentials,
        result: Result<StartOutcome, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy_rule_id.as_deref() != Some(rule.id.as_str()) {
            return;
        }
        self.busy_rule_id = None;
        if !self.visible {
            return;
        }
        match result {
            Ok(StartOutcome::Started) => {
                self.close_credentials(window, cx);
                self.refresh(cx);
                cx.notify();
            }
            Ok(StartOutcome::NeedsCredentials { requests }) => {
                let existing = self
                    .credentials
                    .take()
                    .filter(|state| state.flow.rule.id == rule.id);
                let modal = match existing {
                    Some(mut modal) => {
                        modal.replace_requests(requests, submitted, window, cx);
                        modal
                    }
                    None => {
                        let mut flow = CredentialFlowState::new(rule, requests);
                        flow.entered = submitted;
                        TunnelCredentialsModalState::new(flow, window, cx)
                    }
                };
                self.credentials = Some(modal);
                cx.notify();
            }
            Err(error) => {
                self.close_credentials(window, cx);
                let message = self.failure(keys::tunnels::START_FAILED, &error, cx);
                self.action_error = Some(message);
                cx.notify();
            }
        }
    }

    /// Clears every typed secret and closes the dialog.
    pub(super) fn cancel_credentials(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.credentials.take().is_none() {
            return;
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Submits the answers for this round, then retries the start.
    pub(super) fn submit_credentials(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(modal) = self.credentials.as_mut() else {
            return;
        };
        if modal.flow.busy || !modal.is_complete(cx) {
            return;
        }
        let values = modal.values(cx);
        let credentials = modal.flow.submitted(&values, modal.remember);
        modal.flow.entered = credentials.clone();
        modal.flow.busy = true;
        let rule = modal.flow.rule.clone();
        modal.clear_inputs(window, cx);
        cx.notify();
        self.begin_start(rule, credentials, window, cx);
    }

    pub(super) fn toggle_credentials_remember(&mut self, cx: &mut Context<Self>) {
        let Some(modal) = self.credentials.as_mut() else {
            return;
        };
        modal.set_remember(!modal.remember);
        cx.notify();
    }

    /// Closes the credentials dialog when one is open.
    fn close_credentials(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.credentials.take().is_none() {
            return;
        }
        self.focus.focus(window, cx);
    }
}
