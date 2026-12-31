//! Window tests for typed MCP UI handoffs over a live local shell.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Context, Entity, TestAppContext, VisualTestContext};
use tterm_core::config::AppConfig;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::profiles::launch::{SavedProfileLaunch, SavedProfileSummary};
use tterm_core::sftp::internal::types::SftpDirectoryListing;
use tterm_core::sftp::view::paths::{join_remote_path, parent_remote_path};
use tterm_core::workspace::tab::{Tab, TabType};
use tterm_terminal::terminal::Terminal;

use super::Prototype;
use crate::app::runtime::{GpuiRuntime, test_runtime};
use crate::app::test_support::quiet_child;
use crate::app::window::session::split_session_tests::make_workspace_with;
use crate::mcp::pump::{HandoffTarget, UiHandoffAction, UiHandoffRequest};
use crate::sftp_drawer::loader::{SftpDirectoryLoader, SftpListRequest};

struct Harness<'a> {
    _runtime: GpuiRuntime,
    _root: Entity<gpui_kit::base::Root>,
    workspace: Entity<Prototype>,
    visual: &'a mut VisualTestContext,
}

impl Drop for Harness<'_> {
    fn drop(&mut self) {
        let visual = &mut *self.visual;
        let handle = gpui_kit::VisualContext::window_handle(visual);
        let _ = gpui_kit::AppContext::update_window(visual, handle, |_, window, _| {
            window.remove_window();
        });
    }
}

impl<'a> Harness<'a> {
    fn new(cx: &'a mut TestAppContext) -> Self {
        let mut runtime = test_runtime();
        let events = std::mem::replace(
            &mut runtime.events,
            tokio::sync::mpsc::unbounded_channel().1,
        );
        cx.executor().allow_parking();
        cx.update(|cx| {
            gpui_kit::init(cx);
            tterm_ui::init(cx);
            tterm_terminal_view::view::bind_keys(cx);
        });
        let mut built = None;
        let (root, visual) = cx.add_window_view(|window, cx| {
            let workspace = cx.new(|cx| {
                make_workspace_with(&runtime, events, quiet_child(), AppConfig::default(), cx)
            });
            built = Some(workspace.clone());
            gpui_kit::base::Root::new(workspace, window, cx)
        });
        let workspace = built.expect("the workspace entity is built with the window");
        Self {
            _runtime: runtime,
            _root: root,
            workspace,
            visual,
        }
    }

    fn update<R>(
        &mut self,
        f: impl FnOnce(&mut Prototype, &mut gpui_kit::Window, &mut Context<Prototype>) -> R,
    ) -> R {
        self.render();
        let workspace = self.workspace.clone();
        self.visual
            .update(|window, cx| workspace.update(cx, |workspace, cx| f(workspace, window, cx)))
    }

    fn read<R>(&mut self, f: impl FnOnce(&Prototype, &gpui_kit::App) -> R) -> R {
        let workspace = self.workspace.clone();
        self.visual.update(|_, cx| f(workspace.read(cx), cx))
    }

    fn render(&mut self) {
        self.visual.update(|window, cx| window.render_frame(cx));
    }

    fn pump(&mut self) {
        self.visual.run_until_parked();
        self.render();
    }

    fn tab_id(&mut self, id: usize) -> String {
        self.read(|workspace, _| {
            workspace
                .tabs
                .get(id)
                .and_then(|tab| tab.binding.as_ref())
                .expect("the tab has a live binding")
                .tab_id()
                .to_owned()
        })
    }

    fn model(&mut self, id: usize) -> Arc<Terminal> {
        self.read(|workspace, _| {
            workspace
                .tabs
                .get(id)
                .and_then(|tab| tab.binding.as_ref())
                .and_then(|binding| binding.session())
                .expect("the tab has a live session")
                .model()
        })
    }

    fn add_tab(&mut self) -> usize {
        self.update(|workspace, window, cx| {
            let previous = workspace.visible_ids();
            workspace.tabs.push(|id| {
                workspace
                    .factory
                    .open(id, quiet_child(), &workspace.ui.locale, cx)
            });
            let id = workspace.tabs.active_id();
            workspace.splits.open(id);
            workspace.refresh_panes(previous, window, cx);
            id
        })
    }

