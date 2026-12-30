//! Window tests for the platform event routes: launch folders, notification
//! clicks and the tray's page requests.

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext, Entity, TestAppContext, VisualTestContext};
use tokio::sync::mpsc::UnboundedReceiver;
use tterm_core::config::AppConfig;
use tterm_core::events::AppEvent;
use tterm_core::events::background::BackgroundEvent;
use tterm_core::events::mcp::{McpApprovalRequest, McpEvent};
use tterm_core::events::notification::ActivatedPayload;
use tterm_core::i18n::keys;
use tterm_core::i18n::language::Language;
use tterm_core::launch_dir::open_from_second_launch;
use tterm_core::mcp::ToolClass;
use tterm_core::services::AppServices;
use tterm_core::workspace::tab::TabType;

use super::super::session::session_workspace;
use super::super::*;
use crate::app::binding::SessionManager;
use crate::app::command::CommandSpec;
use crate::app::keymap::{KeymapRouter, encoder_config};
use crate::app::runtime::{GpuiRuntime, test_runtime};
use crate::app::window::settings::settings_page::tabs::SettingsTab;
use crate::app::window::{Prototype, PrototypeStartup};
use crate::app_window::state::{SaveQueue, WindowGeometry};
use crate::app_window::theme;
use crate::config_state::ConfigState;
use crate::locale::{Locale, LocaleGlobal};

fn test_shell() -> CommandSpec {
    #[cfg(windows)]
    let (program, args) = (
        "cmd.exe",
        vec![
            "/d".into(),
            "/q".into(),
            "/k".into(),
            "prompt".into(),
            "P5PLATFORM".into(),
        ],
    );
    #[cfg(not(windows))]
    let (program, args) = (
        "/usr/bin/env",
        vec![
            "PS1=P5PLATFORM".into(),
            "ENV=".into(),
            "/bin/sh".into(),
            "-i".into(),
        ],
    );
    CommandSpec::Program {
        program: program.into(),
        args,
    }
}

fn make_workspace(
    runtime: &GpuiRuntime,
    events: UnboundedReceiver<AppEvent>,
    cx: &mut Context<Prototype>,
) -> Prototype {
    let config = AppConfig::default();
    let keymap = Rc::new(KeymapRouter::new(&config.keymap, cfg!(target_os = "macos")));
    let locale = cx.new(|_| Locale::new(Language::En));
    LocaleGlobal::set(cx, locale.clone());
    let handle = runtime._runtime.handle();
    let queue = SaveQueue::start(handle, Arc::new(|_| Ok(())));
    let geometry = cx.new(|_| WindowGeometry::new(None, Default::default(), queue));
    let config = cx.new(|_| ConfigState::new(config, handle));
    Prototype::new(
        cx,
        PrototypeStartup {
            command: test_shell(),
            workspace: session_workspace::test_startup(handle),
            sessions: Rc::new(SessionManager::new(
                runtime.services.clone(),
                Default::default(),
            )),
            events,
            keyboard: encoder_config(cfg!(target_os = "macos"), false),
            keymap,
            locale,
            config,
            theme: theme::default_theme(),
        },
        geometry,
    )
}

/// Closes a test window when the owning value drops, even on a panic.
struct WindowGuard {
    cx: TestAppContext,
    handle: gpui_kit::AnyWindowHandle,
}

impl WindowGuard {
    fn new(visual: &VisualTestContext) -> Self {
        let handle = gpui_kit::VisualContext::window_handle(visual);
        Self {
            cx: visual.cx.clone(),
            handle,
        }
    }
}

impl Drop for WindowGuard {
    fn drop(&mut self) {
        let _ = gpui_kit::AppContext::update_window(&mut self.cx, self.handle, |_, window, _| {
            window.remove_window();
        });
    }
}

struct WindowRoot<T: 'static> {
    root: Entity<T>,
    _guard: WindowGuard,
}

impl<T: 'static> WindowRoot<T> {
    fn new(root: Entity<T>, visual: &VisualTestContext) -> Self {
        Self {
            root,
            _guard: WindowGuard::new(visual),
        }
    }
}

impl<T: 'static> std::ops::Deref for WindowRoot<T> {
    type Target = Entity<T>;

    fn deref(&self) -> &Self::Target {
        &self.root
    }
}

fn open_window<'a>(
    cx: &'a mut TestAppContext,
    runtime: &mut GpuiRuntime,
) -> (WindowRoot<Prototype>, &'a mut VisualTestContext) {
    let core_events = std::mem::replace(
        &mut runtime.events,
        tokio::sync::mpsc::unbounded_channel().1,
    );
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        tterm_terminal_view::view::bind_keys(cx);
    });
    let (root, visual) = cx.add_window_view(|_, cx| make_workspace(runtime, core_events, cx));
    (WindowRoot::new(root, &*visual), visual)
}

