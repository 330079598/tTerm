//! Tests for the activity snapshot, temporary grant revocation and shutdown.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use tterm_core::config::mcp_file::{
    McpGrants, McpSettings, load_mcp_settings_in, save_mcp_settings_in,
};
use tterm_core::events::EventSink;
use tterm_core::events::recording::RecordingEventSink;
use tterm_core::identity::AppIdentity;
use tterm_core::mcp::{McpAccessLevel, TemporaryGrant, ToolClass};
use tterm_core::paths::AppPaths;
use tterm_core::profiles::launch::{McpHostRecord, SavedSshProfileSummary};
use tterm_core::prompts::PromptBroker;
use tterm_core::services::AppServices;
use tterm_core::services::app::AppLevelServices;
use tterm_core::services::session::SessionServices;
use tterm_core::services::sftp::SftpServices;
use tterm_core::services::shared::{PlatformServices, SharedServices};
use tterm_core::ssh::secret_store::types::SecretStoreState;
use tterm_platform::PlatformFuture;
use tterm_platform::clipboard::Clipboard;
use tterm_platform::drag::{DragOutItem, DragOutResult, FileDrag};
use tterm_platform::notifications::{
    AppBadge, NotificationPermission, NotificationRequest, Notifications, RgbaImage,
};
use tterm_platform::open::{ApplicationChoice, OpenTargets};
use tterm_platform::process::ProcessControl;
use tterm_platform::tray::{Tray, TrayModel};
use tterm_platform::updates::{AvailableUpdate, Updates};
use tterm_platform::verification::UserVerification;
use tterm_platform::window::MainWindow;

use tterm_mcp::backend::{CancelToken, ConnectionInfo, ToolCallContext};
use tterm_mcp::endpoint::activity::McpActivity;

use super::auth::{CallAuthorization, access_scope, authorize_call};
use super::catalog::Catalog;
use super::endpoint_host::McpEndpointHost;
use super::pump::PumpHandle;

struct TestContext {
    services: Arc<AppServices>,
    config_dir: PathBuf,
    _runtime: tokio::runtime::Runtime,
    _dir: tempfile::TempDir,
}

fn test_context(label: &str) -> TestContext {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let root = dir.path().join(label);
    let paths = Arc::new(AppPaths {
        config_dir: root.join("config"),
        data_dir: root.join("data"),
        local_data_dir: root.join("local-data"),
        cache_dir: root.join("cache"),
        log_dir: root.join("logs"),
        download_dir: Some(root.join("downloads")),
        temp_dir: root.join("temp"),
    });
    std::fs::create_dir_all(&paths.config_dir).expect("config dir");
    std::fs::create_dir_all(&paths.cache_dir).expect("cache dir");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("test runtime");
    let identity = Arc::new(AppIdentity {
        identifier: format!("test.mcp.{label}"),
        name: "test".to_string(),
        version: "0.0.0".to_string(),
    });
    let events: Arc<dyn EventSink> = Arc::new(RecordingEventSink::default());
    let prompts = Arc::new(PromptBroker::new(Arc::clone(&events)));
    let noop = Arc::new(NoopCapability);
    let services = Arc::new(AppServices {
        shared: SharedServices {
            paths: Arc::clone(&paths),
            identity,
            prompts,
            events,
            secrets: SecretStoreState::with_keyring_available(false),
            runtime: runtime.handle().clone(),
            platform: PlatformServices {
                notifications: noop.clone(),
                integration: Err("not available in tests".to_string()),
                badge: noop.clone(),
                tray: noop.clone(),
                file_drag: noop.clone(),
                main_window: noop.clone(),
                process: noop.clone(),
                verification: noop.clone(),
                updates: noop.clone(),
                open: noop.clone(),
                clipboard: noop,
            },
        },
        session: SessionServices {
            ptys: Default::default(),
            zmodem: Default::default(),
            zmodem_armed_send: Default::default(),
            zmodem_manual_detect: Default::default(),
            monitors: Default::default(),
            monitor_prompts: Arc::new(
                tterm_core::monitor::prompts::PendingMonitorPrompts::default(),
            ),
        },
        sftp: SftpServices {
            pool: Default::default(),
            transfer_cancel: Default::default(),
            external_edit: Arc::new(
                tterm_core::sftp::internal::api::external::ExternalEditState::default(),
            ),
        },
        app: AppLevelServices {
            tunnels: Arc::new(tterm_core::tunnel::manager::TunnelManager::default()),
            session_log: Arc::new(tterm_core::session_log::SessionLogState::default()),
            close_behavior: Arc::new(tterm_core::background::CloseBehaviorState::default()),
            quit: Arc::new(tterm_core::background::quit::QuitState::default()),
            exit_guard: Arc::new(tterm_core::background::exit_guard::ExitGuardState::default()),
            launch_dirs: Arc::new(tterm_core::launch_dir::LaunchDirs::default()),
            tray: Arc::new(tterm_core::background::tray::TrayState::default()),
            pending_updates: Arc::new(tterm_core::updater::PendingUpdateDownloads::default()),
        },
    });
    TestContext {
        services,
        config_dir: paths.config_dir.clone(),
        _runtime: runtime,
        _dir: dir,
    }
}

