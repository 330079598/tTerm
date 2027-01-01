//! Acceptance tests for the saved-SSH picker over live split sessions.

mod composer;
mod early_query;
mod first_trust;
mod lifecycle;
mod server;
mod ssh_query;
mod tab_menu;
#[cfg(unix)]
mod vim;

use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use gpui_kit::InputEvent as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{MouseButton, MouseDownEvent, MouseUpEvent, TestAppContext, VisualTestContext};
use serde_json::json;
use tterm_core::profiles::launch::{
    SavedSshLaunch, SavedSshProfileSummary, launch_from_saved_profile,
};
use tterm_core::profiles::storage::upsert_profile;
use tterm_core::profiles::types::SavedProfile;
use tterm_core::ssh::store::{KnownHostRecord, now_unix_ms, save_known_host_entry};
use tterm_core::workspace::tab::{ConnectionType, Tab, TabConnection, TabType};
use tterm_terminal::terminal::Terminal;

use crate::app::runtime::{GpuiRuntime, test_runtime};
use crate::app::window::connections::saved_connections::{
    CANCEL_BUTTON_ID, CONFIRM_BUTTON_ID, ERROR_ID, OPEN_BUTTON_ID, ROW_CONNECT_PREFIX,
};
use crate::app::window::session::split_session_tests::make_workspace_with;
use crate::app::window::session::split_state::Edge;
use crate::app::window::*;
use server::ShellServer;

const OPENING_DEADLINE: Duration = Duration::from_secs(20);
const FIRST_ROW: &str = "saved-connections-row-0";
const SECOND_ROW: &str = "saved-connections-row-1";

fn shell() -> CommandSpec {
    #[cfg(windows)]
    let (program, args) = ("cmd.exe", vec!["/d".into(), "/q".into()]);
    #[cfg(not(windows))]
    let (program, args) = ("/bin/sh", vec!["-i".into()]);
    CommandSpec::Program {
        program: program.into(),
        args,
    }
}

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

struct Harness<'a> {
    _window_guard: WindowGuard,
    _runtime: GpuiRuntime,
    root: Entity<Prototype>,
    visual: &'a mut VisualTestContext,
}

fn harness<'a>(cx: &'a mut TestAppContext) -> Harness<'a> {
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
        make_workspace_with(&runtime, events, shell(), AppConfig::default(), cx)
    });
    let window_guard = WindowGuard::new(visual);
    Harness {
        _window_guard: window_guard,
        _runtime: runtime,
        root,
        visual,
    }
}

pub(in crate::app::window) fn ensure_storage() {
    static STORAGE: OnceLock<Result<(), String>> = OnceLock::new();
    let initialized = STORAGE.get_or_init(|| {
        let target = std::env::var_os("CARGO_TARGET_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("..")
                    .join("..")
                    .join("target")
            });
        let target = if target.is_absolute() {
            target
        } else {
            std::env::current_dir()
                .map_err(|error| format!("Failed to resolve the test data directory: {error}"))?
                .join(target)
        };
        let root = target.join(format!("gpui-saved-connections-{}", std::process::id()));
        let paths = tterm_core::paths::AppPaths {
            config_dir: root.join("config"),
            data_dir: root.join("data"),
            local_data_dir: root.join("local-data"),
            cache_dir: root.join("cache"),
            log_dir: root.join("logs"),
            download_dir: None,
            temp_dir: root.join("temp"),
        };
        tterm_core::config::paths::init_config_dir(&paths)?;
        tterm_core::db::init()?;
        Ok(())
    });
    initialized
        .as_ref()
        .expect("the isolated saved-connection database should open");
}

fn seed_profile(id: &str, name: &str, port: u16) -> SavedProfile {
    ensure_storage();
    let profile: SavedProfile = serde_json::from_value(json!({
        "id": id,
        "name": name,
        "connection_type": "ssh",
        "host": "127.0.0.1",
        "port": port,
        "username": "picker-test",
        "auth_method": "password",
        "keepalive_interval_secs": 15,
        "keepalive_count_max": 3
    }))
    .expect("the seeded profile should deserialize");
    tterm_core::db::write(|transaction| upsert_profile(transaction, &profile))
        .expect("the seeded profile should be stored");
    profile
}

