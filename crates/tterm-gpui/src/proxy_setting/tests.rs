//! Draft, state and isolated-storage tests for the proxies settings page.

use std::fs;
use std::path::PathBuf;

use gpui_kit::prelude::*;
use tterm_core::paths::AppPaths;
use tterm_core::profiles::storage::upsert_profile;
use tterm_core::profiles::types::SavedProfile;
use tterm_core::proxy::forms::ProxyDraftError;
use tterm_core::proxy::{ProxyChoice, ProxyKind, ProxyServer, ProxyServerEntry, SaveProxyInput};
use tterm_core::ssh::secret_store::types::SecretStoreState;
use uuid::Uuid;

use super::actions::{delete_proxy, load_proxies, prepare_delete, save_proxy, set_default_proxy};
use super::draft::ProxyEditorDraft;
use super::state::{ProxySettingState, count_profiles_using_proxy_in_db};

const STORAGE_ROOT_ENV: &str = "tterm_GPUI_PROXY_SETTING_ROOT";
const COMMAND: &str = "cloudflared access ssh --hostname %h";

fn network_entry(
    id: &str,
    name: &str,
    kind: ProxyKind,
    host: &str,
    port: u16,
    username: Option<&str>,
    has_password: bool,
) -> ProxyServerEntry {
    ProxyServerEntry {
        server: ProxyServer {
            id: id.to_owned(),
            name: name.to_owned(),
            kind,
            host: host.to_owned(),
            port,
            username: username.map(str::to_owned),
            command: None,
        },
        has_password,
    }
}

fn command_entry(id: &str, name: &str, has_password: bool) -> ProxyServerEntry {
    ProxyServerEntry {
        server: ProxyServer {
            id: id.to_owned(),
            name: name.to_owned(),
            kind: ProxyKind::Command,
            host: String::new(),
            port: 0,
            username: None,
            command: Some(COMMAND.to_owned()),
        },
        has_password,
    }
}

fn new_draft() -> ProxyEditorDraft {
    ProxyEditorDraft::default()
}

#[test]
fn add_editor_starts_with_the_socks5_defaults() {
    let draft = new_draft();
    assert_eq!(draft.editing_id, None);
    assert_eq!(draft.kind, ProxyKind::Socks5);
    assert_eq!(draft.host, "127.0.0.1");
    assert_eq!(draft.port_text, "1080");
    assert!(draft.name.is_empty());
    assert!(draft.username.is_empty());
    assert!(draft.password.is_empty());
    assert!(draft.command.is_empty());
    assert!(!draft.saved_password);
    assert!(!draft.clear_password);
}

#[test]
fn editing_a_network_proxy_keeps_its_address_and_saved_password() {
    let draft = ProxyEditorDraft::for_edit(&network_entry(
        "p1",
        "Office",
        ProxyKind::Http,
        "proxy.corp",
        8080,
        Some("alice"),
        true,
    ));
    assert_eq!(draft.editing_id.as_deref(), Some("p1"));
    assert_eq!(draft.name, "Office");
    assert_eq!(draft.kind, ProxyKind::Http);
    assert_eq!(draft.host, "proxy.corp");
    assert_eq!(draft.port_text, "8080");
    assert_eq!(draft.username, "alice");
    assert_eq!(draft.command, "");
    assert!(draft.password.is_empty());
    assert!(draft.saved_password);
    assert!(!draft.clear_password);
}

#[test]
fn editing_a_command_proxy_starts_from_the_socks5_address() {
    let draft = ProxyEditorDraft::for_edit(&command_entry("p2", "Cloudflare", false));
    assert_eq!(draft.editing_id.as_deref(), Some("p2"));
    assert_eq!(draft.kind, ProxyKind::Command);
    assert_eq!(draft.host, "127.0.0.1");
    assert_eq!(draft.port_text, "1080");
    assert_eq!(draft.command, COMMAND);
    assert!(draft.username.is_empty());
}

#[test]
fn a_default_port_follows_the_kind_and_a_typed_port_stays() {
    assert_eq!(
        ProxyEditorDraft::follow_port(ProxyKind::Socks5, "1080", ProxyKind::Http),
        "8080"
    );
    assert_eq!(
        ProxyEditorDraft::follow_port(ProxyKind::Http, "8080", ProxyKind::Socks5),
        "1080"
    );
    assert_eq!(
        ProxyEditorDraft::follow_port(ProxyKind::Socks5, " 1080 ", ProxyKind::Http),
        "8080"
    );
    assert_eq!(
        ProxyEditorDraft::follow_port(ProxyKind::Socks5, "7890", ProxyKind::Http),
        "7890"
    );

    let mut draft = new_draft();
    draft.set_kind(ProxyKind::Http);
    assert_eq!(
        (draft.kind, draft.port_text.as_str()),
        (ProxyKind::Http, "8080")
    );
    draft.set_kind(ProxyKind::Socks5);
    assert_eq!(
        (draft.kind, draft.port_text.as_str()),
        (ProxyKind::Socks5, "1080")
    );
}