fn closed_pump() -> PumpHandle {
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    drop(receiver);
    PumpHandle::new(sender)
}

fn host(context: &TestContext) -> Arc<McpEndpointHost> {
    Arc::new(McpEndpointHost::new(
        Arc::clone(&context.services),
        closed_pump(),
    ))
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn confirm_catalog() -> Catalog {
    let mut grants = McpGrants::default();
    grants
        .hosts
        .insert("host-1".to_string(), McpAccessLevel::Confirm);
    Catalog {
        settings: McpSettings {
            enabled: true,
            default_access: McpAccessLevel::Hidden,
            access_ceiling: McpAccessLevel::Trusted,
            ..McpSettings::default()
        },
        grants,
        hosts: vec![McpHostRecord {
            summary: SavedSshProfileSummary {
                id: "host-1".to_string(),
                name: "prod-web".to_string(),
                username: Some("deploy".to_string()),
                host: Some("host-1.example.com".to_string()),
                port: Some(22),
                group_path: Some("prod/web".to_string()),
                auth_method: Some("key".to_string()),
                use_jump_host: None,
                jump_hosts: Vec::new(),
            },
            group_id: None,
        }],
        groups: Vec::new(),
        recent_connected_at: Default::default(),
    }
}

fn exec_call() -> ToolCallContext {
    ToolCallContext {
        tool_name: "run_command".to_string(),
        tool_class: ToolClass::Exec,
        host_id: Some("host-1".to_string()),
        host_name: Some("prod-web".to_string()),
        arguments: serde_json::json!({ "command": "secret-command" }),
        connection: ConnectionInfo {
            connection_id: "conn-1".to_string(),
            client_name: Some("claude".to_string()),
            ..ConnectionInfo::default()
        },
        write_preview: None,
        session_preview: None,
        transfer_preview: None,
        sudo_requested: false,
        call_id: None,
    }
}

#[test]
fn revoking_a_grant_removes_it_and_the_next_call_needs_confirmation() {
    let activity = McpActivity::new();
    let now = 1_000;
    activity.record_grant(
        "conn-1",
        Some("claude".to_string()),
        Some("prod-web".to_string()),
        TemporaryGrant::new("host-1", ToolClass::Exec, now, 600).expect("grant"),
        access_scope(&confirm_catalog(), "host-1").unwrap(),
    );
    let catalog = confirm_catalog();
    let call = exec_call();
    let grants = activity.grants_for_connection(
        "conn-1",
        now + 1,
        &access_scope(&catalog, "host-1").unwrap(),
    );
    assert_eq!(
        authorize_call(&catalog, &call, &grants, now + 1),
        CallAuthorization::Allow
    );

    assert!(activity.revoke_grant("conn-1", "host-1", ToolClass::Exec));
    assert!(!activity.revoke_grant("conn-1", "host-1", ToolClass::Exec));
    let grants = activity.grants_for_connection(
        "conn-1",
        now + 1,
        &access_scope(&catalog, "host-1").unwrap(),
    );
    assert!(
        matches!(
            authorize_call(&catalog, &call, &grants, now + 1),
            CallAuthorization::Confirm(_)
        ),
        "the revoked grant still covered the next call"
    );
}

#[test]
fn temporary_approval_does_not_follow_a_changed_profile_or_policy() {
    for retarget in [true, false] {
        let activity = McpActivity::new();
        let mut catalog = confirm_catalog();
        let original = access_scope(&catalog, "host-1").unwrap();
        activity.record_grant(
            "conn-1",
            None,
            None,
            TemporaryGrant::new("host-1", ToolClass::Exec, 1000, 600).unwrap(),
            original.clone(),
        );
        if retarget {
            catalog.hosts[0].summary.host = Some("replacement.example.com".into());
        } else {
            catalog.settings.access_ceiling = McpAccessLevel::Confirm;
        }
        let current = access_scope(&catalog, "host-1").unwrap();
        let grants = activity.grants_for_connection("conn-1", 1001, &current);
        assert!(matches!(
            authorize_call(&catalog, &exec_call(), &grants, 1001),
            CallAuthorization::Confirm(_)
        ));
        assert!(
            activity
                .grants_for_connection("conn-1", 1002, &original)
                .is_empty()
        );
    }
}

#[test]
fn expired_grants_are_omitted_from_the_activity_snapshot() {
    let activity = McpActivity::new();
    activity.record_grant(
        "conn-1",
        Some("claude".to_string()),
        Some("prod-web".to_string()),
        TemporaryGrant::new("host-1", ToolClass::Exec, 1_000, 10).expect("grant"),
        access_scope(&confirm_catalog(), "host-1").unwrap(),
    );
    let before = activity.snapshot_at(true, true, Vec::new(), 1_009);
    assert_eq!(before.active_grants.len(), 1);
    let grant = &before.active_grants[0];
    assert_eq!(grant.connection_id, "conn-1");
    assert_eq!(grant.client_name.as_deref(), Some("claude"));
    assert_eq!(grant.host_id, "host-1");
    assert_eq!(grant.host_name.as_deref(), Some("prod-web"));
    assert_eq!(grant.tool_class, ToolClass::Exec);
    assert_eq!(grant.expires_at_secs, 1_010);

    let after = activity.snapshot_at(true, true, Vec::new(), 1_010);
    assert!(after.active_grants.is_empty());
    assert!(activity.list_grants(1_010).is_empty());
    assert!(
        TemporaryGrant::new("host-1", ToolClass::SessionWrite, 1_000, 600).is_err(),
        "SessionWrite must never become eligible for a temporary grant"
    );
}

#[test]
fn disconnect_all_cancels_calls_clears_grants_stops_and_saves_the_switch_off() {
    let context = test_context("disconnect-all");
    let settings = McpSettings {
        enabled: true,
        risk_acknowledged: true,
        ..McpSettings::default()
    };
    save_mcp_settings_in(&context.config_dir, &settings).expect("seed mcp.json");
    let host = host(&context);
    context._runtime.block_on(async {
        host.start_if_enabled().await.expect("start endpoint");
        assert!(host.is_listening());
        let activity = host.test_activity();
        let cancel = CancelToken::new();
        activity.call_started(
            "conn-1",
            Some("claude".to_string()),
            "run_command",
            cancel.clone(),
        );
        activity.record_grant(
            "conn-1",
            Some("claude".to_string()),
            Some("prod-web".to_string()),
            TemporaryGrant::new("host-1", ToolClass::Exec, unix_now_secs(), 600).expect("grant"),
            access_scope(&confirm_catalog(), "host-1").unwrap(),
        );
        let before = host.activity_snapshot();
        assert_eq!(before.active_calls.len(), 1);
        assert_eq!(before.active_grants.len(), 1);

        host.disconnect_all().await.expect("disconnect all");

        assert!(cancel.is_cancelled());
        assert!(!host.is_listening());
        let after = host.activity_snapshot();
        assert!(!after.enabled);
        assert!(!after.listening);
        assert!(after.clients.is_empty());
        assert!(after.active_calls.is_empty());
        assert!(after.active_grants.is_empty());
        assert!(host.active_grants().is_empty());
        let saved = load_mcp_settings_in(&context.config_dir).expect("reload settings");
        assert!(!saved.enabled);
        assert!(saved.risk_acknowledged);
    });
}

#[test]
fn turning_the_master_switch_off_closes_the_endpoint() {
    let context = test_context("master-switch-off");
    let settings = McpSettings {
        enabled: true,
        risk_acknowledged: true,
        ..McpSettings::default()
    };
    save_mcp_settings_in(&context.config_dir, &settings).expect("seed mcp.json");
    let host = host(&context);
    context._runtime.block_on(async {
        host.start_if_enabled().await.expect("start endpoint");
        assert!(host.is_listening());
        let (saved, action_error) = crate::settings::mcp::operations::apply_enabled(
            context.config_dir.clone(),
            Some(Arc::clone(&host)),
            false,
            false,
        )
        .await;
        assert!(action_error.is_none(), "{action_error:?}");
        assert!(!saved.expect("save settings").enabled);
        assert!(!host.is_listening());
        let loaded = load_mcp_settings_in(&context.config_dir).expect("reload settings");
        assert!(!loaded.enabled);
        assert!(loaded.risk_acknowledged);
    });
}

struct NoopCapability;

impl Notifications for NoopCapability {
    fn show(&self, _: NotificationRequest) -> PlatformFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn permission(&self) -> PlatformFuture<'_, NotificationPermission> {
        Box::pin(async { Ok(NotificationPermission::Granted) })
    }
}