fn trust_server(id: &str, name: &str, server: &ShellServer) {
    ensure_storage();
    save_known_host_entry(KnownHostRecord {
        profile_id: Some(id.to_string()),
        profile_name: name.to_string(),
        host: "127.0.0.1".to_string(),
        port: server.port(),
        algorithm: server.algorithm(),
        fingerprint: server.fingerprint(),
        trusted_at: now_unix_ms(),
    })
    .expect("the loopback host should be trusted");
}

fn summary(id: &str, name: &str, port: u16) -> SavedSshProfileSummary {
    SavedSshProfileSummary {
        id: id.to_string(),
        name: name.to_string(),
        username: Some("picker-test".to_string()),
        host: Some("127.0.0.1".to_string()),
        port: Some(port),
        group_path: None,
        auth_method: None,
        use_jump_host: None,
        jump_hosts: Vec::new(),
    }
}

fn split_workspace(harness: &mut Harness<'_>) -> [Rc<TabBinding>; 2] {
    let root = harness.root.clone();
    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.tabs.push(|id| {
                workspace
                    .factory
                    .open(id, shell(), &workspace.ui.locale, cx)
            });
            workspace.select_tab(1, window, cx);
            workspace.split_tab(2, 1, Edge::Right, window, cx);
            assert!(
                workspace.splits.resize(1, &[], &[0.6, 0.4]),
                "the split ratio should be adjustable before the picker opens"
            );
            for id in [1, 2] {
                let binding = workspace
                    .tabs
                    .get(id)
                    .and_then(|tab| tab.binding.as_ref())
                    .expect("both split panes run a live PTY");
                assert!(binding.session().is_some());
            }
            [1, 2].map(|id| {
                Rc::clone(
                    workspace
                        .tabs
                        .get(id)
                        .and_then(|tab| tab.binding.as_ref())
                        .expect("the split binding"),
                )
            })
        })
    })
}

