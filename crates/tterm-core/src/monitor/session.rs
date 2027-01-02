use crate::core::session::types::SessionPlan;
use crate::monitor::metrics::parse_metrics_output;
use crate::sftp::internal::exec::RemoteScript;
use crate::ssh::context::ConnectionContext;
use crate::{
    monitor::types::MONITOR_SESSION_IDLE_TIMEOUT, monitor::types::MonitorSession,
    monitor::types::MonitorSessionMap,
};
use crate::{
    ssh::jump::connect::ConnectContext, ssh::jump::connect::SshTarget,
    ssh::jump::connect::open_target_ssh_session, ssh::types::ConnectionStatusOptions,
};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use tokio::sync::Mutex;
use tokio::time::Instant;

/// A monitor connection that was refused for a reason retrying cannot fix:
/// rejected credentials, a prompt nobody can answer, a rejected host key.
struct RefusedConnection {
    session_nonce: u32,
    fingerprint: String,
    message: String,
}

/// Refusals by tab id. The status bar polls every few seconds, and without
/// this each poll would be another failed login on the server; enough of
/// those get the user's address banned. An entry lasts until the tab's
/// monitor session is released (reconnect, profile change, bar hidden).
static REFUSED: LazyLock<std::sync::Mutex<HashMap<String, RefusedConnection>>> =
    LazyLock::new(Default::default);

fn refused() -> std::sync::MutexGuard<'static, HashMap<String, RefusedConnection>> {
    REFUSED.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// The remembered refusal for exactly this connection, if any.
fn remembered_refusal(tab_id: &str, session_nonce: u32, fingerprint: &str) -> Option<String> {
    refused()
        .get(tab_id)
        .filter(|entry| entry.session_nonce == session_nonce && entry.fingerprint == fingerprint)
        .map(|entry| entry.message.clone())
}

#[cfg(test)]
fn remember_refusal(tab_id: &str, session_nonce: u32, fingerprint: &str, message: &str) {
    refused().insert(
        tab_id.to_string(),
        RefusedConnection {
            session_nonce,
            fingerprint: fingerprint.to_string(),
            message: message.to_string(),
        },
    );
}

fn record_connect_failure(
    tab_id: &str,
    nonce: u32,
    fingerprint: &str,
    owner: &crate::prompts::PromptOwner,
    error: &crate::ssh::types::SshConnectError,
) {
    // Release cancels first, then clears this cache. Check under the cache lock
    // so a late completion cannot insert between that check and the clear.
    let mut cache = refused();
    if !owner.is_closed()
        && !error.is_retryable()
        && !matches!(error, crate::ssh::types::SshConnectError::Cancelled(_))
    {
        cache.insert(
            tab_id.to_string(),
            RefusedConnection {
                session_nonce: nonce,
                fingerprint: fingerprint.to_string(),
                message: error.message().to_string(),
            },
        );
    }
}

pub(crate) fn monitor_connection_fingerprint(plan: &SessionPlan) -> Result<String, String> {
    let host = plan
        .host
        .as_deref()
        .ok_or_else(|| "SSH host is required".to_string())?;
    let username = plan
        .username
        .as_deref()
        .ok_or_else(|| "SSH username is required".to_string())?;

    let jump_chain = plan
        .jump_hosts
        .iter()
        .map(|jump| {
            (
                jump.host.as_str(),
                jump.port,
                jump.username.as_str(),
                jump.private_key_path.as_deref().unwrap_or(""),
                jump.private_key_passphrase.is_some(),
                jump.certificate_path.as_deref().unwrap_or(""),
            )
        })
        .collect::<Vec<_>>();

    serde_json::to_string(&(
        plan.profile_id.as_deref().unwrap_or(""),
        plan.profile_name.as_str(),
        host,
        plan.port,
        username,
        plan.private_key_path.as_deref().unwrap_or(""),
        plan.private_key_passphrase.is_some(),
        plan.certificate_path.as_deref().unwrap_or(""),
        plan.keepalive_interval_secs,
        jump_chain,
    ))
    .map_err(|err| format!("Failed to fingerprint monitor connection: {err}"))
}

pub(super) struct MonitorContext<'a> {
    pub(super) connection: &'a ConnectionContext,
    pub(super) registry: &'a super::prompts::PendingMonitorPrompts,
}

