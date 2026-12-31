//! UI-readable MCP activity: connected clients, calls in progress and grants.
//!
//! The snapshot is deliberately narrower than the internal call state: it
//! carries no tool arguments, stdin, file contents, write previews, passwords
//! or error text. Client and parent names are stored exactly as the caller
//! reported them; the UI escapes them before display.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use tterm_core::mcp::{TemporaryGrant, ToolClass};

use crate::backend::{AccessScope, CancelToken};

/// A stable identifier for one in-flight tool call.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CallId(u64);

/// One connected MCP client in a UI-readable snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActivityClient {
    /// The unique id assigned when the connection was accepted.
    pub connection_id: String,
    /// The self-reported client name, stored as received.
    pub client_name: Option<String>,
    /// The self-reported client version, stored as received.
    pub client_version: Option<String>,
    /// The self-reported parent process name, stored as received.
    pub parent_name: Option<String>,
    /// Unix time in seconds when the connection was accepted.
    pub connected_at: u64,
    /// How many `tools/call` requests the endpoint accepted for this client.
    pub call_count: u64,
    /// Whether the client reached the endpoint over the remote HTTP listener.
    pub is_remote: bool,
    /// The network peer address of a remote client, for display only.
    pub remote_addr: Option<String>,
}

/// One tool call currently in progress.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActivityCall {
    /// The connection that made the call.
    pub connection_id: String,
    /// The self-reported client name, when known.
    pub client_name: Option<String>,
    /// The tool being called.
    pub tool_name: String,
    /// The resolved host display name, when the call targets a host.
    pub host_name: Option<String>,
}

/// One active time-bounded temporary grant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActivityGrant {
    /// The connection the grant is scoped to.
    pub connection_id: String,
    /// The self-reported client name, when known.
    pub client_name: Option<String>,
    /// The host profile id the grant applies to.
    pub host_id: String,
    /// The host display name, when known.
    pub host_name: Option<String>,
    /// The tool class the grant covers.
    pub tool_class: ToolClass,
    /// Unix time in seconds after which the grant is no longer active.
    pub expires_at_secs: u64,
}

/// Everything the activity indicator and its popover need to display.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpActivitySnapshot {
    /// Whether the MCP master switch is on.
    pub enabled: bool,
    /// Whether the local endpoint is currently listening.
    pub listening: bool,
    /// Clients currently connected to the endpoint.
    pub clients: Vec<ActivityClient>,
    /// Tool calls currently in progress.
    pub active_calls: Vec<ActivityCall>,
    /// Temporary grants that have not expired or been revoked.
    pub active_grants: Vec<ActivityGrant>,
}

struct CallRecord {
    id: CallId,
    connection_id: String,
    client_name: Option<String>,
    tool_name: String,
    host_name: Option<String>,
    cancel: CancelToken,
}

struct GrantRecord {
    scope: AccessScope,
    connection_id: String,
    client_name: Option<String>,
    host_id: String,
    host_name: Option<String>,
    tool_class: ToolClass,
    expires_at_secs: u64,
}

#[derive(Default)]
struct ActivityInner {
    next_call_id: u64,
    calls: Vec<CallRecord>,
    grants: Vec<GrantRecord>,
}

/// The runtime-owned activity state shared by the endpoint and the backend.
#[derive(Default)]
pub struct McpActivity {
    inner: Mutex<ActivityInner>,
}

impl McpActivity {
    /// Creates an empty activity state.
    pub fn new() -> Self {
        Self::default()
    }

    /// Records one call that has started.
    pub fn call_started(
        &self,
        connection_id: &str,
        client_name: Option<String>,
        tool_name: &str,
        cancel: CancelToken,
    ) -> CallId {
        let mut inner = lock(&self.inner);
        inner.next_call_id = inner.next_call_id.saturating_add(1);
        let id = CallId(inner.next_call_id);
        inner.calls.push(CallRecord {
            id,
            connection_id: connection_id.to_string(),
            client_name,
            tool_name: tool_name.to_string(),
            host_name: None,
            cancel,
        });
        id
    }

