use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext, Context, MouseButton, TestAppContext, VisualTestContext, WindowOptions,
};
use tokio::sync::mpsc::UnboundedReceiver;
use tterm_core::config::AppConfig;
use tterm_core::events::AppEvent;
use tterm_core::i18n::keys;
use tterm_core::i18n::language::Language;
use tterm_core::launch_dir::{LaunchDir, resolve_dir};
use tterm_core::session_restore::SessionData;
use tterm_core::session_restore::scrollback::ScrollbackSnapshot;
use tterm_core::session_restore::workspace::{WorkspaceLoad, WorkspaceSnapshot, decode_session};
use tterm_core::workspace::tab::{Tab, TabType};
use tterm_ui::components::toast::{ToastEntry, ToastVariant};

use super::launch::launch_for_tab;
use super::save::{
    SAVE_DEBOUNCE, WorkspacePersistence, test_persistence, test_persistence_with_scrollback,
};
use super::{StartupWorkspace, can_save, snapshot};
use crate::app::binding::SessionManager;
use crate::app::command::CommandSpec;
use crate::app::keymap::{KeymapRouter, encoder_config};
use crate::app::runtime::{GpuiRuntime, test_runtime};
use crate::app::window::session::split_state::SplitState;
use crate::app::window::{Prototype, PrototypeStartup, WindowTab};
use crate::app_window::logical_bounds::LogicalBounds;
use crate::app_window::state::{SaveQueue, SavedWindowState, WindowGeometry};
use crate::app_window::theme;
use crate::config_state::ConfigState;
use crate::locale::{Locale, LocaleGlobal};

mod legacy;
mod restart;
mod resume;

const WORKSPACE_FIXTURE: &str =
    include_str!("../../../../../../tterm-core/tests/fixtures/session/gpui-v1-workspace.json");

fn fixture() -> WorkspaceSnapshot {
    let session: SessionData = serde_json::from_str(WORKSPACE_FIXTURE).expect("workspace fixture");
    match decode_session(session) {
        WorkspaceLoad::Readable { snapshot, .. } => snapshot,
        other => panic!("expected readable workspace, got {other:?}"),
    }
}

fn saved_snapshot(id: &str) -> WorkspaceSnapshot {
    WorkspaceSnapshot {
        tabs: vec![Tab::new(id, "", TabType::Terminal)],
        active_tab_id: Some(id.to_string()),
        groups: Vec::new(),
    }
}

fn scrollback(tab_id: &str, content: &str) -> ScrollbackSnapshot {
    ScrollbackSnapshot {
        tab_id: tab_id.to_string(),
        content: content.to_string(),
    }
}

fn test_workspace<'a>(
    cx: &'a mut TestAppContext,
    writes: Arc<Mutex<Vec<&'static str>>>,
    notified: mpsc::Sender<()>,
) -> (
    GpuiRuntime,
    gpui_kit::Entity<Prototype>,
    &'a mut VisualTestContext,
) {
    test_workspace_loading(cx, writes, notified, WorkspaceLoad::Empty, false)
}

fn test_workspace_loading<'a>(
    cx: &'a mut TestAppContext,
    writes: Arc<Mutex<Vec<&'static str>>>,
    notified: mpsc::Sender<()>,
    load: WorkspaceLoad,
    restore: bool,
) -> (
    GpuiRuntime,
    gpui_kit::Entity<Prototype>,
    &'a mut VisualTestContext,
) {
    test_workspace_with_command(cx, writes, notified, load, restore, CommandSpec::Shell)
}

fn test_workspace_with_command<'a>(
    cx: &'a mut TestAppContext,
    writes: Arc<Mutex<Vec<&'static str>>>,
    notified: mpsc::Sender<()>,
    load: WorkspaceLoad,
    restore: bool,
    command: CommandSpec,
) -> (
    GpuiRuntime,
    gpui_kit::Entity<Prototype>,
    &'a mut VisualTestContext,
) {
    test_workspace_with_config(
        cx,
        writes,
        notified,
        load,
        restore,
        AppConfig::default(),
        command,
    )
}

/// Opens a workspace window with the configuration the test chooses.
fn test_workspace_with_config<'a>(
    cx: &'a mut TestAppContext,
    writes: Arc<Mutex<Vec<&'static str>>>,
    notified: mpsc::Sender<()>,
    load: WorkspaceLoad,
    restore: bool,
    config: AppConfig,
    command: CommandSpec,
) -> (
    GpuiRuntime,
    gpui_kit::Entity<Prototype>,
    &'a mut VisualTestContext,
) {
    let mut runtime = test_runtime();
    let events = std::mem::replace(
        &mut runtime.events,
        tokio::sync::mpsc::unbounded_channel().1,
    );
    let handle = runtime._runtime.handle();
    let workspace_writes = Arc::clone(&writes);
    let workspace_notified = notified.clone();
    let persistence = test_persistence(handle, true, move |_| {
        workspace_writes.lock().expect("writes").push("workspace");
        let _ = workspace_notified.send(());
        Box::pin(async { Ok(()) })
    });
    let geometry_writes = Arc::clone(&writes);
    let geometry_queue = SaveQueue::start(
        handle,
        Arc::new(move |_| {
            geometry_writes.lock().expect("writes").push("geometry");
            let _ = notified.send(());
            Ok(())
        }),
    );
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
    (runtime, root, visual)
}

fn make_workspace(
    runtime: &GpuiRuntime,
    events: UnboundedReceiver<AppEvent>,
    persistence: WorkspacePersistence,
    geometry_queue: SaveQueue,
    load: WorkspaceLoad,
    restore: bool,
    cx: &mut Context<Prototype>,
) -> Prototype {
    make_startup_window(
        runtime,
        events,
        StartupWorkspace {
            load,
            persistence,
            restore,
            legacy: Default::default(),
            defer_ssh: false,
        },
        geometry_queue,
        CommandSpec::Shell,
        cx,
    )
}

fn make_startup_window(
    runtime: &GpuiRuntime,
    events: UnboundedReceiver<AppEvent>,
    workspace: StartupWorkspace,
    geometry_queue: SaveQueue,
    command: CommandSpec,
    cx: &mut Context<Prototype>,
) -> Prototype {
    make_startup_window_with_config(
        runtime,
        events,
        workspace,
        geometry_queue,
        command,
        AppConfig::default(),
        cx,
    )
}

