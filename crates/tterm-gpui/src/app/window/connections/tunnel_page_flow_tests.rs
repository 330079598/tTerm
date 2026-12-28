//! The interactive Port Forwarding page: creating, editing and running rules.
//!
//! Every test seeds its own profile and tunnel ids in the shared test database,
//! so a parallel test's rows may be on the page but only this test's rows are
//! asserted about. The page reads the real core services and the real database;
//! nothing here touches the application's own data directory.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, MouseButton, TestAppContext, VisualTestContext};
use tterm_core::config::AppConfig;
use tterm_core::events::tunnel::{TunnelState, TunnelStatus};
use tterm_core::profiles::storage::upsert_profile;
use tterm_core::profiles::types::SavedProfile;
use tterm_core::tunnel::storage::{add_tunnel_traffic, list_tunnel_rules, tunnel_traffic};
use tterm_core::tunnel::types::{TunnelKind, TunnelRule};
use tterm_ui::components::toast::ToastVariant;

use crate::app::runtime::{GpuiRuntime, test_runtime};
use crate::app::window::connections::saved_connections_tests::ensure_storage;
use crate::app::window::connections::tunnel_page::actions;
use crate::app::window::connections::tunnel_page::confirm_dialog::CONFIRM_ACCEPT_ID;
use crate::app::window::connections::tunnel_page::credentials_dialog::{
    CREDENTIALS_CANCEL_ID, CREDENTIALS_DIALOG_ID, CREDENTIALS_INPUT_PREFIX, CREDENTIALS_SUBMIT_ID,
};
use crate::app::window::connections::tunnel_page::editor_dialog::{
    EDITOR_BIND_PORT_ID, EDITOR_DEST_HOST_ID, EDITOR_DEST_PORT_ID, EDITOR_DIALOG_ID,
    EDITOR_KIND_PREFIX, EDITOR_NAME_ID, EDITOR_SAVE_ID,
};
use crate::app::window::connections::tunnel_page::view::{TUNNEL_PAGE_ADD_ID, TUNNEL_PAGE_ID};
use crate::app::window::connections::tunnel_page::{OPEN_BUTTON_ID, TunnelPage};
use crate::app::window::session::split_session_tests::make_workspace_with;
use crate::app::window::*;

/// The startup tab launches nothing. The page's dialogs only need a focusable
/// tab behind them, and a missing program keeps these windows from spawning
/// live shells that would compete with the other window tests.
fn idle_command() -> CommandSpec {
    CommandSpec::Program {
        program: "tterm-gpui-missing-test-command".into(),
        args: Vec::new(),
    }
}

struct Harness<'a> {
    runtime: GpuiRuntime,
    root: Entity<Prototype>,
    visual: &'a mut VisualTestContext,
}

fn harness<'a>(cx: &'a mut TestAppContext) -> Harness<'a> {
    ensure_storage();
    let mut runtime = test_runtime();
    let events = std::mem::replace(
        &mut runtime.events,
        tokio::sync::mpsc::unbounded_channel().1,
    );
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        tterm_terminal_view::view::bind_keys(cx);
    });
    let (root, visual) = cx.add_window_view(|_, cx| {
        make_workspace_with(&runtime, events, idle_command(), AppConfig::default(), cx)
    });
    Harness {
        runtime,
        root,
        visual,
    }
}

fn unique(prefix: &str) -> String {
    format!("{prefix}-{}", uuid::Uuid::new_v4())
}

fn modifier() -> &'static str {
    if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    }
}

fn bound(visual: &mut VisualTestContext, id: &str) -> bool {
    let id: &'static str = Box::leak(id.to_string().into_boxed_str());
    visual.update(|window, cx| window.render_frame(cx));
    visual.debug_bounds(id).is_some()
}

