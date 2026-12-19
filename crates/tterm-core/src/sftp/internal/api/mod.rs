//! The SFTP commands' shared machinery: the `with_sftp!` macro, the
//! transfer parallelism and bandwidth budgets, and one module per command
//! group.

macro_rules! with_sftp {
    ($app:expr_2021, $tab_id:expr_2021, $plan:expr_2021, $prompts:expr_2021, $pool:expr_2021, $sftp:ident => $body:block) => {{
        let key = crate::sftp::internal::types::SftpConnectionKey::from_plan($tab_id, $plan)?;

        // Ensure connection exists
        crate::sftp::internal::connection::get_or_create_sftp_connection(
            $app,
            $tab_id,
            $plan,
            $prompts.clone(),
            $pool,
        )
        .await?;

        // Clone the session handle so long-running operations do not hold the pool lock.
        let sftp = {
            let pool_guard = $pool.read().await;
            let cached = pool_guard.get(&key).ok_or("Connection not found")?;
            cached.connection.sftp.clone()
        };

        let result: Result<_, String> = async {
            let $sftp = sftp.as_ref();
            $body
        }
        .await;

        // A failed request may mean a broken connection. One that still
        // answers stays pooled, so that an error the server answered, such as
        // a missing file, costs no reconnect, nor in sudo mode another
        // password prompt.
        if result.is_err() && !crate::sftp::internal::connection::session_answers(&sftp).await {
            let mut pool_guard = $pool.write().await;
            if let Some(cached) = pool_guard.remove(&key) {
                tokio::spawn(async move {
                    crate::sftp::internal::connection::close_sftp(cached.connection).await;
                });
            }
        }

        result
    }};
}

pub mod archive;
pub mod base;
pub mod conflict;
pub mod delete;
pub mod download;
pub mod edit;
pub mod external;
pub mod permissions;
pub mod search;
pub mod upload;

use crate::core::session::types::{PtyConnectionOptions, SessionPlan};
use crate::sftp::internal::connection::SftpContext;
use crate::sftp::internal::connection::ensure_ssh_plan;
use crate::sftp::internal::connection::evict_connection;
use crate::sftp::internal::connection::get_or_create_sftp_connection;
use crate::sftp::internal::connection::pooled_handles;
use crate::sftp::internal::transfer::DEFAULT_PARALLELISM;
use crate::sftp::internal::transfer::MAX_PARALLELISM;
use crate::sftp::internal::transfer::RemoteChannels;
use crate::sftp::internal::transfer::TransferDirection;
use crate::sftp::internal::transfer::rate_limit::RateLimiter;
use crate::sftp::internal::types::SftpConnectionKey;
use crate::sftp::internal::types::SftpConnectionPool;
use crate::sftp::internal::types::SftpHandles;
use crate::sftp::internal::types::TransferCancelMap;
use crate::ssh::secret_store::types::SecretStoreState;
use russh_sftp::client::SftpSession;
use std::future::Future;
use std::sync::PoisonError;
use std::sync::{Arc, LazyLock, RwLock};
use std::time::SystemTime;

/// Resolved parallelism cached against the config file's mtime: transfers
/// resolve this per file (directory batches), and re-reading + re-parsing the
/// config from disk each time shows up as per-file startup latency.
static PARALLELISM_CACHE: RwLock<Option<(Option<SystemTime>, usize)>> = RwLock::new(None);

/// Cache lookup for [`resolve_transfer_parallelism`]: a hit requires the
/// whole mtime token — including `None` ("config file absent") — to match,
/// so a machine running on default config still hits the cache instead of
/// stat-ing the disk on every transfer.
fn parallelism_cache_hit(
    cached: Option<(Option<SystemTime>, usize)>,
    mtime: Option<SystemTime>,
) -> Option<usize> {
    cached
        .filter(|(cached_mtime, _)| *cached_mtime == mtime)
        .map(|(_, value)| value)
}

/// Resolve the configured number of parallel SFTP channels (clamped safely).
pub fn resolve_transfer_parallelism() -> usize {
    let mtime = crate::config::paths::get_config_path()
        .ok()
        .map(|dir| dir.join("config.json"))
        .and_then(|path| std::fs::metadata(path).ok())
        .and_then(|metadata| metadata.modified().ok());
    if let Some(cached) = parallelism_cache_hit(
        *PARALLELISM_CACHE
            .read()
            .unwrap_or_else(PoisonError::into_inner),
        mtime,
    ) {
        return cached;
    }

    let parallelism = crate::config::load_config_file()
        .ok()
        .map(|config| config.sftp_transfer_parallelism as usize)
        .unwrap_or(DEFAULT_PARALLELISM)
        .clamp(1, MAX_PARALLELISM);

    if let Ok(mut cache) = PARALLELISM_CACHE.write() {
        *cache = Some((mtime, parallelism));
    }
    parallelism
}

