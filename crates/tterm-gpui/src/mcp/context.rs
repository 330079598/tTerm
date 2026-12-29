//! Resolution of a bridge connection's current tab and host.

use tterm_mcp::backend::ConnectionInfo;
use tterm_mcp::tools::HostRef;
use tterm_mcp::tools::tunnels::CurrentContext;

use super::catalog::{Catalog, visible_host_ids, visible_hosts};
use super::pump::TabSnapshot;
use super::sessions::is_session_visible;

const NO_TAB_HOST_CONTEXT: &str =
    "This connection did not identify a current tab. Pass a host id or name from list_hosts.";
const CLOSED_TAB_HOST: &str =
    "The current tab is no longer open. Use list_hosts to see the granted hosts.";
const STALE_HOST_NONCE: &str =
    "The current tab's session changed since this connection was opened. Run list_hosts again.";
const HOSTLESS_TAB: &str =
    "The current tab is not connected to a saved host. Use list_hosts to see the granted hosts.";
const HIDDEN_TAB_HOST: &str = "The current tab's host is not available to this connection. Use list_hosts to see the granted hosts.";

/// Resolves `host: "current"` to a visible saved host id.
pub(crate) fn resolve_current_host(
    catalog: &Catalog,
    snapshots: &[TabSnapshot],
    connection: &ConnectionInfo,
) -> Result<String, String> {
    let Some(context) = &connection.tab_context else {
        return Err(NO_TAB_HOST_CONTEXT.to_string());
    };
    let snapshot = snapshots
        .iter()
        .find(|snapshot| snapshot.id == context.tab_id)
        .ok_or_else(|| CLOSED_TAB_HOST.to_string())?;
    if context
        .session_nonce
        .is_some_and(|nonce| snapshot.session_nonce != Some(nonce))
    {
        return Err(STALE_HOST_NONCE.to_string());
    }
    let host_id = snapshot
        .host_id
        .clone()
        .ok_or_else(|| HOSTLESS_TAB.to_string())?;
    if !visible_host_ids(catalog, connection).contains(&host_id) {
        return Err(HIDDEN_TAB_HOST.to_string());
    }
    Ok(host_id)
}

/// Builds `current_context`, hiding tabs that `list_sessions` would hide.
pub(crate) fn current_context(
    catalog: &Catalog,
    snapshots: &[TabSnapshot],
    connection: &ConnectionInfo,
) -> CurrentContext {
    let Some(context) = &connection.tab_context else {
        return CurrentContext::default();
    };
    let invalid = || CurrentContext {
        tab_valid: false,
        tab_id: Some(context.tab_id.clone()),
        host: None,
        working_directory: None,
        session_nonce: context.session_nonce,
    };
    let Some(snapshot) = snapshots
        .iter()
        .find(|snapshot| snapshot.id == context.tab_id)
    else {
        return invalid();
    };
    if context
        .session_nonce
        .is_some_and(|nonce| snapshot.session_nonce != Some(nonce))
    {
        return invalid();
    }
    let visible_ids = visible_host_ids(catalog, connection);
    if !is_session_visible(snapshot, catalog, &visible_ids) {
        return invalid();
    }
    let host = if snapshot.kind == "ssh" {
        snapshot
            .host_id
            .as_deref()
            .and_then(|host_id| {
                visible_hosts(catalog, connection)
                    .into_iter()
                    .find(|host| host.id == host_id)
            })
            .map(|host| HostRef {
                id: host.id,
                name: host.name,
            })
    } else {
        None
    };
    CurrentContext {
        tab_valid: true,
        tab_id: Some(snapshot.id.clone()),
        host,
        working_directory: snapshot.working_directory.clone(),
        session_nonce: snapshot.session_nonce.or(context.session_nonce),
    }
}
