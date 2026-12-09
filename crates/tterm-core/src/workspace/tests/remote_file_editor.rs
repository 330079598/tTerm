//! Remote file editor tabs, checked against `useTabOpeners.ts`.

use serde_json::json;

use crate::sftp::entry::SftpDirectoryEntry;
use crate::workspace::remote_file_editor::{
    connection_key, connection_label, is_editor_for, remote_file_tab,
};
use crate::workspace::tab::{ConnectionType, Tab, TabConnection, TabType};

fn connection(profile_id: Option<&str>, host: &str, username: &str, port: u32) -> TabConnection {
    let mut connection = TabConnection::default();
    connection.set_connection_type(Some(ConnectionType::Ssh));
    connection.set_profile_id(profile_id.map(str::to_owned));
    connection.set_profile_name(profile_id.map(|id| format!("{id} profile")));
    connection.set_host(Some(host.to_owned()));
    connection.set_username(Some(username.to_owned()));
    connection.set_port(Some(port));
    connection
}

fn entry(path: &str, name: &str) -> SftpDirectoryEntry {
    SftpDirectoryEntry {
        name: name.to_owned(),
        path: path.to_owned(),
        is_dir: false,
        is_symlink: false,
        size: Some(7),
        modified_at: Some(1_700_000_000_000),
        permissions: None,
        mode: None,
        owner: None,
        group: None,
    }
}

#[test]
fn a_saved_connection_is_keyed_by_its_profile_and_working_as_root_is_another_identity() {
    let mut saved = connection(Some("prod"), "db.internal", "deploy", 22);
    assert_eq!(connection_key(&saved), "profile:prod");

    saved.set_sftp_sudo(Some(true));
    assert_eq!(connection_key(&saved), "profile:prod:sudo");
}

#[test]
fn a_quick_connection_is_keyed_by_its_trimmed_account_and_port() {
    let connection = connection(None, " host.example ", " user ", 22);
    assert_eq!(connection_key(&connection), "target:user@host.example:22");

    let mut other = connection.clone();
    other.set_port(Some(2222));
    assert_eq!(connection_key(&other), "target:user@host.example:2222");

    other.set_sftp_sudo(Some(true));
    assert_eq!(connection_key(&other), "target:user@host.example:2222:sudo");

    let mut unnamed = TabConnection::default();
    unnamed.set_profile_id(Some(String::new()));
    assert_eq!(connection_key(&unnamed), "target:@:22");
}

#[test]
fn the_connection_label_names_the_profile_or_the_user_host_and_port() {
    let mut connection = connection(Some("prod"), "db.internal", "deploy", 2222);
    assert_eq!(
        connection_label(&connection).as_deref(),
        Some("prod profile")
    );

    connection.set_profile_name(None);
    connection.set_port(Some(22));
    assert_eq!(
        connection_label(&connection).as_deref(),
        Some(concat!("deploy", "@", "db.internal"))
    );

    connection.set_port(Some(2222));
    assert_eq!(
        connection_label(&connection).as_deref(),
        Some(concat!("deploy", "@", "db.internal", ":2222"))
    );

    connection.set_username(Some(String::new()));
    assert_eq!(
        connection_label(&connection).as_deref(),
        Some("db.internal:2222")
    );
    connection.set_host(None);
    assert_eq!(connection_label(&connection), None);
}

#[test]
fn an_editor_tab_keeps_its_source_connection_and_file_metadata() {
    let mut connection = connection(None, "host.example", "user", 2222);
    connection.set_sftp_sudo(Some(true));
    let entry = entry("/srv/app.log", "app.log");
    let tab = remote_file_tab("tab-4", "sftp-1", &connection, &entry);

    assert_eq!(tab.id, "tab-4");
    assert_eq!(tab.title, "app.log");
    assert_eq!(tab.tab_type, TabType::RemoteFileEditor);
    assert_eq!(tab.is_modified, Some(false));
    assert_eq!(tab.has_connected, Some(true));
    assert_eq!(tab.session_nonce, Some(0));
    assert_eq!(
        tab.connection.as_ref().and_then(|saved| saved.sftp_sudo),
        Some(true)
    );
    let remote_file = tab.remote_file.as_ref().expect("the file's metadata");
    assert_eq!(
        remote_file
            .get("sourceTabId")
            .and_then(|value| value.as_str()),
        Some("sftp-1")
    );
    assert_eq!(
        remote_file
            .get("connectionKey")
            .and_then(|value| value.as_str()),
        Some("target:user@host.example:2222:sudo")
    );
    assert_eq!(
        remote_file
            .get("connectionLabel")
            .and_then(|value| value.as_str()),
        Some("user@host.example:2222")
    );
    assert_eq!(
        remote_file.get("path").and_then(|value| value.as_str()),
        Some("/srv/app.log")
    );
    assert_eq!(
        remote_file.get("fileName").and_then(|value| value.as_str()),
        Some("app.log")
    );
    assert_eq!(
        remote_file.get("size").and_then(|value| value.as_u64()),
        Some(7)
    );
    assert_eq!(
        remote_file
            .get("modifiedAt")
            .and_then(|value| value.as_i64()),
        Some(1_700_000_000_000)
    );

    assert!(is_editor_for(
        &tab,
        "target:user@host.example:2222:sudo",
        "/srv/app.log"
    ));
    assert!(!is_editor_for(
        &tab,
        "target:user@host.example:2222",
        "/srv/app.log"
    ));
    assert!(!is_editor_for(
        &tab,
        "target:user@host.example:2222:sudo",
        "/srv/other.log"
    ));
}

#[test]
fn an_older_editor_tab_without_a_key_is_judged_by_the_connection_it_kept() {
    let mut tab = Tab::new("tab-5", "app.log", TabType::RemoteFileEditor);
    tab.set_connection(Some(connection(Some("prod"), "db.internal", "deploy", 22)));
    tab.set_remote_file(Some(json!({ "path": "/srv/app.log" })));

    assert!(is_editor_for(&tab, "profile:prod", "/srv/app.log"));
    assert!(!is_editor_for(&tab, "profile:staging", "/srv/app.log"));
    assert!(!is_editor_for(&tab, "profile:prod", "/srv/other.log"));

    let mut bare = Tab::new("tab-6", "app.log", TabType::RemoteFileEditor);
    bare.set_remote_file(Some(json!({ "path": "/srv/app.log" })));
    assert!(is_editor_for(&bare, "target:@:22", "/srv/app.log"));

    let mut other_type = Tab::new("tab-7", "app.log", TabType::Terminal);
    other_type.set_remote_file(Some(json!({ "path": "/srv/app.log" })));
    assert!(!is_editor_for(&other_type, "target:@:22", "/srv/app.log"));
}
