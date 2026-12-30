//! Concurrency and authentication-failure guards for MCP remote commands.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};

use super::DEFAULT_MAX_CONCURRENT_PER_HOST;
use crate::sftp::internal::exec::cancelled;
use crate::ssh::types::SshConnectError;

const MAX_CONCURRENT_PER_HOST: u32 = 32;
const CANCELLED: &str = "Command cancelled";
/// Consecutive authentication failures that pause further MCP retries.
pub(super) const AUTH_FAILURE_THRESHOLD: u32 = 3;
/// Failures older than this window do not count toward a cooldown.
pub(super) const AUTH_FAILURE_WINDOW: Duration = Duration::from_secs(60);
/// How long MCP pauses retries after repeated authentication failures.
pub(super) const AUTH_COOLDOWN_DURATION: Duration = Duration::from_secs(30);
/// Caps concurrent MCP remote commands per host with cancellable waiting.
#[derive(Default)]
pub(super) struct HostConcurrencyLimiter {
    hosts: Mutex<HashMap<String, (u32, Arc<Semaphore>)>>,
}

impl HostConcurrencyLimiter {
    /// Waits for a per-host permit, cancelling while queued when asked.
    pub(super) async fn acquire(
        &self,
        host_id: &str,
        max_concurrent: u32,
        cancel: &watch::Receiver<bool>,
    ) -> Result<OwnedSemaphorePermit, String> {
        let limit = normalized_limit(max_concurrent);
        let semaphore = {
            let mut hosts = lock(&self.hosts);
            match hosts.get(host_id) {
                Some((cached, semaphore)) if *cached == limit => Arc::clone(semaphore),
                _ => {
                    let semaphore = Arc::new(Semaphore::new(limit as usize));
                    hosts.insert(host_id.to_string(), (limit, Arc::clone(&semaphore)));
                    semaphore
                }
            }
        };
        if *cancel.borrow() {
            return Err(CANCELLED.to_string());
        }
        let mut cancel = cancel.clone();
        let permit = tokio::select! {
            biased;
            () = cancelled(&mut cancel) => None,
            permit = semaphore.acquire_owned() => permit.ok(),
        };
        permit.ok_or_else(|| CANCELLED.to_string())
    }
}

fn normalized_limit(max_concurrent: u32) -> u32 {
    if max_concurrent == 0 {
        DEFAULT_MAX_CONCURRENT_PER_HOST
    } else {
        max_concurrent.clamp(1, MAX_CONCURRENT_PER_HOST)
    }
}
#[derive(Default)]
struct AuthState {
    failures: Vec<Instant>,
    cooldown_until: Option<Instant>,
}
/// Pauses retries after repeated SSH authentication failures to avoid `fail2ban`.
#[derive(Default)]
pub(super) struct AuthCooldownTracker {
    hosts: Mutex<HashMap<String, AuthState>>,
}

impl AuthCooldownTracker {
    /// Refuses a new attempt while the host is in its authentication cooldown.
    pub(super) fn check(&self, host_id: &str, now: Instant) -> Result<(), String> {
        let mut hosts = lock(&self.hosts);
        let Some(state) = hosts.get_mut(host_id) else {
            return Ok(());
        };
        let Some(until) = state.cooldown_until else {
            return Ok(());
        };
        if now >= until {
            state.cooldown_until = None;
            return Ok(());
        }
        let remaining = until.saturating_duration_since(now).as_secs().max(1);
        Err(format!(
            "Repeated SSH authentication failures for host {host_id} have paused MCP retries for \
             {remaining} more seconds to avoid triggering fail2ban. Check the saved password or \
             key, then try again after the cooldown."
        ))
    }
    /// Records one authentication failure, starting a cooldown at the threshold.
    pub(super) fn record_auth_failure(&self, host_id: &str, now: Instant) {
        let mut hosts = lock(&self.hosts);
        let state = hosts.entry(host_id.to_string()).or_default();
        if let Some(until) = state.cooldown_until {
            if now < until {
                return;
            }
            state.cooldown_until = None;
            state.failures.clear();
        }
        state
            .failures
            .retain(|at| now.saturating_duration_since(*at) < AUTH_FAILURE_WINDOW);
        state.failures.push(now);
        if state.failures.len() >= AUTH_FAILURE_THRESHOLD as usize {
            state.cooldown_until = Some(now + AUTH_COOLDOWN_DURATION);
            state.failures.clear();
        }
    }