#[test]
fn switching_to_or_from_a_command_keeps_the_port() {
    assert_eq!(
        ProxyEditorDraft::follow_port(ProxyKind::Socks5, "1080", ProxyKind::Command),
        "1080"
    );
    assert_eq!(
        ProxyEditorDraft::follow_port(ProxyKind::Command, "1080", ProxyKind::Http),
        "1080"
    );
    assert_eq!(
        ProxyEditorDraft::follow_port(ProxyKind::Command, "7890", ProxyKind::Socks5),
        "7890"
    );
}

#[test]
fn validation_reports_the_first_field_to_fix() {
    let mut draft = new_draft();
    assert_eq!(draft.build_submission().unwrap_err(), ProxyDraftError::Name);

    draft.name = "Office".to_owned();
    draft.host = " ".to_owned();
    assert_eq!(draft.build_submission().unwrap_err(), ProxyDraftError::Host);

    draft.host = "proxy.corp".to_owned();
    for port in ["0", "70000", "abc", ""] {
        draft.port_text = port.to_owned();
        assert_eq!(
            draft.build_submission().unwrap_err(),
            ProxyDraftError::Port,
            "port {port}"
        );
    }

    draft.port_text = "8080".to_owned();
    draft.set_kind(ProxyKind::Command);
    assert_eq!(
        draft.build_submission().unwrap_err(),
        ProxyDraftError::Command
    );
    draft.command = "nc %d".to_owned();
    assert_eq!(
        draft.build_submission().unwrap_err(),
        ProxyDraftError::CommandToken
    );
    draft.command = "nc 100%".to_owned();
    assert_eq!(
        draft.build_submission().unwrap_err(),
        ProxyDraftError::CommandToken
    );
}

#[test]
fn a_network_submission_trims_its_fields_and_keeps_the_saved_password() {
    let mut draft = ProxyEditorDraft::for_edit(&network_entry(
        "p1",
        "Office",
        ProxyKind::Socks5,
        "127.0.0.1",
        1080,
        Some("alice"),
        true,
    ));
    draft.name = " Office ".to_owned();
    draft.host = " proxy.corp ".to_owned();
    draft.port_text = " 8080 ".to_owned();
    draft.username = " alice ".to_owned();

    let (server, password, clear) = draft.build_submission().expect("a valid server");
    assert_eq!(server.id, "p1");
    assert_eq!(server.name, "Office");
    assert_eq!(server.host, "proxy.corp");
    assert_eq!(server.port, 8080);
    assert_eq!(server.username.as_deref(), Some("alice"));
    assert_eq!(server.command, None);
    assert_eq!(password, None);
    assert!(!clear);

    draft.password = "secret".to_owned();
    let (_, password, clear) = draft.build_submission().expect("a new password");
    assert_eq!(password.as_deref(), Some("secret"));
    assert!(!clear);

    draft.clear_password = true;
    let (_, _, clear) = draft.build_submission().expect("a cleared password");
    assert!(clear);
}

#[test]
fn a_command_submission_uses_only_the_command_and_clears_the_password() {
    let mut draft = ProxyEditorDraft::for_edit(&command_entry("p2", "Cloudflare", true));
    draft.command = format!(" {COMMAND} ");
    draft.password = "typed but unused".to_owned();

    let (server, password, clear) = draft.build_submission().expect("a valid command");
    assert_eq!(server.id, "p2");
    assert_eq!(server.kind, ProxyKind::Command);
    assert_eq!(server.host, "");
    assert_eq!(server.port, 0);
    assert_eq!(server.username, None);
    assert_eq!(server.command.as_deref(), Some(COMMAND));
    assert_eq!(password, None);
    assert!(clear);
}

#[test]
fn a_new_proxy_gets_an_id_and_an_edited_one_keeps_it() {
    let mut draft = new_draft();
    draft.name = "Office".to_owned();
    let (first, _, _) = draft.build_submission().expect("a valid server");
    let (second, _, _) = draft.build_submission().expect("a valid server");
    assert!(Uuid::parse_str(&first.id).is_ok());
    assert_ne!(first.id, second.id);

    let mut edited = ProxyEditorDraft::for_edit(&network_entry(
        "p1",
        "Office",
        ProxyKind::Socks5,
        "127.0.0.1",
        1080,
        None,
        false,
    ));
    edited.name = "Renamed".to_owned();
    let (server, _, _) = edited.build_submission().expect("a valid server");
    assert_eq!(server.id, "p1");
    assert_eq!(server.name, "Renamed");
}

