//! The page's writes against the shared test database.
//!
//! Every test uses ids of its own: the database is shared by the whole test
//! binary, so a test may only assert about the tunnels it saved itself.

use std::future::Future;
use std::sync::Arc;

use tterm_core::profiles::storage::upsert_profile;
use tterm_core::profiles::types::SavedProfile;
use tterm_core::tunnel::credentials::{CredentialKind, StartOutcome, TunnelCredentials};
use tterm_core::tunnel::manager::list_tunnels_service;
use tterm_core::tunnel::storage::{add_tunnel_traffic, tunnel_traffic};
use tterm_core::tunnel::types::{TunnelKind, TunnelRule};

use super::{
    auto_start_tunnels, delete_tunnel, reset_tunnel_traffic, save_tunnel, start_tunnel, stop_tunnel,
};
use crate::app::runtime::{GpuiRuntime, test_runtime};
use crate::app::window::connections::saved_connections_tests::ensure_storage;

/// Runs a future to completion, waiting for the shared runtime's workers.
fn block_on<T>(future: impl Future<Output = T>) -> T {
    let mut future = std::pin::pin!(future);
    let waker = std::task::Waker::noop();
    let mut context = std::task::Context::from_waker(waker);
    loop {
        match future.as_mut().poll(&mut context) {
            std::task::Poll::Ready(value) => return value,
            std::task::Poll::Pending => std::thread::yield_now(),
        }
    }
}

/// Stores a password-auth SSH profile the tunnel rules can point at.
fn seed_profile(id: &str) {
    ensure_storage();
    let profile: SavedProfile = serde_json::from_value(serde_json::json!({
        "id": id,
        "name": id,
        "connection_type": "ssh",
        "host": "127.0.0.1",
        "port": 22,
        "username": "deploy",
        "auth_method": "password",
    }))
    .expect("the seeded profile deserializes");
    tterm_core::db::write(|transaction| upsert_profile(transaction, &profile))
        .expect("the seeded profile is stored");
}

fn rule(id: &str, profile_id: &str) -> TunnelRule {
    TunnelRule {
        id: id.to_string(),
        name: id.to_string(),
        profile_id: profile_id.to_string(),
        kind: TunnelKind::Local,
        bind_host: "127.0.0.1".to_string(),
        bind_port: 5432,
        dest_host: "db.internal".to_string(),
        dest_port: 5432,
        auto_start: false,
    }
}

/// The saved rules, read through the service the page polls with.
fn saved_rules(runtime: &GpuiRuntime) -> Vec<TunnelRule> {
    let task = runtime
        .services
        .shared
        .runtime
        .spawn(list_tunnels_service());
    block_on(task)
        .expect("the list task finishes")
        .expect("the saved rules load")
}

fn find(runtime: &GpuiRuntime, id: &str) -> Option<TunnelRule> {
    saved_rules(runtime).into_iter().find(|rule| rule.id == id)
}

fn traffic(id: &str) -> tterm_core::events::tunnel::TunnelTraffic {
    tterm_core::db::read(|connection| tunnel_traffic(connection, id))
        .expect("the saved traffic loads")
}

#[test]
fn saving_a_rule_stores_it_and_deleting_it_removes_it() {
    let runtime = test_runtime();
    seed_profile("tunnel-actions-save-profile");
    let services = Arc::clone(&runtime.services);
    let mut draft = rule("tunnel-actions-save-tunnel", "tunnel-actions-save-profile");
    draft.name = "  Database  ".to_string();

    let stored = block_on(save_tunnel(&services, draft)).expect("the rule saves");
    assert_eq!(stored.name, "Database", "the core trims the saved name");
    let listed = find(&runtime, "tunnel-actions-save-tunnel").expect("the rule is listed");
    assert_eq!(listed.bind_port, 5432);
    assert_eq!(listed.dest_host, "db.internal");

    block_on(delete_tunnel(
        &services,
        "tunnel-actions-save-tunnel".to_string(),
    ))
    .expect("the rule deletes");
    assert!(
        find(&runtime, "tunnel-actions-save-tunnel").is_none(),
        "a deleted rule is gone from the list"
    );
}