    fn perform(&mut self, request: UiHandoffRequest) -> Result<String, String> {
        self.update(|workspace, window, cx| {
            workspace
                .perform_mcp_handoff(request, window, cx)
                .map(|outcome| outcome.session_id)
        })
    }
}

fn output(model: &Terminal) -> String {
    model
        .snapshot()
        .rows()
        .iter()
        .flat_map(|row| row.cells())
        .map(|cell| cell.ch)
        .collect()
}

fn wait_until(mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if done() {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the handoff"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[gpui_kit::test]
fn stage_command_binds_a_guarded_draft_without_running_it(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    let second = harness.add_tab();
    let second_tab_id = harness.tab_id(second);
    harness.update(|workspace, window, cx| workspace.select_tab(1, window, cx));
    let session_id = harness
        .perform(UiHandoffRequest {
            client_name: Some("Claude Code".to_string()),
            action: UiHandoffAction::StageCommand {
                target: HandoffTarget::Existing {
                    tab_id: second_tab_id.clone(),
                },
                command: "echo NEVER_RUNS".to_string(),
                target_label: Some("prod-web".to_string()),
            },
        })
        .expect("empty composer accepts the draft");
    assert_eq!(session_id, second_tab_id);
    harness.update(|workspace, _window, cx| {
        assert_eq!(workspace.tabs.active_id(), second);
        let composer = workspace.ui.command_tools.composer.read(cx);
        assert!(composer.is_open());
        assert_eq!(composer.text_value(), "echo NEVER_RUNS");
        assert!(composer.is_guarded());
        let toasts = workspace.ui.toast_center.read(cx).entries();
        assert!(
            toasts.iter().any(
                |entry| entry.item.description.as_deref().is_some_and(|text| text
                    .contains("Claude Code")
                    && text.contains("staged a command"))
            ),
            "the toast names the client and action"
        );
    });
    harness.pump();
    assert!(!output(&harness.model(second)).contains("NEVER_RUNS"));
    assert_eq!(
        harness.read(|workspace, cx| {
            workspace
                .ui
                .command_tools
                .composer
                .read(cx)
                .text_value()
                .to_owned()
        }),
        "echo NEVER_RUNS"
    );
}

#[gpui_kit::test]
fn stage_command_refuses_a_user_draft_and_does_not_send_input(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    let tab = harness.tab_id(1);
    harness.update(|workspace, window, cx| {
        let composer = workspace.ui.command_tools.composer.clone();
        composer.update(cx, |composer, cx| {
            composer.load_text("typed by the user", false, window, cx)
        });
    });
    let error = harness
        .perform(UiHandoffRequest {
            client_name: Some("Codex".to_string()),
            action: UiHandoffAction::StageCommand {
                target: HandoffTarget::Existing { tab_id: tab },
                command: "rm -rf /tmp/x".to_string(),
                target_label: None,
            },
        })
        .expect_err("user text is never overwritten");
    assert!(error.contains("clear or send"), "{error}");
    harness.update(|workspace, _window, cx| {
        let composer = workspace.ui.command_tools.composer.read(cx);
        assert_eq!(composer.text_value(), "typed by the user");
    });
    harness.pump();
    assert!(!output(&harness.model(1)).contains("rm -rf"));
}

#[gpui_kit::test]
fn open_session_adds_a_tab_without_writing_to_it(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    let before = harness.read(|workspace, _| workspace.tabs.len());
    let launch = SavedProfileLaunch {
        summary: SavedProfileSummary {
            id: "host-1".to_string(),
            name: "prod-web".to_string(),
            connection_type: "ssh".to_string(),
            distro: None,
            username: None,
            host: Some("127.0.0.1".to_string()),
            port: Some(22),
            group_path: None,
            auth_method: None,
            use_jump_host: None,
            jump_hosts: Vec::new(),
            serial_port: None,
            serial_summary: None,
        },
        connection: PtyConnectionOptions {
            connection_type: Some("terminal".to_string()),
            terminal_shell: Some("auto".to_string()),
            ..PtyConnectionOptions::default()
        },
        saved_tab: Tab::new("saved-1", "prod-web", TabType::Ssh),
    };
    let session_id = harness
        .perform(UiHandoffRequest {
            client_name: Some("Claude Code".to_string()),
            action: UiHandoffAction::OpenSession {
                launch: Box::new(launch),
                host_name: "prod-web".to_string(),
            },
        })
        .expect("open_session opens a tab");
    assert!(session_id.starts_with("gpui-"), "{session_id}");
    assert_eq!(
        harness.read(|workspace, _| workspace.tabs.len()),
        before + 1
    );
    let new_id = harness.read(|workspace, _| workspace.tabs.active_id());
    harness.pump();
    assert!(!output(&harness.model(new_id)).contains("opened-session"));
    harness.update(|workspace, _window, cx| {
        assert!(
            !workspace.ui.command_tools.composer.read(cx).is_open(),
            "open_session does not stage anything"
        );
    });
}

#[gpui_kit::test]
fn focus_session_selects_the_tab_and_activates_the_window(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    let second = harness.add_tab();
    let second_tab = harness.tab_id(second);
    harness.update(|workspace, window, cx| workspace.select_tab(1, window, cx));
    harness.visual.deactivate_window();
    let session_id = harness
        .perform(UiHandoffRequest {
            client_name: Some("Claude Code".to_string()),
            action: UiHandoffAction::FocusSession { tab_id: second_tab },
        })
        .expect("focus_session succeeds");
    assert_eq!(session_id, format!("gpui-{second}"));
    assert_eq!(
        harness.read(|workspace, _| workspace.tabs.active_id()),
        second
    );
    harness.pump();
    harness
        .visual
        .update(|window, _| assert!(window.is_window_active()));
}

#[gpui_kit::test]
fn open_sftp_path_opens_the_drawer_and_selects_a_file(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    let connection = PtyConnectionOptions {
        connection_type: Some("ssh".to_string()),
        host: Some("db.example".to_string()),
        username: Some("user".to_string()),
        ..PtyConnectionOptions::default()
    };
    harness.update(|workspace, _window, cx| {
        let binding = workspace
            .tabs
            .active()
            .binding
            .as_ref()
            .expect("binding")
            .clone();
        binding.set_test_sftp_connection(&connection);
        let drawer = workspace.ui.sftp_drawer.as_ref().expect("drawer").clone();
        let loader: SftpDirectoryLoader = Arc::new(|request: SftpListRequest| {
            let requested = request.path.unwrap_or_default();
            Box::pin(async move {
                if requested == "/home/user/notes.txt" {
                    return Err("Not a directory".to_string());
                }
                let path = "/home/user";
                let entry =
                    |name: &str, is_dir: bool| tterm_core::sftp::entry::SftpDirectoryEntry {
                        name: name.to_string(),
                        path: join_remote_path(path, name),
                        is_dir,
                        is_symlink: false,
                        size: None,
                        modified_at: None,
                        permissions: None,
                        mode: None,
                        owner: None,
                        group: None,
                    };
                Ok(SftpDirectoryListing {
                    current_path: path.to_string(),
                    parent_path: Some(parent_remote_path(path)),
                    entries: vec![entry("notes.txt", false)],
                })
            })
        });
        drawer.read(cx).controller().set_loader(loader);
    });
    let tab_id = harness.tab_id(1);
    let session_id = harness
        .perform(UiHandoffRequest {
            client_name: Some("Claude Code".to_string()),
            action: UiHandoffAction::OpenSftpPath {
                target: HandoffTarget::Existing { tab_id },
                path: "/home/user/notes.txt".to_string(),
                host_name: "db.example".to_string(),
            },
        })
        .expect("open_sftp_path succeeds");
    assert_eq!(session_id, "gpui-1");
    wait_until(|| {
        harness.pump();
        harness.read(|workspace, cx| {
            let drawer = workspace.ui.sftp_drawer.as_ref().expect("drawer");
            let controller = drawer.read(cx).controller();
            controller
                .with_state("gpui-1", |state| {
                    state.open
                        && state.current_path == "/home/user"
                        && state.selected_path() == Some("/home/user/notes.txt")
                })
                .unwrap_or(false)
        })
    });
}

#[gpui_kit::test]
fn open_monitor_shows_the_existing_tab_monitor(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.update(|workspace, _window, cx| {
        let binding = workspace
            .tabs
            .get(1)
            .and_then(|tab| tab.binding.clone())
            .expect("binding");
        binding.set_test_sftp_connection(&PtyConnectionOptions {
            connection_type: Some("ssh".to_string()),
            host: Some("db.example".to_string()),
            username: Some("user".to_string()),
            ..PtyConnectionOptions::default()
        });
        workspace.attach_test_server_monitor(1, cx);
    });
    let tab_id = harness.tab_id(1);
    let session_id = harness
        .perform(UiHandoffRequest {
            client_name: Some("Claude Code".to_string()),
            action: UiHandoffAction::OpenMonitor {
                target: HandoffTarget::Existing { tab_id },
                host_name: "db.example".to_string(),
            },
        })
        .expect("open_monitor succeeds");
    assert_eq!(session_id, "gpui-1");
    assert_eq!(
        harness.read(|workspace, cx| workspace.server_monitor_visible(1, cx)),
        Some(true)
    );
}

#[gpui_kit::test]
fn send_to_session_types_on_the_target_tab_without_broadcast_or_focus(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    let second = harness.add_tab();
    harness.update(|workspace, window, cx| workspace.select_tab(1, window, cx));
    let target_tab_id = harness.tab_id(1);
    let target_nonce = harness.read(|workspace, _| {
        workspace
            .tabs
            .get(1)
            .and_then(|tab| tab.binding.as_ref())
            .and_then(|binding| binding.session())
            .map(|session| u64::from(session.session_nonce()))
            .expect("live session")
    });
    let observed = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&observed);
    let interceptor_calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&interceptor_calls);
    harness.update(|workspace, _window, _cx| {
        let binding = workspace
            .tabs
            .get(1)
            .and_then(|tab| tab.binding.as_ref())
            .expect("target binding")
            .clone();
        let session = binding.session().expect("target session");
        let _observer = session.add_input_observer(Arc::new(move |bytes: &[u8]| {
            seen.lock().expect("observer log").extend_from_slice(bytes);
        }));
        binding
            .set_input_interceptor(Arc::new(move |_| {
                counted.fetch_add(1, Ordering::Relaxed);
                true
            }))
            .expect("interceptor");
    });
    let active_before = harness.read(|workspace, _| workspace.tabs.active_id());
    harness.visual.deactivate_window();
    let session_id = harness
        .perform(UiHandoffRequest {
            client_name: Some("Claude Code".to_string()),
            action: UiHandoffAction::SendToSession {
                tab_id: target_tab_id.clone(),
                session_nonce: Some(target_nonce),
                text: "one\ntwo".to_string(),
            },
        })
        .expect("send_to_session succeeds");
    assert_eq!(session_id, target_tab_id);
    assert_eq!(
        harness.read(|workspace, _| workspace.tabs.active_id()),
        active_before,
        "typing must not change the active tab"
    );
    assert_eq!(
        interceptor_calls.load(Ordering::Relaxed),
        0,
        "LocalOnly input must not reach the live-broadcast interceptor"
    );
    assert_eq!(
        &*observed.lock().expect("observer log"),
        b"one\rtwo",
        "newlines become CR with no extra Enter"
    );
    harness
        .visual
        .update(|window, _| assert!(!window.is_window_active()));
    assert_ne!(
        harness.read(|workspace, _| workspace.tabs.active_id()),
        second
    );
    harness.pump();
}

