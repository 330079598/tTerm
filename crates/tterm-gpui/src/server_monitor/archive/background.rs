//! Hidden tabs use a separate, low-frequency loop with no chart updates.
use super::{Mode, Recording, ServerMonitorView, Service};
use gpui_kit::{Context, Task};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;
use tterm_core::monitor::archive::recording::Counters;
use tterm_core::monitor::diagnostics::Details;

/// Foreground SSH requests never take one of these permits.
pub(super) struct Pool {
    limit: Arc<Semaphore>,
    hosts: RefCell<HashMap<Arc<str>, Weak<Host>>>,
    ticket: Cell<u64>,
}

impl Default for Pool {
    fn default() -> Self {
        Self {
            limit: Arc::new(Semaphore::new(2)),
            hosts: Default::default(),
            ticket: Cell::new(0),
        }
    }
}

#[derive(Default)]
struct Host {
    visible: Cell<usize>,
    owner: RefCell<Weak<()>>,
}

impl Pool {
    fn host(&self, key: Arc<str>) -> Rc<Host> {
        let mut hosts = self.hosts.borrow_mut();
        if let Some(host) = hosts.get(&key).and_then(Weak::upgrade) {
            return host;
        }
        hosts.retain(|_, host| host.strong_count() != 0);
        let host = Rc::new(Host::default());
        hosts.insert(key, Rc::downgrade(&host));
        host
    }

    // Spread starts across the first interval even when restoring many tabs together.
    fn stagger(&self, seconds: u16) -> Duration {
        let ticket = self.ticket.get();
        self.ticket.set(ticket.wrapping_add(1));
        Duration::from_millis(1000 + ticket.wrapping_mul(7919) % (u64::from(seconds) * 1000 - 1000))
    }
}

impl Host {
    fn claim(&self, token: &Rc<()>) -> bool {
        if self.visible.get() != 0 {
            return false;
        }
        let mut current = self.owner.borrow_mut();
        if let Some(owner) = current.upgrade() {
            return Rc::ptr_eq(&owner, token);
        }
        *current = Rc::downgrade(token);
        true
    }
}

#[derive(Default)]
pub(in crate::server_monitor) struct Sampling {
    foreground: Option<Rc<Host>>,
    background: Option<(u16, Task<()>)>,
}

impl Drop for Sampling {
    fn drop(&mut self) {
        if let Some(host) = &self.foreground {
            host.visible.set(host.visible.get().saturating_sub(1));
        }
    }
}

impl ServerMonitorView {
    /// Re-evaluate on visibility, connection and policy changes. Dropping a
    /// task also cancels a queued permit or an in-flight SSH request.
    pub(in crate::server_monitor) fn sync_recording(&mut self, cx: &mut Context<Self>) {
        let sampling = &mut self.archive.sampling;
        let (Some(service), Some(key), Some(settings)) = (
            cx.try_global::<Service>(),
            self.archive.key.clone(),
            cx.try_global::<Recording>(),
        ) else {
            *sampling = Sampling::default();
            return;
        };
        let policy = settings.0.policy(&key);
        if !self.visible
            || !self.connected
            || self.state.paused
            || self.state.unsupported
            || policy.effective_mode() != Mode::Continuous
        {
            *sampling = Sampling::default();
            return;
        }
        let seconds = policy.defaults.seconds;
        if self.active {
            if sampling.foreground.is_none() {
                *sampling = Sampling::default();
                let host = service.pool.host(key);
                host.visible.set(host.visible.get() + 1);
                sampling.foreground = Some(host);
            }
            return;
        }
        if sampling
            .background
            .as_ref()
            .is_some_and(|(s, _)| *s == seconds)
        {
            return;
        }
        *sampling = Sampling::default();
        let host = service.pool.host(key.clone());
        let permits = service.pool.limit.clone();
        let recorder = service.recorder.clone();
        let mut counters = self
            .state
            .snapshot
            .as_ref()
            .zip(self.state.last_sample_at)
            .filter(|_| !self.state.gap && !self.state.stale)
            .map(|(s, at)| Counters::from_visible(s, at))
            .unwrap_or_default();
        let mut delay = service.pool.stagger(seconds);
        let interval = Duration::from_secs(u64::from(seconds));
        let backend = self.backend.clone();
        let target = self.target.clone();
        self.session_open = true;
        let task = cx.spawn(async move |view, cx| {
            let token = Rc::new(());
            let mut failures = 0;
            loop {
                cx.background_executor().timer(delay).await;
                delay = interval;
                if !host.claim(&token) {
                    counters = Counters::default();
                    continue;
                }
                let Ok(permit) = permits.acquire().await else {
                    break;
                };
                if !host.claim(&token) {
                    continue;
                }
                let details = Details {
                    io: true,
                    ..Default::default()
                };
                let result = backend.get_snapshot(&target, details).await;
                drop(permit);
                if !host.claim(&token) {
                    counters = Counters::default();
                    continue;
                }
                match result {
                    Ok(snapshot) if snapshot.supported => {
                        failures = 0;
                        let sample = counters.sample(snapshot, Instant::now(), interval);
                        if !recorder.record_background(&key, sample) {
                            let _ = view.update(cx, |v, _| v.archive.dropped = true);
                        }
                    }
                    Ok(_) => break,
                    Err(_) => {
                        failures = (failures + 1).min(5);
                        counters = Counters::default();
                        delay = (interval * (1u32 << failures)).min(Duration::from_secs(300));
                    }
                }
            }
        });
        sampling.background = Some((seconds, task));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thirty_restored_tabs_spread_their_work_and_share_two_background_slots() {
        let pool = Pool::default();
        let starts: std::collections::BTreeSet<_> = (0..30).map(|_| pool.stagger(30)).collect();
        assert_eq!(starts.len(), 30);
        assert!(starts.last().unwrap() < &Duration::from_secs(30));
        let a = pool.limit.try_acquire().unwrap();
        let _b = pool.limit.try_acquire().unwrap();
        assert!(pool.limit.try_acquire().is_err());
        drop(a);
        assert!(pool.limit.try_acquire().is_ok());
    }
}
