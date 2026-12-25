//! Restoring the agent-resume record a saved tab carries.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use gpui_kit::{TestAppContext, VisualTestContext};
use tterm_core::agent_status::AgentResumeSession;
use tterm_core::config::AppConfig;
use tterm_core::config::local_shells::LocalShell;
use tterm_core::custom_agents::CustomAgent;
use tterm_core::session_restore::workspace::{WorkspaceLoad, WorkspaceSnapshot};
use tterm_core::workspace::tab::Tab;

use super::{
    CommandSpec, StartupWorkspace, make_startup_window_with_config, test_persistence,
    test_workspace_with_config,
};
use crate::app_window::state::SaveQueue;
use crate::terminal_demo::runtime::{GpuiRuntime, test_runtime};
use crate::terminal_demo::test_support::quiet_child;

const TEST_SHELL_ID: &str = "test-sh";

fn test_local_shells() -> Vec<LocalShell> {
    if cfg!(unix) {
        vec![LocalShell {
            id: TEST_SHELL_ID.to_string(),
            name: "sh".to_string(),
            path: "/bin/sh".to_string(),
            // A sleeping child never prints a prompt, reports a directory, or
            // emits command marks on its own schedule.
            args: "-c 'sleep 60'".to_string(),
        }]
    } else {
        Vec::new()
    }
}

/// A saved local tab carrying `resume` exactly as the workspace write stores it.
fn saved_local_tab(id: &str, resume: Option<&AgentResumeSession>) -> Tab {
    // Use the quiet `/bin/sh` entry on Unix so an interactive zsh/bash from
    // the runner cannot start shell integration, emit OSC 7/133 reports, or
    // clear the restored record before the test inspects it.
    let mut connection = if cfg!(unix) {
        serde_json::json!({
            "type": "terminal",
            "terminalShell": "custom",
            "terminalShellId": TEST_SHELL_ID,
            "terminalShellCustomPath": "/bin/sh",
        })
    } else {
        serde_json::json!({
            "type": "terminal",
            "terminalShell": "auto",
        })
    };
    if let Some(resume) = resume {
        connection["agentResume"] = serde_json::to_value(resume).expect("resume record json");
    }
    serde_json::from_value(serde_json::json!({
        "id": id,
        "title": id,
        "type": "terminal",
        "connection": connection,
    }))
    .expect("saved local tab")
}

#[gpui_kit::test]
fn a_restored_agent_tab_keeps_its_resume_record_and_controller(cx: &mut TestAppContext) {
    let resume = AgentResumeSession {
        agent: "claudeCode".to_string(),
        session_id: "0b28e9a1-6998-4191-8e2b-aed9275e28ab".to_string(),
        cwd: Some("/work".to_string()),
    };
    let load = WorkspaceLoad::Readable {
        snapshot: WorkspaceSnapshot {
            tabs: vec![
                saved_local_tab("tab-1", None),
                saved_local_tab("tab-2", Some(&resume)),
            ],
            active_tab_id: Some("tab-2".to_string()),
            groups: Vec::new(),
        },
        can_save: true,
    };
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (notified, _notifications) = mpsc::channel();
    // The command-marks setting keeps a test from typing the resume command
    // into a live shell; the record and the controller's state are still the
    // ones a real restart uses.
    let config = AppConfig {
        resume_agent_sessions: true,
        command_marks: false,
        local_unix_shell_integration: false,
        local_shells: test_local_shells(),
        ..AppConfig::default()
    };
    let (_runtime, root, visual) =
        test_workspace_with_config(cx, writes, notified, load, true, config, CommandSpec::Shell);

    visual.update(|window, cx| {
        let workspace = root.read(cx);
        let tabs = workspace.tabs.ordered().collect::<Vec<_>>();
        assert_eq!(tabs.len(), 2);

        let ordinary = tabs[0].1;
        assert_eq!(ordinary.agent_resume(), None);
        assert!(
            ordinary.binding.is_some(),
            "the ordinary tab still starts its shell"
        );
        let ordinary_controller = ordinary
            .agent_resume_controller
            .as_ref()
            .expect("the ordinary tab captures a later agent");
        assert_eq!(
            ordinary_controller.restored_session(),
            None,
            "an ordinary tab has nothing to resume"
        );

        let agent = tabs[1].1;
        assert_eq!(agent.agent_resume(), Some(&resume));
        assert!(agent.may_resume_agent());
        assert!(
            agent.binding.is_some(),
            "the agent tab still starts its shell"
        );
        let agent_controller = agent
            .agent_resume_controller
            .as_ref()
            .expect("the restored record is handed to the resume controller");
        assert_eq!(
            agent_controller.restored_session(),
            Some(resume.clone()),
            "the controller holds the saved Claude session"
        );

        // The next workspace write must keep the agent record and must not
        // invent one for the ordinary tab.
        let snapshot = workspace
            .workspace_snapshot(cx)
            .expect("the restored workspace is savable");
        let saved_resume = |id: &str| {
            snapshot
                .tabs
                .iter()
                .find(|tab| tab.id == id)
                .and_then(|tab| tab.connection.as_ref())
                .and_then(|connection| connection.saved_field("agentResume"))
                .cloned()
        };
        assert_eq!(saved_resume("tab-1"), None);
        assert_eq!(
            saved_resume("tab-2"),
            Some(serde_json::to_value(&resume).expect("resume record json"))
        );
        window.remove_window();
    });
}

