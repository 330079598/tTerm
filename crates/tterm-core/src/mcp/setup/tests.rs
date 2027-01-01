use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

use super::bridge;
use super::clients::config_path;
use super::edits::read_client;
use super::*;

struct Fixture {
    _dir: TempDir,
    #[cfg(unix)]
    root: PathBuf,
    #[cfg(unix)]
    home: PathBuf,
    env: SetupEnvironment,
    exe: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        Self::with_home_name("home")
    }

    fn with_home_name(name: &str) -> Self {
        let dir = tempfile::tempdir().expect("temporary directory");
        let root = dir.path().to_path_buf();
        let home = root.join(name);
        // Windows keeps the bridge under local app data, so it carries the same name.
        let local = root.join(format!("local-data-{name}"));
        fs::create_dir_all(&home).expect("home directory");
        fs::create_dir_all(&local).expect("local data directory");
        let exe = root.join("fake app");
        fs::write(
            &exe,
            "#!/bin/sh\nprintf 'arg:%s\\n' \"$*\"\ncat\nprintf 'stderr-line\\n' >&2\n",
        )
        .expect("fake executable");
        set_executable(&exe);
        #[cfg(unix)]
        let fixture_home = home.clone();
        let env =
            SetupEnvironment::from_parts(Some(home), Some(local), BTreeMap::new(), Vec::new());
        Self {
            _dir: dir,
            #[cfg(unix)]
            root,
            #[cfg(unix)]
            home: fixture_home,
            env,
            exe,
        }
    }

    fn config(&self, client: McpClient) -> PathBuf {
        config_path(&self.env, client).expect("config path")
    }

    fn write_config(&self, client: McpClient, text: &str) -> PathBuf {
        let path = self.config(client);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("config directory");
        }
        fs::write(&path, text).expect("config file");
        path
    }
}

fn set_executable(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("executable mode");
    }
    #[cfg(not(unix))]
    let _ = path;
}

fn json_file(path: &Path) -> serde_json::Value {
    serde_json::from_str(&fs::read_to_string(path).expect("read JSON")).expect("parse JSON")
}

fn companion_name() -> &'static str {
    if cfg!(windows) {
        "tterm-mcp.exe"
    } else {
        "tterm-mcp"
    }
}

fn desktop_path_file(shim: &Path) -> PathBuf {
    shim.parent()
        .expect("shim parent")
        .join(bridge::DESKTOP_PATH_FILE)
}

#[test]
fn companion_bridge_executable_finds_a_sibling_file_but_not_itself() {
    let fixture = Fixture::new();
    let parent = fixture.exe.parent().expect("executable parent");
    let companion = parent.join(companion_name());
    assert_eq!(bridge::companion_bridge_executable(&fixture.exe), None);

    fs::write(&companion, "#!/bin/sh\nexit 0\n").expect("companion bridge");
    set_executable(&companion);
    assert_eq!(
        bridge::companion_bridge_executable(&fixture.exe),
        Some(companion.clone())
    );
    assert_eq!(bridge::companion_bridge_executable(&companion), None);
}

#[test]
fn refresh_shim_prefers_the_companion_bridge_and_records_the_desktop_path() {
    let fixture = Fixture::new();
    let parent = fixture.exe.parent().expect("executable parent");
    let companion = parent.join(companion_name());
    fs::write(&companion, "companion-bridge-contents\n").expect("companion bridge");
    set_executable(&companion);

    let shim = refresh_bridge_shim_in(&fixture.env, &fixture.exe).expect("refresh shim");
    #[cfg(unix)]
    assert_eq!(
        fs::read_to_string(&shim).expect("shim text"),
        bridge::shim_content(&companion).expect("expected shim content")
    );
    #[cfg(windows)]
    assert_eq!(
        fs::read(&shim).expect("shim contents"),
        fs::read(&companion).expect("companion contents")
    );
    assert_eq!(
        fs::read_to_string(desktop_path_file(&shim)).expect("desktop path"),
        fixture.exe.to_string_lossy()
    );
}

