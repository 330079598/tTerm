//! Bounded change streams. Idle tool subscriptions sleep until settings change.

use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio::time::{Instant, MissedTickBehavior};

use super::connection::{LogLevel, SharedConnection};
use crate::backend::{CancelToken, ConnectionInfo, ScreenProbe};
use crate::protocol::jsonrpc::{self, RpcError, RpcRequest};
use crate::protocol::messages::Era;
use crate::resources;

const POLL: Duration = Duration::from_millis(500);
const MAX_SCREENS: usize = 8;
const SUB_ID: &str = "io.modelcontextprotocol/subscriptionId";

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Filter {
    tools_list_changed: bool,
    resource_subscriptions: Vec<String>,
}

impl Filter {
    fn parse(request: &RpcRequest, era: Era) -> Result<Self, RpcError> {
        if era == Era::Legacy {
            let (uri, _) = resources::parse_subscribable_session_uri(request.params.as_ref())?;
            return Ok(Self {
                resource_subscriptions: vec![uri],
                ..Self::default()
            });
        }
        let value = request
            .params
            .as_ref()
            .and_then(|p| p.get("notifications"))
            .filter(|v| v.is_object())
            .ok_or_else(|| RpcError::invalid_params("Expected a notifications filter."))?;
        if value
            .get("resourceSubscriptions")
            .and_then(Value::as_array)
            .is_some_and(|v| v.len() > MAX_SCREENS)
        {
            return Err(RpcError::invalid_params(
                "Subscribe to at most eight screens per request.",
            ));
        }
        Self::deserialize(value).map_err(|e| RpcError::invalid_params(e.to_string()))
    }
}

struct Screen {
    uri: String,
    session: String,
    probe: ScreenProbe,
    version: u64,
}

async fn approve_screens(
    shared: &SharedConnection,
    connection: &ConnectionInfo,
    uris: Vec<String>,
    cancel: &CancelToken,
) -> Result<Vec<Screen>, RpcError> {
    let mut targets = Vec::new();
    for uri in uris {
        if !targets.iter().any(|(seen, _)| seen == &uri)
            && let Ok(target) = resources::subscribable_session(uri)
        {
            targets.push(target);
        }
    }
    if targets.is_empty() {
        return Ok(Vec::new());
    }
    let sessions: Vec<_> = targets.iter().map(|(_, id)| id.as_str()).collect();
    let probes = shared
        .backend
        .screen_probes(&sessions, connection)
        .await
        .map_err(|e| RpcError::new(-32000, e))?;
    if probes.len() != targets.len() {
        return Err(RpcError::internal("Missing screen change detector."));
    }
    let mut screens = Vec::with_capacity(targets.len());
    for ((uri, session), probe) in targets.into_iter().zip(probes) {
        // Approval and auditing are per tab, even when visibility is checked in bulk.
        resources::read_session_screen(&shared.backend, connection, cancel.clone(), &uri, &session)
            .await?;
        let version = (probe.version)().ok_or_else(|| RpcError::new(-32000, "The tab closed."))?;
        screens.push(Screen {
            uri,
            session,
            probe,
            version,
        });
    }
    Ok(screens)
}

/// The idle path only reads counters. A busy group shares one catalog and UI snapshot.
async fn changed_screens(
    shared: &SharedConnection,
    connection: &ConnectionInfo,
    screens: &mut [Screen],
    settings_changed: bool,
) -> Option<[bool; MAX_SCREENS]> {
    let mut changed = [false; MAX_SCREENS];
    for (flag, screen) in changed.iter_mut().zip(screens.iter_mut()) {
        let version = (screen.probe.version)()?;
        *flag = std::mem::replace(&mut screen.version, version) != version;
    }
    if !screens.is_empty() && (settings_changed || changed.contains(&true)) {
        let sessions: Vec<_> = screens.iter().map(|s| s.session.as_str()).collect();
        let probes = shared
            .backend
            .screen_probes(&sessions, connection)
            .await
            .ok()?;
        if probes.len() != screens.len()
            || probes.iter().zip(screens).any(|(current, screen)| {
                current.generation != screen.probe.generation
                    || current.host_id != screen.probe.host_id
            })
        {
            return None;
        }
    }
    Some(changed)
}