/// Process-wide bandwidth budgets, one per direction: every transfer of a
/// direction draws from the same limiter, so the configured limit caps the
/// sum of all concurrent transfers rather than each of them.
static UPLOAD_LIMITER: LazyLock<Arc<RateLimiter>> = LazyLock::new(|| Arc::new(RateLimiter::new(0)));
static DOWNLOAD_LIMITER: LazyLock<Arc<RateLimiter>> =
    LazyLock::new(|| Arc::new(RateLimiter::new(0)));

pub fn transfer_rate_limiter(direction: TransferDirection) -> Arc<RateLimiter> {
    match direction {
        TransferDirection::Upload => UPLOAD_LIMITER.clone(),
        TransferDirection::Download => DOWNLOAD_LIMITER.clone(),
    }
}

/// Process-wide file-level transfer scheduler, limiting concurrent file
/// transfers while supporting task prioritization and direction preference.
static TRANSFER_SCHEDULER: LazyLock<
    Arc<crate::sftp::internal::transfer::scheduler::TransferScheduler>,
> = LazyLock::new(|| {
    Arc::new(
        crate::sftp::internal::transfer::scheduler::TransferScheduler::new(
            crate::sftp::internal::transfer::scheduler::DEFAULT_MAX_CONCURRENT_TRANSFERS,
        ),
    )
});

/// Shared file-level transfer scheduler for SFTP uploads and downloads.
pub fn transfer_scheduler() -> Arc<crate::sftp::internal::transfer::scheduler::TransferScheduler> {
    TRANSFER_SCHEDULER.clone()
}

/// Whether `tab_id` can start another SFTP transfer right now, so the
/// interface can reflect the scheduler's remaining capacity.
pub fn transfer_has_free_slot(tab_id: &str) -> bool {
    transfer_scheduler().has_free_slot(tab_id)
}

/// Applies the configured SFTP bandwidth limits (KiB/s, 0 = unlimited) and
/// per-tab scheduler settings (concurrent files, channel budget, direction
/// preference). Takes effect immediately, waking the queued transfers the new
/// settings allow.
pub fn apply_bandwidth_limits(config: &crate::config::AppConfig) {
    UPLOAD_LIMITER.set_rate(u64::from(config.sftp_upload_limit_kib) * 1024);
    DOWNLOAD_LIMITER.set_rate(u64::from(config.sftp_download_limit_kib) * 1024);
    // One atomic update: waking the queue per field would start work against a
    // half-applied configuration and then have to hold it back again.
    transfer_scheduler().apply_settings(
        config.sftp_max_concurrent_transfers as usize,
        config.sftp_transfer_parallelism as usize,
        crate::sftp::view::transfer::TransferDirectionPreference::from_config_str(
            &config.sftp_transfer_direction_preference,
        ),
    );
}

/// What a command that works on the tab's host needs to reach it.
pub struct SftpHost<'a> {
    pub app: &'a SftpContext,
    pub tab_id: &'a str,
    pub connection: Option<PtyConnectionOptions>,
    pub prompts: std::sync::Arc<crate::prompts::PromptBroker>,
    pub secret_state: &'a SecretStoreState,
    pub pool: &'a SftpConnectionPool,
}

impl SftpHost<'_> {
    /// The tab's pooled SFTP session, the SSH connection under it and the
    /// launcher for its command channels.
    pub async fn handles(self) -> Result<SftpHandles, String> {
        let plan = ensure_ssh_plan(self.secret_state, self.connection)?;
        pooled_handles(self.app, self.tab_id, &plan, self.prompts, self.pool).await
    }
}

/// Runs `work` as the operation `operation_id`, which the cancel map can stop
/// from the moment the command starts, connecting included.
pub async fn with_cancel<F, Fut, T>(
    cancel_map: &TransferCancelMap,
    operation_id: &str,
    work: F,
) -> T
where
    F: FnOnce(tokio::sync::watch::Receiver<bool>) -> Fut,
    Fut: Future<Output = T>,
{
    let (sender, receiver) = tokio::sync::watch::channel(false);
    cancel_map
        .write()
        .await
        .insert(operation_id.to_string(), sender);
    let result = work(receiver).await;
    cancel_map.write().await.remove(operation_id);
    result
}