#[test]
fn refresh_shim_falls_back_to_the_executable_and_records_the_desktop_path() {
    let fixture = Fixture::new();
    let shim = refresh_bridge_shim_in(&fixture.env, &fixture.exe).expect("refresh shim");
    #[cfg(unix)]
    assert_eq!(
        fs::read_to_string(&shim).expect("shim text"),
        bridge::shim_content(&fixture.exe).expect("expected shim content")
    );
    #[cfg(windows)]
    assert_eq!(
        fs::read(&shim).expect("shim contents"),
        fs::read(&fixture.exe).expect("executable contents")
    );
    assert_eq!(
        fs::read_to_string(desktop_path_file(&shim)).expect("desktop path"),
        fixture.exe.to_string_lossy()
    );
}

#[cfg(unix)]
#[test]
fn unix_shim_uses_exec_forwards_arguments_and_keeps_stdio() {
    let fixture = Fixture::new();
    let shim = refresh_bridge_shim_in(&fixture.env, &fixture.exe).expect("refresh shim");
    let content = fs::read_to_string(&shim).expect("shim text");
    assert!(content.contains("\nexec "), "{content}");
    assert!(!content.contains('&'), "{content}");
    assert!(!content.contains("/dev/null"), "{content}");
    assert!(!content.contains("2>"), "{content}");

    let mut child = std::process::Command::new(&shim)
        .args(["one two", "--mcp"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn shim");
    use std::io::Write;
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(b"hello-stdio\n")
        .expect("write stdin");
    let output = child.wait_with_output().expect("wait shim");
    assert!(output.status.success(), "{:?}", output.status);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stdout.contains("arg:one two --mcp"), "{stdout}");
    assert!(stdout.contains("hello-stdio"), "{stdout}");
    assert!(stderr.contains("stderr-line"), "{stderr}");
}

#[test]
fn json_add_preserves_other_servers_and_removal_deletes_only_ours() {
    let fixture = Fixture::new();
    let path = fixture.write_config(
        McpClient::Cursor,
        r#"{
  "theme": "dark",
  "mcpServers": {
    "other": { "command": "/bin/other", "args": ["serve"] }
  }
}
"#,
    );
    add_client_in(&fixture.env, &fixture.exe, McpClient::Cursor).expect("add cursor");
    let value = json_file(&path);
    let shim = bridge::stable_bridge_path(&fixture.env).expect("stable path");
    let server = &value["mcpServers"]["tTerm"];
    assert_eq!(server["type"], "stdio");
    assert_eq!(server["command"], shim.to_string_lossy().as_ref());
    assert_eq!(server["args"], serde_json::json!(["--mcp"]));
    assert_eq!(value["theme"], "dark");
    assert_eq!(value["mcpServers"]["other"]["command"], "/bin/other");

    remove_client_in(&fixture.env, McpClient::Cursor).expect("remove cursor");
    let value = json_file(&path);
    assert_eq!(value["theme"], "dark");
    assert_eq!(value["mcpServers"]["other"]["command"], "/bin/other");
    assert!(value["mcpServers"].get("tTerm").is_none());
}

#[test]
fn json_edit_backs_up_the_previous_file() {
    let fixture = Fixture::new();
    let original = "{\n  \"mcpServers\": {\n    \"other\": { \"command\": \"x\" }\n  }\n}\n";
    let path = fixture.write_config(McpClient::Pi, original);
    add_client_in(&fixture.env, &fixture.exe, McpClient::Pi).expect("add pi");
    let backup = path.with_file_name("mcp.json.tterm-bak");
    assert_eq!(fs::read_to_string(backup).expect("backup"), original);
}