fn click(visual: &mut VisualTestContext, selector: &str) {
    let selector: &'static str = Box::leak(selector.to_string().into_boxed_str());
    visual.update(|window, cx| window.render_frame(cx));
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} should be laid out"));
    let center = bounds.center();
    // Dispatch both halves of the click in one update so no background task
    // can run between mouse-down and mouse-up and change the row under it.
    visual.update(|window, cx| {
        window.dispatch_event(
            MouseDownEvent {
                button: MouseButton::Left,
                position: center,
                modifiers: Default::default(),
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        window.dispatch_event(
            MouseUpEvent {
                button: MouseButton::Left,
                position: center,
                modifiers: Default::default(),
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
        window.render_frame(cx);
    });
}

/// Dispatches the two presses a double click sends, because the simulated
/// click helpers always count as a single click.
fn double_click(visual: &mut VisualTestContext, selector: &str) {
    let selector: &'static str = Box::leak(selector.to_string().into_boxed_str());
    visual.update(|window, cx| window.render_frame(cx));
    let center = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} should be laid out"))
        .center();
    visual.update(|window, cx| {
        for click_count in 1..=2 {
            window.dispatch_event(
                gpui_kit::MouseDownEvent {
                    button: MouseButton::Left,
                    position: center,
                    modifiers: Default::default(),
                    click_count,
                    first_mouse: false,
                }
                .to_platform_input(),
                cx,
            );
            window.dispatch_event(
                gpui_kit::MouseUpEvent {
                    button: MouseButton::Left,
                    position: center,
                    modifiers: Default::default(),
                    click_count,
                }
                .to_platform_input(),
                cx,
            );
        }
        window.render_frame(cx);
    });
}

fn pump_until(visual: &mut VisualTestContext, what: &str, mut condition: impl FnMut(&App) -> bool) {
    let deadline = Instant::now() + OPENING_DEADLINE;
    loop {
        visual.run_until_parked();
        if visual.update(|_, cx| condition(cx)) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn picker<'a>(root: &'a Entity<Prototype>, cx: &'a App) -> &'a SavedConnectionsUi {
    root.read(cx).ui.saved_connections.read(cx)
}

fn open_picker(harness: &mut Harness<'_>) {
    click(harness.visual, OPEN_BUTTON_ID);
    let root = harness.root.clone();
    pump_until(harness.visual, "the picker to load", move |cx| {
        let picker = picker(&root, cx);
        picker.is_open() && (!picker.profiles().is_empty() || picker.error().is_some())
    });
}

fn active_view_is_focused(root: &Prototype, window: &Window, cx: &App) -> bool {
    root.tabs
        .active()
        .view
        .read(cx)
        .focus_handle()
        .is_focused(window)
}

fn search_bar_is_open(root: &Prototype, cx: &App) -> bool {
    root.tabs
        .active()
        .search_bar
        .as_ref()
        .is_some_and(|bar| bar.read(cx).is_open())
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

#[gpui_kit::test]
fn browsing_saved_connections_keeps_the_split_and_never_dials(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let server = ShellServer::start(harness._runtime._runtime.handle());
    let split = split_workspace(&mut harness);
    let root = harness.root.clone();
    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.ui.saved_connections.update(cx, |picker, cx| {
                picker.set_profiles_for_test(
                    Ok(vec![
                        summary("alpha", "Alpha", server.port()),
                        summary("beta", "Beta", server.port()),
                    ]),
                    cx,
                );
            });
            assert!(active_view_is_focused(workspace, window, cx));
        });
    });
    open_picker(&mut harness);
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        let picker = picker(&root, cx);
        assert!(picker.is_open());
        assert_eq!(picker.profiles().len(), 2);
        assert_eq!(picker.selected_profile_id(), Some("alpha"));
        assert!(!active_view_is_focused(workspace, window, cx));
        assert_eq!(workspace.tabs.len(), 2);
        assert_eq!(workspace.visible_ids(), vec![1, 2]);
        assert_eq!(workspace.tabs.active_id(), 2);
        assert_eq!(workspace.splits.split_sizes(1, &[]), Some(vec![0.6, 0.4]));
    });
    assert_eq!(server.connections(), 0, "browsing must not dial a host");
    harness.visual.simulate_keystrokes("down");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(picker(&root, cx).selected_profile_id(), Some("beta"));
    });
    harness.visual.simulate_keystrokes("home");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(picker(&root, cx).selected_profile_id(), Some("alpha"));
    });
    click(harness.visual, SECOND_ROW);
    harness.visual.update(|_window, cx| {
        let workspace = root.read(cx);
        assert_eq!(picker(&root, cx).selected_profile_id(), Some("beta"));
        assert_eq!(workspace.tabs.len(), 2);
        assert_eq!(workspace.splits.split_sizes(1, &[]), Some(vec![0.6, 0.4]));
    });
    assert_eq!(server.connections(), 0, "selecting a row must not dial");
    harness.visual.simulate_keystrokes("escape");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let workspace = root.read(cx);
        assert!(!picker(&root, cx).is_open());
        assert!(active_view_is_focused(workspace, window, cx));
        assert_eq!(workspace.visible_ids(), vec![1, 2]);
        assert_eq!(workspace.tabs.active_id(), 2);
    });
    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.open_saved_connections(window, cx);
        });
    });
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let workspace = root.read(cx);
        assert!(picker(&root, cx).is_open());
        assert_eq!(picker(&root, cx).selected_profile_id(), Some("alpha"));
        let before = workspace.tabs.len();
        root.update(cx, |workspace, cx| {
            workspace.open_saved_connections(window, cx);
            assert_eq!(workspace.tabs.len(), before);
        });
        assert_eq!(picker(&root, cx).profiles().len(), 2);
    });
    assert_eq!(server.connections(), 0);
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        for id in [1, 2] {
            let binding = workspace
                .tabs
                .get(id)
                .and_then(|tab| tab.binding.as_ref())
                .expect("the original split binding");
            assert!(Rc::ptr_eq(&split[id - 1], binding));
        }
        window.remove_window();
    });
}

