//! The proxies settings page over live services.

use super::*;
use crate::settings::proxy::ProxySetting;
use crate::settings::proxy::{
    ADD_ID, COMMAND_FIELD_ID, DEFAULT_BADGE_PREFIX, DEFAULT_MISSING_ID, DEFAULT_NONE_ID,
    DEFAULT_OPTION_PREFIX, DELETE_CONFIRM_ID, DELETE_DIALOG_ID, DELETE_PREFIX, EDIT_PREFIX,
    EDITOR_ID, HOST_FIELD_ID, KIND_OPTION_PREFIX, PAGE_ID, PORT_FIELD_ID, ROW_PREFIX, SAVE_ID,
    SUMMARY_PREFIX,
};
use tterm_core::profiles::storage::upsert_profile;
use tterm_core::profiles::types::SavedProfile;
use tterm_core::proxy::forms::{ProxyDraftError, proxy_summary};
use tterm_core::proxy::{ProxyChoice, ProxyKind, ProxyServer, ProxyServerEntry, SaveProxyInput};

/// Initializes the process-wide isolated database the proxy services share.
fn ensure_proxy_storage() {
    crate::app::window::connections::saved_connections_tests::ensure_storage();
}

/// A name or id no other test or previous run shares.
fn unique(prefix: &str) -> String {
    format!("{prefix}-{}", uuid::Uuid::new_v4())
}

/// Whether an element was laid out, for the dynamic row and badge ids.
fn bound(visual: &mut VisualTestContext, id: &str) -> bool {
    let id: &'static str = Box::leak(id.to_string().into_boxed_str());
    visual.debug_bounds(id).is_some()
}

fn proxies_of(harness: &mut Harness<'_>) -> Entity<ProxySetting> {
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        root.read(cx)
            .ui
            .settings_page
            .read(cx)
            .proxies()
            .cloned()
            .expect("the proxies page is available with services")
    })
}

/// Opens settings, switches to the proxies tab and waits for the saved list.
fn open_proxies(harness: &mut Harness<'_>) -> Entity<ProxySetting> {
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    click(harness.visual, settings_page::SETTINGS_TAB_PROXIES_ID);
    let proxies = proxies_of(harness);
    wait_until("the saved proxies to load", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            proxies.read(cx).state.loaded
        })
    });
    proxies
}

fn open_add_editor(harness: &mut Harness<'_>) {
    click(harness.visual, ADD_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness.visual.debug_bounds(EDITOR_ID).is_some(),
        "the editor should be laid out"
    );
}

fn editor_error(
    harness: &mut Harness<'_>,
    proxies: &Entity<ProxySetting>,
) -> Option<ProxyDraftError> {
    harness
        .visual
        .update(|_, cx| proxies.read(cx).state.editor_validation_error)
}

fn port_value(harness: &mut Harness<'_>, proxies: &Entity<ProxySetting>) -> String {
    harness.visual.update(|_, cx| {
        proxies
            .read(cx)
            .editor
            .as_ref()
            .expect("the editor is open")
            .inputs
            .port
            .read(cx)
            .value()
            .to_string()
    })
}

fn fill(harness: &mut Harness<'_>, field_id: &'static str, text: &str) {
    click(harness.visual, field_id);
    replace_focused_text(harness, text);
}

fn wait_for_saved(
    harness: &mut Harness<'_>,
    proxies: &Entity<ProxySetting>,
    name: &str,
) -> ProxyServerEntry {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        harness.visual.run_until_parked();
        let found = harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let page = proxies.read(cx);
            if page.state.saving {
                return None;
            }
            assert!(
                page.state.editor_error.is_none(),
                "saving {name} failed: {:?}",
                page.state.editor_error
            );
            page.state
                .servers
                .iter()
                .find(|entry| entry.server.name == name)
                .cloned()
        });
        if let Some(entry) = found {
            return entry;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {name} to be saved"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn seed_proxy(harness: &Harness<'_>, server: ProxyServer) {
    let services = harness._runtime.services.clone();
    services
        .shared
        .runtime
        .block_on(tterm_core::proxy::save_proxy_service(
            services.shared.secrets.clone(),
            SaveProxyInput {
                server,
                password: None,
                clear_password: false,
            },
        ))
        .expect("save the seeded proxy");
}

fn network_server(id: &str, name: &str, kind: ProxyKind) -> ProxyServer {
    ProxyServer {
        id: id.to_owned(),
        name: name.to_owned(),
        kind,
        host: "127.0.0.1".to_owned(),
        port: 1080,
        username: None,
        command: None,
    }
}

