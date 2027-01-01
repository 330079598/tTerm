use crate::core::blocking::run_blocking;
use crate::core::session::saved_hops::load_saved_hop_password;
use crate::profiles::connection::ssh_connection_options_for_profile;
use crate::profiles::types::SavedProfile;
use crate::ssh::context::ConnectionContext;
use crate::ssh::secret_store::types::SecretStoreState;
use crate::tunnel::credentials::CredentialRequest;
use crate::tunnel::credentials::StartOutcome;
use crate::tunnel::credentials::TunnelCredentials;
use crate::tunnel::credentials::apply_credentials;
use crate::tunnel::credentials::collect_requests;
use crate::tunnel::hub::SessionHub;
use crate::tunnel::hub::SshConnection;
use crate::tunnel::policy::TunnelConnectionPolicy;
use crate::tunnel::runtime::RunContext;
use crate::tunnel::runtime::reporter::TunnelReporter;
use crate::tunnel::runtime::run_tunnel;
use crate::tunnel::storage::{
    delete_tunnel as delete_tunnel_rule, load_tunnels, reset_tunnel_traffic, upsert_tunnel,
};
use crate::tunnel::types::TunnelRule;
use crate::{
    core::session::load_saved_ssh_password, core::session::normalize_connection,
    core::session::resolve_ssh_password,
};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tterm_platform::tray::Tray;

use crate::events::tunnel::{TunnelState, TunnelStatus, TunnelTraffic};
use tokio::sync::{Mutex, watch};
use tokio::task::JoinHandle;

/// Concrete dependencies shared by tunnel starts and reconnection tasks.
#[derive(Clone)]
pub struct TunnelContext {
    pub connection: ConnectionContext,
    pub secrets: SecretStoreState,
    pub tray: Arc<dyn Tray>,
    pub tray_state: Arc<crate::background::tray::TrayState>,
    pub manager: std::sync::Weak<TunnelManager>,
}

impl TunnelContext {
    fn refresh_tray(&self) {
        crate::background::tray::refresh_tunnels_with(&self.tray, &self.tray_state, &self.manager);
    }
}

const STOP_TIMEOUT: Duration = Duration::from_secs(5);

struct RunningTunnel {
    stop_tx: watch::Sender<bool>,
    task: JoinHandle<()>,
}

#[derive(Default)]
pub struct TunnelManager {
    running: Mutex<HashMap<String, RunningTunnel>>,
    reporters: std::sync::Mutex<HashMap<String, Arc<TunnelReporter>>>,
    /// The SSH connections tunnels share, one per host.
    hub: Arc<SessionHub<SshConnection>>,
    auto_started: AtomicBool,
}

impl TunnelManager {
    fn reporter_for(&self, context: &TunnelContext, id: &str) -> Arc<TunnelReporter> {
        self.reporters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(id.to_string())
            .or_insert_with(|| {
                TunnelReporter::new(
                    context.tray.clone(),
                    context.tray_state.clone(),
                    context.manager.clone(),
                    context.connection.events.clone(),
                    id.to_string(),
                )
            })
            .clone()
    }

    fn reporter(&self, id: &str) -> Option<Arc<TunnelReporter>> {
        self.reporters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .cloned()
    }

    /// `saved` is the rule's traffic in the database, used when the rule has
    /// not run since launch.
    fn status_of(&self, id: &str, saved: TunnelTraffic) -> TunnelStatus {
        self.reporter(id)
            .map(|reporter| reporter.snapshot())
            .unwrap_or_else(|| TunnelStatus::stopped(id, saved))
    }

    /// The live snapshot for every rule, in the order given. A rule that has
    /// not run since launch reports its saved lifetime totals.
    pub fn statuses_for(
        &self,
        rules: &[TunnelRule],
        saved: &HashMap<String, TunnelTraffic>,
    ) -> Vec<TunnelStatus> {
        rules
            .iter()
            .map(|rule| self.status_of(&rule.id, saved.get(&rule.id).copied().unwrap_or_default()))
            .collect()
    }

    /// Saves the traffic every tunnel carried since its last save. Called
    /// when the app exits, while tunnels may still be running.
    pub fn save_traffic(&self) {
        let reporters = self
            .reporters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect::<Vec<_>>();
        for reporter in reporters {
            reporter.save_traffic();
        }
    }

    /// Stops a rule that is being deleted and forgets its status.
    pub async fn discard(&self, id: &str) {
        self.stop(id).await;
        self.reporters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
    }

    /// Stops every running tunnel that connects through `profile_id`.
    pub async fn stop_for_profile(&self, profile_id: &str) {
        let ids = load_tunnels()
            .unwrap_or_default()
            .into_iter()
            .filter(|rule| rule.profile_id == profile_id)
            .map(|rule| rule.id)
            .collect::<Vec<_>>();
        for id in ids {
            self.stop(&id).await;
        }
    }

    fn is_running(&self, id: &str) -> bool {
        self.reporters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .is_some_and(|reporter| reporter.state().is_active())
    }

    /// The tunnel's state, `Stopped` when it has not run since launch.
    pub(crate) fn state_of(&self, id: &str) -> TunnelState {
        self.reporter(id)
            .map_or(TunnelState::Stopped, |reporter| reporter.state())
    }