#[test]
fn default_missing_needs_a_loaded_list() {
    let mut state = ProxySettingState {
        default_proxy_id: "p1".to_owned(),
        ..ProxySettingState::default()
    };
    assert!(!state.default_missing(), "nothing is loaded yet");

    state.loaded = true;
    assert!(state.default_missing(), "the loaded list has no p1");

    state.servers = vec![network_entry(
        "p1",
        "Office",
        ProxyKind::Socks5,
        "127.0.0.1",
        1080,
        None,
        false,
    )];
    assert!(!state.default_missing());

    state.default_proxy_id.clear();
    assert!(!state.default_missing(), "there is no default to miss");
}

/// Core storage is process-global, so the database scenarios run in a child
/// process with their own config root, as the workspace startup tests do. The
/// parent returns `None` once the child passed and cleans the root up.
fn isolated_storage_root(test: &str) -> Option<PathBuf> {
    let Some(root) = std::env::var_os(STORAGE_ROOT_ENV) else {
        let root = std::env::temp_dir().join(format!(
            "tterm-gpui-proxy-setting-{}-{test}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let name = child_test_name(test);
        let result =
            std::process::Command::new(std::env::current_exe().expect("the test binary path"))
                .args(["--exact", &name, "--nocapture"])
                .env(STORAGE_ROOT_ENV, &root)
                .output()
                .expect("run the isolated proxy settings test");
        let stdout = String::from_utf8_lossy(&result.stdout);
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            result.status.success() && stdout.contains("1 passed"),
            "{name}\n{stdout}\n{stderr}"
        );
        let _ = fs::remove_dir_all(&root);
        return None;
    };
    Some(PathBuf::from(root))
}

fn child_test_name(test: &str) -> String {
    let module = module_path!();
    let path = module
        .split_once("::")
        .map_or(module, |(_, without_crate)| without_crate);
    format!("{path}::{test}")
}

fn open_isolated_storage(root: &std::path::Path) {
    let paths = AppPaths {
        config_dir: root.join("config"),
        data_dir: root.join("data"),
        local_data_dir: root.join("local-data"),
        cache_dir: root.join("cache"),
        log_dir: root.join("logs"),
        download_dir: None,
        temp_dir: root.join("temp"),
    };
    tterm_core::config::paths::init_config_dir(&paths)
        .expect("initialize the isolated config directory");
    tterm_core::db::init().expect("open the isolated database");
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("test runtime")
}

fn save(runtime: &tokio::runtime::Runtime, secrets: &SecretStoreState, server: ProxyServer) {
    runtime
        .block_on(save_proxy(
            secrets.clone(),
            SaveProxyInput {
                server,
                password: None,
                clear_password: false,
            },
        ))
        .expect("save the proxy");
}

fn listed_ids(servers: &[ProxyServerEntry]) -> Vec<&str> {
    servers
        .iter()
        .map(|entry| entry.server.id.as_str())
        .collect()
}

fn seed_profile(id: &str, proxy: ProxyChoice) {
    let profile: SavedProfile = serde_json::from_value(serde_json::json!({
        "id": id,
        "name": id,
        "connection_type": "ssh",
        "host": "127.0.0.1",
        "port": 22,
        "username": "user",
        "auth_method": "password",
        "proxy": proxy,
    }))
    .expect("a seeded profile");
    tterm_core::db::write(|transaction| upsert_profile(transaction, &profile))
        .expect("store the seeded profile");
}

fn trusted_command_count() -> i64 {
    tterm_core::db::read(|connection| {
        connection
            .query_row("SELECT COUNT(*) FROM trusted_proxy_commands", [], |row| {
                row.get(0)
            })
            .map_err(|error| error.to_string())
    })
    .expect("count allowed proxy commands")
}

#[test]
fn stores_each_proxy_kind_and_allows_the_saved_command() {
    let Some(root) = isolated_storage_root("stores_each_proxy_kind_and_allows_the_saved_command")
    else {
        return;
    };
    open_isolated_storage(&root);
    let runtime = runtime();
    let secrets = SecretStoreState::new();

    save(
        &runtime,
        &secrets,
        network_entry(
            "socks",
            "Office",
            ProxyKind::Socks5,
            "127.0.0.1",
            1080,
            Some("alice"),
            false,
        )
        .server,
    );
    save(
        &runtime,
        &secrets,
        network_entry(
            "http",
            "Corp",
            ProxyKind::Http,
            "proxy.corp",
            8080,
            None,
            false,
        )
        .server,
    );
    save(
        &runtime,
        &secrets,
        command_entry("command", "Cloudflare", false).server,
    );

    let servers = runtime
        .block_on(load_proxies(secrets.clone()))
        .expect("list the proxies");
    assert_eq!(listed_ids(&servers), ["socks", "http", "command"]);
    assert_eq!(servers[0].server.username.as_deref(), Some("alice"));
    assert_eq!(servers[1].server.host, "proxy.corp");
    assert_eq!(servers[2].server.command.as_deref(), Some(COMMAND));
    assert!(!servers.iter().any(|entry| entry.has_password));
    assert_eq!(trusted_command_count(), 1, "a typed command is allowed");

    seed_profile("direct", ProxyChoice::Direct);
    seed_profile("default", ProxyChoice::Default);
    seed_profile(
        "office",
        ProxyChoice::Server {
            id: "socks".to_owned(),
        },
    );
    seed_profile(
        "other",
        ProxyChoice::Server {
            id: "other".to_owned(),
        },
    );
    assert_eq!(count_profiles_using_proxy_in_db("socks"), 1);
    assert_eq!(count_profiles_using_proxy_in_db("other"), 1);
    assert_eq!(count_profiles_using_proxy_in_db("missing"), 0);

    let pending = runtime.block_on(prepare_delete(servers[0].clone()));
    assert_eq!(pending.server.server.id, "socks");
    assert_eq!(pending.profile_count, 1);
}

#[test]
fn deleting_the_default_proxy_clears_the_default_and_deleting_another_keeps_it() {
    let Some(root) = isolated_storage_root(
        "deleting_the_default_proxy_clears_the_default_and_deleting_another_keeps_it",
    ) else {
        return;
    };
    open_isolated_storage(&root);
    let runtime = runtime();
    let secrets = SecretStoreState::new();

    for server in [
        network_entry(
            "a",
            "Office",
            ProxyKind::Socks5,
            "127.0.0.1",
            1080,
            None,
            false,
        ),
        network_entry("b", "Lab", ProxyKind::Http, "proxy.lab", 8080, None, false),
    ] {
        save(&runtime, &secrets, server.server);
    }
    tterm_core::config::default_proxy_file::save_default_proxy_id("a")
        .expect("save the default proxy");
    assert_eq!(
        tterm_core::config::load_config_file()
            .expect("load the config")
            .default_proxy_id,
        "a"
    );

    let was_default = {
        {
            tterm_core::config::load_config_file()
                .expect("load the config")
                .default_proxy_id
        }
    } == "b";
    let (servers, clear) = runtime
        .block_on(delete_proxy(secrets.clone(), "b".to_owned(), was_default))
        .expect("delete the other proxy");
    assert!(!clear);
    assert_eq!(listed_ids(&servers), ["a"]);
    if clear {
        tterm_core::config::default_proxy_file::save_default_proxy_id("")
            .expect("clear the default proxy");
    }
    assert_eq!(
        tterm_core::config::load_config_file()
            .expect("load the config")
            .default_proxy_id,
        "a",
        "deleting another proxy keeps the default"
    );

    let was_default = {
        {
            tterm_core::config::load_config_file()
                .expect("load the config")
                .default_proxy_id
        }
    } == "a";
    let (servers, clear) = runtime
        .block_on(delete_proxy(secrets.clone(), "a".to_owned(), was_default))
        .expect("delete the default proxy");
    assert!(clear, "the caller must clear the deleted default");
    assert!(servers.is_empty());
    if clear {
        tterm_core::config::default_proxy_file::save_default_proxy_id("")
            .expect("clear the default proxy");
    }
    assert_eq!(
        tterm_core::config::load_config_file()
            .expect("load the config")
            .default_proxy_id,
        ""
    );
}

#[gpui_kit::test]
async fn saving_the_default_proxy_publishes_it_only_after_the_write_succeeds(
    cx: &mut gpui_kit::TestAppContext,
) {
    let runtime = runtime();
    let writes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let recorded = std::sync::Arc::clone(&writes);
    let writer: crate::config_state::DefaultProxyWriter = std::sync::Arc::new(move |id| {
        recorded.lock().expect("default proxy writes").push(id);
        Ok(())
    });
    let state = cx.update(|cx| {
        cx.new(|_| {
            crate::config_state::ConfigState::with_default_proxy_writer(
                tterm_core::config::AppConfig::default(),
                runtime.handle(),
                writer,
            )
        })
    });
    cx.executor().allow_parking();

    let result = cx
        .update(|cx| set_default_proxy(&state, "office".to_owned(), cx))
        .await;

    assert_eq!(result, Ok(()));
    assert_eq!(*writes.lock().expect("default proxy writes"), ["office"]);
    assert_eq!(
        cx.read(|app| state.read(app).config().default_proxy_id.clone()),
        "office"
    );
}