fn make_startup_window_with_config(
    runtime: &GpuiRuntime,
    events: UnboundedReceiver<AppEvent>,
    workspace: StartupWorkspace,
    geometry_queue: SaveQueue,
    command: CommandSpec,
    config: AppConfig,
    cx: &mut Context<Prototype>,
) -> Prototype {
    let keymap = Rc::new(KeymapRouter::new(&config.keymap, cfg!(target_os = "macos")));
    let locale = cx.new(|_| Locale::new(Language::En));
    LocaleGlobal::set(cx, locale.clone());
    let handle = runtime._runtime.handle();
    let geometry = cx.new(|_| {
        WindowGeometry::new(
            Some(SavedWindowState {
                bounds: LogicalBounds {
                    x: 40.0,
                    y: 40.0,
                    width: 1024.0,
                    height: 720.0,
                },
                maximized: false,
            }),
            Default::default(),
            geometry_queue,
        )
    });
    let config = cx.new(|_| ConfigState::new(config, handle));
    Prototype::new(
        cx,
        PrototypeStartup {
            command,
            workspace,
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

/// Opens the window with final savers the test controls, so the workspace or
/// the geometry write can fail without touching the debounced path.
fn test_window_with_savers(
    cx: &mut TestAppContext,
    mut runtime: GpuiRuntime,
    persistence: WorkspacePersistence,
    geometry_queue: SaveQueue,
) -> (
    GpuiRuntime,
    gpui_kit::Entity<Prototype>,
    &mut VisualTestContext,
) {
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
        make_startup_window(
            &runtime,
            events,
            StartupWorkspace {
                load: WorkspaceLoad::Empty,
                persistence,
                restore: false,
                legacy: Default::default(),
                defer_ssh: false,
            },
            geometry_queue,
            CommandSpec::Shell,
            cx,
        )
    });
    (runtime, root, visual)
}

/// Opens the same startup window through the production wrapper, whose root is
/// a `gpui_base::Root` around the `Prototype` rather than the prototype itself.
fn test_window_with_savers_production_root(
    cx: &mut TestAppContext,
    mut runtime: GpuiRuntime,
    persistence: WorkspacePersistence,
    geometry_queue: SaveQueue,
) -> (GpuiRuntime, gpui_kit::Entity<Prototype>, VisualTestContext) {
    let events = std::mem::replace(
        &mut runtime.events,
        tokio::sync::mpsc::unbounded_channel().1,
    );
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        tterm_terminal_view::view::bind_keys(cx);
    });
    let runtime_slot = std::rc::Rc::new(std::cell::RefCell::new(Some(runtime)));
    let runtime_for_build = std::rc::Rc::clone(&runtime_slot);
    let opened = std::rc::Rc::new(std::cell::RefCell::new(None));
    let slot = std::rc::Rc::clone(&opened);
    cx.update(|cx| {
        let task = gpui_kit::open_window(WindowOptions::default(), cx, move |_, cx| {
            let runtime = runtime_for_build.borrow();
            let runtime = runtime.as_ref().expect("runtime lives during build");
            cx.new(|cx| {
                make_startup_window(
                    runtime,
                    events,
                    StartupWorkspace {
                        load: WorkspaceLoad::Empty,
                        persistence,
                        restore: false,
                        legacy: Default::default(),
                        defer_ssh: false,
                    },
                    geometry_queue,
                    CommandSpec::Shell,
                    cx,
                )
            })
        });
        cx.spawn(async move |_| {
            *slot.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let (window, root) = opened
        .borrow_mut()
        .take()
        .expect("production-root test window open task resolved")
        .expect("open the production-root test window");
    let runtime = runtime_slot
        .borrow_mut()
        .take()
        .expect("runtime survives window build");
    let visual = VisualTestContext::from_window(window, cx);
    (runtime, root, visual)
}

/// A final save that records each write and fails the first
/// `workspace_failures` workspace attempts, like a full disk.
fn final_savers(
    runtime: &GpuiRuntime,
    writes: Arc<Mutex<Vec<&'static str>>>,
    workspace_failures: u32,
) -> (WorkspacePersistence, SaveQueue) {
    let attempts = Arc::new(AtomicU32::new(0));
    let workspace_writes = Arc::clone(&writes);
    let persistence = test_persistence(runtime._runtime.handle(), true, move |_| {
        workspace_writes.lock().expect("writes").push("workspace");
        let failed = attempts.fetch_add(1, Ordering::SeqCst) < workspace_failures;
        Box::pin(async move {
            if failed {
                Err("the workspace disk is full".to_string())
            } else {
                Ok(())
            }
        })
    });
    let geometry_writes = Arc::clone(&writes);
    let geometry_queue = SaveQueue::start(
        runtime._runtime.handle(),
        Arc::new(move |_| {
            geometry_writes.lock().expect("writes").push("geometry");
            Ok(())
        }),
    );
    (persistence, geometry_queue)
}

fn wait_for_close_gate(visual: &mut VisualTestContext, root: &gpui_kit::Entity<Prototype>) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while visual.update(|_, cx| root.read(cx).closing) && Instant::now() < deadline {
        visual.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        !visual.update(|_, cx| root.read(cx).closing),
        "the final save did not finish"
    );
}

fn wait_for_window_close(visual: &mut VisualTestContext) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !visual.cx.windows().is_empty() && Instant::now() < deadline {
        visual.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        visual.cx.windows().is_empty(),
        "the close gate did not remove the window"
    );
}

fn local_tab(connection: serde_json::Value) -> Tab {
    serde_json::from_value(serde_json::json!({
        "id": "local-1",
        "title": "Shell",
        "type": "terminal",
        "connection": connection,
    }))
    .expect("local tab")
}

fn saved_local_tab(id: &str) -> Tab {
    serde_json::from_value(serde_json::json!({
        "id": id,
        "title": id,
        "type": "terminal",
        "connection": {
            "type": "terminal",
            "terminalShell": "auto",
        },
    }))
    .expect("saved local tab")
}

#[test]
fn persisted_ids_round_trip_through_numeric_pane_keys() {
    let snapshot = fixture();
    let ids = HashMap::from([("local shell 1", 4usize), ("ssh:prod host", 9usize)]);
    let splits = SplitState::restore(&snapshot.groups, |id| ids.get(id).copied());

    assert_eq!(splits.group_for(4), splits.group_for(9));
    assert_eq!(splits.zoomed(9), Some(9));
    assert_eq!(splits.visible_ids(9), vec![9]);
    assert_eq!(
        splits.saved_groups(|id| match id {
            4 => Some("local shell 1".to_string()),
            9 => Some("ssh:prod host".to_string()),
            _ => None,
        }),
        snapshot.groups
    );
}

#[gpui_kit::test]
fn restoring_enters_only_the_saved_active_tab(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (notified, _notifications) = mpsc::channel();
    let load = WorkspaceLoad::Readable {
        snapshot: WorkspaceSnapshot {
            tabs: vec![saved_local_tab("tab-1"), saved_local_tab("tab-2")],
            active_tab_id: Some("tab-2".to_string()),
            groups: Vec::new(),
        },
        can_save: true,
    };
    let (_runtime, root, visual) = test_workspace_loading(cx, writes, notified, load, true);

    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            for (_, tab) in workspace.tabs.ordered() {
                assert!(
                    tab.binding
                        .as_ref()
                        .is_some_and(|binding| !binding.is_active()),
                    "opening a restored tab must not mark it visible"
                );
            }
            workspace.initialize_workspace(window, cx);
        });
    });

    visual.update(|_, cx| {
        root.update(cx, |workspace, cx| {
            let active = workspace
                .tabs
                .ordered()
                .map(|(id, tab)| {
                    (
                        id,
                        tab.binding
                            .as_ref()
                            .is_some_and(|binding| binding.is_active()),
                    )
                })
                .collect::<Vec<_>>();
            assert_eq!(active, [(1, false), (2, true)]);
            let visible = workspace
                .tabs
                .ordered()
                .map(|(id, tab)| (id, tab.view.read(cx).is_visible()))
                .collect::<Vec<_>>();
            assert_eq!(visible, [(1, false), (2, true)]);
        });
    });
}