#[test]
fn toml_add_preserves_comments_and_other_servers() {
    let fixture = Fixture::new();
    let path = fixture.write_config(
        McpClient::Codex,
        "# keep this comment\n\n[mcp_servers.other]\ncommand = \"/bin/other\"\nargs = [\"serve\"]\n\n[other_section]\nvalue = 1\n",
    );
    add_client_in(&fixture.env, &fixture.exe, McpClient::Codex).expect("add codex");
    let text = fs::read_to_string(&path).expect("toml text");
    assert!(text.contains("# keep this comment"), "{text}");
    assert!(text.contains("[mcp_servers.other]"), "{text}");
    assert!(text.contains("[other_section]"), "{text}");
    let document: toml_edit::DocumentMut = text.parse().expect("valid TOML");
    let shim = bridge::stable_bridge_path(&fixture.env).expect("stable path");
    let servers = document["mcp_servers"].as_table().expect("servers table");
    assert_eq!(servers["tTerm"]["command"].as_str(), shim.to_str());
    assert_eq!(
        servers["tTerm"]["args"]
            .as_array()
            .expect("args")
            .iter()
            .filter_map(|value| value.as_str())
            .collect::<Vec<_>>(),
        ["--mcp"]
    );
    assert_eq!(servers["other"]["command"].as_str(), Some("/bin/other"));

    remove_client_in(&fixture.env, McpClient::Codex).expect("remove codex");
    let text = fs::read_to_string(&path).expect("toml text after remove");
    assert!(text.contains("# keep this comment"), "{text}");
    assert!(text.contains("[mcp_servers.other]"), "{text}");
    let document: toml_edit::DocumentMut = text.parse().expect("valid TOML after remove");
    let servers = document["mcp_servers"].as_table().expect("servers table");
    assert!(servers.get("tTerm").is_none());
    assert!(servers.get("other").is_some());
}

#[test]
fn opencode_writes_v2_for_a_new_file_and_preserves_other_servers() {
    let fixture = Fixture::new();
    let path = fixture.config(McpClient::OpenCode);
    add_client_in(&fixture.env, &fixture.exe, McpClient::OpenCode).expect("add opencode");
    assert_eq!(
        path.file_name().and_then(|name| name.to_str()),
        Some("opencode.json")
    );
    let shim = bridge::stable_bridge_path(&fixture.env).expect("stable path");
    let value = json_file(&path);
    let entry = &value["mcp"]["servers"]["tTerm"];
    assert_eq!(entry["type"], "local");
    assert_eq!(entry["command"][0], shim.to_string_lossy().as_ref());
    assert_eq!(entry["command"][1], "--mcp");
    assert!(entry.get("enabled").is_none());
    assert!(value["mcp"].get("tTerm").is_none());

    let mut value = value;
    value["mcp"]["servers"]["other"] = serde_json::json!({
        "type": "local",
        "command": ["/bin/other"]
    });
    fs::write(&path, serde_json::to_string_pretty(&value).unwrap()).expect("write v2");
    add_client_in(&fixture.env, &fixture.exe, McpClient::OpenCode).expect("replace opencode");
    let value = json_file(&path);
    assert_eq!(value["mcp"]["servers"]["other"]["command"][0], "/bin/other");

    remove_client_in(&fixture.env, McpClient::OpenCode).expect("remove opencode");
    let value = json_file(&path);
    assert!(value["mcp"]["servers"].get("tTerm").is_none());
    assert_eq!(value["mcp"]["servers"]["other"]["command"][0], "/bin/other");
}

#[test]
fn opencode_writes_v2_when_mcp_has_settings_but_no_direct_servers() {
    let fixture = Fixture::new();
    let path = fixture.write_config(
        McpClient::OpenCode,
        r#"{
  "mcp": {
    "timeout": 30000
  }
}
"#,
    );
    add_client_in(&fixture.env, &fixture.exe, McpClient::OpenCode).expect("add opencode");
    let value = json_file(&path);
    assert_eq!(value["mcp"]["timeout"], 30000);
    assert!(value["mcp"]["servers"]["tTerm"].is_object());
    assert!(value["mcp"].get("tTerm").is_none());
}