fn click(visual: &mut VisualTestContext, id: &str) {
    let id: &'static str = Box::leak(id.to_string().into_boxed_str());
    visual.update(|window, cx| window.render_frame(cx));
    let bounds = visual
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} should be laid out"));
    let center = bounds.center();
    visual.simulate_mouse_down(center, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(center, MouseButton::Left, Default::default());
    visual.update(|window, cx| window.render_frame(cx));
}

fn press(visual: &mut VisualTestContext, chord: &str) {
    visual.update(|window, cx| window.render_frame(cx));
    visual.simulate_keystrokes(chord);
    visual.update(|window, cx| window.render_frame(cx));
}

fn fill(visual: &mut VisualTestContext, field_id: &str, text: &str) {
    click(visual, field_id);
    press(visual, &format!("{}-a", modifier()));
    if text.is_empty() {
        press(visual, "backspace");
        return;
    }
    visual.simulate_input(text);
    visual.update(|window, cx| window.render_frame(cx));
}

fn wait_for(
    harness: &mut Harness<'_>,
    what: &str,
    mut condition: impl FnMut(&mut Harness<'_>) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| window.render_frame(cx));
        if condition(harness) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn page_view(
    harness: &mut Harness<'_>,
) -> Entity<crate::app::window::connections::tunnel_page::view::TunnelPageView> {
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        let page: &TunnelPage = &root.read(cx).ui.tunnel_page;
        page.view_entity().clone()
    })
}

fn open_page(harness: &mut Harness<'_>) {
    click(harness.visual, OPEN_BUTTON_ID);
    wait_for(harness, "the tunnel page to load", |harness| {
        bound(harness.visual, "tunnel-page-list") || bound(harness.visual, "tunnel-page-empty")
    });
}

fn open_editor(harness: &mut Harness<'_>) {
    click(harness.visual, TUNNEL_PAGE_ADD_ID);
    wait_for(harness, "the editor dialog", |harness| {
        bound(harness.visual, EDITOR_DIALOG_ID)
    });
}

fn wait_for_card(harness: &mut Harness<'_>, id: &str) {
    let card = format!("tunnel-card-{id}");
    wait_for(harness, "the tunnel card", |harness| {
        bound(harness.visual, &card)
    });
}

