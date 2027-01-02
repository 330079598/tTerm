//! One bounded FIFO shared by the application's monitor views. Nothing
//! on the sampling path waits for SQLite, a busy worker or another tab.
use super::recording::{Defaults, Mode, Preferences};
use super::store::{self, Batch};
use super::{Change, DAY, Page, Sample};
use crate::core::blocking::run_blocking;
use crate::db::Database;
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{Duration, MissedTickBehavior};

enum Message {
    Sample(Arc<str>, Sample, bool),
    Defaults(Defaults, oneshot::Sender<Result<(), String>>),
    Query {
        key: Arc<str>,
        start: i64,
        end: i64,
        change: Change,
        reply: oneshot::Sender<Result<Page, String>>,
    },
    Flush(oneshot::Sender<Result<(), String>>),
}

/// A cheap handle to the shared recorder.
#[derive(Clone)]
pub struct Recorder(
    mpsc::Sender<Message>,
    watch::Receiver<Option<Arc<Preferences>>>,
);

impl Recorder {
    /// Starts one task on the application runtime, independent of tab lifetimes.
    pub fn start(runtime: &tokio::runtime::Handle, db: &'static Database) -> Self {
        let (tx, rx) = mpsc::channel(1024);
        let (updates, settings) = watch::channel(None);
        runtime.spawn(run(db, rx, updates));
        Self(tx, settings)
    }

    /// Changes are published after commit, including overrides saved in another tab.
    pub fn subscribe(&self) -> watch::Receiver<Option<Arc<Preferences>>> {
        self.1.clone()
    }

    /// Serialize defaults with samples so old readings keep their original policy.
    pub async fn set_defaults(&self, next: Defaults) -> Result<(), String> {
        let (tx, rx) = oneshot::channel();
        self.0
            .send(Message::Defaults(next, tx))
            .await
            .map_err(|_| stopped())?;
        rx.await.map_err(|_| stopped())?
    }

    /// Late background samples must not enter a foreground-only series.
    pub fn record_background(&self, key: &Arc<str>, sample: Sample) -> bool {
        self.0
            .try_send(Message::Sample(key.clone(), sample, true))
            .is_ok()
    }

    /// Returns false on overload. Never apply queue backpressure to terminal input.
    pub fn record(&self, key: &Arc<str>, sample: Sample) -> bool {
        self.0
            .try_send(Message::Sample(key.clone(), sample, false))
            .is_ok()
    }

    /// Applies a settings change, if any, before returning the selected range.
    pub async fn query(
        &self,
        key: Arc<str>,
        start: i64,
        end: i64,
        change: Change,
    ) -> Result<Page, String> {
        if start >= end || end.saturating_sub(start) > 30 * DAY + 60 {
            return Err("Choose a time range up to 30 days".into());
        }
        let (reply, rx) = oneshot::channel();
        self.0
            .send(Message::Query {
                key,
                start,
                end,
                change,
                reply,
            })
            .await
            .map_err(|_| stopped())?;
        rx.await.map_err(|_| stopped())?
    }

    /// Drains earlier messages and commits outstanding samples on normal quit.
    pub async fn flush(&self) -> Result<(), String> {
        let (tx, rx) = oneshot::channel();
        self.0
            .send(Message::Flush(tx))
            .await
            .map_err(|_| stopped())?;
        rx.await.map_err(|_| stopped())?
    }
}

fn stopped() -> String {
    "Monitor history worker is unavailable".to_owned()
}

struct Worker {
    db: &'static Database,
    reader: Option<Arc<Database>>,
    pending: Batch,
    settings: watch::Sender<Option<Arc<Preferences>>>,
    save_error: Option<String>,
}

impl Worker {
    async fn new(db: &'static Database, settings: watch::Sender<Option<Arc<Preferences>>>) -> Self {
        let reader = run_blocking(move || db.open_reader())
            .await
            .unwrap_or_else(|e| {
                eprintln!("Monitor history will use the shared database: {e}");
                None
            })
            .map(Arc::new);
        let conn = reader.clone();
        match run_blocking(move || store::load(conn.as_deref().unwrap_or(db))).await {
            Ok(prefs) => settings.send_replace(Some(Arc::new(prefs))),
            Err(error) => {
                eprintln!("Cannot load monitor preferences: {error}");
                None
            }
        };
        Self {
            db,
            reader,
            settings,
            pending: Batch::new(),
            save_error: None,
        }
    }

    async fn set_defaults(&mut self, next: Defaults) -> Result<(), String> {
        self.flush(None).await?;
        let db = self.db;
        let prefs =
            run_blocking(move || store::set_defaults(db, next, chrono::Utc::now().timestamp()))
                .await?;
        self.settings.send_replace(Some(Arc::new(prefs)));
        Ok(())
    }

    fn sample(&mut self, id: Arc<str>, s: Sample, background: bool) {
        let mode = self
            .settings
            .borrow()
            .as_ref()
            .map(|prefs| prefs.policy(&id).effective_mode())
            .unwrap_or_default();
        if mode == Mode::Live || (background && mode != Mode::Continuous) {
            return;
        }
        let key = (id, s.stamp.div_euclid(60) * 60);
        if self.pending.len() >= 2048 && !self.pending.contains_key(&key) {
            // Evict by time, not lexical server name, during prolonged disk failure.
            if let Some(oldest) = self.pending.keys().min_by_key(|(_, stamp)| *stamp).cloned() {
                self.pending.remove(&oldest);
            }
        }
        s.add(self.pending.entry(key).or_default());
    }