pub(crate) async fn get_or_open_monitor_session(
    context: MonitorContext<'_>,
    tab_id: &str,
    session_nonce: u32,
    plan: &SessionPlan,
    fingerprint: &str,
    prompts: std::sync::Arc<crate::prompts::PromptBroker>,
    monitor_sessions: MonitorSessionMap,
) -> Result<Arc<Mutex<MonitorSession>>, String> {
    let MonitorContext {
        connection: app,
        registry,
    } = context;
    if let Some(message) = remembered_refusal(tab_id, session_nonce, fingerprint) {
        return Err(message);
    }
    if plan.keyboard_interactive || plan.jump_hosts.iter().any(|jump| jump.keyboard_interactive) {
        // Known up front, so not even one login attempt is spent on it.
        return Err(
            "Monitoring needs its own SSH connection, and this host's interactive login \
             cannot be answered in the background"
                .to_string(),
        );
    }

    let existing_session = {
        let sessions = monitor_sessions.lock().await;
        sessions.get(tab_id).cloned()
    };

    if let Some(session) = existing_session {
        let matches_request = {
            let mut session_guard = session.lock().await;
            session_guard.last_used_at = Instant::now();
            session_guard.session_nonce == session_nonce && session_guard.fingerprint == fingerprint
        };
        if matches_request {
            return Ok(session);
        }
    }

    let stale_session = {
        let mut sessions = monitor_sessions.lock().await;
        sessions.remove(tab_id)
    };
    close_monitor_session(stale_session, "monitor session replaced").await;

    let host = plan
        .host
        .clone()
        .ok_or_else(|| "SSH host is required".to_string())?;
    let username = plan
        .username
        .clone()
        .ok_or_else(|| "SSH username is required".to_string())?;

    let prompt_scope = registry.begin(prompts.clone(), tab_id, session_nonce)?;
    let (jump_chain, ssh) = open_target_ssh_session(
        ConnectContext {
            app,
            tab_id,
            prompts: &prompts,
            status_options: ConnectionStatusOptions::QUIET,
            host_key_verification_mode:
                crate::ssh::types::HostKeyVerificationMode::PromptAndPersist,
            // Monitoring starts on its own; a prompt would appear out of nowhere.
            prompt_owner: Some(&prompt_scope.scope.owner),
            auth_prompter: &crate::ssh::auth::AuthPrompter::Unavailable,
        },
        SshTarget::from_plan(plan, &host, &username),
    )
    .await
    .map_err(|error| {
        record_connect_failure(
            tab_id,
            session_nonce,
            fingerprint,
            &prompt_scope.scope.owner,
            &error,
        );
        String::from(error)
    })?;

    let cached_session = Arc::new(Mutex::new(MonitorSession {
        cache: Default::default(),
        session_nonce,
        fingerprint: fingerprint.to_string(),
        last_used_at: Instant::now(),
        jump_chain,
        ssh,
    }));

    let replaced_session = {
        let mut sessions = monitor_sessions.lock().await;
        sessions.insert(tab_id.to_string(), cached_session.clone())
    };
    close_monitor_session(replaced_session, "monitor session replaced").await;
    schedule_monitor_session_idle_timeout(
        monitor_sessions.clone(),
        tab_id.to_string(),
        cached_session.clone(),
    );

    Ok(cached_session)
}

pub(crate) async fn collect_metrics_snapshot(
    monitor_session: Arc<Mutex<MonitorSession>>,
    details: super::diagnostics::Details,
) -> Result<crate::monitor::types::ServerMetricsSnapshot, String> {
    let mut session = monitor_session.lock().await;
    session.last_used_at = Instant::now();
    let channel_open_started_at = Instant::now();
    let channel = session
        .ssh
        .channel_open_session()
        .await
        .map_err(|err| format!("Failed to open SSH channel: {err}"))?;
    let network_latency_ms = channel_open_started_at
        .elapsed()
        .as_millis()
        .min(u64::MAX as u128) as u64;

    let result = read_sample(
        channel,
        &mut session.cache,
        details,
        network_latency_ms,
        std::future::pending(),
    )
    .await;
    session.last_used_at = Instant::now();
    result
}