fn seed_profile(profile_id: &str, proxy_id: &str) {
    let profile: SavedProfile = serde_json::from_value(serde_json::json!({
        "id": profile_id,
        "name": profile_id,
        "connection_type": "ssh",
        "host": "127.0.0.1",
        "port": 22,
        "username": "user",
        "auth_method": "password",
        "proxy": ProxyChoice::Server { id: proxy_id.to_owned() },
    }))
    .expect("a seeded profile");
    tterm_core::db::write(|transaction| upsert_profile(transaction, &profile))
        .expect("store the seeded profile");
}

fn wait_for_loaded(harness: &mut Harness<'_>, proxies: &Entity<ProxySetting>) {
    wait_until("the saved proxies to load", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            proxies.read(cx).state.loaded
        })
    });
}

#[gpui_kit::test]
fn the_proxies_tab_opens_from_the_sidebar_and_from_search(cx: &mut TestAppContext) {
    ensure_proxy_storage();
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    assert!(
        harness
            .visual
            .debug_bounds(settings_page::SETTINGS_TAB_PROXIES_ID)
            .is_some(),
        "the workspace group should list proxies"
    );
    click(harness.visual, settings_page::SETTINGS_TAB_PROXIES_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(PAGE_ID).is_some());
    harness.visual.update(|_, cx| {
        assert_eq!(
            root.read(cx).ui.settings_page.read(cx).active_tab(),
            SettingsTab::Proxies
        );
    });

    click(harness.visual, settings_page::SETTINGS_SEARCH_FIELD_ID);
    type_search(&mut harness, "proxy");
    press(harness.visual, "enter");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert_eq!(page.search_query(), "");
        assert_eq!(page.active_tab(), SettingsTab::Proxies);
    });
    assert!(
        harness
            .visual
            .debug_bounds(settings_page::SETTINGS_SEARCH_RESULTS_ID)
            .is_none()
    );

    harness.visual.update(|_, cx| {
        let locale = root.read(cx).ui.locale.clone();
        locale.update(cx, |locale, cx| locale.set_language(Language::Zh, cx));
    });
    click(harness.visual, settings_page::SETTINGS_SEARCH_FIELD_ID);
    type_search(&mut harness, "代理");
    press(harness.visual, "enter");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert_eq!(page.search_query(), "");
        assert_eq!(page.active_tab(), SettingsTab::Proxies);
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn adding_a_network_proxy_follows_the_port_and_validates_fields(cx: &mut TestAppContext) {
    ensure_proxy_storage();
    let mut harness = harness(cx, AppConfig::default());
    let proxies = open_proxies(&mut harness);
    let name = unique("HTTP proxy");
    open_add_editor(&mut harness);
    assert_eq!(port_value(&mut harness, &proxies), "1080");
    click_id(harness.visual, &format!("{KIND_OPTION_PREFIX}http"));
    let kind = harness.visual.update(|_, cx| {
        proxies
            .read(cx)
            .editor
            .as_ref()
            .expect("the editor is open")
            .draft
            .kind
    });
    assert_eq!(kind, ProxyKind::Http);
    assert_eq!(port_value(&mut harness, &proxies), "8080");

    click(harness.visual, SAVE_ID);
    assert_eq!(
        editor_error(&mut harness, &proxies),
        Some(ProxyDraftError::Name)
    );
    assert!(bound(harness.visual, "settings-proxies-error-name"));
    assert!(
        harness.visual.debug_bounds(EDITOR_ID).is_some(),
        "an invalid draft keeps the dialog open"
    );

    replace_focused_text(&mut harness, &name);
    click(harness.visual, HOST_FIELD_ID);
    press(harness.visual, &format!("{}-a backspace", modifier()));
    click(harness.visual, SAVE_ID);
    assert_eq!(
        editor_error(&mut harness, &proxies),
        Some(ProxyDraftError::Host)
    );
    assert!(bound(harness.visual, "settings-proxies-error-host"));
    fill(&mut harness, HOST_FIELD_ID, "proxy.corp");

    fill(&mut harness, PORT_FIELD_ID, "0");
    click(harness.visual, SAVE_ID);
    assert_eq!(
        editor_error(&mut harness, &proxies),
        Some(ProxyDraftError::Port)
    );
    assert!(bound(harness.visual, "settings-proxies-error-port"));
    fill(&mut harness, PORT_FIELD_ID, "8080");

    click(harness.visual, SAVE_ID);
    let entry = wait_for_saved(&mut harness, &proxies, &name);
    assert_eq!(entry.server.kind, ProxyKind::Http);
    assert_eq!(proxy_summary(&entry.server), "HTTP proxy.corp:8080");
    harness.visual.update(|window, cx| window.render_frame(cx));
    harness.visual.update(|_, cx| {
        assert!(proxies.read(cx).editor.is_none());
        assert!(proxies.read(cx).state.load_error.is_none());
    });
    assert!(harness.visual.debug_bounds(EDITOR_ID).is_none());
    assert!(bound(
        harness.visual,
        &format!("{ROW_PREFIX}{}", entry.server.id)
    ));
    assert!(bound(
        harness.visual,
        &format!("{SUMMARY_PREFIX}{}", entry.server.id)
    ));

    click_id(harness.visual, &format!("{EDIT_PREFIX}{}", entry.server.id));
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(EDITOR_ID).is_some());
    let edited = harness.visual.update(|_, cx| {
        proxies
            .read(cx)
            .editor
            .as_ref()
            .expect("the edit dialog is open")
            .inputs
            .name
            .read(cx)
            .value()
            .to_string()
    });
    assert_eq!(edited, name, "editing starts from the saved values");
    press(harness.visual, "escape");
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(EDITOR_ID).is_none());
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn adding_a_command_proxy_rejects_unknown_tokens(cx: &mut TestAppContext) {
    ensure_proxy_storage();
    let mut harness = harness(cx, AppConfig::default());
    let proxies = open_proxies(&mut harness);
    let name = unique("Command proxy");
    open_add_editor(&mut harness);
    replace_focused_text(&mut harness, &name);
    click_id(harness.visual, &format!("{KIND_OPTION_PREFIX}command"));
    click(harness.visual, COMMAND_FIELD_ID);
    harness
        .visual
        .simulate_input("cloudflared access ssh --hostname %d");
    click(harness.visual, SAVE_ID);
    assert_eq!(
        editor_error(&mut harness, &proxies),
        Some(ProxyDraftError::CommandToken)
    );
    assert!(
        bound(harness.visual, "settings-proxies-error-command-token"),
        "the unknown token should be explained"
    );
    replace_focused_text(&mut harness, "ssh -W %h:%p bastion");
    click(harness.visual, SAVE_ID);
    let entry = wait_for_saved(&mut harness, &proxies, &name);
    assert_eq!(entry.server.kind, ProxyKind::Command);
    assert_eq!(
        entry.server.command.as_deref(),
        Some("ssh -W %h:%p bastion")
    );
    assert_eq!(proxy_summary(&entry.server), "$ ssh -W %h:%p bastion");
    assert!(bound(
        harness.visual,
        &format!("{ROW_PREFIX}{}", entry.server.id)
    ));
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn choosing_a_default_proxy_saves_it_and_shows_the_badge(cx: &mut TestAppContext) {
    ensure_proxy_storage();
    let mut harness = harness(cx, AppConfig::default());
    let id = unique("default-proxy");
    let name = unique("Default proxy");
    seed_proxy(&harness, network_server(&id, &name, ProxyKind::Socks5));
    let proxies = open_proxies(&mut harness);
    let config = harness.config.clone();
    click_id(harness.visual, &format!("{DEFAULT_OPTION_PREFIX}{id}"));
    wait_until("the default proxy write", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            config.read(cx).config().default_proxy_id == id
        })
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    harness.visual.update(|_, cx| {
        assert_eq!(proxies.read(cx).state.default_proxy_id, id);
    });
    assert!(
        bound(harness.visual, &format!("{DEFAULT_BADGE_PREFIX}{id}")),
        "the chosen default should be marked"
    );

    click(harness.visual, DEFAULT_NONE_ID);
    wait_until("the default proxy to be cleared", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            config.read(cx).config().default_proxy_id.is_empty()
        })
    });
    assert!(!bound(
        harness.visual,
        &format!("{DEFAULT_BADGE_PREFIX}{id}")
    ));
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn a_missing_default_shows_the_deleted_warning_and_option(cx: &mut TestAppContext) {
    ensure_proxy_storage();
    let mut config = AppConfig::default();
    let missing = unique("missing-proxy");
    config.default_proxy_id = missing.clone();
    let mut harness = harness(cx, config);
    let id = unique("replacement-proxy");
    let name = unique("Replacement proxy");
    seed_proxy(&harness, network_server(&id, &name, ProxyKind::Socks5));
    let proxies = open_proxies(&mut harness);
    wait_for_loaded(&mut harness, &proxies);
    harness.visual.update(|window, cx| window.render_frame(cx));
    harness.visual.update(|_, cx| {
        let page = proxies.read(cx);
        assert_eq!(page.state.default_proxy_id, missing);
        assert!(page.state.default_missing());
    });
    assert!(
        harness.visual.debug_bounds(DEFAULT_MISSING_ID).is_some(),
        "the deleted default should stay visible as its own option"
    );
    assert!(
        harness
            .visual
            .debug_bounds("settings-proxies-default")
            .is_some()
    );

    click_id(harness.visual, &format!("{DEFAULT_OPTION_PREFIX}{id}"));
    wait_until("the replacement default write", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            !proxies.read(cx).state.default_missing()
                && proxies.read(cx).state.default_proxy_id == id
        })
    });
    assert!(harness.visual.debug_bounds(DEFAULT_MISSING_ID).is_none());
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn deleting_a_proxy_in_use_confirms_the_count_and_clears_the_default(cx: &mut TestAppContext) {
    ensure_proxy_storage();
    let mut harness = harness(cx, AppConfig::default());
    let id = unique("used-proxy");
    let name = unique("Used proxy");
    let profile = unique("profile");
    seed_proxy(&harness, network_server(&id, &name, ProxyKind::Socks5));
    seed_profile(&profile, &id);
    let config = harness.config.clone();
    let proxies = open_proxies(&mut harness);
    click_id(harness.visual, &format!("{DEFAULT_OPTION_PREFIX}{id}"));
    wait_until("the default proxy write", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            config.read(cx).config().default_proxy_id == id
        })
    });

    click_id(harness.visual, &format!("{DELETE_PREFIX}{id}"));
    wait_until("the delete confirmation", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            proxies.read(cx).state.pending_delete.is_some()
        })
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness.visual.debug_bounds(DELETE_DIALOG_ID).is_some(),
        "the confirmation dialog should be laid out"
    );
    harness.visual.update(|_, cx| {
        let page = proxies.read(cx);
        let pending = page.state.pending_delete.as_ref().expect("pending delete");
        assert_eq!(pending.profile_count, 1);
        let message = page.delete_message(cx).expect("the confirmation message");
        assert!(message.contains(&name), "{message}");
        assert!(message.contains("1 host connects"), "{message}");
    });

    click(harness.visual, DELETE_CONFIRM_ID);
    wait_until("the proxy deletion to finish", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let page = proxies.read(cx);
            page.state.deleting_id.is_none()
                && !page.state.servers.iter().any(|entry| entry.server.id == id)
                && config.read(cx).config().default_proxy_id.is_empty()
        })
    });
    assert!(!bound(harness.visual, &format!("{ROW_PREFIX}{id}")));
    assert!(!bound(
        harness.visual,
        &format!("{DEFAULT_BADGE_PREFIX}{id}")
    ));
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn escape_dismisses_the_editor_and_the_delete_dialog(cx: &mut TestAppContext) {
    ensure_proxy_storage();
    let mut harness = harness(cx, AppConfig::default());
    let id = unique("escape-proxy");
    let name = unique("Escape proxy");
    seed_proxy(&harness, network_server(&id, &name, ProxyKind::Socks5));
    let proxies = open_proxies(&mut harness);
    wait_for_loaded(&mut harness, &proxies);

    open_add_editor(&mut harness);
    press(harness.visual, "escape");
    harness.visual.update(|window, cx| window.render_frame(cx));
    harness.visual.update(|_, cx| {
        assert!(proxies.read(cx).editor.is_none());
        assert!(harness.root.read(cx).settings_is_open());
    });
    assert!(harness.visual.debug_bounds(EDITOR_ID).is_none());
    assert!(
        harness
            .visual
            .debug_bounds(settings_page::SETTINGS_PANEL_ID)
            .is_some(),
        "Escape should leave the settings page open"
    );

    click_id(harness.visual, &format!("{DELETE_PREFIX}{id}"));
    wait_until("the delete confirmation", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            proxies.read(cx).state.pending_delete.is_some()
        })
    });
    press(harness.visual, "escape");
    harness.visual.update(|window, cx| window.render_frame(cx));
    harness.visual.update(|_, cx| {
        assert!(
            harness.root.read(cx).settings_is_open(),
            "the settings page should stay open"
        );
        assert!(
            proxies.read(cx).state.pending_delete.is_none(),
            "the delete dialog should be dismissed"
        );
    });
    assert!(harness.visual.debug_bounds(DELETE_DIALOG_ID).is_none());
    assert!(
        harness
            .visual
            .debug_bounds(settings_page::SETTINGS_PANEL_ID)
            .is_some(),
        "Escape should leave the settings page open"
    );
    harness.visual.update(|window, _| window.remove_window());
}