    /// The live snapshot for one rule, when it has run in this process.
    pub(crate) fn live_status(&self, id: &str) -> Option<TunnelStatus> {
        self.reporter(id).map(|reporter| reporter.snapshot())
    }

    /// Whether a tunnel task for `id` is still alive.
    pub(crate) async fn has_active_task(&self, id: &str) -> bool {
        self.running
            .lock()
            .await
            .get(id)
            .is_some_and(|running| !running.task.is_finished())
    }

    /// Counts active forwarding rules for exit and restart confirmations.
    pub fn active_count(&self) -> usize {
        self.reporters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .filter(|reporter| reporter.state().is_active())
            .count()
    }

    pub async fn stop(&self, id: &str) {
        let running = self.running.lock().await.remove(id);
        let Some(running) = running else {
            return;
        };
        let _ = running.stop_tx.send(true);
        let mut task = running.task;
        if tokio::time::timeout(STOP_TIMEOUT, &mut task).await.is_err() {
            task.abort();
            if let Some(reporter) = self.reporter(id) {
                reporter.set_state(TunnelState::Stopped, None);
            }
        }
    }
}

fn find_profile(profile_id: &str) -> Result<SavedProfile, String> {
    let mut profile = crate::profiles::storage::find_profile(profile_id)?
        .ok_or_else(|| "The host for this tunnel no longer exists".to_string())?;
    crate::profiles::storage::normalize_profile(&mut profile);
    Ok(profile)
}

pub async fn list_tunnels_service() -> Result<Vec<TunnelRule>, String> {
    run_blocking(load_tunnels).await
}

/// Zeroes a tunnel's lifetime traffic and starts counting again from now.
pub async fn reset_tunnel_traffic_totals_service(
    id: String,
    manager: &TunnelManager,
) -> Result<(), String> {
    let reporter = manager.reporter(&id);
    run_blocking(move || match reporter {
        Some(reporter) => reporter.reset_traffic(),
        None => {
            let now = crate::ssh::store::now_unix_ms().max(0) as u64;
            crate::db::write(|transaction| reset_tunnel_traffic(transaction, &id, now))
        }
    })
    .await
}

pub async fn save_tunnel_service(
    context: &TunnelContext,
    tunnel: &mut TunnelRule,
) -> Result<TunnelRule, String> {
    tunnel.validate()?;
    let tunnel = tunnel.clone();
    let tunnel = run_blocking(move || {
        let profile = find_profile(&tunnel.profile_id)?;
        ssh_connection_options_for_profile(&profile)?;
        crate::db::write(|transaction| upsert_tunnel(transaction, &tunnel))?;
        Ok(tunnel)
    })
    .await?;
    context.refresh_tray();
    Ok(tunnel)
}

pub async fn delete_tunnel_service(
    context: &TunnelContext,
    id: String,
    manager: &TunnelManager,
) -> Result<(), String> {
    manager.discard(&id).await;
    crate::db::write(|transaction| delete_tunnel_rule(transaction, &id))?;
    context.refresh_tray();
    Ok(())
}

/// Input for one tunnel start, after the caller has decided its policy.
pub(crate) struct LaunchRequest<'a> {
    pub context: &'a TunnelContext,
    pub manager: &'a TunnelManager,
    pub id: &'a str,
    pub credentials: &'a TunnelCredentials,
    pub auto: bool,
    pub policy: TunnelConnectionPolicy,
}

/// How a launch request ended before the running task did its work.
pub(crate) enum LaunchOutcome {
    /// A new task was spawned for this rule.
    Spawned,
    /// The rule already has a live task; no second task was spawned.
    AlreadyActive,
    /// The user path needs secrets before it can connect.
    NeedsCredentials(Vec<CredentialRequest>),
}

fn map_policy_error(error: String, policy: TunnelConnectionPolicy) -> String {
    match policy {
        TunnelConnectionPolicy::User => error,
        TunnelConnectionPolicy::Mcp => crate::remote_exec::connect::map_plan_error(error),
    }
}

fn load_rule(all_rules: &[TunnelRule], id: &str) -> Result<TunnelRule, String> {
    all_rules
        .iter()
        .find(|rule| rule.id == id)
        .cloned()
        .ok_or_else(|| "Tunnel not found".to_string())
}

fn ensure_port_available(
    all_rules: &[TunnelRule],
    rule: &TunnelRule,
    manager: &TunnelManager,
) -> Result<(), String> {
    if let Some(rival) = all_rules.iter().find(|other| {
        other.id != rule.id && other.competes_for_port_with(rule) && manager.is_running(&other.id)
    }) {
        return Err(format!(
            "Port {} is already used by the running tunnel \"{}\". Stop it first.",
            rule.bind_port, rival.name
        ));
    }
    Ok(())
}