/// The permit covers setup only. An idle listener never occupies a tool slot.
pub(super) async fn listen(
    shared: &Arc<SharedConnection>,
    request: &mut RpcRequest,
    era: Era,
    cancel: &CancelToken,
    slot: super::dispatch::CallSlot<'_>,
) -> Result<Value, RpcError> {
    let filter = Filter::parse(request, era)?;
    // Avoid retaining arbitrary client metadata for the lifetime of a stream.
    request.params = None;
    let slots = Arc::clone(&shared.budget.streams)
        .try_acquire_owned()
        .map_err(|_| RpcError::new(-32000, "Too many active subscriptions."))?;
    let connection = shared.connection_info();
    let mut changes = shared.tool_changes.subscribe();
    let mut screens = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Ok(json!({})),
        result = approve_screens(shared, &connection, filter.resource_subscriptions, cancel) => result?,
    };
    drop(slot);
    if cancel.is_cancelled() {
        return Ok(json!({}));
    }
    if era == Era::Legacy {
        let uri = screens
            .first()
            .ok_or_else(|| RpcError::invalid_params("Invalid resource."))?
            .uri
            .clone();
        let (stop, mut stopped) = watch::channel(false);
        shared.register_subscription(uri.clone(), stop.clone());
        let shared = Arc::clone(shared);
        tokio::spawn(async move {
            let _slots = slots;
            tokio::select! {
                biased;
                _ = stopped.changed() => {}
                _ = monitor(&shared, &connection, &mut changes, &mut screens, false, None) => {
                    shared.send_log(LogLevel::Info, "tterm.resources", &format!("Session subscription ended for {uri}."));
                }
            }
            shared.unsubscribe_current(&uri, &stop);
        });
        return Ok(json!({}));
    }

    let meta = json!({(SUB_ID): request.id.to_value()});
    let mut accepted = json!({});
    if filter.tools_list_changed {
        accepted["toolsListChanged"] = json!(true);
    }
    if !screens.is_empty() {
        accepted["resourceSubscriptions"] =
            json!(screens.iter().map(|s| &s.uri).collect::<Vec<_>>());
    }
    shared.send(jsonrpc::notification_message(
        "notifications/subscriptions/acknowledged",
        json!({"_meta": meta, "notifications": accepted}),
    ));
    if filter.tools_list_changed || !screens.is_empty() {
        tokio::select! {
            biased;
            _ = cancel.cancelled() => {}
            _ = monitor(shared, &connection, &mut changes, &mut screens, filter.tools_list_changed, Some(&meta)) => {}
        }
    }
    Ok(json!({"resultType":"complete","_meta":meta}))
}

async fn monitor(
    shared: &SharedConnection,
    connection: &ConnectionInfo,
    changes: &mut watch::Receiver<()>,
    screens: &mut [Screen],
    tools: bool,
    meta: Option<&Value>,
) {
    let mut timer = tokio::time::interval_at(Instant::now() + POLL, POLL);
    timer.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let send = |method: &str, mut params: Value| {
        if let Some(meta) = meta {
            params["_meta"] = meta.clone();
        }
        shared.send(jsonrpc::notification_message(method, params));
    };
    loop {
        let settings_changed = tokio::select! {
            _ = changes.changed() => true,
            _ = timer.tick(), if !screens.is_empty() => false,
        };
        if settings_changed && tools {
            send("notifications/tools/list_changed", json!({}));
        }
        let Some(changed) = changed_screens(shared, connection, screens, settings_changed).await
        else {
            return;
        };
        for (screen, changed) in screens.iter().zip(changed) {
            if changed {
                send("notifications/resources/updated", json!({"uri":screen.uri}));
            }
        }
    }
}