/// A scratch folder under the workspace target, so the test stays inside the
/// build tree instead of the user's profile or a system directory.
fn test_folder(name: &str) -> (PathBuf, String) {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/gpui-test-launch-dirs")
        .join(format!(
            "tterm-gpui-startup-folder-{}-{}-{name} with space",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    std::fs::create_dir_all(&dir).expect("create the test folder");
    let path = std::path::absolute(&dir)
        .unwrap_or_else(|_| dir.clone())
        .to_string_lossy()
        .into_owned();
    (dir, path)
}

fn missing_folder(name: &str) -> (PathBuf, String) {
    let (dir, path) = test_folder(name);
    std::fs::remove_dir_all(&dir).expect("remove the test folder");
    (dir, path)
}

fn folder_arg(path: &str) -> LaunchDir {
    resolve_dir(path, Path::new(""))
}

fn saved_cwd(tab: &WindowTab) -> Option<String> {
    tab.saved()
        .connection
        .as_ref()
        .and_then(|connection| connection.saved_field("cwd"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
}

/// Whether a tab sits in the folder a launch named.
///
/// A shell reports the path the system resolved, which spells a symlinked
/// temporary folder or a `..` differently from the argument, so both sides are
/// resolved before they are compared.
fn is_folder(reported: Option<String>, expected: &str) -> bool {
    let Some(reported) = reported.and_then(|path| std::fs::canonicalize(path).ok()) else {
        return false;
    };
    std::fs::canonicalize(expected).is_ok_and(|expected| expected == reported)
}

/// The destructive toast that reports a launch folder no shell could open.
fn missing_folder_toast(
    root: &gpui_kit::Entity<Prototype>,
    cx: &gpui_kit::App,
) -> Option<ToastEntry> {
    root.read(cx)
        .ui
        .toast_center
        .read(cx)
        .entries()
        .iter()
        .find(|entry| entry.item.variant == ToastVariant::Destructive)
        .cloned()
}

/// Clicks a toast button whose number is only known at run time.
///
/// `debug_bounds` needs a `'static` selector, so one string is leaked per
/// click; the tests are short-lived processes.
fn click_toast(visual: &mut VisualTestContext, id: u64) {
    let selector: &'static str = Box::leak(format!("toast-dismiss-{id}").into_boxed_str());
    visual.update(|window, cx| window.render_frame(cx));
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} should be laid out"));
    let center = bounds.center();
    visual.simulate_mouse_down(center, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(center, MouseButton::Left, Default::default());
    visual.update(|window, cx| window.render_frame(cx));
}

#[gpui_kit::test]
fn folder_arguments_are_appended_after_the_restored_workspace(cx: &mut TestAppContext) {
    let (first_dir, first) = test_folder("first");
    let (second_dir, second) = test_folder("second");
    let (_missing_dir, missing) = missing_folder("missing");
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (notified, _notifications) = mpsc::channel();
    let load = WorkspaceLoad::Readable {
        snapshot: WorkspaceSnapshot {
            tabs: vec![saved_local_tab("tab-7")],
            active_tab_id: Some("tab-7".to_string()),
            groups: Vec::new(),
        },
        can_save: true,
    };
    let command = CommandSpec::Folders(vec![
        folder_arg(&first),
        folder_arg(&missing),
        folder_arg(&second),
    ]);
    let (_runtime, root, visual) =
        test_workspace_with_command(cx, writes, notified, load, true, command);

    visual.update(|window, cx| {
        let workspace = root.read(cx);
        let ids: Vec<_> = workspace
            .tabs
            .ordered()
            .map(|(_, tab)| tab.saved_id().to_string())
            .collect();
        assert_eq!(ids, ["tab-7", "tab-8", "tab-9"]);
        assert_eq!(workspace.tabs.len(), 3, "only openable folders get a tab");
        let toast = missing_folder_toast(&root, cx).expect("the missing folder is reported");
        let expected_title = workspace
            .ui
            .locale
            .read(cx)
            .text(keys::LAUNCH_DIR_NOT_FOUND_TITLE)
            .expect("the folder title is translated");
        assert_eq!(toast.item.title, expected_title);
        assert!(
            toast
                .item
                .description
                .as_deref()
                .unwrap_or_default()
                .contains(&missing),
            "the toast names the missing folder: {:?}",
            toast.item.description
        );
        assert_eq!(workspace.tabs.active().saved_id(), "tab-9");
        let cwds: Vec<_> = workspace
            .tabs
            .ordered()
            .skip(1)
            .map(|(_, tab)| saved_cwd(tab))
            .collect();
        assert!(is_folder(cwds[0].clone(), &first), "{:?}", cwds[0]);
        assert!(is_folder(cwds[1].clone(), &second), "{:?}", cwds[1]);
        window.remove_window();
    });
    let _ = std::fs::remove_dir_all(&first_dir);
    let _ = std::fs::remove_dir_all(&second_dir);
}

#[gpui_kit::test]
fn openable_folders_alone_do_not_add_the_default_shell(cx: &mut TestAppContext) {
    let (first_dir, first) = test_folder("one");
    let (second_dir, second) = test_folder("two");
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (notified, _notifications) = mpsc::channel();
    let command = CommandSpec::Folders(vec![folder_arg(&first), folder_arg(&second)]);
    let (_runtime, root, visual) =
        test_workspace_with_command(cx, writes, notified, WorkspaceLoad::Empty, true, command);

    visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert_eq!(workspace.tabs.len(), 2);
        assert!(
            workspace.ui.toast_center.read(cx).entries().is_empty(),
            "no folder is missing, so nothing is reported"
        );
        let tabs: Vec<_> = workspace.tabs.ordered().map(|(_, tab)| tab).collect();
        assert!(is_folder(saved_cwd(tabs[0]), &first));
        assert!(is_folder(saved_cwd(tabs[1]), &second));
        assert_eq!(workspace.tabs.active().saved_id(), "tab-2");
        window.remove_window();
    });
    let _ = std::fs::remove_dir_all(&first_dir);
    let _ = std::fs::remove_dir_all(&second_dir);
}

#[gpui_kit::test]
fn a_missing_folder_is_reported_and_the_normal_shell_opens(cx: &mut TestAppContext) {
    let (_missing_dir, missing) = missing_folder("missing-alone");
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (notified, _notifications) = mpsc::channel();
    let command = CommandSpec::Folders(vec![folder_arg(&missing)]);
    let (_runtime, root, visual) =
        test_workspace_with_command(cx, writes, notified, WorkspaceLoad::Empty, true, command);

    visual.run_until_parked();
    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.initialize_workspace(window, cx)
        });
        window.render_frame(cx);
    });
    assert!(
        visual.debug_bounds("launch-dir-notice").is_none()
            && visual.debug_bounds("launch-dir-notice-close").is_none(),
        "the old notice bar is gone; the toast carries the report"
    );
    let toast = visual
        .update(|_, cx| missing_folder_toast(&root, cx))
        .expect("the missing folder is reported as a toast");
    let expected_title = visual.update(|_, cx| {
        root.read(cx)
            .ui
            .locale
            .read(cx)
            .text(keys::LAUNCH_DIR_NOT_FOUND_TITLE)
            .expect("the folder title is translated")
    });
    assert_eq!(toast.item.title, expected_title);
    assert!(
        toast
            .item
            .description
            .as_deref()
            .unwrap_or_default()
            .contains(&missing),
        "the toast names the missing folder: {:?}",
        toast.item.description
    );
    visual.update(|_, cx| {
        let workspace = root.read(cx);
        assert_eq!(workspace.tabs.len(), 1);
        // The normal shell opens in its own directory, never in the folder
        // that is missing.
        assert_ne!(
            saved_cwd(workspace.tabs.active()).as_deref(),
            Some(missing.as_str())
        );
        assert_eq!(
            workspace
                .tabs
                .active()
                .saved()
                .connection
                .as_ref()
                .and_then(|connection| connection.saved_field("terminalShell"))
                .and_then(serde_json::Value::as_str),
            Some("auto")
        );
    });
    click_toast(visual, toast.item.id);
    assert!(
        visual
            .update(|_, cx| missing_folder_toast(&root, cx))
            .is_none(),
        "dismissing the toast takes the report down"
    );
    visual.update(|window, cx| {
        assert!(root.read(cx).ui.toast_center.read(cx).entries().is_empty());
        window.remove_window();
    });
}
#[test]
fn tabs_missing_from_the_saved_layout_get_their_own_card() {
    let snapshot = fixture();
    let ids = HashMap::from([("local shell 1", 4usize), ("ssh:prod host", 9usize)]);
    let mut splits = SplitState::restore(&snapshot.groups, |id| ids.get(id).copied());

    assert!(splits.group_for(4).is_some());
    assert!(splits.group_for(9).is_some());
    splits.open(12);
    assert_eq!(splits.visible_ids(12), vec![12]);
    assert!(splits.group_for(12).is_some());
}