impl AppBadge for NoopCapability {
    fn set_unseen(&self, _: u32, _: Option<RgbaImage>) -> PlatformFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn restore(&self) -> Result<(), String> {
        Ok(())
    }
}

impl Tray for NoopCapability {
    fn dispatch(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), String> {
        task();
        Ok(())
    }

    fn present(&self, _: TrayModel) -> Result<(), String> {
        Ok(())
    }

    fn remove(&self) -> Result<(), String> {
        Ok(())
    }

    fn is_present(&self) -> bool {
        false
    }

    fn set_tooltip(&self, _: String) -> Result<(), String> {
        Ok(())
    }
}

impl MainWindow for NoopCapability {
    fn save_before_update(&self) -> PlatformFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn send_to_background(&self, _: bool) -> Result<(), String> {
        Ok(())
    }

    fn show_and_focus(&self) -> Result<(), String> {
        Ok(())
    }

    fn reveal_for_prompt(&self) -> Result<(), String> {
        Ok(())
    }

    fn set_attention(&self, _: bool) -> Result<(), String> {
        Ok(())
    }
}

impl ProcessControl for NoopCapability {
    fn exit(&self, _: i32) -> Result<(), String> {
        Ok(())
    }

    fn restart(&self) -> Result<(), String> {
        Ok(())
    }
}