    /// Records the resolved host display name for one in-flight call.
    pub fn set_call_host(&self, call_id: CallId, host_name: Option<String>) {
        if host_name.is_none() {
            return;
        }
        let mut inner = lock(&self.inner);
        if let Some(call) = inner.calls.iter_mut().find(|call| call.id == call_id) {
            call.host_name = host_name;
        }
    }

    /// Removes one finished call.
    pub fn call_finished(&self, call_id: CallId) {
        lock(&self.inner).calls.retain(|call| call.id != call_id);
    }

    /// The local and HTTP endpoints share this activity list.
    pub(crate) fn cancel_connection_calls(&self, connection_id: &str) {
        let mut inner = lock(&self.inner);
        inner.calls.retain(|call| {
            if call.connection_id == connection_id {
                call.cancel.cancel();
                false
            } else {
                true
            }
        });
    }

    /// Cancels every call currently in progress without removing the records;
    /// the call guards remove them as their tasks wind down.
    pub fn cancel_all_calls(&self) {
        let tokens: Vec<CancelToken> = {
            let inner = lock(&self.inner);
            inner.calls.iter().map(|call| call.cancel.clone()).collect()
        };
        for token in tokens {
            token.cancel();
        }
    }

    /// Drops every call record, used after the endpoint has stopped.
    pub fn clear_calls(&self) {
        lock(&self.inner).calls.clear();
    }

    /// Records one temporary grant created by an approval.
    pub fn record_grant(
        &self,
        connection_id: &str,
        client_name: Option<String>,
        host_name: Option<String>,
        grant: TemporaryGrant,
        scope: AccessScope,
    ) {
        if scope.host.summary.id != grant.host_id || !grant.tool_class.temporary_grant_eligible() {
            return;
        }
        lock(&self.inner).grants.push(GrantRecord {
            scope,
            connection_id: connection_id.to_string(),
            client_name,
            host_id: grant.host_id,
            host_name,
            tool_class: grant.tool_class,
            expires_at_secs: grant.expires_at_secs,
        });
    }

    /// Remove stale approvals when a profile ID is reused or its grant changes.
    pub fn grants_for_connection(
        &self,
        connection_id: &str,
        now_secs: u64,
        scope: &AccessScope,
    ) -> Vec<TemporaryGrant> {
        let mut inner = lock(&self.inner);
        inner.grants.retain(|grant| {
            grant.expires_at_secs > now_secs
                && (grant.host_id != scope.host.summary.id || grant.scope == *scope)
        });
        inner
            .grants
            .iter()
            .filter(|grant| {
                grant.connection_id == connection_id && grant.host_id == scope.host.summary.id
            })
            .map(|grant| TemporaryGrant {
                host_id: grant.host_id.clone(),
                tool_class: grant.tool_class,
                expires_at_secs: grant.expires_at_secs,
            })
            .collect()
    }

    /// Lists active temporary grants, pruning expired ones from the state.
    pub fn list_grants(&self, now_secs: u64) -> Vec<ActivityGrant> {
        let mut inner = lock(&self.inner);
        inner
            .grants
            .retain(|grant| grant.expires_at_secs > now_secs);
        let mut grants: Vec<ActivityGrant> = inner.grants.iter().map(to_activity_grant).collect();
        grants.sort_by(|left, right| {
            left.connection_id
                .cmp(&right.connection_id)
                .then_with(|| left.host_id.cmp(&right.host_id))
                .then_with(|| left.tool_class.label().cmp(right.tool_class.label()))
                .then_with(|| left.expires_at_secs.cmp(&right.expires_at_secs))
        });
        grants
    }

    /// Lists active temporary grants using the current clock.
    pub fn list_active_grants(&self) -> Vec<ActivityGrant> {
        self.list_grants(unix_now_secs())
    }

