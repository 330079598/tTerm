//! Session-write behavior and recording helpers for `FakeBackend`.

use std::collections::HashMap;

use super::{FakeBackend, lock};
use crate::backend::ConnectionInfo;
use crate::tools::HostRef;
use crate::tools::sessions::{
    SESSION_WRITE_CHANGED_MESSAGE, SESSION_WRITE_SSH_ONLY_MESSAGE, SendToSessionPrepareResult,
    SendToSessionRequest, SendToSessionResult, unavailable_session_message,
};

const CURRENT_TAB_MISSING: &str =
    "This connection did not identify a current tab. Pass a tab id from list_sessions.";
const CURRENT_TAB_CLOSED: &str =
    "The current tab is no longer open. Run list_sessions to see the visible tabs.";

/// Recorded session-write calls and configurable answers.
#[derive(Default)]
pub(super) struct SessionWriteState {
    pub(super) tail: String,
    pub(super) nonces: HashMap<String, u64>,
    pub(super) pending_nonce_change: Option<(String, u64)>,
    pub(super) prepare_requests: Vec<String>,
    pub(super) requests: Vec<SendToSessionRequest>,
}

impl SessionWriteState {
    pub(super) fn apply_pending_nonce_change(&mut self) {
        if let Some((session_id, nonce)) = self.pending_nonce_change.take() {
            self.nonces.insert(session_id, nonce);
        }
    }
}

impl FakeBackend {
    /// Sets the tail preview returned by `prepare_send_to_session`.
    pub fn set_session_write_tail(&self, tail: impl Into<String>) {
        lock(&self.inner.state).session_write.tail = tail.into();
    }

    /// Sets the session generation reported for one fake tab.
    pub fn set_session_write_nonce(&self, session_id: &str, nonce: u64) {
        lock(&self.inner.state)
            .session_write
            .nonces
            .insert(session_id.to_string(), nonce);
    }

    /// Changes a fake tab's nonce when the next call is authorized.
    pub fn change_session_write_nonce_on_authorize(&self, session_id: &str, nonce: u64) {
        let mut state = lock(&self.inner.state);
        state.session_write.pending_nonce_change = Some((session_id.to_string(), nonce));
    }

    /// The `prepare_send_to_session` requests recorded so far.
    pub fn send_to_session_prepare_requests(&self) -> Vec<String> {
        lock(&self.inner.state)
            .session_write
            .prepare_requests
            .clone()
    }

    /// The `send_to_session` requests recorded so far.
    pub fn send_to_session_requests(&self) -> Vec<SendToSessionRequest> {
        lock(&self.inner.state).session_write.requests.clone()
    }

    pub(super) fn handle_prepare_send_to_session(
        &self,
        requested: &str,
        connection: &ConnectionInfo,
    ) -> Result<SendToSessionPrepareResult, String> {
        let id = if requested == "current" {
            connection
                .tab_context
                .as_ref()
                .map(|context| context.tab_id.clone())
                .ok_or_else(|| CURRENT_TAB_MISSING.to_string())?
        } else {
            requested.to_string()
        };
        let session = {
            let state = lock(&self.inner.state);
            state.sessions.iter().find(|item| item.id == id).cloned()
        };
        let Some(session) = session else {
            if requested == "current" {
                return Err(CURRENT_TAB_CLOSED.to_string());
            }
            return Err(unavailable_session_message(requested));
        };
        if session.kind != "ssh" {
            return Err(SESSION_WRITE_SSH_ONLY_MESSAGE.to_string());
        }
        let Some(host_id) = session.host_id.clone() else {
            return Err(unavailable_session_message(requested));
        };
        let host = self
            .visible_hosts(connection)
            .into_iter()
            .find(|host| host.summary.id == host_id)
            .ok_or_else(|| unavailable_session_message(requested))?;
        let nonce = lock(&self.inner.state)
            .session_write
            .nonces
            .get(&session.id)
            .copied()
            .unwrap_or(1);
        let tail = lock(&self.inner.state).session_write.tail.clone();
        lock(&self.inner.state)
            .session_write
            .prepare_requests
            .push(requested.to_string());
        Ok(SendToSessionPrepareResult {
            session_id: session.id,
            session_nonce: Some(nonce),
            host: HostRef {
                id: host.summary.id,
                name: host.summary.name,
            },
            tail,
        })
    }

    pub(super) fn handle_send_to_session(
        &self,
        request: SendToSessionRequest,
        connection: &ConnectionInfo,
    ) -> Result<SendToSessionResult, String> {
        let session = {
            let state = lock(&self.inner.state);
            state
                .sessions
                .iter()
                .find(|item| item.id == request.session_id)
                .cloned()
        };
        let Some(session) = session else {
            return Err(unavailable_session_message(&request.session_id));
        };
        if session.kind != "ssh" {
            return Err(SESSION_WRITE_SSH_ONLY_MESSAGE.to_string());
        }
        let Some(host_id) = session.host_id.clone() else {
            return Err(unavailable_session_message(&request.session_id));
        };
        let host_visible = self
            .visible_hosts(connection)
            .into_iter()
            .any(|host| host.summary.id == host_id);
        if !host_visible {
            return Err(unavailable_session_message(&request.session_id));
        }
        if host_id != request.host_id {
            return Err(SESSION_WRITE_CHANGED_MESSAGE.to_string());
        }
        let nonce = lock(&self.inner.state)
            .session_write
            .nonces
            .get(&session.id)
            .copied()
            .unwrap_or(1);
        if request.session_nonce != Some(nonce) {
            return Err(SESSION_WRITE_CHANGED_MESSAGE.to_string());
        }
        let bytes_written = request.text.len() as u64;
        let session_id = request.session_id.clone();
        lock(&self.inner.state).session_write.requests.push(request);
        Ok(SendToSessionResult {
            session_id,
            bytes_written,
        })
    }
}