impl UserVerification for NoopCapability {
    fn available(&self) -> bool {
        false
    }

    fn verify(&self, _: &str) -> Result<(), String> {
        Err("Verification is not available in tests.".to_string())
    }
}

impl Updates for NoopCapability {
    fn check(&self, _: String) -> PlatformFuture<'_, Option<Box<dyn AvailableUpdate>>> {
        Box::pin(async { Ok(None) })
    }
}

impl FileDrag for NoopCapability {
    fn start(&self, _: Vec<DragOutItem>) -> PlatformFuture<'_, DragOutResult> {
        Box::pin(async { Ok(DragOutResult::UnknownTarget) })
    }

    fn refresh_folder(&self, _: PathBuf) -> PlatformFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }
}

impl Clipboard for NoopCapability {
    fn read_text(&self) -> PlatformFuture<'_, String> {
        Box::pin(async { Ok(String::new()) })
    }

    fn write_text(&self, _: String) -> PlatformFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn read_files(&self) -> PlatformFuture<'_, Vec<PathBuf>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

impl OpenTargets for NoopCapability {
    fn open_url(&self, _: String) -> PlatformFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn open_file(&self, _: PathBuf) -> PlatformFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn reveal(&self, _: PathBuf) -> PlatformFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn open_with(&self, _: String, _: PathBuf) -> PlatformFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn choose_application(&self, _: PathBuf) -> PlatformFuture<'_, bool> {
        Box::pin(async { Ok(false) })
    }

    fn applications_for(&self, _: String) -> PlatformFuture<'_, Vec<ApplicationChoice>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn application_icons(
        &self,
        _: Vec<String>,
    ) -> PlatformFuture<'_, HashMap<String, Option<Vec<u8>>>> {
        Box::pin(async { Ok(HashMap::new()) })
    }
}

#[test]
fn indicator_revoke_and_disconnect_actions_use_the_host_apis() {
    let context = test_context("indicator-actions");
    let settings = McpSettings {
        enabled: true,
        risk_acknowledged: true,
        ..McpSettings::default()
    };
    save_mcp_settings_in(&context.config_dir, &settings).expect("seed mcp.json");
    let host = host(&context);
    context._runtime.block_on(async {
        host.start_if_enabled().await.expect("start endpoint");
        let activity = host.test_activity();
        activity.record_grant(
            "conn-1",
            Some("claude".to_string()),
            Some("prod-web".to_string()),
            TemporaryGrant::new("host-1", ToolClass::Exec, unix_now_secs(), 600).expect("grant"),
            access_scope(&confirm_catalog(), "host-1").unwrap(),
        );
        let grant = host
            .activity_snapshot()
            .active_grants
            .into_iter()
            .next()
            .expect("the active grant");
        assert!(
            super::indicator::perform_revoke(
                &host,
                &grant.connection_id,
                &grant.host_id,
                grant.tool_class,
            ),
            "the indicator revoke must call revoke_grant"
        );
        assert!(host.active_grants().is_empty());

        activity.record_grant(
            "conn-1",
            Some("claude".to_string()),
            Some("prod-web".to_string()),
            TemporaryGrant::new("host-1", ToolClass::Exec, unix_now_secs(), 600).expect("grant"),
            access_scope(&confirm_catalog(), "host-1").unwrap(),
        );
        super::indicator::perform_disconnect_all(&host)
            .await
            .expect("disconnect all");
        let after = host.activity_snapshot();
        assert!(!after.enabled);
        assert!(!after.listening);
        assert!(after.clients.is_empty());
        assert!(after.active_grants.is_empty());
    });
}