#[test]
fn an_unsupported_saved_tab_stays_inert_and_keeps_its_fields() {
    let tab: Tab = serde_json::from_value(serde_json::json!({
        "id": "future-1",
        "title": "Future",
        "type": "future-session",
        "futureTabField": {"kept": true},
        "connection": {
            "type": "future-session",
            "loginScript": "echo this must not run",
        },
    }))
    .expect("future tab");

    let launch = launch_for_tab(&tab, &AppConfig::default());

    assert!(launch.is_restored());
    assert!(!launch.may_resume_agent());
    assert!(!launch.is_serial());
    assert_eq!(launch.saved().id, "future-1");
    assert_eq!(
        launch.saved().saved_field("futureTabField"),
        Some(&serde_json::json!({"kept": true}))
    );
    assert!(
        launch
            .connection_options()
            .expect_err("unsupported tab")
            .contains("not supported")
    );
}

#[test]
fn unknown_local_shells_and_control_character_directories_are_not_started() {
    let unknown = launch_for_tab(
        &local_tab(serde_json::json!({
            "type": "terminal",
            "terminalShell": "made-up",
            "loginScript": "echo this must not run",
        })),
        &AppConfig::default(),
    );
    assert!(unknown.connection_options().is_err());

    let launch = launch_for_tab(
        &local_tab(serde_json::json!({
            "type": "terminal",
            "terminalShell": "auto",
            "cwd": "folder\nwith-control",
            "loginScript": "echo this must not run",
        })),
        &AppConfig::default(),
    );
    let options = launch.connection_options().expect("safe local shell");
    assert_eq!(options.terminal_shell.as_deref(), Some("auto"));
    assert_eq!(options.cwd, None);
    assert_eq!(
        launch
            .saved()
            .connection
            .as_ref()
            .and_then(|connection| connection.saved_field("loginScript")),
        Some(&serde_json::json!("echo this must not run"))
    );
}