    /// Clears failure history after a successful connection.
    pub(super) fn record_success(&self, host_id: &str) {
        lock(&self.hosts).remove(host_id);
    }

    /// Whether a connect error is an authentication rejection rather than a
    /// host-key, cancellation, or network failure.
    pub(super) fn is_auth_failure(error: &SshConnectError) -> bool {
        let SshConnectError::Permanent(message) = error else {
            return false;
        };
        let lower = message.to_ascii_lowercase();
        if lower.contains("host key")
            || lower.contains("hostkey")
            || lower.contains("fingerprint")
            || lower.contains("known_host")
            || lower.contains("known host")
            || lower.contains("not pinned")
        {
            return false;
        }
        lower.contains("auth")
            || lower.contains("permission denied")
            || lower.contains("password")
            || lower.contains("passphrase")
            || lower.contains("key rejected")
            || lower.contains("publickey")
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rx() -> watch::Receiver<bool> {
        watch::channel(false).1
    }
    #[tokio::test]
    async fn host_limiter_blocks_releases_and_cancels() {
        let limiter = Arc::new(HostConcurrencyLimiter::default());
        let cancel = rx();
        let first = limiter.acquire("h", 1, &cancel).await.expect("permit");
        let waiting = {
            let limiter = Arc::clone(&limiter);
            let cancel = cancel.clone();
            tokio::spawn(async move { limiter.acquire("h", 1, &cancel).await })
        };
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!waiting.is_finished());
        drop(first);
        assert!(waiting.await.expect("join").is_ok());
        let _held = limiter.acquire("h", 1, &cancel).await.expect("permit");
        let (cancel_tx, cancel_rx) = watch::channel(false);
        cancel_tx.send(true).expect("signal cancellation");
        let error = limiter
            .acquire("h", 1, &cancel_rx)
            .await
            .expect_err("cancelled waiter");
        assert_eq!(error, "Command cancelled");
    }
    #[test]
    fn auth_cooldown_triggers_expires_and_resets() {
        let tracker = AuthCooldownTracker::default();
        let start = Instant::now();
        tracker.record_auth_failure("h", start);
        tracker.record_auth_failure("h", start + Duration::from_secs(1));
        assert!(tracker.check("h", start + Duration::from_secs(2)).is_ok());
        tracker.record_auth_failure("h", start + Duration::from_secs(2));
        let error = tracker
            .check("h", start + Duration::from_secs(3))
            .expect_err("cooling down");
        assert!(
            error.contains("paused") && error.contains("fail2ban"),
            "{error}"
        );
        assert!(tracker.check("h", start + Duration::from_secs(32)).is_ok());
        tracker.record_success("h");
        tracker.record_auth_failure("h", start + Duration::from_secs(100));
        tracker.record_auth_failure("h", start + Duration::from_secs(101));
        tracker.record_success("h");
        tracker.record_auth_failure("h", start + Duration::from_secs(102));
        assert!(tracker.check("h", start + Duration::from_secs(103)).is_ok());
        for _ in 0..3 {
            tracker.record_auth_failure("h", start + Duration::from_secs(170));
        }
        let later = start + Duration::from_secs(171);
        assert!(tracker.check("h", later).is_err());
    }
    #[test]
    fn auth_failure_classification_stays_narrow() {
        for message in [
            "Authentication failed",
            "Permission denied (publickey)",
            "Bad password",
            "Key rejected",
        ] {
            let error = SshConnectError::Permanent(message.to_string());
            assert!(AuthCooldownTracker::is_auth_failure(&error), "{message}");
        }
        for message in [
            "SSH host key is not pinned",
            "Unknown server key fingerprint",
            "connection refused",
            "timeout",
        ] {
            let error = SshConnectError::Permanent(message.to_string());
            assert!(!AuthCooldownTracker::is_auth_failure(&error), "{message}");
        }
        assert!(!AuthCooldownTracker::is_auth_failure(
            &SshConnectError::HostKeyRejected
        ));
        let cancelled = SshConnectError::Cancelled("auth cancelled".to_string());
        assert!(!AuthCooldownTracker::is_auth_failure(&cancelled));
        let network = SshConnectError::Network("auth timeout".to_string());
        assert!(!AuthCooldownTracker::is_auth_failure(&network));
    }
}