#[test]
fn legacy_codex_name_survives_repair_without_creating_a_second_server() {
    let fixture = Fixture::new();
    let client = McpClient::Codex;
    let path = fixture.write_config(client, "[mcp_servers.tterm]\ncommand = '/old/app'\n");
    repair_client_in(&fixture.env, &fixture.exe, client).expect("repair legacy server");
    let text = fs::read_to_string(&path).expect("read repaired config");
    let document: toml_edit::DocumentMut = text.parse().expect("valid TOML");
    let servers = document["mcp_servers"].as_table().expect("servers");
    let shim = bridge::stable_bridge_path(&fixture.env).expect("bridge");
    assert_eq!(servers["tterm"]["command"].as_str(), shim.to_str());
    assert!(!servers.contains_key("tTerm"));
    remove_client_in(&fixture.env, client).expect("remove legacy server");
    assert!(
        !fs::read_to_string(path)
            .expect("read config")
            .contains("tterm")
    );
}

#[test]
fn opencode_writes_v1_when_the_existing_file_uses_v1_and_removes_it() {
    let fixture = Fixture::new();
    let path = fixture.write_config(
        McpClient::OpenCode,
        r#"{
  "mcp": {
    "tterm": {
      "type": "local",
      "command": ["/old/app", "--mcp"],
      "enabled": true
    },
    "other": { "type": "local", "command": ["/bin/other"] }
  }
}
"#,
    );
    add_client_in(&fixture.env, &fixture.exe, McpClient::OpenCode).expect("add v1");
    let shim = bridge::stable_bridge_path(&fixture.env).expect("stable path");
    let value = json_file(&path);
    let entry = &value["mcp"]["tterm"];
    assert_eq!(entry["type"], "local");
    assert_eq!(entry["command"][0], shim.to_string_lossy().as_ref());
    assert_eq!(entry["command"][1], "--mcp");
    assert_eq!(entry["enabled"], true);
    assert!(value["mcp"].get("servers").is_none());
    assert_eq!(value["mcp"]["other"]["command"][0], "/bin/other");

    remove_client_in(&fixture.env, McpClient::OpenCode).expect("remove v1");
    let value = json_file(&path);
    assert!(value["mcp"].get("tterm").is_none());
    assert_eq!(value["mcp"]["other"]["command"][0], "/bin/other");
}

#[test]
fn opencode_jsonc_with_comments_is_refused_and_left_unchanged() {
    let fixture = Fixture::new();
    let path = fixture
        .config(McpClient::OpenCode)
        .with_file_name("opencode.jsonc");
    fs::create_dir_all(path.parent().expect("config directory")).expect("config directory");
    fs::write(&path, "{\n  // keep this comment\n  \"mcp\": {}\n}\n").expect("config file");
    let original = fs::read_to_string(&path).expect("original");
    let error = add_client_in(&fixture.env, &fixture.exe, McpClient::OpenCode)
        .expect_err("comments must be refused");
    assert!(error.contains("comments"), "{error}");
    assert!(error.contains(&path.display().to_string()), "{error}");
    assert_eq!(fs::read_to_string(&path).expect("unchanged"), original);
    assert!(
        !fixture
            .config(McpClient::OpenCode)
            .with_file_name("opencode.json")
            .exists()
    );
}