#[test]
fn a_removed_custom_shell_does_not_run_its_saved_command() {
    let launch = launch_for_tab(
        &local_tab(serde_json::json!({
            "type": "terminal",
            "terminalShell": "custom",
            "terminalShellId": "removed-shell",
            "terminalShellCustomPath": "C:\\removed.exe",
            "terminalShellCustomArgs": "--run-anything",
        })),
        &AppConfig::default(),
    );

    assert!(launch.connection_options().is_err());
}

#[test]
fn only_a_bare_launch_uses_the_saved_workspace() {
    assert!(CommandSpec::Shell.uses_saved_workspace());
    assert!(
        !CommandSpec::Program {
            program: "vim".to_string(),
            args: Vec::new(),
        }
        .uses_saved_workspace()
    );
    assert!(
        !CommandSpec::SshProfile {
            selector: "prod".to_string(),
        }
        .uses_saved_workspace()
    );
}

#[test]
fn saved_ids_wrap_at_the_maximum_without_colliding() {
    let taken = [format!("tab-{}", u64::MAX), "tab-1".to_string()];
    let mut next = u64::MAX;

    let id = Prototype::take_saved_id(&mut next, |id| taken.iter().any(|item| item == id));

    assert_eq!(id, "tab-2");
    assert_eq!(next, 3);
}

#[test]
fn unreadable_and_future_workspaces_are_never_written() {
    assert!(!can_save(&WorkspaceLoad::Unreadable {
        reason: "bad layout".to_string(),
    }));
    assert!(!can_save(&WorkspaceLoad::Future { schema_version: 2 }));
    assert!(can_save(&WorkspaceLoad::Empty));
    assert!(snapshot(WorkspaceLoad::Future { schema_version: 2 }).is_none());
}

#[test]
fn workspace_writes_are_flushed_in_order() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("test runtime");
    let writes = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&writes);
    let persistence = test_persistence(runtime.handle(), true, move |snapshot| {
        recorded
            .lock()
            .expect("writes")
            .push(snapshot.tabs[0].id.clone());
        Box::pin(async { Ok(()) })
    });

    runtime.block_on(async {
        persistence
            .flush(saved_snapshot("tab-1"))
            .await
            .expect("first save");
        persistence
            .flush(saved_snapshot("tab-2"))
            .await
            .expect("second save");
    });

    assert_eq!(*writes.lock().expect("writes"), ["tab-1", "tab-2"]);
}

#[test]
fn workspace_saves_write_scrollback_before_the_workspace() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("test runtime");
    let writes = Arc::new(Mutex::new(Vec::<String>::new()));
    let workspace_writes = Arc::clone(&writes);
    let scrollback_writes = Arc::clone(&writes);
    let persistence = test_persistence_with_scrollback(
        runtime.handle(),
        true,
        move |_| {
            workspace_writes
                .lock()
                .expect("writes")
                .push("workspace".to_string());
            Box::pin(async { Ok(()) })
        },
        move |snapshots| {
            let mut writes = scrollback_writes.lock().expect("writes");
            for snapshot in snapshots {
                writes.push(format!("snapshot:{}:{}", snapshot.tab_id, snapshot.content));
            }
            drop(writes);
            Box::pin(async { Ok(()) })
        },
    );
    persistence.publish_with_scrollback(
        Some(saved_snapshot("tab-1")),
        vec![scrollback("tab-1", "shown")],
    );

    runtime
        .block_on(persistence.flush_latest())
        .expect("workspace and scrollback write");

    assert_eq!(
        *writes.lock().expect("writes"),
        ["snapshot:tab-1:shown", "workspace"]
    );
}

#[test]
fn a_failed_scrollback_save_still_writes_the_workspace() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("test runtime");
    let writes = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&writes);
    let persistence = test_persistence_with_scrollback(
        runtime.handle(),
        true,
        move |_| {
            recorded.lock().expect("writes").push("workspace");
            Box::pin(async { Ok(()) })
        },
        |_| Box::pin(async { Err("the scrollback disk is full".to_string()) }),
    );

    runtime
        .block_on(
            persistence
                .flush_with_scrollback(saved_snapshot("tab-1"), vec![scrollback("tab-1", "shown")]),
        )
        .expect("a snapshot failure must not stop the workspace write");

    assert_eq!(*writes.lock().expect("writes"), ["workspace"]);
}

#[test]
fn a_disabled_workspace_keeps_state_in_memory_without_writing() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("test runtime");
    let writes = Arc::new(Mutex::new(0usize));
    let recorded = Arc::clone(&writes);
    let persistence = test_persistence(runtime.handle(), false, move |_| {
        *recorded.lock().expect("writes") += 1;
        Box::pin(async { Ok(()) })
    });

    runtime
        .block_on(persistence.flush(saved_snapshot("tab-1")))
        .expect("disabled flush");

    assert_eq!(*writes.lock().expect("writes"), 0);
    assert_eq!(
        persistence.latest().expect("latest workspace").tabs[0].id,
        "tab-1"
    );
}

#[test]
fn the_quit_fallback_flushes_the_latest_published_workspace() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("test runtime");
    let writes = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&writes);
    let persistence = test_persistence(runtime.handle(), true, move |snapshot| {
        recorded
            .lock()
            .expect("writes")
            .push(snapshot.tabs[0].id.clone());
        Box::pin(async { Ok(()) })
    });
    persistence.publish(Some(saved_snapshot("tab-1")));
    persistence.publish(Some(saved_snapshot("tab-2")));

    runtime
        .block_on(persistence.flush_latest())
        .expect("quit flush");

    assert_eq!(*writes.lock().expect("writes"), ["tab-2"]);
}