#[gpui_kit::test]
fn send_to_session_refuses_a_changed_session_nonce_without_typing(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    let tab_id = harness.tab_id(1);
    let nonce = harness.read(|workspace, _| {
        workspace
            .tabs
            .get(1)
            .and_then(|tab| tab.binding.as_ref())
            .and_then(|binding| binding.session())
            .map(|session| u64::from(session.session_nonce()))
            .expect("live session")
    });
    let observed = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&observed);
    harness.update(|workspace, _window, _cx| {
        let binding = workspace
            .tabs
            .get(1)
            .and_then(|tab| tab.binding.as_ref())
            .expect("target binding")
            .clone();
        let session = binding.session().expect("target session");
        let _observer = session.add_input_observer(Arc::new(move |bytes: &[u8]| {
            seen.lock().expect("observer log").extend_from_slice(bytes);
        }));
    });
    let error = harness
        .perform(UiHandoffRequest {
            client_name: Some("Claude Code".to_string()),
            action: UiHandoffAction::SendToSession {
                tab_id,
                session_nonce: Some(nonce + 1),
                text: "echo SHOULD_NOT_TYPE".to_string(),
            },
        })
        .expect_err("changed nonce must refuse the write");
    assert!(error.contains("changed"), "{error}");
    assert!(observed.lock().expect("observer log").is_empty());
}