    /// Bound write lock duration after a long stall. Remove only committed
    /// chunks, otherwise retrying an interrupted flush doubles their counts.
    async fn flush(&mut self, server: Option<&Arc<str>>) -> Result<(), String> {
        let db = self.db;
        while !self.pending.is_empty() {
            let batch: Batch = self
                .pending
                .iter()
                .filter(|((key, _), _)| server.is_none_or(|id| id == key))
                .take(64)
                .map(|(k, v)| (k.clone(), *v))
                .collect();
            if batch.is_empty() {
                break;
            }
            let saved = run_blocking(move || {
                store::flush(db, &batch, chrono::Utc::now().timestamp())?;
                Ok(batch)
            })
            .await?;
            for key in saved.keys() {
                self.pending.remove(key);
            }
        }
        if self.pending.is_empty() {
            self.save_error = None;
        }
        Ok(())
    }

    async fn query(
        &mut self,
        key: Arc<str>,
        start: i64,
        end: i64,
        change: Change,
    ) -> Result<Page, String> {
        let db = self.db;
        let now = chrono::Utc::now().timestamp();
        if !matches!(change, Change::Read) {
            if !matches!(change, Change::Clear) {
                // Only this server's earlier samples need to follow its old policy.
                self.flush(Some(&key)).await?;
            }
            let server = key.clone();
            let prefs = run_blocking(move || store::change(db, &server, change, now)).await?;
            if matches!(change, Change::Clear) {
                self.pending.retain(|(k, _), _| k != &key);
            } else {
                self.settings.send_replace(Some(Arc::new(prefs)));
            }
        }
        let batch: Batch = self
            .pending
            .iter()
            .filter(|((k, _), _)| k == &key)
            .map(|(k, v)| (k.clone(), *v))
            .collect();
        let warning = if batch.is_empty() {
            None
        } else {
            self.save_error.clone()
        };
        let reader = self.reader.clone();
        let mut page = run_blocking(move || {
            store::page(
                reader.as_deref().unwrap_or(db),
                &key,
                start,
                end,
                now,
                &batch,
            )
        })
        .await?;
        page.warning = page.warning.or(warning);
        Ok(page)
    }

    async fn maintain(&self) -> Result<bool, String> {
        let db = self.db;
        let reader = self.reader.clone();
        run_blocking(move || {
            let now = chrono::Utc::now().timestamp();
            if !store::has_due(reader.as_deref().unwrap_or(db), now)? {
                return Ok(false);
            }
            store::maintain(db, now)
        })
        .await
    }
}

async fn run(
    db: &'static Database,
    mut rx: mpsc::Receiver<Message>,
    settings: watch::Sender<Option<Arc<Preferences>>>,
) {
    let mut changes = db.subscribe_monitor_settings();
    let mut worker = Worker::new(db, settings).await;
    // Align writes with the UTC buckets to avoid rewriting the same minute twice.
    let delay = 60_000 - chrono::Utc::now().timestamp_millis().rem_euclid(60_000);
    let mut tick = tokio::time::interval_at(
        tokio::time::Instant::now() + Duration::from_millis(delay as u64),
        Duration::from_secs(60),
    );
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut maintenance = tokio::time::Instant::now();
    loop {
        let message = tokio::select! {
            _ = changes.changed() => {
                match run_blocking(move ||store::load(db)).await {
                    Ok(prefs) => {
                        worker.settings.send_replace(Some(Arc::new(prefs)));
                    }
                    Err(error) => eprintln!("Cannot refresh synced monitor preferences: {error}"),
                }
                continue;
            }
            _ = tick.tick() => {
                if let Err(error) = worker.flush(None).await {
                    worker.save_error=Some(error);
                }
                continue;
            }
            _ = tokio::time::sleep_until(maintenance) => {
                // Service queued reads and samples between catch-up transactions.
                let more=worker.maintain().await.unwrap_or_else(|e| {
                    eprintln!("Monitor history maintenance failed: {e}");
                    false
                });
                maintenance=tokio::time::Instant::now()+if more {Duration::from_millis(100)} else {Duration::from_secs(60)};
                continue;
            }
            message = rx.recv() => message,
        };
        match message {
            Some(Message::Sample(id, s, bg)) => worker.sample(id, s, bg),
            Some(Message::Defaults(next, reply)) => {
                let _ = reply.send(worker.set_defaults(next).await);
            }
            Some(Message::Flush(reply)) => {
                let _ = reply.send(worker.flush(None).await);
            }
            Some(Message::Query {
                key,
                start,
                end,
                change,
                reply,
            }) => {
                // Rapid range changes can cancel obsolete reads, never user actions.
                if !reply.is_closed() || !matches!(change, Change::Read) {
                    let _ = reply.send(worker.query(key, start, end, change).await);
                }
            }
            None => {
                let _ = worker.flush(None).await;
                break;
            }
        }
    }
}