#[test]
fn the_quit_flush_carries_the_final_scrollback_with_the_latest_workspace() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("test runtime");
    let saves = Arc::new(Mutex::new(Vec::<String>::new()));
    let workspace_saves = Arc::clone(&saves);
    let scrollback_saves = Arc::clone(&saves);
    let persistence = test_persistence_with_scrollback(
        runtime.handle(),
        true,
        move |snapshot| {
            workspace_saves
                .lock()
                .expect("saves")
                .push(format!("workspace:{}", snapshot.tabs[0].id));
            Box::pin(async { Ok(()) })
        },
        move |snapshots| {
            let mut saves = scrollback_saves.lock().expect("saves");
            for snapshot in snapshots {
                saves.push(format!("snapshot:{}:{}", snapshot.tab_id, snapshot.content));
            }
            drop(saves);
            Box::pin(async { Ok(()) })
        },
    );
    persistence.publish_with_scrollback(
        Some(saved_snapshot("tab-1")),
        vec![scrollback("tab-1", "debounced")],
    );
    persistence.publish_with_scrollback(
        Some(saved_snapshot("tab-2")),
        vec![scrollback("tab-2", "debounced")],
    );

    runtime
        .block_on(persistence.flush_latest_with_scrollback(vec![scrollback("tab-2", "final")]))
        .expect("quit flush");

    assert_eq!(
        *saves.lock().expect("saves"),
        ["snapshot:tab-2:final", "workspace:tab-2"]
    );
}

#[gpui_kit::test]
fn mark_workspace_dirty_updates_latest_snapshot_without_capturing_scrollback(
    cx: &mut TestAppContext,
) {
    let runtime = test_runtime();
    let handle = runtime._runtime.handle();
    let scrollback_writes = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&scrollback_writes);
    let persistence = test_persistence_with_scrollback(
        handle,
        true,
        |_| Box::pin(async { Ok(()) }),
        move |snapshots| {
            recorded
                .lock()
                .expect("scrollback writes")
                .extend(snapshots);
            Box::pin(async { Ok(()) })
        },
    );
    let geometry_queue = SaveQueue::start(handle, Arc::new(|_| Ok(())));
    let (_runtime, root, visual) =
        test_window_with_savers(cx, runtime, persistence.clone(), geometry_queue);
    let session = visual.update(|_, cx| {
        root.read(cx)
            .tabs
            .active()
            .binding
            .as_ref()
            .and_then(|binding| binding.session())
            .expect("the startup session")
    });
    let active_id = visual.update(|_, cx| root.read(cx).tabs.active().saved_id().to_string());
    persistence.publish_with_scrollback(
        Some(saved_snapshot("sentinel")),
        vec![scrollback("sentinel", "kept")],
    );
    session.model().write(b"MARK-DIRTY-NO-CAPTURE\r\n");
    let before = persistence.publish_count();

    visual.update(|_, cx| {
        root.update(cx, |workspace, cx| {
            assert!(workspace.mark_workspace_dirty(cx));
        });
    });

    let latest = persistence.latest().expect("latest workspace snapshot");
    assert_eq!(latest.tabs.len(), 1);
    assert_eq!(latest.tabs[0].id, active_id);
    assert_eq!(persistence.publish_count(), before + 1);
    let kept = persistence.latest_scrollback();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].tab_id, "sentinel");
    assert_eq!(kept[0].content, "kept");
    assert!(
        scrollback_writes
            .lock()
            .expect("scrollback writes")
            .is_empty(),
        "marking the workspace dirty must not serialize live scrollback"
    );
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn close_tabs_batch_closes_many_tabs_with_one_workspace_dirty_mark(cx: &mut TestAppContext) {
    let runtime = test_runtime();
    let handle = runtime._runtime.handle();
    let persistence = test_persistence(handle, true, |_| Box::pin(async { Ok(()) }));
    let geometry_queue = SaveQueue::start(handle, Arc::new(|_| Ok(())));
    let (runtime, root, visual) =
        test_window_with_savers(cx, runtime, persistence.clone(), geometry_queue);
    let first_saved_id = visual.update(|_, cx| root.read(cx).tabs.active().saved_id().to_string());
    let (first, second, third, second_binding, third_binding) = visual.update(|_, cx| {
        root.update(cx, |workspace, cx| {
            let first = workspace.tabs.active_id();
            let mut added = Vec::new();
            for _ in 0..2 {
                workspace.tabs.push(|id| {
                    workspace
                        .factory
                        .open(id, CommandSpec::Shell, &workspace.ui.locale, cx)
                });
                let id = workspace.tabs.active_id();
                workspace.splits.open(id);
                added.push(id);
            }
            let second = added[0];
            let third = added[1];
            workspace.tabs.select(second);
            workspace.splits.focus(second);
            let binding_id = |pane| {
                workspace
                    .tabs
                    .get(pane)
                    .and_then(|tab| tab.binding.as_ref())
                    .map(|binding| binding.tab_id().to_owned())
                    .expect("the new tab has a binding")
            };
            (first, second, third, binding_id(second), binding_id(third))
        })
    });
    assert_eq!(visual.update(|_, cx| root.read(cx).tabs.len()), 3);
    let before = persistence.publish_count();

    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.close_tabs_batch(&[second, third], window, cx);
        });
    });

    assert_eq!(
        persistence.publish_count(),
        before + 1,
        "closing a batch marks the workspace dirty once"
    );
    let latest = persistence.latest().expect("latest workspace snapshot");
    assert_eq!(latest.tabs.len(), 1);
    assert_eq!(latest.tabs[0].id, first_saved_id);
    visual.update(|_, cx| {
        let workspace = root.read(cx);
        assert_eq!(workspace.tabs.len(), 1);
        assert_eq!(workspace.tabs.active_id(), first);
        assert_eq!(workspace.visible_ids(), vec![first]);
        assert!(!workspace.has_closed_tabs());
        assert!(workspace.factory.sessions.tab(&second_binding).is_none());
        assert!(workspace.factory.sessions.tab(&third_binding).is_none());
    });
    let ptys = runtime.services.session.ptys.blocking_read();
    assert!(!ptys.contains_key(&second_binding));
    assert!(!ptys.contains_key(&third_binding));
    drop(ptys);

    let before_last = persistence.publish_count();
    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.close_tabs_batch(&[first], window, cx);
        });
    });
    assert_eq!(persistence.publish_count(), before_last);
    visual.update(|_, cx| {
        let workspace = root.read(cx);
        assert_eq!(workspace.tabs.len(), 1, "the last tab is never closed");
        assert_eq!(workspace.tabs.active_id(), first);
    });
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn repeated_changes_coalesce_into_one_debounced_write(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (notified, notifications) = mpsc::channel();
    let (_runtime, root, visual) = test_workspace(cx, Arc::clone(&writes), notified);

    visual.update(|_, cx| {
        root.update(cx, |workspace, cx| {
            assert!(workspace.mark_workspace_dirty(cx));
            assert!(workspace.mark_workspace_dirty(cx));
            assert!(workspace.mark_workspace_dirty(cx));
        });
    });
    visual.run_until_parked();
    visual
        .cx
        .executor()
        .advance_clock(SAVE_DEBOUNCE + Duration::from_millis(1));
    visual.run_until_parked();
    notifications
        .recv_timeout(Duration::from_secs(2))
        .expect("debounced save");
    visual.run_until_parked();

    assert_eq!(*writes.lock().expect("writes"), ["workspace"]);
}