#[gpui_kit::test]
fn a_failed_profile_read_shows_an_error_and_opens_nothing(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let server = ShellServer::start(harness._runtime._runtime.handle());
    let root = harness.root.clone();
    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.select_tab(1, window, cx);
        });
        window.render_frame(cx);
    });
    harness.visual.update(|_window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.ui.saved_connections.update(cx, |picker, cx| {
                picker.set_profiles_for_test(Err("profile data is corrupt".to_string()), cx);
            });
        });
    });
    open_picker(&mut harness);
    harness.visual.update(|window, cx| window.render_frame(cx));
    let error_visible = harness.visual.debug_bounds(ERROR_ID).is_some();
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let workspace = root.read(cx);
        let picker = picker(&root, cx);
        assert!(picker.is_open());
        assert!(picker.error().is_some());
        assert!(picker.profiles().is_empty());
        assert!(picker.selected_profile_id().is_none());
        assert_eq!(workspace.tabs.len(), 1);
    });
    assert!(error_visible, "the load error should have a visible status");
    let no_rows = harness.visual.debug_bounds(FIRST_ROW).is_none();
    assert!(no_rows, "an unreadable source must not render profile rows");
    click(harness.visual, CONFIRM_BUTTON_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let workspace = root.read(cx);
        assert!(!picker(&root, cx).is_opening());
        assert_eq!(workspace.tabs.len(), 1);
        assert_eq!(workspace.tabs.active_id(), 1);
    });
    assert_eq!(server.connections(), 0);
    click(harness.visual, CANCEL_BUTTON_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(!picker(&root, cx).is_open());
        assert!(active_view_is_focused(root.read(cx), window, cx));
        window.remove_window();
    });
}