/// Only the monitor channel is closed on timeout, even on a shared connection.
pub(super) async fn read_sample(
    channel: russh::Channel<russh::client::Msg>,
    cache: &mut super::cadence::Cache,
    details: super::diagnostics::Details,
    network_latency_ms: u64,
    cancelled: impl std::future::Future<Output = ()>,
) -> Result<super::types::ServerMetricsSnapshot, String> {
    use tokio::time::{Duration, timeout};
    let request = cache.request(details);
    let mut script = RemoteScript::on_channel(channel);
    let mut stdout = Vec::new();
    let collect = async {
        timeout(Duration::from_secs(3), script.send_script(&request.source))
            .await
            .map_err(|_| "Monitor command startup timed out")?
            .map_err(|_| "Cannot start monitor command. Check remote shell access.")?;
        timeout(Duration::from_secs(11), async {
            while let Some(output) = script.next_output().await {
                if stdout.len() + output.len() > 2 * 1024 * 1024 {
                    return Err("Monitor output exceeded 2 MiB. Check the remote device list.");
                }
                stdout.extend_from_slice(&output);
            }
            Ok(())
        })
        .await
        .unwrap_or_else(|_| {
            cache.timed_out(&request);
            Err("Monitor sample timed out. Check remote mounts.")
        })
    };
    let read = tokio::select! {
        biased;
        _ = cancelled => Err("Monitor sample cancelled"),
        result = collect => result,
    };
    if let Err(error) = read {
        let _ = timeout(Duration::from_millis(500), script.stop()).await;
        return Err(error.into());
    }
    let outcome = timeout(Duration::from_secs(1), script.finish())
        .await
        .map_err(|_| "Monitor channel close timed out")?;

    // A server that closes the channel without an exit status still sent
    // the output.
    if outcome.exit_status.is_some_and(|code| code != 0) {
        return Err(outcome.failure_message("Metrics command"));
    }

    let output = String::from_utf8_lossy(&stdout);
    let mut snapshot = parse_metrics_output(&output);
    if snapshot.kernel.is_none() {
        return Err("Incomplete monitor output. Check remote shell access.".to_owned());
    }
    cache.merge(request, &mut snapshot, &output);
    snapshot.network_latency_ms = Some(network_latency_ms);
    Ok(snapshot)
}

pub(crate) async fn reap_idle_monitor_sessions(monitor_sessions: MonitorSessionMap) {
    let sessions = {
        let sessions = monitor_sessions.lock().await;
        sessions
            .iter()
            .map(|(tab_id, session)| (tab_id.clone(), session.clone()))
            .collect::<Vec<_>>()
    };
    let now = Instant::now();
    let mut idle_sessions = Vec::new();

    for (tab_id, session) in sessions {
        let is_idle = {
            let session = session.lock().await;
            now.duration_since(session.last_used_at) >= MONITOR_SESSION_IDLE_TIMEOUT
        };
        if is_idle {
            idle_sessions.push((tab_id, session));
        }
    }

    for (tab_id, idle_session) in idle_sessions {
        let session_to_close = {
            let mut sessions = monitor_sessions.lock().await;
            let should_remove = sessions
                .get(&tab_id)
                .is_some_and(|current| Arc::ptr_eq(current, &idle_session));
            should_remove.then(|| sessions.remove(&tab_id)).flatten()
        };
        close_monitor_session(session_to_close, "monitor session idle timeout").await;
    }
}

fn schedule_monitor_session_idle_timeout(
    monitor_sessions: MonitorSessionMap,
    tab_id: String,
    watched_session: Arc<Mutex<MonitorSession>>,
) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(MONITOR_SESSION_IDLE_TIMEOUT).await;

            let is_still_current = {
                let sessions = monitor_sessions.lock().await;
                sessions
                    .get(&tab_id)
                    .is_some_and(|current| Arc::ptr_eq(current, &watched_session))
            };
            if !is_still_current {
                break;
            }

            let is_idle = {
                let session = watched_session.lock().await;
                Instant::now().duration_since(session.last_used_at) >= MONITOR_SESSION_IDLE_TIMEOUT
            };
            if !is_idle {
                continue;
            }

            let session_to_close = {
                let mut sessions = monitor_sessions.lock().await;
                let should_remove = sessions
                    .get(&tab_id)
                    .is_some_and(|current| Arc::ptr_eq(current, &watched_session));
                should_remove.then(|| sessions.remove(&tab_id)).flatten()
            };
            close_monitor_session(session_to_close, "monitor session idle timeout").await;
            break;
        }
    });
}

pub(crate) async fn release_monitor_session_inner(
    monitor_sessions: MonitorSessionMap,
    tab_id: &str,
    session_nonce: Option<u32>,
    reason: &'static str,
) {
    refused().remove(tab_id);
    let session = {
        let mut sessions = monitor_sessions.lock().await;
        sessions.remove(tab_id)
    };

    if let Some(session) = session {
        if let Some(nonce) = session_nonce {
            let matches_nonce = {
                let session_guard = session.lock().await;
                session_guard.session_nonce == nonce
            };
            if !matches_nonce {
                let mut session_to_close = None;
                let mut sessions = monitor_sessions.lock().await;
                if sessions.contains_key(tab_id) {
                    session_to_close = Some(session);
                } else {
                    sessions.insert(tab_id.to_string(), session);
                }
                drop(sessions);
                close_monitor_session(session_to_close, "monitor session superseded").await;
                return;
            }
        }

        close_monitor_session(Some(session), reason).await;
    }
}