#[gpui_kit::test]
fn a_debounced_workspace_save_includes_the_live_scrollback(cx: &mut TestAppContext) {
    let saves = Arc::new(Mutex::new(Vec::<String>::new()));
    let (notified, notifications) = mpsc::channel();
    let runtime = test_runtime();
    let workspace_saves = Arc::clone(&saves);
    let scrollback_saves = Arc::clone(&saves);
    let workspace_notified = notified.clone();
    let scrollback_notified = notified;
    let persistence = test_persistence_with_scrollback(
        runtime._runtime.handle(),
        true,
        move |_| {
            workspace_saves
                .lock()
                .expect("saves")
                .push("workspace".to_string());
            let _ = workspace_notified.send(());
            Box::pin(async { Ok(()) })
        },
        move |snapshots| {
            let mut saves = scrollback_saves.lock().expect("saves");
            for snapshot in snapshots {
                saves.push(format!("snapshot:{}:{}", snapshot.tab_id, snapshot.content));
            }
            drop(saves);
            let _ = scrollback_notified.send(());
            Box::pin(async { Ok(()) })
        },
    );
    let geometry_queue = SaveQueue::start(runtime._runtime.handle(), Arc::new(|_| Ok(())));
    let (_runtime, root, visual) =
        test_window_with_savers(cx, runtime, persistence, geometry_queue);
    let session = visual.update(|_, cx| {
        root.read(cx)
            .tabs
            .active()
            .binding
            .as_ref()
            .and_then(|binding| binding.session())
            .expect("the startup session")
    });
    let active_id = visual.update(|_, cx| root.read(cx).tabs.active().saved_id().to_string());
    session.model().write(b"DEBOUNCED-SNAPSHOT\r\n");

    visual.update(|_, cx| {
        root.update(cx, |workspace, cx| {
            assert!(workspace.mark_workspace_dirty(cx));
        });
    });
    visual.run_until_parked();
    visual
        .cx
        .executor()
        .advance_clock(SAVE_DEBOUNCE + Duration::from_millis(1));
    visual.run_until_parked();
    notifications
        .recv_timeout(Duration::from_secs(2))
        .expect("scrollback save");
    notifications
        .recv_timeout(Duration::from_secs(2))
        .expect("workspace save");
    visual.run_until_parked();

    let saves = saves.lock().expect("saves");
    assert_eq!(
        saves.len(),
        2,
        "expected one snapshot and one workspace: {saves:?}"
    );
    assert!(
        saves[0].starts_with(&format!("snapshot:{active_id}:")),
        "{:?}",
        saves[0]
    );
    assert!(saves[0].contains("DEBOUNCED-SNAPSHOT"), "{:?}", saves[0]);
    assert_eq!(saves[1], "workspace");
}

#[gpui_kit::test]
fn close_flushes_the_live_scrollback_before_workspace_and_geometry(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::<String>::new()));
    let snapshots = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
    let runtime = test_runtime();
    let workspace_writes = Arc::clone(&writes);
    let scrollback_writes = Arc::clone(&writes);
    let saved_snapshots = Arc::clone(&snapshots);
    let persistence = test_persistence_with_scrollback(
        runtime._runtime.handle(),
        true,
        move |_| {
            workspace_writes
                .lock()
                .expect("writes")
                .push("workspace".to_string());
            Box::pin(async { Ok(()) })
        },
        move |saved| {
            let mut writes = scrollback_writes.lock().expect("writes");
            let mut snapshots = saved_snapshots.lock().expect("snapshots");
            for snapshot in saved {
                writes.push("snapshot".to_string());
                snapshots.push((snapshot.tab_id, snapshot.content));
            }
            drop(snapshots);
            drop(writes);
            Box::pin(async { Ok(()) })
        },
    );
    let geometry_writes = Arc::clone(&writes);
    let geometry_queue = SaveQueue::start(
        runtime._runtime.handle(),
        Arc::new(move |_| {
            geometry_writes
                .lock()
                .expect("writes")
                .push("geometry".to_string());
            Ok(())
        }),
    );
    let (_runtime, root, visual) =
        test_window_with_savers(cx, runtime, persistence, geometry_queue);
    let session = visual.update(|_, cx| {
        root.read(cx)
            .tabs
            .active()
            .binding
            .as_ref()
            .and_then(|binding| binding.session())
            .expect("the startup session")
    });
    let active_id = visual.update(|_, cx| root.read(cx).tabs.active().saved_id().to_string());
    session.model().write(b"CLOSE-SNAPSHOT\r\n");

    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            assert!(!workspace.begin_close(window, cx));
        });
    });
    wait_for_window_close(visual);

    assert_eq!(
        *writes.lock().expect("writes"),
        ["snapshot", "workspace", "geometry"],
        "the final scrollback must be written before the workspace metadata and geometry"
    );
    let snapshots = snapshots.lock().expect("snapshots");
    assert_eq!(snapshots.len(), 1);
    assert_eq!(snapshots[0].0, active_id);
    assert!(
        snapshots[0].1.contains("CLOSE-SNAPSHOT"),
        "{:?}",
        snapshots[0].1
    );
}