#[test]
fn paths_with_spaces_survive_json_toml_and_the_snippet_as_one_argument() {
    let fixture = Fixture::with_home_name("home with space");
    let shim = bridge::stable_bridge_path(&fixture.env).expect("stable path");
    assert!(shim.to_string_lossy().contains(' '));
    let shim_text = shim.to_string_lossy().to_string();

    add_client_in(&fixture.env, &fixture.exe, McpClient::Cursor).expect("add cursor");
    let cursor = json_file(&fixture.config(McpClient::Cursor));
    assert_eq!(cursor["mcpServers"]["tTerm"]["command"], shim_text.as_str());

    add_client_in(&fixture.env, &fixture.exe, McpClient::Codex).expect("add codex");
    let text = fs::read_to_string(fixture.config(McpClient::Codex)).expect("codex toml");
    let document: toml_edit::DocumentMut = text.parse().expect("valid TOML");
    let table = &document["mcp_servers"]["tTerm"];
    assert_eq!(table["command"].as_str(), Some(shim_text.as_str()));
    let args = table["args"].as_array().expect("args");
    assert_eq!(args.len(), 1);
    assert_eq!(args.get(0).and_then(|value| value.as_str()), Some("--mcp"));

    add_client_in(&fixture.env, &fixture.exe, McpClient::OpenCode).expect("add opencode");
    let opencode = json_file(&fixture.config(McpClient::OpenCode));
    let command = &opencode["mcp"]["servers"]["tTerm"]["command"];
    assert_eq!(command.as_array().map(Vec::len), Some(2));
    assert_eq!(command[0], shim_text.as_str());
    assert_eq!(command[1], "--mcp");

    let snippet = configuration_snippet(&shim).expect("snippet");
    let value: serde_json::Value = serde_json::from_str(&snippet).expect("valid snippet");
    assert_eq!(value["mcpServers"]["tTerm"]["command"], shim_text.as_str());
    assert_eq!(
        value["mcpServers"]["tTerm"]["args"],
        serde_json::json!(["--mcp"])
    );
}

#[cfg(unix)]
#[test]
fn cli_add_passes_the_shim_and_mcp_as_separate_arguments() {
    let mut fixture = Fixture::with_home_name("home with space");
    let bin = fixture.root.join("bin");
    fs::create_dir_all(&bin).expect("bin");
    let capture = fixture.root.join("claude-args.txt");
    let script = format!(
        "#!/bin/sh\nfor arg in \"$@\"; do printf '%s\\n' \"$arg\"; done > '{}'\nexit 0\n",
        capture.display()
    );
    let claude = bin.join("claude");
    fs::write(&claude, script).expect("fake claude");
    set_executable(&claude);
    fixture.env.path_dirs = vec![bin];

    add_client_in(&fixture.env, &fixture.exe, McpClient::ClaudeCode).expect("add via cli");
    let shim = bridge::stable_bridge_path(&fixture.env).expect("stable path");
    let captured = fs::read_to_string(&capture).expect("captured args");
    let args: Vec<&str> = captured.lines().collect();
    assert_eq!(
        args,
        [
            "mcp",
            "add",
            "--scope",
            "user",
            "--transport",
            "stdio",
            "tTerm",
            "--",
            shim.to_str().expect("shim UTF-8"),
            "--mcp",
        ]
    );
    assert!(!fixture.home.join(".claude.json").exists());
}

#[test]
fn stale_command_is_detected_and_repair_rewrites_only_ours() {
    let fixture = Fixture::new();
    refresh_bridge_shim_in(&fixture.env, &fixture.exe).expect("refresh shim");
    let shim = bridge::stable_bridge_path(&fixture.env).expect("stable path");
    let path = fixture.write_config(
        McpClient::Cursor,
        r#"{
  "mcpServers": {
    "tterm": { "type": "stdio", "command": "/old/path", "args": ["--mcp"] },
    "other": { "command": "/bin/other" }
  }
}
"#,
    );
    let status = setup_status_in(&fixture.env).expect("status");
    let cursor = status
        .clients
        .iter()
        .find(|row| row.client == McpClient::Cursor)
        .expect("cursor row");
    assert!(cursor.detected);
    assert!(cursor.configured);
    assert!(cursor.stale);

    repair_client_in(&fixture.env, &fixture.exe, McpClient::Cursor).expect("repair cursor");
    let value = json_file(&path);
    assert_eq!(
        value["mcpServers"]["tterm"]["command"],
        shim.to_string_lossy().as_ref()
    );
    assert_eq!(value["mcpServers"]["other"]["command"], "/bin/other");
    let status = setup_status_in(&fixture.env).expect("status after repair");
    let cursor = status
        .clients
        .iter()
        .find(|row| row.client == McpClient::Cursor)
        .expect("cursor row");
    assert!(!cursor.stale);
}