fn pump_until(
    visual: &mut VisualTestContext,
    what: &str,
    mut condition: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        visual.run_until_parked();
        if condition(visual) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn emit(services: &Arc<AppServices>, event: AppEvent) {
    services
        .shared
        .events
        .emit(event)
        .expect("the event loop accepts the event");
}

fn tab_count(visual: &mut VisualTestContext, root: &Entity<Prototype>) -> usize {
    visual.update(|_, cx| root.read(cx).tabs.len())
}

#[gpui_kit::test]
fn a_queued_existing_launch_dir_opens_a_local_tab_at_that_directory_in_launch_dir(
    cx: &mut TestAppContext,
) {
    let temp = tempfile::tempdir().expect("a temporary folder");
    let directory = temp.path().to_string_lossy().into_owned();
    let mut runtime = test_runtime();
    let services = Arc::clone(&runtime.services);
    let (root, visual) = open_window(cx, &mut runtime);
    let initial = visual.update(|_, cx| root.read(cx).tabs.active_id());

    open_from_second_launch(
        &services.app.launch_dirs,
        services.shared.events.as_ref(),
        &["tterm".to_string(), directory.clone()],
        &directory,
    );

    pump_until(visual, "the launch folder tab", |visual| {
        tab_count(visual, &root) == 2
    });
    visual.update(|_, cx| {
        let prototype = root.read(cx);
        let active = prototype.tabs.active_id();
        assert_ne!(active, initial, "the new folder tab must become active");
        let tab = prototype.tabs.active();
        assert_eq!(tab.saved().tab_type, TabType::Terminal);
        // A shell reports the path the system resolved, which spells a
        // symlinked temporary folder differently from the argument.
        let reported = tab
            .saved()
            .connection
            .as_ref()
            .and_then(|connection| connection.cwd.as_deref())
            .and_then(|cwd| std::fs::canonicalize(cwd).ok());
        assert_eq!(
            reported,
            std::fs::canonicalize(&directory).ok(),
            "the shell must start in the folder the launch named"
        );
    });
}

#[gpui_kit::test]
fn a_missing_launch_dir_pushes_a_destructive_toast_and_opens_no_tab(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().expect("a temporary folder");
    let missing = temp
        .path()
        .join("p5-platform-missing")
        .to_string_lossy()
        .into_owned();
    let mut runtime = test_runtime();
    let services = Arc::clone(&runtime.services);
    let (root, visual) = open_window(cx, &mut runtime);
    let initial_tabs = tab_count(visual, &root);

    open_from_second_launch(
        &services.app.launch_dirs,
        services.shared.events.as_ref(),
        &["tterm".to_string(), missing],
        &temp.path().to_string_lossy(),
    );

    let title = visual.update(|_, cx| {
        root.read(cx)
            .ui
            .locale
            .read(cx)
            .text(keys::LAUNCH_DIR_NOT_FOUND_TITLE)
            .expect("the translated title")
    });
    pump_until(visual, "the missing folder toast", |visual| {
        visual.update(|_, cx| {
            root.read(cx)
                .ui
                .toast_center
                .read(cx)
                .titles()
                .contains(&title.as_str())
        })
    });
    assert_eq!(
        tab_count(visual, &root),
        initial_tabs,
        "a missing folder must not leave a broken tab"
    );
}

#[gpui_kit::test]
fn a_notification_click_closes_settings_and_focuses_the_named_tab(cx: &mut TestAppContext) {
    let mut runtime = test_runtime();
    let services = Arc::clone(&runtime.services);
    let (root, visual) = open_window(cx, &mut runtime);
    let (wanted, focus, initial_active) = visual.update(|_, cx| {
        let prototype = root.read(cx);
        let tab = prototype.tabs.active();
        let binding = tab.binding.as_ref().expect("the tab has a live session");
        (
            binding.tab_id().to_string(),
            tab.view.clone(),
            prototype.tabs.active_id(),
        )
    });

    visual.update(|window, cx| {
        root.update(cx, |prototype, cx| prototype.open_settings(window, cx));
    });
    assert!(visual.update(|_, cx| root.read(cx).settings_is_open()));

    emit(
        &services,
        AppEvent::Notification(
            tterm_core::events::notification::NotificationEvent::Activated(ActivatedPayload {
                tab_id: Some(wanted),
            }),
        ),
    );

    pump_until(visual, "the notification route", |visual| {
        !visual.update(|_, cx| root.read(cx).settings_is_open())
    });
    visual.update(|window, cx| {
        assert_eq!(root.read(cx).tabs.active_id(), initial_active);
        assert!(
            focus.read(cx).focus_handle().is_focused(window),
            "the notified terminal must own the keyboard"
        );
    });
}

#[gpui_kit::test]
fn tray_page_requests_open_port_forwarding_and_then_settings(cx: &mut TestAppContext) {
    let mut runtime = test_runtime();
    let services = Arc::clone(&runtime.services);
    let (root, visual) = open_window(cx, &mut runtime);

    emit(
        &services,
        AppEvent::Background(BackgroundEvent::OpenTunnels),
    );
    pump_until(visual, "the Port Forwarding page", |visual| {
        visual.update(|_, cx| root.read(cx).tunnel_page_is_open())
    });

    emit(
        &services,
        AppEvent::Background(BackgroundEvent::CheckUpdates),
    );
    pump_until(visual, "the Updates settings page", |visual| {
        visual.update(|_, cx| {
            let prototype = root.read(cx);
            prototype.settings_is_open()
                && !prototype.tunnel_page_is_open()
                && prototype.ui.settings_page.read(cx).active_tab() == SettingsTab::Updates
        })
    });
}

fn approval_request() -> McpApprovalRequest {
    McpApprovalRequest {
        request_id: "approval-1".to_string(),
        connection_id: "conn-1".to_string(),
        tool_name: "run_command".to_string(),
        tool_class: ToolClass::Exec,
        host_id: Some("host-1".to_string()),
        host_name: Some("prod-web-1".to_string()),
        host_group_path: None,
        host_address: Some("prod-web-1.example".to_string()),
        protected: false,
        temporary_grant_eligible: true,
        sudo: false,
        arguments: serde_json::json!({ "command": "uptime" }),
        client_name: Some("Claude Code".to_string()),
        client_version: Some("1.0".to_string()),
        parent_name: Some("shell".to_string()),
        reason: "Running commands requires approval.".to_string(),
        write_preview: None,
        session_preview: None,
        transfer_preview: None,
        session_read_preview: None,
    }
}

#[gpui_kit::test]
fn a_notification_activation_with_a_pending_mcp_approval_focuses_deny(cx: &mut TestAppContext) {
    let mut runtime = test_runtime();
    let services = Arc::clone(&runtime.services);
    let (root, visual) = open_window(cx, &mut runtime);

    emit(
        &services,
        AppEvent::Mcp(McpEvent::ApprovalRequest(Box::new(approval_request()))),
    );
    pump_until(visual, "the pending approval", |visual| {
        visual.update(|_, cx| root.read(cx).mcp_approvals.front().is_some())
    });
    visual.update(|window, cx| window.render_frame(cx));

    visual.update(|window, cx| {
        let focus = root.read(cx).tabs.active().view.read(cx).focus_handle();
        focus.focus(window, cx);
    });
    emit(
        &services,
        AppEvent::Notification(
            tterm_core::events::notification::NotificationEvent::Activated(ActivatedPayload {
                tab_id: None,
            }),
        ),
    );
    pump_until(visual, "the approval dialog focus", |visual| {
        visual.update(|window, cx| root.read(cx).mcp_approvals.modal.deny.is_focused(window))
    });
    visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(
            root.read(cx).mcp_approvals.front().is_some(),
            "the pending dialog stays queued"
        );
    });
}