async fn close_monitor_session(session: Option<Arc<Mutex<MonitorSession>>>, reason: &'static str) {
    if let Some(session) = session {
        let mut session = session.lock().await;
        if let Err(err) = session
            .ssh
            .disconnect(russh::Disconnect::ByApplication, reason, "en")
            .await
        {
            eprintln!("Failed to disconnect monitor session ({reason}): {err}");
        }
        drop(session.jump_chain.take());
    }
}

#[cfg(test)]
mod tests {
    use super::{refused, remember_refusal, remembered_refusal};

    #[tokio::test]
    async fn cancelled_monitor_can_reopen_same_session_and_ask_again() {
        use crate::events::{recording::RecordingEventSink, ssh::SshHostKeyPromptPayload};
        use crate::prompts::{PromptBroker, PromptOutcome, PromptReply};
        use std::sync::{Arc, Mutex};
        let tab = "monitor-cancel-reopen";
        let sink = Arc::new(RecordingEventSink::default());
        let broker = Arc::new(PromptBroker::new(sink.clone()));
        let registry = crate::monitor::prompts::PendingMonitorPrompts::default();
        broker.open_session(&crate::prompts::SessionKey {
            tab_id: tab.into(),
            session_nonce: 1,
        });
        let scope = registry.begin(broker.clone(), tab, 1).unwrap();
        let payload = |id: &str| SshHostKeyPromptPayload {
            request_id: id.into(),
            profile_name: "test".into(),
            host: "test".into(),
            port: 22,
            algorithm: "ssh-ed25519".into(),
            fingerprint: "SHA256:test".into(),
            reason: "unknown".into(),
            known_fingerprint: None,
        };
        let first =
            crate::prompt_scope::host_key(&broker, &scope.scope.owner, tab, payload("first"));
        registry.cancel(&broker, tab, Some(1));
        refused().remove(tab);
        // The connect task finishes only after release has cleared REFUSED.
        let slot = Mutex::new(None);
        let error = crate::ssh::host_key_prompt::resolve(first, &slot)
            .await
            .unwrap_err();
        super::record_connect_failure(tab, 1, "fp", &scope.scope.owner, &error);
        // Even another permanent result from the closed task cannot poison the cache.
        super::record_connect_failure(
            tab,
            1,
            "fp",
            &scope.scope.owner,
            &crate::ssh::types::SshConnectError::Permanent("late failure".into()),
        );
        assert!(remembered_refusal(tab, 1, "fp").is_none());
        assert!(matches!(
            crate::ssh::host_key_prompt::failure(&slot),
            Some(crate::ssh::types::SshConnectError::Cancelled(_))
        ));
        let reopened = registry.begin(broker.clone(), tab, 1).unwrap();
        let second =
            crate::prompt_scope::host_key(&broker, &reopened.scope.owner, tab, payload("second"))
                .unwrap();
        broker.reply_host_key("second", true).unwrap();
        assert_eq!(
            second.wait().await.unwrap(),
            PromptOutcome::Answered(PromptReply::HostKey(true))
        );
        assert_eq!(
            sink.events()
                .iter()
                .filter(|event| matches!(
                    event,
                    crate::events::AppEvent::Ssh(
                        crate::events::ssh::SshEvent::HostKeyPrompt { .. }
                    )
                ))
                .count(),
            2
        );
        assert!(broker.reply_host_key("first", true).is_err());
    }

    #[test]
    fn a_refusal_is_remembered_for_the_same_connection_only() {
        let tab_id = "monitor-refusal-test-tab";
        remember_refusal(tab_id, 3, "fingerprint", "SSH authentication failed");

        assert_eq!(
            remembered_refusal(tab_id, 3, "fingerprint").as_deref(),
            Some("SSH authentication failed")
        );
        // A reconnect (new nonce) or an edited profile gets a fresh attempt.
        assert_eq!(remembered_refusal(tab_id, 4, "fingerprint"), None);
        assert_eq!(remembered_refusal(tab_id, 3, "other"), None);
        assert_eq!(remembered_refusal("another-tab", 3, "fingerprint"), None);

        refused().remove(tab_id);
        assert_eq!(remembered_refusal(tab_id, 3, "fingerprint"), None);
    }
}