#[test]
fn missing_shim_is_stale_and_repair_recreates_it() {
    let fixture = Fixture::new();
    let shim = bridge::stable_bridge_path(&fixture.env).expect("stable path");
    fixture.write_config(
        McpClient::Cursor,
        &format!(
            "{{\n  \"mcpServers\": {{\n    \"tterm\": {{ \"command\": \"{}\", \"args\": [\"--mcp\"] }}\n  }}\n}}\n",
            shim.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"")
        ),
    );
    let status = setup_status_in(&fixture.env).expect("status");
    let cursor = status
        .clients
        .iter()
        .find(|row| row.client == McpClient::Cursor)
        .expect("cursor row");
    assert!(cursor.configured);
    assert!(cursor.stale);

    repair_client_in(&fixture.env, &fixture.exe, McpClient::Cursor).expect("repair");
    assert!(shim.exists(), "repair must recreate the shim");
    let status = setup_status_in(&fixture.env).expect("status after repair");
    let cursor = status
        .clients
        .iter()
        .find(|row| row.client == McpClient::Cursor)
        .expect("cursor row");
    assert!(!cursor.stale);
    let _ = read_client(&fixture.env, McpClient::Cursor).expect("read cursor");
}

#[cfg(unix)]
#[test]
fn a_shim_pointing_at_a_deleted_executable_is_stale_and_repair_updates_it() {
    let fixture = Fixture::new();
    let shim = refresh_bridge_shim_in(&fixture.env, &fixture.exe).expect("refresh shim");
    fixture.write_config(
        McpClient::Cursor,
        &format!(
            "{{\n  \"mcpServers\": {{\n    \"tterm\": {{ \"type\": \"stdio\", \"command\": \"{}\", \"args\": [\"--mcp\"] }}\n  }}\n}}\n",
            shim.to_string_lossy()
        ),
    );
    fs::remove_file(&fixture.exe).expect("remove fake executable");
    let status = setup_status_in(&fixture.env).expect("status");
    let cursor = status
        .clients
        .iter()
        .find(|row| row.client == McpClient::Cursor)
        .expect("cursor row");
    assert!(cursor.stale, "a deleted shim target must be stale");

    fs::write(&fixture.exe, "#!/bin/sh\nexit 0\n").expect("recreate executable");
    set_executable(&fixture.exe);
    repair_client_in(&fixture.env, &fixture.exe, McpClient::Cursor).expect("repair");
    let status = setup_status_in(&fixture.env).expect("status after repair");
    let cursor = status
        .clients
        .iter()
        .find(|row| row.client == McpClient::Cursor)
        .expect("cursor row");
    assert!(!cursor.stale);
}

#[test]
fn damaged_config_is_left_untouched_and_the_error_names_the_file() {
    let fixture = Fixture::new();
    let path = fixture.write_config(McpClient::Cursor, "{ not valid json");
    let error = add_client_in(&fixture.env, &fixture.exe, McpClient::Cursor)
        .expect_err("damaged config must fail");
    assert!(error.contains(&path.display().to_string()), "{error}");
    assert_eq!(
        fs::read_to_string(&path).expect("unchanged"),
        "{ not valid json"
    );
}

#[test]
fn unresolved_home_or_local_data_fails_without_fallback() {
    let env = SetupEnvironment::from_parts(None, None, BTreeMap::new(), Vec::new());
    assert!(bridge::stable_bridge_path(&env).is_err());
    assert!(setup_status_in(&env).is_err());
}