/// Launches a rule under an explicit connection policy without prompting.
pub(crate) async fn launch_rule(request: LaunchRequest<'_>) -> Result<LaunchOutcome, String> {
    let LaunchRequest {
        context,
        manager,
        id,
        credentials,
        auto,
        policy,
    } = request;
    let all_rules = load_tunnels()?;
    let rule = load_rule(&all_rules, id)?;
    if policy == TunnelConnectionPolicy::Mcp && manager.has_active_task(id).await {
        return Ok(LaunchOutcome::AlreadyActive);
    }
    // Two rules may share a port so long as only one runs at a time; say so
    // plainly instead of failing later with a bare "address in use".
    ensure_port_available(&all_rules, &rule, manager)?;

    let profile = find_profile(&rule.profile_id)?;
    let mut options = ssh_connection_options_for_profile(&profile)?;
    apply_credentials(&mut options, credentials);
    if policy == TunnelConnectionPolicy::Mcp {
        options.agent_forward = false;
        options.sftp_sudo = false;
    }
    let mut plan = normalize_connection(Some(options))?;
    if policy == TunnelConnectionPolicy::Mcp {
        // Normalization and secret loading must never turn either capability
        // back on for an MCP-started tunnel.
        plan.agent_forward = false;
        plan.sftp_sudo = false;
    }

    let requests = collect_requests(
        &mut plan,
        |plan| {
            load_saved_ssh_password(
                &context.secrets,
                plan.profile_id.as_deref(),
                Some(plan.profile_name.as_str()),
            )
        },
        |plan, jump| load_saved_hop_password(&context.secrets, plan, jump),
    )
    .map_err(|error| map_policy_error(error, policy))?;

    if policy == TunnelConnectionPolicy::Mcp {
        if !requests.is_empty() {
            // Resolve once more to report a locked vault instead of treating
            // it as a missing password.
            resolve_ssh_password(&context.secrets, &mut plan)
                .map_err(|error| map_policy_error(error, policy))?;
            return Err(crate::tunnel::mcp::MISSING_CREDENTIALS.to_string());
        }
        resolve_ssh_password(&context.secrets, &mut plan)
            .map_err(|error| map_policy_error(error, policy))?;
    } else if !requests.is_empty() {
        if auto {
            manager
                .reporter_for(context, id)
                .set_state(TunnelState::NeedsCredentials, None);
        }
        return Ok(LaunchOutcome::NeedsCredentials(requests));
    } else {
        // Persists entered passwords when the user asked to remember them.
        resolve_ssh_password(&context.secrets, &mut plan)?;
    }

    // Check and register under one lock so a double click cannot start two
    // tasks for the same rule.
    let mut running = manager.running.lock().await;
    if running
        .get(id)
        .is_some_and(|existing| !existing.task.is_finished())
    {
        return Ok(LaunchOutcome::AlreadyActive);
    }

    let reporter = manager.reporter_for(context, id);
    let (stop_tx, stop_rx) = watch::channel(false);
    let task = tokio::spawn(run_tunnel(
        RunContext {
            connection: context.connection.clone(),
            rule,
            plan,
            prompts: context.connection.prompts.clone(),
            reporter,
            hub: manager.hub.clone(),
            policy,
        },
        stop_rx,
    ));
    running.insert(id.to_string(), RunningTunnel { stop_tx, task });
    Ok(LaunchOutcome::Spawned)
}

/// Resolves a rule's connection, asking for missing secrets instead of
/// failing, and spawns its task. `auto` marks an unattended start: missing
/// secrets are recorded on the tunnel's status rather than prompted for.
pub async fn start_rule(
    context: &TunnelContext,
    manager: &TunnelManager,
    id: &str,
    credentials: &TunnelCredentials,
    auto: bool,
) -> Result<StartOutcome, String> {
    let outcome = launch_rule(LaunchRequest {
        context,
        manager,
        id,
        credentials,
        auto,
        policy: TunnelConnectionPolicy::User,
    })
    .await?;
    match outcome {
        LaunchOutcome::Spawned | LaunchOutcome::AlreadyActive => Ok(StartOutcome::Started),
        LaunchOutcome::NeedsCredentials(requests) => {
            Ok(StartOutcome::NeedsCredentials { requests })
        }
    }
}

/// Starts a rule with no one at the tunnels page to ask (on launch, or from
/// the tray menu): a missing secret or an error is left on its status for the
/// page to show. Returns whether the tunnel is starting.
pub(crate) async fn start_unattended(
    context: &TunnelContext,
    manager: &TunnelManager,
    id: &str,
) -> bool {
    let result = start_rule(context, manager, id, &TunnelCredentials::default(), true).await;
    match result {
        Ok(StartOutcome::Started) => true,
        Ok(StartOutcome::NeedsCredentials { .. }) => false,
        Err(message) => {
            manager
                .reporter_for(context, id)
                .set_state(TunnelState::Error, Some(message));
            false
        }
    }
}

/// Starts every rule flagged `auto_start`. Runs once per app launch so that
/// reloading the window does not revive tunnels the user stopped.
pub async fn auto_start_tunnels_service(
    context: &TunnelContext,
    manager: &TunnelManager,
) -> Result<(), String> {
    if manager.auto_started.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    for rule in load_tunnels()?.into_iter().filter(|rule| rule.auto_start) {
        start_unattended(context, manager, &rule.id).await;
    }
    Ok(())
}
