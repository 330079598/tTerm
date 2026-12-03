//! The credentials dialog's field keys and its multi-round answer merging.
//!
//! A tunnel start can ask for several secrets at once — the target's password
//! and each jump host's passphrase, say — and a wrong passphrase makes the
//! backend ask again for only that one. The dialog therefore keys every field
//! by host and secret kind, and folds each round of answers into everything
//! entered so far instead of starting over.

use std::collections::HashMap;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Subscription, Window};
use tterm_core::tunnel::credentials::{
    CredentialKind, CredentialRequest, JumpCredentials, TunnelCredentials,
};
use tterm_core::tunnel::types::TunnelRule;

use super::view::TunnelPageView;

/// The form field key of one secret: its host and the kind of secret.
///
/// The target host uses `target` because a hop's position, not the host name,
/// is what the backend matches answers against.
pub fn credential_field_key(request: &CredentialRequest) -> String {
    let host = match request.hop {
        Some(index) => index.to_string(),
        None => "target".to_string(),
    };
    let kind = match request.kind {
        CredentialKind::Password => "password",
        CredentialKind::Passphrase => "passphrase",
    };
    format!("{host}:{kind}")
}

/// Folds one round of answers into everything entered so far.
///
/// A later round only re-asks for the secrets it names, so answers to the
/// earlier ones must be carried along or the next start asks for them again.
pub fn merge_credentials(
    previous: &TunnelCredentials,
    requests: &[CredentialRequest],
    values: &HashMap<String, String>,
    remember: bool,
) -> TunnelCredentials {
    let mut next = TunnelCredentials {
        password: previous.password.clone(),
        key_passphrase: previous.key_passphrase.clone(),
        remember: previous.remember || remember,
        jump_hosts: previous.jump_hosts.clone(),
    };
    for request in requests {
        let value = values
            .get(&credential_field_key(request))
            .cloned()
            .unwrap_or_default();
        let Some(index) = request.hop else {
            match request.kind {
                CredentialKind::Password => next.password = Some(value),
                CredentialKind::Passphrase => next.key_passphrase = Some(value),
            }
            continue;
        };
        let position = match next
            .jump_hosts
            .iter()
            .position(|entry| entry.index == index)
        {
            Some(position) => position,
            None => {
                next.jump_hosts.push(JumpCredentials {
                    index,
                    password: None,
                    key_passphrase: None,
                });
                next.jump_hosts.len() - 1
            }
        };
        match request.kind {
            CredentialKind::Password => next.jump_hosts[position].password = Some(value),
            CredentialKind::Passphrase => next.jump_hosts[position].key_passphrase = Some(value),
        }
    }
    next
}

/// One tunnel's way through the credentials dialog.
pub struct CredentialFlowState {
    /// The rule whose start is waiting for these secrets.
    pub rule: TunnelRule,
    /// The secrets the backend asked for in this round.
    pub requests: Vec<CredentialRequest>,
    /// The answers collected so far, including the previous rounds'.
    pub entered: TunnelCredentials,
    /// A start is running with the answers handed over.
    pub busy: bool,
}

impl CredentialFlowState {
    /// Opens the flow for a start that needs secrets before it can connect.
    pub fn new(rule: TunnelRule, requests: Vec<CredentialRequest>) -> Self {
        Self {
            rule,
            requests,
            entered: TunnelCredentials::default(),
            busy: false,
        }
    }

    /// Whether every requested field has an answer, so Connect can submit.
    pub fn is_complete(&self, values: &HashMap<String, String>) -> bool {
        self.requests.iter().all(|request| {
            values
                .get(&credential_field_key(request))
                .is_some_and(|value| !value.is_empty())
        })
    }

    /// Whether a password is being asked for, so saving it can be offered.
    /// Only passwords are stored; passphrases stay in the key file.
    pub fn has_password(&self) -> bool {
        self.requests
            .iter()
            .any(|request| request.kind == CredentialKind::Password)
    }

    /// The answers to submit for this round, carrying earlier rounds along.
    pub fn submitted(&self, values: &HashMap<String, String>, remember: bool) -> TunnelCredentials {
        merge_credentials(&self.entered, &self.requests, values, remember)
    }
}

/// The open credentials dialog: the flow, one masked input per request and
/// the save-in-storage choice.
pub(super) struct TunnelCredentialsModalState {
    pub(super) flow: CredentialFlowState,
    pub(super) inputs: HashMap<String, Entity<InputState>>,
    pub(super) remember: bool,
    _changes: Vec<Subscription>,
}

impl TunnelCredentialsModalState {
    /// Builds the dialog for `flow` and focuses its first field.
    pub(super) fn new(
        flow: CredentialFlowState,
        window: &mut Window,
        cx: &mut Context<TunnelPageView>,
    ) -> Self {
        let mut state = Self {
            flow,
            inputs: HashMap::new(),
            remember: false,
            _changes: Vec::new(),
        };
        state.rebuild_inputs(window, cx);
        state
    }

    /// Replaces the round's requests, dropping every typed secret.
    pub(super) fn replace_requests(
        &mut self,
        requests: Vec<CredentialRequest>,
        entered: TunnelCredentials,
        window: &mut Window,
        cx: &mut Context<TunnelPageView>,
    ) {
        self.flow.entered = entered;
        self.flow.requests = requests;
        self.flow.busy = false;
        self.rebuild_inputs(window, cx);
    }

    pub(super) fn set_remember(&mut self, remember: bool) {
        self.remember = remember;
    }

    /// Wipes every typed secret and hides it again, keeping the fields.
    pub(super) fn clear_inputs(&mut self, window: &mut Window, cx: &mut Context<TunnelPageView>) {
        let inputs = self.inputs.values().cloned().collect::<Vec<_>>();
        for input in inputs {
            input.update(cx, |input, cx| {
                input.set_value("", window, cx);
                input.set_masked(true, window, cx);
            });
        }
    }

    /// The current answer for every requested secret.
    pub(super) fn values(&self, cx: &App) -> HashMap<String, String> {
        self.flow
            .requests
            .iter()
            .filter_map(|request| {
                let key = credential_field_key(request);
                let input = self.inputs.get(&key)?;
                Some((key, input.read(cx).value().to_string()))
            })
            .collect()
    }

    pub(super) fn is_complete(&self, cx: &App) -> bool {
        self.flow.is_complete(&self.values(cx))
    }

    fn rebuild_inputs(&mut self, window: &mut Window, cx: &mut Context<TunnelPageView>) {
        self._changes.clear();
        self.inputs.clear();
        for request in &self.flow.requests {
            let key = credential_field_key(request);
            let input = cx.new(|cx| InputState::new(window, cx).masked(true));
            self._changes.push(
                cx.subscribe_in(&input, window, |_this, _, event, _window, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                }),
            );
            self.inputs.insert(key, input);
        }
        let first = self
            .flow
            .requests
            .first()
            .and_then(|request| self.inputs.get(&credential_field_key(request)))
            .cloned();
        if let Some(first) = first {
            first.update(cx, |input, cx| input.focus(window, cx));
        }
    }
}

#[cfg(test)]
mod tests;