#[gpui_kit::test]
fn confirming_once_opens_one_tab_and_one_dial_under_repeat_input(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let server = ShellServer::start(harness._runtime._runtime.handle());
    let name = "Picker Live";
    seed_profile("picker-live", name, server.port());
    trust_server("picker-live", name, &server);
    let split = split_workspace(&mut harness);
    let root = harness.root.clone();
    click(harness.visual, OPEN_BUTTON_ID);
    pump_until(harness.visual, "the saved profile list", {
        let root = root.clone();
        move |cx| {
            picker(&root, cx)
                .profiles()
                .iter()
                .any(|profile| profile.id == "picker-live")
        }
    });
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        root.update(cx, |workspace, cx| {
            workspace
                .ui
                .saved_connections
                .update(cx, |picker, cx| picker.select_profile("picker-live", cx));
        });
    });
    let database = tterm_core::db::get()
        .expect("the isolated database is initialized")
        .lock()
        .expect("the isolated database lock");
    click(harness.visual, CONFIRM_BUTTON_ID);
    harness.visual.update(|_window, cx| {
        assert!(picker(&root, cx).is_open());
        assert!(picker(&root, cx).is_opening());
        assert_eq!(root.read(cx).tabs.len(), 2);
    });
    click(harness.visual, CONFIRM_BUTTON_ID);
    harness.visual.simulate_keystrokes("enter");
    harness.visual.update(|_window, cx| {
        assert!(picker(&root, cx).is_open());
        assert!(picker(&root, cx).is_opening());
        assert_eq!(root.read(cx).tabs.len(), 2);
    });
    assert_eq!(
        server.connections(),
        0,
        "no dial before the profile is read"
    );
    drop(database);
    pump_until(harness.visual, "the picker to finish opening", {
        let root = root.clone();
        move |cx| !picker(&root, cx).is_open()
    });
    pump_until(harness.visual, "the first dial", |_| {
        server.connections() == 1
    });
    std::thread::sleep(Duration::from_secs(1));
    harness.visual.run_until_parked();
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let workspace = root.read(cx);
        assert_eq!(
            server.connections(),
            1,
            "only one connection should be dialed"
        );
        assert_eq!(workspace.tabs.len(), 3);
        assert_eq!(workspace.tabs.active_id(), 3);
        assert_eq!(workspace.visible_ids(), vec![3]);
        let opened = workspace.tabs.get(3).expect("the saved tab");
        assert_eq!(opened.saved_id(), "tab-3");
        assert_eq!(
            opened
                .saved()
                .saved_field("connection")
                .and_then(|connection| connection.get("profileId"))
                .and_then(|value| value.as_str()),
            Some("picker-live")
        );
        for id in [1, 2] {
            let binding = workspace
                .tabs
                .get(id)
                .and_then(|tab| tab.binding.as_ref())
                .expect("the original split binding");
            assert!(Rc::ptr_eq(&split[id - 1], binding));
        }
    });
    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.select_tab(2, window, cx);
        });
    });
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let workspace = root.read(cx);
        assert_eq!(workspace.visible_ids(), vec![1, 2]);
        assert_eq!(workspace.tabs.active_id(), 2);
        assert_eq!(workspace.splits.split_sizes(1, &[]), Some(vec![0.6, 0.4]));
        assert!(active_view_is_focused(workspace, window, cx));
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn a_saved_launch_authenticates_once_and_keeps_the_existing_split_alive(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let server = ShellServer::start(harness._runtime._runtime.handle());
    let name = "Direct Live";
    trust_server("direct-live", name, &server);
    let split = split_workspace(&mut harness);
    let root = harness.root.clone();
    let launch = direct_launch("direct-live", name, &server);
    let new_id = harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace
                .open_saved_profile_launch(launch, window, cx)
                .expect("the direct saved launch should open one tab")
        })
    });
    assert_eq!(new_id, 3);
    let model = harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let workspace = root.read(cx);
        assert_eq!(workspace.tabs.len(), 3);
        assert_eq!(workspace.tabs.active_id(), new_id);
        assert_eq!(workspace.visible_ids(), vec![new_id]);
        let opened = workspace.tabs.get(new_id).expect("the saved tab");
        assert_eq!(opened.saved_id(), "tab-3");
        assert_eq!(
            opened
                .saved()
                .saved_field("connection")
                .and_then(|connection| connection.get("profileId"))
                .and_then(|value| value.as_str()),
            Some("direct-live")
        );
        workspace
            .tabs
            .get(new_id)
            .and_then(|tab| tab.binding.as_ref())
            .and_then(|binding| binding.session())
            .expect("the saved launch runs a live session")
            .model()
    });
    pump_until(harness.visual, "the SSH shell to become ready", |_| {
        output(&model).contains("SAVED_SSH_READY")
    });
    assert_eq!(server.connections(), 1);
    assert_eq!(server.shells(), 1);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(active_view_is_focused(root.read(cx), window, cx));
    });
    harness
        .visual
        .simulate_keystrokes("p i c k e r space t y p e d enter");
    pump_until(
        harness.visual,
        "the SSH shell to receive typed input",
        |_| {
            server
                .inputs()
                .windows(b"picker typed".len())
                .any(|window| window == b"picker typed")
        },
    );
    assert_eq!(server.connections(), 1, "typing must not redial");
    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.select_tab(2, window, cx);
        });
    });
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let workspace = root.read(cx);
        assert_eq!(workspace.visible_ids(), vec![1, 2]);
        assert_eq!(workspace.tabs.active_id(), 2);
        assert_eq!(workspace.splits.split_sizes(1, &[]), Some(vec![0.6, 0.4]));
        assert!(active_view_is_focused(workspace, window, cx));
        for id in [1, 2] {
            let session = workspace
                .tabs
                .get(id)
                .and_then(|tab| tab.binding.as_ref())
                .and_then(|binding| binding.session())
                .expect("the surviving split session");
            let binding = workspace
                .tabs
                .get(id)
                .and_then(|tab| tab.binding.as_ref())
                .expect("the surviving split binding");
            assert!(Rc::ptr_eq(&split[id - 1], binding));
            assert!(Arc::ptr_eq(
                &split[id - 1].session().expect("the original session"),
                &session
            ));
        }
    });
    let survivor = harness.visual.update(|window, cx| {
        window.render_frame(cx);
        root.read(cx)
            .tabs
            .get(2)
            .and_then(|tab| tab.binding.as_ref())
            .and_then(|binding| binding.session())
            .expect("the surviving PTY")
            .model()
    });
    send_marker(harness.visual, &survivor, "survivorpane");
    harness.visual.update(|window, _| window.remove_window());
}

fn direct_launch(id: &str, name: &str, server: &ShellServer) -> SavedSshLaunch {
    let profile: SavedProfile = serde_json::from_value(json!({
        "id": id,
        "name": name,
        "connection_type": "ssh",
        "host": "127.0.0.1",
        "port": server.port(),
        "username": "picker-test",
        "auth_method": "password"
    }))
    .expect("the direct launch profile should deserialize");
    let mut launch = launch_from_saved_profile(&profile).expect("a launch from the saved profile");
    launch.connection.password = Some("disposable-test-password".to_string());
    launch.connection.ignore_saved_password = true;
    launch.connection.auth_method = Some("password".to_string());
    launch.connection.ssh_shell_integration = Some(false);
    launch.connection.session_log = Some("never".to_string());
    launch.saved_tab = saved_tab(id, name);
    launch
}