#[gpui_kit::test]
fn a_failed_workspace_flush_keeps_the_window_open_and_unlocks_the_close(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let runtime = test_runtime();
    let (persistence, geometry_queue) = final_savers(&runtime, Arc::clone(&writes), 1);
    let (_runtime, root, visual) =
        test_window_with_savers(cx, runtime, persistence, geometry_queue);

    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            assert!(!workspace.begin_close(window, cx));
            assert!(workspace.closing);
            assert_eq!(workspace.close_error, None);
        });
    });
    wait_for_close_gate(visual, &root);

    visual.update(|_, cx| {
        let workspace = root.read(cx);
        let error = workspace
            .close_error
            .as_deref()
            .expect("a failed save explains why the window stayed open");
        assert!(
            error.contains("workspace") && error.contains("close it again to retry"),
            "the error must name the failed save and the next step: {error}"
        );
        assert!(!workspace.closing, "a failed close must unlock the gate");
        assert!(!cx.windows().is_empty(), "the window must stay open");
    });
    assert_eq!(
        *writes.lock().expect("writes"),
        ["workspace"],
        "a failed workspace save must not write geometry"
    );
}

#[gpui_kit::test]
fn a_retried_close_after_a_failed_save_removes_the_window_in_order(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let runtime = test_runtime();
    let (persistence, geometry_queue) = final_savers(&runtime, Arc::clone(&writes), 1);
    let (_runtime, root, visual) =
        test_window_with_savers(cx, runtime, persistence, geometry_queue);

    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            assert!(!workspace.begin_close(window, cx));
        });
    });
    wait_for_close_gate(visual, &root);
    assert!(
        visual.update(|_, cx| root.read(cx).close_error.is_some()),
        "the first attempt must report its failure"
    );
    assert!(!visual.cx.windows().is_empty());

    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            assert!(!workspace.begin_close(window, cx));
            assert_eq!(
                workspace.close_error, None,
                "a retry starts without the previous error"
            );
        });
    });
    wait_for_window_close(visual);

    assert_eq!(
        *writes.lock().expect("writes"),
        ["workspace", "workspace", "geometry"],
        "the retry must save the workspace before geometry and keep earlier writes in order"
    );
}

#[gpui_kit::test]
fn a_production_root_close_saves_in_order_and_removes_the_window(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let runtime = test_runtime();
    let (persistence, geometry_queue) = final_savers(&runtime, Arc::clone(&writes), 0);
    let (_runtime, root, mut visual) =
        test_window_with_savers_production_root(cx, runtime, persistence, geometry_queue);

    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            assert!(!workspace.begin_close(window, cx));
        });
    });
    wait_for_window_close(&mut visual);

    assert_eq!(
        *writes.lock().expect("writes"),
        ["workspace", "geometry"],
        "the production window root must not block the close gate"
    );
}

#[gpui_kit::test]
fn a_production_root_retried_close_after_a_failed_save_removes_the_window(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let runtime = test_runtime();
    let (persistence, geometry_queue) = final_savers(&runtime, Arc::clone(&writes), 1);
    let (_runtime, root, mut visual) =
        test_window_with_savers_production_root(cx, runtime, persistence, geometry_queue);

    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            assert!(!workspace.begin_close(window, cx));
        });
    });
    wait_for_close_gate(&mut visual, &root);

    visual.update(|_, cx| {
        let workspace = root.read(cx);
        let error = workspace
            .close_error
            .as_deref()
            .expect("a failed save explains why the window stayed open");
        assert!(
            error.contains("workspace") && error.contains("close it again to retry"),
            "the error must name the failed save and the next step: {error}"
        );
        assert!(!workspace.closing, "a failed close must unlock the gate");
        assert!(!cx.windows().is_empty(), "the window must stay open");
    });

    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            assert!(!workspace.begin_close(window, cx));
        });
    });
    wait_for_window_close(&mut visual);

    assert_eq!(
        *writes.lock().expect("writes"),
        ["workspace", "workspace", "geometry"],
        "the retry must save the workspace before geometry and keep earlier writes in order"
    );
}

#[gpui_kit::test]
fn a_second_close_while_the_gate_is_busy_saves_and_removes_once(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let runtime = test_runtime();
    let (persistence, geometry_queue) = final_savers(&runtime, Arc::clone(&writes), 0);
    let (_runtime, root, visual) =
        test_window_with_savers(cx, runtime, persistence, geometry_queue);

    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            assert!(!workspace.begin_close(window, cx));
            assert!(workspace.closing);
            assert!(
                !workspace.begin_close(window, cx),
                "a repeated close must not start a second gate"
            );
            assert!(workspace.closing);
        });
    });
    wait_for_window_close(visual);

    assert_eq!(
        *writes.lock().expect("writes"),
        ["workspace", "geometry"],
        "one accepted close writes one snapshot and one geometry, so it removes the window once"
    );
}

#[test]
fn workspace_import_serializes_with_saves_and_blocks_stale_quit_writes() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let writes = std::sync::Arc::new(AtomicUsize::new(0));
    let count = writes.clone();
    let saver = super::save::test_persistence(runtime.handle(), true, move |_| {
        count.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(()) })
    });
    let layout = WorkspaceSnapshot {
        tabs: vec![],
        groups: vec![],
        active_tab_id: None,
    };
    runtime.block_on(async {
        saver.flush(layout.clone()).await.unwrap();
        let mut lock = saver.imported.lock().await;
        let copy = saver.clone();
        let pending = tokio::spawn(async move { copy.flush(layout).await });
        tokio::task::yield_now().await;
        *lock = true;
        drop(lock);
        pending.await.unwrap().unwrap();
        saver.flush_latest_with_scrollback(vec![]).await.unwrap();
        assert_eq!(writes.load(Ordering::SeqCst), 1);
    });
}