/// Ensure a pooled connection exists, then open `parallelism` SFTP channels
/// over that single SSH connection. Returns the high-level control session and
/// the raw parallel channels.
pub async fn prepare_transfer(
    app: &SftpContext,
    tab_id: &str,
    plan: &SessionPlan,
    prompts: std::sync::Arc<crate::prompts::PromptBroker>,
    pool: &SftpConnectionPool,
) -> Result<(Arc<SftpSession>, RemoteChannels), String> {
    prepare_transfer_with_parallelism(
        app,
        tab_id,
        plan,
        prompts,
        pool,
        resolve_transfer_parallelism(),
    )
    .await
}

/// Same as [`prepare_transfer`] with an explicit channel budget allocated by
/// [`transfer_scheduler`].
pub async fn prepare_transfer_with_parallelism(
    app: &SftpContext,
    tab_id: &str,
    plan: &SessionPlan,
    prompts: std::sync::Arc<crate::prompts::PromptBroker>,
    pool: &SftpConnectionPool,
    parallelism: usize,
) -> Result<(Arc<SftpSession>, RemoteChannels), String> {
    let key = SftpConnectionKey::from_plan(tab_id, plan)?;

    get_or_create_sftp_connection(app, tab_id, plan, prompts, pool).await?;

    let parallelism = parallelism.clamp(1, MAX_PARALLELISM);

    // Clone the pooled handles out from under the pool read lock. Channel
    // setup is network I/O (one or more SSH round trips per channel); doing
    // it while holding the lock would block pool writers — and, because the
    // tokio RwLock is write-preferring, every subsequent reader queued behind
    // them — for the whole setup on a slow link.
    let (sftp, ssh, launcher) = {
        let pool_guard = pool.read().await;
        let cached = pool_guard.get(&key).ok_or("Connection not found")?;
        (
            cached.connection.sftp.clone(),
            cached.connection.ssh.clone(),
            cached.connection.launcher.clone(),
        )
    };

    // Open every channel concurrently: sequentially they cost one (or more)
    // round trips each, which is the bulk of the "first transfer feels slow"
    // wait on high-latency links.
    let mut open_tasks = tokio::task::JoinSet::new();
    for _ in 0..parallelism {
        let ssh = ssh.clone();
        let launcher = launcher.clone();
        open_tasks.spawn(async move { launcher.open_raw_session(ssh.as_ref()).await });
    }

    let mut sessions = Vec::with_capacity(parallelism);
    let mut limits = None;
    let mut open_error = None;
    // Drain every spawned open even when one fails: the requests are already
    // in flight, so aborting them would leak half-opened channels on the
    // connection — and every channel that did open is still usable.
    while let Some(result) = open_tasks.join_next().await {
        match result {
            Ok(Ok((session, negotiated))) => {
                if limits.is_none() {
                    limits = negotiated;
                }
                sessions.push(session);
            }
            Ok(Err(error)) => {
                if open_error.is_none() {
                    open_error = Some(error);
                }
            }
            Err(join_error) => {
                if open_error.is_none() {
                    open_error = Some(format!("SFTP channel open failed: {join_error}"));
                }
            }
        }
    }

    if let Some(error) = open_error
        && sessions.is_empty()
    {
        // Every channel failed. Only evict the pooled connection when
        // the transport itself is gone: a live connection that merely
        // refuses new channels (e.g. a tight MaxSessions limit) must
        // stay — the terminal and other SFTP work on this tab run over
        // it, and evicting would tear them all down.
        if ssh.is_closed() {
            evict_connection(pool, &key).await;
        }
        return Err(error);
    }

    // Elastic degradation: with at least one channel open, run the transfer
    // with as many lanes as we actually got instead of failing the transfer
    // over a rejected extra channel.
    let mut channels = RemoteChannels::new(sessions, limits);
    channels.server = Some(Arc::new(
        crate::sftp::internal::transfer::owner::Server::from_plan(plan)?,
    ));
    Ok((sftp, channels))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallelism_cache_hits_when_config_file_is_absent() {
        assert_eq!(parallelism_cache_hit(None, None), None);
        assert_eq!(
            parallelism_cache_hit(Some((None, 4)), None),
            Some(4),
            "a missing config.json must still hit the cache"
        );
        // A config file created after the cache was populated invalidates it.
        assert_eq!(
            parallelism_cache_hit(Some((None, 4)), Some(SystemTime::UNIX_EPOCH)),
            None
        );
    }

    #[test]
    fn parallelism_cache_matches_mtime_token() {
        let mtime = Some(SystemTime::UNIX_EPOCH);
        assert_eq!(parallelism_cache_hit(Some((mtime, 6)), mtime), Some(6));
        assert_eq!(
            parallelism_cache_hit(Some((Some(SystemTime::now()), 6)), mtime),
            None
        );
    }
}