fn saved_tab(id: &str, name: &str) -> Tab {
    let mut tab = Tab::new("", name, TabType::Ssh);
    let mut connection = TabConnection::default();
    connection.set_connection_type(Some(ConnectionType::Ssh));
    connection.set_profile_id(Some(id.to_string()));
    connection.set_profile_name(Some(name.to_string()));
    tab.set_connection(Some(connection));
    tab
}

fn send_marker(visual: &mut VisualTestContext, model: &Terminal, marker: &str) {
    visual.update(|window, cx| window.render_frame(cx));
    let keys = format!(
        "e c h o space {} enter",
        marker
            .chars()
            .map(|letter| letter.to_string())
            .collect::<Vec<_>>()
            .join(" ")
    );
    visual.simulate_keystrokes(&keys);
    pump_until(visual, "the surviving PTY output", |_| {
        output(model).contains(marker)
    });
}

/// A summary filed in one group, so the picker draws a group heading.
fn grouped_summary(id: &str, name: &str, group: &str) -> SavedSshProfileSummary {
    let mut profile = summary(id, name, 22);
    profile.group_path = Some(group.to_string());
    profile
}

/// Filters the picker down to one seeded profile, so a row click cannot land
/// on a connection another test in this process stored.
fn filter_to(visual: &mut VisualTestContext, root: &Entity<Prototype>, name: &str, id: &str) {
    visual.simulate_input(name);
    visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(root, cx);
        assert_eq!(
            picker.selected_profile_id(),
            Some(id),
            "the search should leave only the seeded profile"
        );
    });
}

/// The collapsed profile groups the shared app state holds now.
fn stored_collapsed_keys() -> Vec<String> {
    tterm_core::db::read(tterm_core::app_state::collapsed_profile_group_keys).unwrap_or_default()
}

#[gpui_kit::test]
fn a_double_click_connects_the_saved_profile_and_closes_the_picker(cx: &mut TestAppContext) {
    let harness = harness(cx);
    let server = ShellServer::start(harness._runtime._runtime.handle());
    let name = "Double Click Live";
    seed_profile("double-click-live", name, server.port());
    trust_server("double-click-live", name, &server);
    let root = harness.root.clone();
    click(harness.visual, OPEN_BUTTON_ID);
    pump_until(harness.visual, "the saved profile list", {
        let root = root.clone();
        move |cx| {
            picker(&root, cx)
                .profiles()
                .iter()
                .any(|profile| profile.id == "double-click-live")
        }
    });

    filter_to(harness.visual, &root, name, "double-click-live");
    // The first click only selects, exactly as a single click always has.
    click(harness.visual, FIRST_ROW);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(picker.selected_profile_id(), Some("double-click-live"));
        assert!(!picker.is_opening());
        assert!(picker.is_open());
        assert_eq!(root.read(cx).tabs.len(), 1);
    });
    assert_eq!(server.connections(), 0, "one click must not dial");

    double_click(harness.visual, FIRST_ROW);
    pump_until(harness.visual, "the picker to finish opening", {
        let root = root.clone();
        move |cx| !picker(&root, cx).is_open()
    });
    pump_until(harness.visual, "the first dial", |_| {
        server.connections() == 1
    });
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(
            root.read(cx).tabs.len(),
            2,
            "the double click opens one new tab"
        );
        window.remove_window();
    });
}

#[gpui_kit::test]
fn the_row_connect_action_opens_the_saved_profile(cx: &mut TestAppContext) {
    let harness = harness(cx);
    let server = ShellServer::start(harness._runtime._runtime.handle());
    let name = "Row Connect Live";
    seed_profile("row-connect-live", name, server.port());
    trust_server("row-connect-live", name, &server);
    let root = harness.root.clone();
    click(harness.visual, OPEN_BUTTON_ID);
    pump_until(harness.visual, "the saved profile list", {
        let root = root.clone();
        move |cx| {
            picker(&root, cx)
                .profiles()
                .iter()
                .any(|profile| profile.id == "row-connect-live")
        }
    });

    filter_to(harness.visual, &root, name, "row-connect-live");
    click(harness.visual, &format!("{ROW_CONNECT_PREFIX}0"));
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(picker(&root, cx).is_opening());
        assert_eq!(root.read(cx).tabs.len(), 1);
    });
    pump_until(harness.visual, "the picker to finish opening", {
        let root = root.clone();
        move |cx| !picker(&root, cx).is_open()
    });
    pump_until(harness.visual, "the first dial", |_| {
        server.connections() == 1
    });
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(root.read(cx).tabs.len(), 2);
        window.remove_window();
    });
}