/// Marks a seeded rule running, as a tunnel-status event would, so the
/// controls the reference only shows for a running tunnel are laid out.
fn mark_running(harness: &mut Harness<'_>, id: &str, bound_port: u16) {
    let root = harness.root.clone();
    let mut status = TunnelStatus::stopped(id, Default::default());
    status.state = TunnelState::Running;
    status.bound_port = Some(bound_port);
    harness.visual.update(|_, cx| {
        root.update(cx, |root, cx| {
            root.ui.tunnel_page.apply_status(status, cx);
        });
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
}

fn seed_key_profile(id: &str) {
    ensure_storage();
    let profile: SavedProfile = serde_json::from_value(serde_json::json!({
        "id": id,
        "name": id,
        "connection_type": "ssh",
        "host": "127.0.0.1",
        "port": 22,
        "username": "deploy",
        "auth_method": "key",
        "private_key_path": "/nonexistent/tunnel-flow/identity",
    }))
    .expect("the seeded key profile deserializes");
    tterm_core::db::write(|transaction| upsert_profile(transaction, &profile))
        .expect("the seeded key profile is stored");
}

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

fn seed_tunnel(harness: &Harness<'_>, rule: TunnelRule) {
    let services = Arc::clone(&harness.runtime.services);
    harness
        .runtime
        .services
        .shared
        .runtime
        .block_on(actions::save_tunnel(&services, rule))
        .expect("the seeded tunnel saves");
}

fn saved_rule(id: &str) -> Option<TunnelRule> {
    tterm_core::db::read(list_tunnel_rules)
        .expect("the saved rules load")
        .into_iter()
        .find(|rule| rule.id == id)
}

fn wait_for_saved_rule(harness: &mut Harness<'_>, id: &str) -> TunnelRule {
    let mut found = None;
    wait_for(harness, "the saved rule", |_| {
        found = saved_rule(id);
        found.is_some()
    });
    found.expect("the rule was found while waiting")
}

#[gpui_kit::test]
fn a_new_local_tunnel_reports_each_invalid_field_then_saves(cx: &mut TestAppContext) {
    seed_profile(&unique("tunnel-flow-local-profile"));
    let mut harness = harness(cx);
    open_page(&mut harness);
    open_editor(&mut harness);
    // An empty name stops the save first.
    click(harness.visual, EDITOR_SAVE_ID);
    assert!(
        bound(harness.visual, "tunnel-editor-error-name"),
        "the empty name is reported inline"
    );

    let name = unique("Local DB");
    fill(harness.visual, EDITOR_NAME_ID, &name);
    fill(harness.visual, EDITOR_BIND_PORT_ID, "0");
    click(harness.visual, EDITOR_SAVE_ID);
    assert!(
        bound(harness.visual, "tunnel-editor-error-bind-port"),
        "port 0 is outside 1-65535"
    );

    fill(harness.visual, EDITOR_BIND_PORT_ID, "5432");
    fill(harness.visual, EDITOR_DEST_HOST_ID, "");
    click(harness.visual, EDITOR_SAVE_ID);
    assert!(
        bound(harness.visual, "tunnel-editor-error-dest-host"),
        "a local forward needs a destination host"
    );

    fill(harness.visual, EDITOR_DEST_HOST_ID, "db.internal");
    fill(harness.visual, EDITOR_DEST_PORT_ID, "5433");
    click(harness.visual, EDITOR_SAVE_ID);
    wait_for(&mut harness, "the editor to close", |harness| {
        !bound(harness.visual, EDITOR_DIALOG_ID)
    });

    let rule = tterm_core::db::read(list_tunnel_rules)
        .expect("the saved rules load")
        .into_iter()
        .find(|rule| rule.name == name)
        .expect("the new rule is stored");
    assert!(!rule.profile_id.is_empty(), "the rule names a saved host");
    assert_eq!(rule.kind, TunnelKind::Local);
    assert_eq!(
        (rule.bind_host.as_str(), rule.bind_port),
        ("127.0.0.1", 5432)
    );
    assert_eq!(
        (rule.dest_host.as_str(), rule.dest_port),
        ("db.internal", 5433)
    );
    wait_for_card(&mut harness, &rule.id);
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn a_dynamic_tunnel_hides_its_destination_and_saves(cx: &mut TestAppContext) {
    seed_profile(&unique("tunnel-flow-dynamic-profile"));
    let mut harness = harness(cx);
    open_page(&mut harness);
    open_editor(&mut harness);

    click(harness.visual, &format!("{EDITOR_KIND_PREFIX}dynamic"));
    assert!(
        !bound(harness.visual, EDITOR_DEST_HOST_ID),
        "a SOCKS5 forward has no destination field"
    );
    assert!(
        !bound(harness.visual, EDITOR_DEST_PORT_ID),
        "a SOCKS5 forward has no destination port"
    );
    let name = unique("SOCKS");
    fill(harness.visual, EDITOR_NAME_ID, &name);
    press(harness.visual, "enter");
    wait_for(&mut harness, "the editor to close", |harness| {
        !bound(harness.visual, EDITOR_DIALOG_ID)
    });

    let rule = tterm_core::db::read(list_tunnel_rules)
        .expect("the saved rules load")
        .into_iter()
        .find(|rule| rule.name == name)
        .expect("the new rule is stored");
    assert_eq!(rule.kind, TunnelKind::Dynamic);
    assert_eq!((rule.bind_port, rule.dest_host.as_str()), (1080, ""));
    assert_eq!(rule.dest_port, 0);
    wait_for_card(&mut harness, &rule.id);
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn editing_a_tunnel_prefills_and_saves_the_changes(cx: &mut TestAppContext) {
    let profile_id = unique("tunnel-flow-edit-profile");
    seed_profile(&profile_id);
    let id = unique("tunnel-flow-edit-tunnel");
    let mut harness = harness(cx);
    seed_tunnel(&harness, rule(&id, &profile_id));
    open_page(&mut harness);
    wait_for_card(&mut harness, &id);

    let view = page_view(&mut harness);
    click(harness.visual, &format!("tunnel-edit-{id}"));
    wait_for(&mut harness, "the edit dialog", |harness| {
        bound(harness.visual, EDITOR_DIALOG_ID)
    });
    let values = harness
        .visual
        .update(|_, cx| view.read(cx).editor_values(cx))
        .expect("the editor is open");
    assert_eq!(values.0, id);
    assert_eq!(values.1, "127.0.0.1");
    assert_eq!(values.2, "5432");
    assert_eq!(values.3, "db.internal");
    assert_eq!(values.4, "5432");

    let renamed = unique("Edited tunnel");
    fill(harness.visual, EDITOR_NAME_ID, &renamed);
    fill(harness.visual, EDITOR_BIND_PORT_ID, "6543");
    click(harness.visual, EDITOR_SAVE_ID);
    wait_for(&mut harness, "the editor to close", |harness| {
        !bound(harness.visual, EDITOR_DIALOG_ID)
    });
    let saved = wait_for_saved_rule(&mut harness, &id);
    assert_eq!(saved.name, renamed);
    assert_eq!(saved.bind_port, 6543);
    wait_for_card(&mut harness, &id);
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn copying_a_local_address_writes_host_and_port(cx: &mut TestAppContext) {
    let profile_id = unique("tunnel-flow-copy-profile");
    seed_profile(&profile_id);
    let id = unique("tunnel-flow-copy-tunnel");
    let mut harness = harness(cx);
    seed_tunnel(&harness, rule(&id, &profile_id));
    open_page(&mut harness);
    wait_for_card(&mut harness, &id);

    // The reference only offers the address while the forward runs.
    assert!(!bound(harness.visual, &format!("tunnel-copy-{id}")));
    mark_running(&mut harness, &id, 5432);

    click(harness.visual, &format!("tunnel-copy-{id}"));
    let clipboard = harness
        .visual
        .update(|_, cx| cx.read_from_clipboard())
        .and_then(|item| item.text());
    assert_eq!(clipboard.as_deref(), Some("127.0.0.1:5432"));
    let root = harness.root.clone();
    let copied = harness.visual.read(|cx| {
        root.read(cx)
            .ui
            .toast_center
            .read(cx)
            .entries()
            .iter()
            .find(|entry| entry.item.variant == ToastVariant::Default)
            .map(|entry| entry.item.title.clone())
    });
    assert_eq!(
        copied.as_deref(),
        Some("Copied 127.0.0.1:5432"),
        "the copy is confirmed on the toast stack"
    );
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn deleting_a_tunnel_confirms_then_removes_it(cx: &mut TestAppContext) {
    let profile_id = unique("tunnel-flow-delete-profile");
    seed_profile(&profile_id);
    let id = unique("tunnel-flow-delete-tunnel");
    let mut harness = harness(cx);
    seed_tunnel(&harness, rule(&id, &profile_id));
    open_page(&mut harness);
    wait_for_card(&mut harness, &id);
    let view = page_view(&mut harness);

    click(harness.visual, &format!("tunnel-delete-{id}"));
    wait_for(&mut harness, "the delete confirmation", |harness| {
        harness.visual.update(|_, cx| view.read(cx).confirm_open())
    });
    press(harness.visual, "escape");
    assert!(
        !harness.visual.update(|_, cx| view.read(cx).confirm_open()),
        "Escape cancels the delete"
    );
    assert!(
        saved_rule(&id).is_some(),
        "the cancelled rule is still stored"
    );

    click(harness.visual, &format!("tunnel-delete-{id}"));
    wait_for(&mut harness, "the delete confirmation", |harness| {
        harness.visual.update(|_, cx| view.read(cx).confirm_open())
    });
    click(harness.visual, CONFIRM_ACCEPT_ID);
    wait_for(&mut harness, "the rule to be deleted", |_| {
        saved_rule(&id).is_none()
    });
    wait_for(&mut harness, "the card to disappear", |harness| {
        !bound(harness.visual, &format!("tunnel-card-{id}"))
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn resetting_traffic_totals_needs_confirmation_and_zeroes_them(cx: &mut TestAppContext) {
    let profile_id = unique("tunnel-flow-reset-profile");
    seed_profile(&profile_id);
    let id = unique("tunnel-flow-reset-tunnel");
    let mut harness = harness(cx);
    seed_tunnel(&harness, rule(&id, &profile_id));
    tterm_core::db::write(|transaction| add_tunnel_traffic(transaction, &id, (10, 20, 3), 1_000))
        .expect("the traffic is stored");
    open_page(&mut harness);
    wait_for_card(&mut harness, &id);

    let view = page_view(&mut harness);
    click(harness.visual, &format!("tunnel-reset-traffic-{id}"));
    assert!(
        harness.visual.update(|_, cx| view.read(cx).confirm_open()),
        "the reset asks for confirmation"
    );
    click(harness.visual, CONFIRM_ACCEPT_ID);
    wait_for(&mut harness, "the totals to reset", |_| {
        let traffic = tterm_core::db::read(|connection| tunnel_traffic(connection, &id))
            .expect("the traffic loads");
        traffic.bytes_up == 0 && traffic.bytes_down == 0 && traffic.connections == 0
    });
    assert!(
        !bound(harness.visual, "tunnel-page-action-error"),
        "a successful reset draws no action error banner"
    );
    let root = harness.root.clone();
    assert!(
        harness
            .visual
            .read(|cx| root.read(cx).ui.toast_center.read(cx).entries().is_empty()),
        "a successful reset reports no error"
    );
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn starting_a_password_tunnel_opens_the_credentials_dialog(cx: &mut TestAppContext) {
    let profile_id = unique("tunnel-flow-credentials-profile");
    seed_profile(&profile_id);
    let id = unique("tunnel-flow-credentials-tunnel");
    let mut harness = harness(cx);
    seed_tunnel(&harness, rule(&id, &profile_id));
    open_page(&mut harness);
    wait_for_card(&mut harness, &id);
    let view = page_view(&mut harness);

    click(harness.visual, &format!("tunnel-toggle-{id}"));
    wait_for(&mut harness, "the credentials dialog", |harness| {
        bound(harness.visual, CREDENTIALS_DIALOG_ID)
    });
    assert_eq!(
        harness
            .visual
            .update(|_, cx| view.read(cx).credentials_complete(cx)),
        Some(false),
        "an empty field keeps Connect disabled"
    );
    click(harness.visual, CREDENTIALS_SUBMIT_ID);
    assert!(
        bound(harness.visual, CREDENTIALS_DIALOG_ID),
        "a disabled Connect leaves the dialog open"
    );

    fill(
        harness.visual,
        &format!("{CREDENTIALS_INPUT_PREFIX}0"),
        "hunter2",
    );
    assert_eq!(
        harness
            .visual
            .update(|_, cx| view.read(cx).credentials_complete(cx)),
        Some(true),
        "a typed secret enables Connect"
    );

    press(harness.visual, "escape");
    assert!(
        !bound(harness.visual, CREDENTIALS_DIALOG_ID),
        "Escape cancels the credentials dialog"
    );
    assert!(
        bound(harness.visual, TUNNEL_PAGE_ID),
        "the page stays open behind the dialog"
    );

    // Starting again must not see the secret that Escape discarded.
    click(harness.visual, &format!("tunnel-toggle-{id}"));
    wait_for(&mut harness, "the second credentials round", |harness| {
        bound(harness.visual, CREDENTIALS_DIALOG_ID)
    });
    assert_eq!(
        harness
            .visual
            .update(|_, cx| view.read(cx).credentials_complete(cx)),
        Some(false),
        "the cancelled secret was wiped"
    );
    click(harness.visual, CREDENTIALS_CANCEL_ID);
    assert!(!bound(harness.visual, CREDENTIALS_DIALOG_ID));
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn escape_only_dismisses_the_editor_and_the_close_chord_closes_the_page(cx: &mut TestAppContext) {
    seed_profile(&unique("tunnel-flow-escape-profile"));
    let mut harness = harness(cx);
    let root = harness.root.clone();
    open_page(&mut harness);
    open_editor(&mut harness);

    press(harness.visual, "escape");
    assert!(
        !bound(harness.visual, EDITOR_DIALOG_ID),
        "the first Escape dismisses the editor"
    );
    assert!(
        bound(harness.visual, TUNNEL_PAGE_ID),
        "the first Escape leaves the Port Forwarding page open"
    );
    harness.visual.update(|_, cx| {
        let workspace = root.read(cx);
        assert!(workspace.tunnel_page_is_open());
        assert!(workspace.tunnel_tab_is_open());
    });

    press(harness.visual, "escape");
    assert!(
        bound(harness.visual, TUNNEL_PAGE_ID),
        "the second Escape keeps the Port Forwarding page open"
    );
    harness.visual.update(|_, cx| {
        let workspace = root.read(cx);
        assert!(workspace.tunnel_page_is_open());
        assert!(workspace.tunnel_tab_is_open());
    });

    press(harness.visual, &format!("{}-shift-w", modifier()));
    assert!(
        !bound(harness.visual, TUNNEL_PAGE_ID),
        "the close chord closes the Port Forwarding page"
    );
    harness.visual.update(|_, cx| {
        let workspace = root.read(cx);
        assert!(!workspace.tunnel_page_is_open());
        assert!(!workspace.tunnel_tab_is_open());
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn a_failed_start_reports_a_dismissible_toast(cx: &mut TestAppContext) {
    let profile_id = unique("tunnel-flow-broken-profile");
    seed_key_profile(&profile_id);
    let id = unique("tunnel-flow-broken-tunnel");
    let mut harness = harness(cx);
    seed_tunnel(&harness, rule(&id, &profile_id));
    open_page(&mut harness);
    wait_for_card(&mut harness, &id);

    let root = harness.root.clone();
    click(harness.visual, &format!("tunnel-toggle-{id}"));
    wait_for(&mut harness, "the failure toast", |harness| {
        harness.visual.read(|cx| {
            root.read(cx)
                .ui
                .toast_center
                .read(cx)
                .entries()
                .iter()
                .any(|entry| entry.item.variant == ToastVariant::Destructive)
        })
    });
    assert!(
        !bound(harness.visual, "tunnel-page-action-error"),
        "the page no longer draws a top-of-page error banner"
    );
    assert!(
        !bound(harness.visual, CREDENTIALS_DIALOG_ID),
        "a missing key file is an error, not a credential prompt"
    );

    let toast_id = harness.visual.read(|cx| {
        root.read(cx)
            .ui
            .toast_center
            .read(cx)
            .entries()
            .iter()
            .find(|entry| entry.item.variant == ToastVariant::Destructive)
            .expect("the failure toast is up")
            .item
            .id
    });
    click(harness.visual, &format!("toast-dismiss-{toast_id}"));
    assert!(
        harness
            .visual
            .read(|cx| root.read(cx).ui.toast_center.read(cx).entries().is_empty()),
        "the dismiss button takes the failure toast down"
    );
    harness.visual.update(|window, _| window.remove_window());
}