type RecordedSnapshots = Arc<Mutex<Vec<WorkspaceSnapshot>>>;
type WriteNotifications = mpsc::Receiver<()>;

/// A live workspace window and the snapshots it has written.
struct LiveWindow<'a> {
    runtime: GpuiRuntime,
    root: gpui_kit::Entity<crate::terminal_demo::window::Prototype>,
    visual: &'a mut VisualTestContext,
    snapshots: RecordedSnapshots,
    notifications: WriteNotifications,
}

/// Opens a live workspace window and records every snapshot it writes.
fn open_window_with_snapshot_writes(
    cx: &mut TestAppContext,
    load: WorkspaceLoad,
    mut config: AppConfig,
) -> LiveWindow<'_> {
    // `CommandSpec::Shell` ignores the configured shell and starts the
    // runner's login shell. On macOS that shell can start integration, report
    // its directory with OSC 7, and clear the resume record with OSC 133
    // prompt marks. On Unix open a saved local tab instead, which starts the
    // explicit quiet `/bin/sh` command and still allows agent resume capture.
    let (load, command) = if cfg!(unix) {
        config.terminal_shell = "custom".to_string();
        config.terminal_shell_id = TEST_SHELL_ID.to_string();
        config.terminal_shell_custom_path = "/bin/sh".to_string();
        config.terminal_shell_custom_args = String::new();
        config.local_shells = test_local_shells();
        let load = match load {
            WorkspaceLoad::Empty => WorkspaceLoad::Readable {
                snapshot: WorkspaceSnapshot {
                    tabs: vec![saved_local_tab("tab-1", None)],
                    active_tab_id: Some("tab-1".to_string()),
                    groups: Vec::new(),
                },
                can_save: true,
            },
            other => other,
        };
        (load, quiet_child())
    } else {
        (load, CommandSpec::Shell)
    };
    let mut runtime = test_runtime();
    let events = std::mem::replace(
        &mut runtime.events,
        tokio::sync::mpsc::unbounded_channel().1,
    );
    let handle = runtime._runtime.handle();
    let snapshots = Arc::new(Mutex::new(Vec::new()));
    let saved_snapshots = Arc::clone(&snapshots);
    let (notified, notifications) = mpsc::channel();
    let persistence = test_persistence(handle, true, move |snapshot| {
        saved_snapshots.lock().expect("snapshots").push(snapshot);
        let _ = notified.send(());
        Box::pin(async { Ok(()) })
    });
    let geometry_queue = SaveQueue::start(handle, Arc::new(|_| Ok(())));
    let restore = matches!(&load, WorkspaceLoad::Readable { .. });
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        tterm_terminal_view::view::bind_keys(cx);
    });
    let (root, visual) = cx.add_window_view(|_, cx| {
        make_startup_window_with_config(
            &runtime,
            events,
            StartupWorkspace {
                load,
                persistence,
                restore,
                legacy: Default::default(),
                defer_ssh: false,
            },
            geometry_queue,
            command,
            config,
            cx,
        )
    });
    LiveWindow {
        runtime,
        root,
        visual,
        snapshots,
        notifications,
    }
}

fn saved_resume(snapshot: &WorkspaceSnapshot, tab_id: &str) -> Option<serde_json::Value> {
    snapshot
        .tabs
        .iter()
        .find(|tab| tab.id == tab_id)?
        .connection
        .as_ref()?
        .saved_field("agentResume")
        .cloned()
}

