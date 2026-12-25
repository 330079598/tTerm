//! The Port Forwarding page's writes, through the core's tunnel services.
//!
//! Each call runs on the shared tokio runtime: the core services check the
//! profile, write the database and read the keychain, none of which may block
//! the GPUI thread that draws the window.

use std::sync::Arc;

use tterm_core::app_context;
use tterm_core::services::AppServices;
use tterm_core::tunnel::credentials::{StartOutcome, TunnelCredentials};
use tterm_core::tunnel::manager::{
    TunnelContext, auto_start_tunnels_service, delete_tunnel_service,
    reset_tunnel_traffic_totals_service, save_tunnel_service, start_rule,
};
use tterm_core::tunnel::types::TunnelRule;

/// Assembles the tunnel context from the services the window already holds.
pub fn build_tunnel_context(services: &Arc<AppServices>) -> TunnelContext {
    app_context::tunnel(services)
}

/// Saves a rule after the core checks its fields and its saved host.
pub async fn save_tunnel(
    services: &Arc<AppServices>,
    mut rule: TunnelRule,
) -> Result<TunnelRule, String> {
    dispatch(services, move |services| async move {
        let context = build_tunnel_context(&services);
        save_tunnel_service(&context, &mut rule).await
    })
    .await
}

/// Stops and removes a rule, together with its saved traffic.
pub async fn delete_tunnel(services: &Arc<AppServices>, id: String) -> Result<(), String> {
    dispatch(services, move |services| async move {
        let context = build_tunnel_context(&services);
        delete_tunnel_service(&context, id, &services.app.tunnels).await
    })
    .await
}

/// Starts a rule with the secrets the user entered.
///
/// The outcome says whether more secrets are needed, in which case the
/// credentials dialog opens again with only those fields.
pub async fn start_tunnel(
    services: &Arc<AppServices>,
    id: String,
    credentials: TunnelCredentials,
) -> Result<StartOutcome, String> {
    dispatch(services, move |services| async move {
        let context = build_tunnel_context(&services);
        start_rule(&context, &services.app.tunnels, &id, &credentials, false).await
    })
    .await
}

/// Stops a running rule and waits for its task to end.
pub async fn stop_tunnel(services: &Arc<AppServices>, id: String) -> Result<(), String> {
    dispatch(services, move |services| async move {
        services.app.tunnels.stop(&id).await;
        Ok(())
    })
    .await
}

/// Zeroes a rule's all-time traffic and starts counting again from now.
pub async fn reset_tunnel_traffic(services: &Arc<AppServices>, id: String) -> Result<(), String> {
    dispatch(services, move |services| async move {
        reset_tunnel_traffic_totals_service(id, &services.app.tunnels).await
    })
    .await
}

/// Starts every rule flagged `auto_start`; the core runs this once per launch.
pub async fn auto_start_tunnels(services: &Arc<AppServices>) -> Result<(), String> {
    dispatch(services, |services| async move {
        let context = build_tunnel_context(&services);
        auto_start_tunnels_service(&context, &services.app.tunnels).await
    })
    .await
}

/// Runs `work` on the shared runtime and reports a task that never finished.
async fn dispatch<T, F, Fut>(services: &Arc<AppServices>, work: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(Arc<AppServices>) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = Result<T, String>> + Send,
{
    let runtime = services.shared.runtime.clone();
    let services = Arc::clone(services);
    runtime
        .spawn(async move { work(services).await })
        .await
        .map_err(|error| format!("The tunnel task stopped: {error}"))?
}

#[cfg(test)]
mod tests;