#[test]
fn a_rule_without_its_saved_host_is_refused() {
    let runtime = test_runtime();
    ensure_storage();
    let services = Arc::clone(&runtime.services);

    let error = block_on(save_tunnel(
        &services,
        rule(
            "tunnel-actions-missing-tunnel",
            "tunnel-actions-no-such-profile",
        ),
    ))
    .expect_err("the saved host is checked");
    assert!(
        error.contains("no longer exists"),
        "the error names the missing host: {error}"
    );
}

#[test]
fn resetting_the_traffic_zeroes_a_saved_tunnel() {
    let runtime = test_runtime();
    seed_profile("tunnel-actions-reset-profile");
    let services = Arc::clone(&runtime.services);
    block_on(save_tunnel(
        &services,
        rule(
            "tunnel-actions-reset-tunnel",
            "tunnel-actions-reset-profile",
        ),
    ))
    .expect("the rule saves");

    tterm_core::db::write(|transaction| {
        add_tunnel_traffic(
            transaction,
            "tunnel-actions-reset-tunnel",
            (10, 20, 3),
            1_000,
        )
    })
    .expect("the traffic is stored");
    let counted = traffic("tunnel-actions-reset-tunnel");
    assert_eq!((counted.bytes_up, counted.connections), (10, 3));

    block_on(reset_tunnel_traffic(
        &services,
        "tunnel-actions-reset-tunnel".to_string(),
    ))
    .expect("the totals reset");
    let reset = traffic("tunnel-actions-reset-tunnel");
    assert_eq!(
        (reset.bytes_up, reset.bytes_down, reset.connections),
        (0, 0, 0)
    );
    assert!(
        reset.since.is_some_and(|since| since > 1_000),
        "the count restarts now, not at the old start"
    );

    block_on(delete_tunnel(
        &services,
        "tunnel-actions-reset-tunnel".to_string(),
    ))
    .expect("the rule deletes");
}

#[test]
fn starting_a_rule_without_a_saved_password_asks_for_it() {
    let runtime = test_runtime();
    seed_profile("tunnel-actions-start-profile");
    let services = Arc::clone(&runtime.services);
    block_on(save_tunnel(
        &services,
        rule(
            "tunnel-actions-start-tunnel",
            "tunnel-actions-start-profile",
        ),
    ))
    .expect("the rule saves");

    let outcome = block_on(start_tunnel(
        &services,
        "tunnel-actions-start-tunnel".to_string(),
        TunnelCredentials::default(),
    ))
    .expect("the start is offered");

    match outcome {
        StartOutcome::NeedsCredentials { requests } => {
            assert_eq!(requests.len(), 1, "only the password is missing");
            assert_eq!(requests[0].kind, CredentialKind::Password);
            assert_eq!(requests[0].hop, None);
            assert_eq!(requests[0].label, "deploy@127.0.0.1:22");
            assert!(!requests[0].incorrect);
        }
        StartOutcome::Started => panic!("a password-auth host cannot start unprompted"),
    }

    block_on(delete_tunnel(
        &services,
        "tunnel-actions-start-tunnel".to_string(),
    ))
    .expect("the rule deletes");
}

#[test]
fn stopping_a_tunnel_that_never_ran_does_nothing() {
    let runtime = test_runtime();
    let services = Arc::clone(&runtime.services);

    block_on(stop_tunnel(
        &services,
        "tunnel-actions-never-started".to_string(),
    ))
    .expect("stopping an idle tunnel is not an error");
}

#[test]
fn auto_start_starts_nothing_a_second_time() {
    let runtime = test_runtime();
    seed_profile("tunnel-actions-auto-profile");
    let services = Arc::clone(&runtime.services);

    // The first call runs once per launch; the second is the no-op a rebuilt
    // window makes, so a tunnel the user stopped does not come back.
    block_on(auto_start_tunnels(&services)).expect("the first auto-start runs");
    block_on(auto_start_tunnels(&services)).expect("the second auto-start is a no-op");
}