#[test]
fn uninstall_cleans_one_click_clients_and_only_owned_bridge_files() {
    let f = Fixture::new();
    f.write_config(
        McpClient::Codex,
        "# preserve\n[mcp_servers.other]\ncommand = 'other'\n",
    );
    f.write_config(
        McpClient::OpenCode,
        r#"{"mcp":{"other":{"type":"local","command":["other"]}}}"#,
    );
    for client in McpClient::ALL {
        add_client_in(&f.env, &f.exe, client).unwrap();
        assert_eq!(read_client(&f.env, client).unwrap().name, Some("tTerm"));
    }
    let shim = bridge::stable_bridge_path(&f.env).unwrap();
    let other = shim.with_file_name("keep.txt");
    fs::write(&other, "keep").unwrap();
    uninstall::clean(&f.env, &f.exe).unwrap();
    uninstall::clean(&f.env, &f.exe).unwrap();
    for client in McpClient::ALL {
        assert_eq!(read_client(&f.env, client).unwrap().name, None);
    }
    assert!(!shim.exists());
    assert!(!desktop_path_file(&shim).exists());
    assert_eq!(fs::read_dir(shim.parent().unwrap()).unwrap().count(), 1);
    assert!(other.exists());
    let codex = fs::read_to_string(f.config(McpClient::Codex)).unwrap();
    assert!(codex.contains("# preserve") && codex.contains("mcp_servers.other"));
    assert_eq!(
        json_file(&f.config(McpClient::OpenCode))["mcp"]["other"]["type"],
        "local"
    );
}

#[test]
fn uninstall_respects_manual_entries_and_another_installation() {
    let f = Fixture::new();
    let shim = refresh_bridge_shim_in(&f.env, &f.exe).unwrap();
    let manual = configuration_snippet(&shim).unwrap();
    let path = f.write_config(McpClient::Pi, &manual);
    add_client_in(&f.env, &f.exe, McpClient::Cursor).unwrap();
    let custom = f.write_config(
        McpClient::Cursor,
        r#"{"mcpServers":{"tTerm":{"command":"other","args":["--mcp"],"type":"stdio"}}}"#,
    );
    add_client_in(&f.env, &f.exe, McpClient::ClaudeCode).unwrap();
    let restricted = f.write_config(
        McpClient::ClaudeCode,
        &manual.replace("--mcp", r#"--mcp", "--read-only"#),
    );
    add_client_in(&f.env, &f.exe, McpClient::OpenCode).unwrap();
    uninstall::clean(&f.env, &f.exe.with_file_name("different")).unwrap();
    assert!(shim.exists());
    assert!(
        read_client(&f.env, McpClient::OpenCode)
            .unwrap()
            .name
            .is_some()
    );
    uninstall::clean(&f.env, &f.exe).unwrap();
    assert!(
        read_client(&f.env, McpClient::OpenCode)
            .unwrap()
            .name
            .is_none()
    );
    assert_eq!(fs::read_to_string(path).unwrap(), manual);
    assert_eq!(
        json_file(&custom)["mcpServers"]["tTerm"]["command"],
        "other"
    );
    assert_eq!(
        json_file(&restricted)["mcpServers"]["tTerm"]["args"][1],
        "--read-only"
    );
}

#[test]
fn uninstall_matches_legacy_entries_and_continues_after_an_invalid_config() {
    let f = Fixture::new();
    let shim = refresh_bridge_shim_in(&f.env, &f.exe).unwrap();
    let old = configuration_snippet(&shim)
        .unwrap()
        .replace(r#""tTerm":"#, r#""tterm":"#);
    let path = f.write_config(McpClient::Pi, &old);
    add_client_in(&f.env, &f.exe, McpClient::Codex).unwrap();
    let broken = f.write_config(McpClient::Codex, "[invalid");
    assert!(uninstall::clean(&f.env, &f.exe).is_err());
    assert_eq!(fs::read_to_string(broken).unwrap(), "[invalid");
    assert!(json_file(&path)["mcpServers"].get("tterm").is_none());
    assert!(!shim.exists());
}

#[test]
fn uninstall_uses_the_original_codex_home() {
    let mut f = Fixture::new();
    let dir = f.exe.with_file_name("custom-codex");
    f.env
        .env
        .insert("CODEX_HOME".into(), dir.to_string_lossy().into_owned());
    add_client_in(&f.env, &f.exe, McpClient::Codex).unwrap();
    let path = f.config(McpClient::Codex);
    f.env.env.remove("CODEX_HOME");
    uninstall::clean(&f.env, &f.exe).unwrap();
    assert!(!fs::read_to_string(path).unwrap().contains("tTerm"));
}