#[gpui_kit::test]
fn deleting_a_profile_closes_its_ssh_tab_and_unlinks_its_local_tab(cx: &mut TestAppContext) {
    let harness = harness(cx);
    let root = harness.root.clone();
    let profile_id = "deleted-profile-tabs";
    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            let local = workspace.tabs.get_mut(1).expect("the initial local tab");
            let mut connection = local.saved.connection.clone().unwrap_or_default();
            connection.set_profile_id(Some(profile_id.to_string()));
            connection.set_profile_name(Some("Deleted".to_string()));
            local.saved.set_connection(Some(connection));

            let saved = saved_tab(profile_id, "Deleted");
            let launch = TabLaunch::unsupported(saved, "A test tab with no session.".to_string());
            workspace.tabs.push(|id| {
                workspace
                    .factory
                    .open_launch(id, launch, &workspace.ui.locale, cx)
            });
            let ssh_id = workspace.tabs.active_id();
            workspace.splits.open(ssh_id);
            workspace.tabs.select(1);

            workspace.handle_deleted_profiles(&[profile_id.to_string()], window, cx);

            assert_eq!(
                workspace.tabs.len(),
                1,
                "the deleted profile's SSH tab closes"
            );
            let local = workspace.tabs.get(1).expect("the local tab stays open");
            assert_eq!(local.saved.tab_type, TabType::Terminal);
            let connection = local
                .saved
                .connection
                .as_ref()
                .expect("the local tab keeps its connection");
            assert_eq!(connection.profile_id, None);
            assert_eq!(connection.profile_name, None);
        });
    });
}

#[gpui_kit::test]
fn collapsing_a_group_stores_the_keys_in_the_app_state(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    ensure_storage();
    tterm_core::db::write(|transaction| {
        tterm_core::app_state::set_collapsed_profile_group_keys(transaction, &[])
    })
    .expect("the test starts with every group open");
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        root.update(cx, |workspace, cx| {
            workspace.ui.saved_connections.update(cx, |picker, cx| {
                picker.set_profiles_for_test(
                    Ok(vec![
                        grouped_summary("web", "Web", "Prod"),
                        grouped_summary("api", "API", "Prod"),
                    ]),
                    cx,
                );
            });
        });
    });
    open_picker(&mut harness);
    harness.visual.update(|window, cx| window.render_frame(cx));

    // The heading's selector is the canonical group path prefixed as the
    // picker names it; the fixture files both profiles under "Prod".
    click(harness.visual, "saved-connections-group-Prod");
    pump_until(harness.visual, "the collapsed groups to be stored", |_| {
        stored_collapsed_keys() == vec!["Prod".to_string()]
    });
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(picker(&root, cx).is_open());
        window.remove_window();
    });
}

#[gpui_kit::test]
fn escape_closes_saved_connections_before_the_open_search_bar(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        root.update(cx, |workspace, cx| {
            workspace.ui.saved_connections.update(cx, |picker, cx| {
                picker.set_profiles_for_test(Ok(vec![summary("alpha", "Alpha", 22)]), cx);
            });
        });
    });
    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| workspace.open_search(window, cx));
    });
    harness.visual.update(|_, cx| {
        assert!(
            search_bar_is_open(root.read(cx), cx),
            "the active tab's search bar opens first"
        );
    });
    open_picker(&mut harness);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(picker(&root, cx).is_open());
        assert!(search_bar_is_open(root.read(cx), cx));
    });

    harness.visual.simulate_keystrokes("escape");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(
            !picker(&root, cx).is_open(),
            "Escape closes the saved connections picker"
        );
        assert!(
            search_bar_is_open(root.read(cx), cx),
            "the terminal search bar stays open behind the picker"
        );
        window.remove_window();
    });
}