#[gpui_kit::test]
fn a_tab_notification_still_opens_its_tab_while_an_mcp_approval_is_pending(
    cx: &mut TestAppContext,
) {
    let mut runtime = test_runtime();
    let services = Arc::clone(&runtime.services);
    let (root, visual) = open_window(cx, &mut runtime);
    let wanted = visual.update(|_, cx| {
        let prototype = root.read(cx);
        prototype
            .tabs
            .active()
            .binding
            .as_ref()
            .expect("the tab has a live session")
            .tab_id()
            .to_string()
    });

    emit(
        &services,
        AppEvent::Mcp(McpEvent::ApprovalRequest(Box::new(approval_request()))),
    );
    pump_until(visual, "the pending approval", |visual| {
        visual.update(|_, cx| root.read(cx).mcp_approvals.front().is_some())
    });
    visual.update(|window, cx| {
        root.update(cx, |prototype, cx| prototype.open_settings(window, cx));
    });
    assert!(visual.update(|_, cx| root.read(cx).settings_is_open()));

    emit(
        &services,
        AppEvent::Notification(
            tterm_core::events::notification::NotificationEvent::Activated(ActivatedPayload {
                tab_id: Some(wanted),
            }),
        ),
    );
    pump_until(visual, "the tab notification route", |visual| {
        !visual.update(|_, cx| root.read(cx).settings_is_open())
    });
    visual.update(|_, cx| {
        assert!(
            root.read(cx).mcp_approvals.front().is_some(),
            "the approval stays queued"
        );
    });
}