    /// Revokes every grant matching one connection, host and tool class.
    ///
    /// Returns whether at least one grant was removed; the next authorization
    /// for that connection rereads the remaining grants.
    pub fn revoke_grant(&self, connection_id: &str, host_id: &str, tool_class: ToolClass) -> bool {
        let mut inner = lock(&self.inner);
        let before = inner.grants.len();
        inner.grants.retain(|grant| {
            !(grant.connection_id == connection_id
                && grant.host_id == host_id
                && grant.tool_class == tool_class)
        });
        inner.grants.len() != before
    }

    /// Removes every temporary grant scoped to one closed connection.
    pub fn clear_grants_for_connection(&self, connection_id: &str) {
        lock(&self.inner)
            .grants
            .retain(|grant| grant.connection_id != connection_id);
    }

    /// Removes every temporary grant, used by disconnect all.
    pub fn clear_all_grants(&self) {
        lock(&self.inner).grants.clear();
    }

    /// Builds a snapshot using the current clock.
    pub fn snapshot(
        &self,
        enabled: bool,
        listening: bool,
        clients: Vec<ActivityClient>,
    ) -> McpActivitySnapshot {
        self.snapshot_at(enabled, listening, clients, unix_now_secs())
    }

    /// Builds a snapshot at an explicit time, so expiry is deterministic in
    /// tests and never depends on a timer thread.
    pub fn snapshot_at(
        &self,
        enabled: bool,
        listening: bool,
        clients: Vec<ActivityClient>,
        now_secs: u64,
    ) -> McpActivitySnapshot {
        let mut inner = lock(&self.inner);
        inner
            .grants
            .retain(|grant| grant.expires_at_secs > now_secs);
        let mut active_calls: Vec<ActivityCall> = inner
            .calls
            .iter()
            .map(|call| ActivityCall {
                connection_id: call.connection_id.clone(),
                client_name: call.client_name.clone(),
                tool_name: call.tool_name.clone(),
                host_name: call.host_name.clone(),
            })
            .collect();
        active_calls.sort_by(|left, right| {
            left.connection_id
                .cmp(&right.connection_id)
                .then_with(|| left.tool_name.cmp(&right.tool_name))
        });
        let mut active_grants: Vec<ActivityGrant> =
            inner.grants.iter().map(to_activity_grant).collect();
        active_grants.sort_by(|left, right| {
            left.connection_id
                .cmp(&right.connection_id)
                .then_with(|| left.host_id.cmp(&right.host_id))
                .then_with(|| left.tool_class.label().cmp(right.tool_class.label()))
                .then_with(|| left.expires_at_secs.cmp(&right.expires_at_secs))
        });
        McpActivitySnapshot {
            enabled,
            listening,
            clients,
            active_calls,
            active_grants,
        }
    }
}

fn to_activity_grant(grant: &GrantRecord) -> ActivityGrant {
    ActivityGrant {
        connection_id: grant.connection_id.clone(),
        client_name: grant.client_name.clone(),
        host_id: grant.host_id.clone(),
        host_name: grant.host_name.clone(),
        tool_class: grant.tool_class,
        expires_at_secs: grant.expires_at_secs,
    }
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Keeps one call record alive until its task finishes or is dropped.
pub(crate) struct ActiveCallGuard {
    activity: Arc<McpActivity>,
    call_id: CallId,
}

impl ActiveCallGuard {
    /// Registers the call and returns its guard and call id.
    pub(crate) fn new(
        activity: Arc<McpActivity>,
        connection_id: &str,
        client_name: Option<String>,
        tool_name: &str,
        cancel: CancelToken,
    ) -> (Self, CallId) {
        let call_id = activity.call_started(connection_id, client_name, tool_name, cancel);
        (Self { activity, call_id }, call_id)
    }
}

impl Drop for ActiveCallGuard {
    fn drop(&mut self) {
        self.activity.call_finished(self.call_id);
    }
}