fn drain_notifications(notifications: &mpsc::Receiver<()>) {
    while notifications.try_recv().is_ok() {}
}

fn wait_for_saved_resume(
    visual: &mut VisualTestContext,
    notifications: &mpsc::Receiver<()>,
    snapshots: &RecordedSnapshots,
    tab_id: &str,
    expected: Option<&AgentResumeSession>,
) {
    let expected = expected.map(|resume| serde_json::to_value(resume).expect("resume json"));
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        visual.run_until_parked();
        {
            let snapshots = snapshots.lock().expect("snapshots");
            if let Some(latest) = snapshots.last()
                && saved_resume(latest, tab_id) == expected
            {
                return;
            }
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(
            !remaining.is_zero(),
            "the workspace did not save agent resume {expected:?} for {tab_id}"
        );
        match notifications.recv_timeout(remaining.min(Duration::from_millis(50))) {
            Ok(()) | Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                panic!("workspace write notifications disconnected")
            }
        }
    }
}

fn wait_for_live_resume(
    visual: &mut VisualTestContext,
    root: &gpui_kit::Entity<crate::terminal_demo::window::Prototype>,
    expected: Option<&AgentResumeSession>,
) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        visual.run_until_parked();
        let actual = visual.update(|_, cx| root.read(cx).tabs.active().agent_resume().cloned());
        if actual.as_ref() == expected {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the active tab did not capture agent resume {expected:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[gpui_kit::test]
fn live_reports_capture_and_persist_agent_resume_immediately(cx: &mut TestAppContext) {
    let config = AppConfig {
        resume_agent_sessions: true,
        command_marks: false,
        local_unix_shell_integration: false,
        ..AppConfig::default()
    };
    let LiveWindow {
        runtime: _runtime,
        root,
        visual,
        snapshots,
        notifications,
    } = open_window_with_snapshot_writes(cx, WorkspaceLoad::Empty, config);
    let (session, tab_id) = visual.update(|_, cx| {
        let workspace = root.read(cx);
        let active = workspace.tabs.active();
        (
            active
                .binding
                .as_ref()
                .and_then(|binding| binding.session())
                .expect("the startup session"),
            active.saved_id().to_string(),
        )
    });
    let reports = session.reports();

    // A direct OpenCode idle report captures and persists without waiting for
    // the debounce timer.
    let opencode = AgentResumeSession {
        agent: "openCode".to_string(),
        session_id: "ses_abc123".to_string(),
        cwd: Some("/work/oc".to_string()),
    };
    drain_notifications(&notifications);
    reports.observe(b"\x1b]777;tterm-agent;opencode;idle;ses_abc123;direct;%2Fwork%2Foc\x07");
    wait_for_saved_resume(visual, &notifications, &snapshots, &tab_id, Some(&opencode));
    assert_eq!(
        visual.update(|_, cx| root.read(cx).tabs.active().agent_resume().cloned()),
        Some(opencode.clone())
    );
    {
        let snapshots = snapshots.lock().expect("snapshots");
        let latest = snapshots.last().expect("saved snapshot");
        assert_eq!(
            saved_resume(latest, &tab_id),
            Some(serde_json::to_value(&opencode).expect("resume json"))
        );
    }

    // An OpenCode idle report without a session clears and persists immediately.
    drain_notifications(&notifications);
    reports.observe(b"\x1b]777;tterm-agent;opencode;idle\x07");
    wait_for_saved_resume(visual, &notifications, &snapshots, &tab_id, None);
    assert_eq!(
        visual.update(|_, cx| root.read(cx).tabs.active().agent_resume().cloned()),
        None
    );
    {
        let snapshots = snapshots.lock().expect("snapshots");
        let latest = snapshots.last().expect("saved snapshot");
        assert_eq!(saved_resume(latest, &tab_id), None);
    }

    // A direct Pi idle report captures its own session directory and persists.
    let pi = AgentResumeSession {
        agent: "pi".to_string(),
        session_id: "01a21adb-4f42-707b-b59d-0a7c6c4ee16b".to_string(),
        cwd: Some("/work/pi".to_string()),
    };
    drain_notifications(&notifications);
    reports.observe(b"\x1b]777;tterm-agent;pi;idle;01a21adb-4f42-707b-b59d-0a7c6c4ee16b;direct;%2Fwork%2Fpi\x07");
    wait_for_saved_resume(visual, &notifications, &snapshots, &tab_id, Some(&pi));
    assert_eq!(
        visual.update(|_, cx| root.read(cx).tabs.active().agent_resume().cloned()),
        Some(pi.clone())
    );
    {
        let snapshots = snapshots.lock().expect("snapshots");
        let latest = snapshots.last().expect("saved snapshot");
        assert_eq!(
            saved_resume(latest, &tab_id),
            Some(serde_json::to_value(&pi).expect("resume json"))
        );
    }

    // Notifications observes the same session, but its tracker has its own
    // registry, so the direct Claude report still reaches agent capture.
    drain_notifications(&notifications);
    reports.observe(b"\x1b]777;tterm-agent;claude;processing;0b28e9a1-6998-4191-8e2b-aed9275e28ab;direct;%2Fwork%2Fclaude\x07");
    let claude = AgentResumeSession {
        agent: "claudeCode".to_string(),
        session_id: "0b28e9a1-6998-4191-8e2b-aed9275e28ab".to_string(),
        cwd: Some("/work/claude".to_string()),
    };
    wait_for_saved_resume(visual, &notifications, &snapshots, &tab_id, Some(&claude));
    let live_claude = visual
        .update(|_, cx| root.read(cx).tabs.active().agent_resume().cloned())
        .expect("captured Claude session");
    assert_eq!(live_claude.agent, "claudeCode");
    assert_eq!(
        live_claude.session_id,
        "0b28e9a1-6998-4191-8e2b-aed9275e28ab"
    );
    {
        let snapshots = snapshots.lock().expect("snapshots");
        let latest = snapshots.last().expect("saved snapshot");
        assert_eq!(
            saved_resume(latest, &tab_id),
            Some(serde_json::to_value(&claude).expect("resume json"))
        );
    }

    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn restored_opencode_and_pi_tabs_keep_and_hand_off_their_resume_records(cx: &mut TestAppContext) {
    let opencode = AgentResumeSession {
        agent: "openCode".to_string(),
        session_id: "ses_d77d8b3b2ffe58atj4d8Y3NeKM".to_string(),
        cwd: Some("/work/opencode".to_string()),
    };
    let pi = AgentResumeSession {
        agent: "pi".to_string(),
        session_id: "01a21adb-4f42-707b-b59d-0a7c6c4ee16b".to_string(),
        cwd: Some("/work/pi".to_string()),
    };
    let load = WorkspaceLoad::Readable {
        snapshot: WorkspaceSnapshot {
            tabs: vec![
                saved_local_tab("tab-open", Some(&opencode)),
                saved_local_tab("tab-pi", Some(&pi)),
            ],
            active_tab_id: Some("tab-pi".to_string()),
            groups: Vec::new(),
        },
        can_save: true,
    };
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (notified, _notifications) = mpsc::channel();
    let config = AppConfig {
        resume_agent_sessions: true,
        command_marks: false,
        local_unix_shell_integration: false,
        local_shells: test_local_shells(),
        ..AppConfig::default()
    };
    let (_runtime, root, visual) =
        test_workspace_with_config(cx, writes, notified, load, true, config, CommandSpec::Shell);

    visual.update(|window, cx| {
        let workspace = root.read(cx);
        let tabs = workspace.tabs.ordered().collect::<Vec<_>>();
        assert_eq!(tabs.len(), 2);
        for (tab, expected) in [(tabs[0].1, &opencode), (tabs[1].1, &pi)] {
            assert_eq!(tab.agent_resume(), Some(expected));
            let controller = tab
                .agent_resume_controller
                .as_ref()
                .expect("the restored record is handed to the resume controller");
            assert_eq!(controller.restored_session(), Some(expected.clone()));
        }
        let snapshot = workspace
            .workspace_snapshot(cx)
            .expect("the restored workspace is savable");
        assert_eq!(
            saved_resume(&snapshot, "tab-open"),
            Some(serde_json::to_value(&opencode).expect("resume json"))
        );
        assert_eq!(
            saved_resume(&snapshot, "tab-pi"),
            Some(serde_json::to_value(&pi).expect("resume json"))
        );
        window.remove_window();
    });
}

fn custom_agent_for_resume() -> (BTreeMap<String, CustomAgent>, AppConfig) {
    let custom: CustomAgent = serde_json::from_value(serde_json::json!({
        "id": "my-agent",
        "displayName": "My Agent",
        "preferReportCwd": true,
        "resumeArgv": ["my-agent", "--resume", "{session}"]
    }))
    .expect("custom agent");
    let custom_agents = BTreeMap::from([(custom.id.clone(), custom)]);
    let config = AppConfig {
        resume_agent_sessions: true,
        command_marks: false,
        local_unix_shell_integration: false,
        custom_agents: custom_agents.clone(),
        ..AppConfig::default()
    };
    (custom_agents, config)
}

fn live_custom_agent_resume_snapshot(
    cx: &mut TestAppContext,
    config: AppConfig,
    resume: &AgentResumeSession,
) -> WorkspaceSnapshot {
    let LiveWindow {
        runtime,
        root,
        visual,
        snapshots,
        notifications,
    } = open_window_with_snapshot_writes(cx, WorkspaceLoad::Empty, config);
    let (session, tab_id) = visual.update(|_, cx| {
        let workspace = root.read(cx);
        let active = workspace.tabs.active();
        (
            active
                .binding
                .as_ref()
                .and_then(|binding| binding.session())
                .expect("the startup session"),
            active.saved_id().to_string(),
        )
    });
    drain_notifications(&notifications);
    session
        .reports()
        .observe(b"\x1b]777;tterm-agent;my-agent;processing;sess-custom-1;direct;%2Fwork\x07");
    wait_for_saved_resume(visual, &notifications, &snapshots, &tab_id, Some(resume));
    assert_eq!(
        visual.update(|_, cx| root.read(cx).tabs.active().agent_resume().cloned()),
        Some(resume.clone())
    );
    let saved = {
        let snapshots = snapshots.lock().expect("snapshots");
        let latest = snapshots.last().expect("saved snapshot");
        assert_eq!(
            saved_resume(latest, &tab_id),
            Some(serde_json::to_value(resume).expect("resume json"))
        );
        latest.clone()
    };
    visual.update(|window, _| window.remove_window());
    drop(runtime);
    saved
}

fn custom_agent_resume_line(
    custom_agents: &BTreeMap<String, CustomAgent>,
    session_id: &str,
    cwd: &str,
) -> String {
    use tterm_core::core::agent_resume::{
        ArgvResumeRequest, build_resume_command_for_argv, resolve_resume_argv,
    };
    use tterm_core::terminal::pty::{
        LocalTerminalShellNameInput, local_terminal_shell_name_service,
    };

    let shell = local_terminal_shell_name_service(LocalTerminalShellNameInput {
        shell: Some("auto".to_string()),
        custom_path: None,
    });
    let argv = resolve_resume_argv("my-agent", custom_agents).expect("custom agent argv");
    shell
        .as_deref()
        .and_then(|shell| {
            build_resume_command_for_argv(&ArgvResumeRequest {
                argv: &argv,
                session_id,
                cwd,
                shell,
            })
        })
        .map(|command| format!("{command}\r"))
        .expect("a supported shell for the test")
}

fn assert_custom_agent_restart_resumes(
    cx: &mut TestAppContext,
    config: AppConfig,
    snapshot: WorkspaceSnapshot,
    resume: &AgentResumeSession,
    custom_agents: &BTreeMap<String, CustomAgent>,
) {
    use std::time::Instant;

    let load = WorkspaceLoad::Readable {
        snapshot,
        can_save: true,
    };
    let LiveWindow {
        runtime: _runtime,
        root,
        visual,
        snapshots: _snapshots,
        notifications: _notifications,
    } = open_window_with_snapshot_writes(cx, load, config);
    let (session, internal_id) = visual.update(|_, cx| {
        let workspace = root.read(cx);
        let active = workspace.tabs.active();
        let controller = active
            .agent_resume_controller
            .as_ref()
            .expect("the restored record is handed to the resume controller");
        assert_eq!(controller.restored_session(), Some(resume.clone()));
        (
            active
                .binding
                .as_ref()
                .and_then(|binding| binding.session())
                .expect("the restored session"),
            workspace.tabs.active_id(),
        )
    });

    let observed = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&observed);
    let _observer = session.add_input_observer(Arc::new(move |bytes: &[u8]| {
        recorded
            .lock()
            .expect("input observer")
            .extend_from_slice(bytes);
    }));

    let expected = custom_agent_resume_line(custom_agents, "sess-custom-1", "/work");
    #[cfg(not(windows))]
    assert_eq!(
        expected,
        "cd -- '/work' && my-agent '--resume' 'sess-custom-1'\r"
    );

    let mut manual = false;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        visual.run_until_parked();
        if !observed.lock().expect("input observer").is_empty() {
            break;
        }
        let notice = visual.update(|_, cx| {
            root.read(cx)
                .tabs
                .active()
                .agent_resume_controller
                .as_ref()
                .and_then(|controller| controller.notice())
        });
        if !manual && notice.is_some_and(|notice| notice.enabled) {
            visual.update(|_, cx| {
                root.update(cx, |workspace, cx| {
                    if let Some(controller) = workspace
                        .tabs
                        .get_mut(internal_id)
                        .and_then(|tab| tab.agent_resume_controller.as_mut())
                    {
                        controller.resume_manually(cx);
                    }
                });
            });
            manual = true;
        }
        assert!(
            Instant::now() < deadline,
            "the resume command was not written into the restored shell"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        String::from_utf8(observed.lock().expect("input observer").clone()).expect("UTF-8"),
        expected
    );
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn custom_agent_report_persists_and_restart_resumes_with_its_argv(cx: &mut TestAppContext) {
    let (custom_agents, config) = custom_agent_for_resume();
    let resume = AgentResumeSession {
        agent: "my-agent".to_string(),
        session_id: "sess-custom-1".to_string(),
        cwd: Some("/work".to_string()),
    };
    let snapshot = live_custom_agent_resume_snapshot(cx, config.clone(), &resume);
    assert_custom_agent_restart_resumes(cx, config, snapshot, &resume, &custom_agents);
}

#[gpui_kit::test]
fn replacing_a_generation_disposes_the_old_capture_for_the_new_session(cx: &mut TestAppContext) {
    let config = AppConfig {
        resume_agent_sessions: false,
        command_marks: false,
        local_unix_shell_integration: false,
        ..AppConfig::default()
    };
    let LiveWindow {
        runtime: _runtime,
        root,
        visual,
        snapshots: _snapshots,
        notifications,
    } = open_window_with_snapshot_writes(cx, WorkspaceLoad::Empty, config);
    let (session, internal_id) = visual.update(|_, cx| {
        let workspace = root.read(cx);
        let id = workspace.tabs.active_id();
        let tab = workspace.tabs.get(id).expect("active tab");
        (
            tab.binding
                .as_ref()
                .and_then(|binding| binding.session())
                .expect("the startup session"),
            id,
        )
    });
    let first = AgentResumeSession {
        agent: "codex".to_string(),
        session_id: "sess-replace".to_string(),
        cwd: None,
    };
    drain_notifications(&notifications);
    session
        .reports()
        .observe(b"\x1b]777;tterm-agent;codex;processing;sess-replace;direct\x07");
    wait_for_live_resume(visual, &root, Some(&first));
    assert_eq!(
        visual.update(|_, cx| root.read(cx).tabs.active().agent_resume().cloned()),
        Some(first)
    );

    let old_nonce = session.session_nonce();
    // Replace with the same explicit quiet shell; the default choice would
    // start the runner's integrated login shell and its prompt mark would
    // clear the new session's capture.
    let replacement_options = quiet_child().connection_options();
    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.restart_local_tab(internal_id, replacement_options, window, cx);
        });
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    let replacement = loop {
        visual.run_until_parked();
        let found = visual.update(|_, cx| {
            root.read(cx).tabs.get(internal_id).and_then(|tab| {
                let session = tab.binding.as_ref()?.session()?;
                (session.session_nonce() != old_nonce).then_some(session)
            })
        });
        if let Some(session) = found {
            break session;
        }
        assert!(
            Instant::now() < deadline,
            "the replacement session did not start"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    drain_notifications(&notifications);
    replacement
        .reports()
        .observe(b"\x1b]777;tterm-agent;codex;processing;sess-replace;direct;%2Fafter\x07");
    let after = AgentResumeSession {
        agent: "codex".to_string(),
        session_id: "sess-replace".to_string(),
        cwd: Some("/after".to_string()),
    };
    wait_for_live_resume(visual, &root, Some(&after));
    assert_eq!(
        visual.update(|_, cx| root.read(cx).tabs.active().agent_resume().cloned()),
        Some(after)
    );
    visual.update(|window, _| window.remove_window());
}
