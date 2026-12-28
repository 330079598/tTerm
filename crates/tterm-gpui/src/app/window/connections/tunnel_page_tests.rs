//! The Port Forwarding route over two live split sessions.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    App, InputEvent as _, Keystroke, MouseButton, MouseDownEvent, MouseUpEvent, TestAppContext,
    VisualTestContext,
};
use tterm_core::config::AppConfig;
use tterm_core::config::titlebar_buttons::{TitleBarButtonId, toggle_titlebar_button};
use tterm_core::events::tunnel::{TunnelEvent, TunnelState, TunnelStatus, TunnelTraffic};
use tterm_core::workspace::tab_groups::{PaneNode, SplitOrientation};

use crate::app::runtime::{GpuiRuntime, test_runtime};
use crate::app::window::connections::tunnel_page::{
    BADGE_ID, CLOSE_BUTTON_ID, OPEN_BUTTON_ID, TAB_ID,
};
use crate::app::window::session::session_workspace;
use crate::app::window::session::split_state::Edge;
use crate::app::window::settings::settings_page::SETTINGS_OPEN_BUTTON_ID;
use crate::app::window::*;
use crate::config_state::{PaneTemplatesWriter, ScrollbackWriter};

fn test_shell() -> CommandSpec {
    #[cfg(windows)]
    let (program, args) = (
        "cmd.exe",
        vec![
            "/d".into(),
            "/q".into(),
            "/k".into(),
            "prompt".into(),
            "ROUTEREADY".into(),
        ],
    );
    #[cfg(not(windows))]
    let (program, args) = (
        "/usr/bin/env",
        vec![
            "PS1=ROUTEREADY".into(),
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
    config: AppConfig,
    scrollback_writer: ScrollbackWriter,
    cx: &mut Context<Prototype>,
) -> Prototype {
    let keymap = Rc::new(KeymapRouter::new(&config.keymap, cfg!(target_os = "macos")));
    let locale = cx.new(|_| Locale::new(Language::En));
    LocaleGlobal::set(cx, locale.clone());
    let handle = runtime._runtime.handle();
    let queue = state::SaveQueue::start(handle, Arc::new(|_| Ok(())));
    let geometry = cx.new(|_| WindowGeometry::new(None, Default::default(), queue));
    let pane_templates_writer: PaneTemplatesWriter = Arc::new(|_| Ok(()));
    let config = cx.new(|_| {
        ConfigState::with_writers(
            config,
            handle,
            scrollback_writer,
            pane_templates_writer,
            crate::config_state::isolated_writers::echo_local_shells_writer(),
        )
    });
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

struct Harness<'a> {
    _runtime: GpuiRuntime,
    root: Entity<Prototype>,
    visual: &'a mut VisualTestContext,
    first: Rc<TabBinding>,
    second: Rc<TabBinding>,
    first_model: Arc<Terminal>,
    second_model: Arc<Terminal>,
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

fn harness<'a>(cx: &'a mut TestAppContext, config: AppConfig) -> Harness<'a> {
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
    let writes = Arc::new(Mutex::new(Vec::new()));
    let scrollback_writer: ScrollbackWriter = Arc::new(move |lines| {
        writes.lock().expect("scrollback writes").push(lines);
        Ok(())
    });
    let (root, visual) =
        cx.add_window_view(|_, cx| make_workspace(&runtime, events, config, scrollback_writer, cx));
    let [first, second] = visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.tabs.push(|id| {
                workspace
                    .factory
                    .open(id, test_shell(), &workspace.ui.locale, cx)
            });
            workspace.select_tab(1, window, cx);
            workspace.split_tab(2, 1, Edge::Bottom, window, cx);
            assert!(workspace.splits.resize(1, &[], &[0.35, 0.65]));
            workspace.focus_pane(2, window, cx);
            match workspace
                .splits
                .root(1)
                .expect("the two panes share a split")
            {
                PaneNode::Split { orientation, .. } => {
                    assert_eq!(*orientation, SplitOrientation::Vertical);
                }
                PaneNode::Pane { .. } => panic!("the panes should be split"),
            }
            [tab_binding(workspace, 1), tab_binding(workspace, 2)]
        })
    });
    let first_model = first.session().expect("first session").model();
    let second_model = second.session().expect("second session").model();
    Harness {
        _runtime: runtime,
        root,
        visual,
        first,
        second,
        first_model,
        second_model,
    }
}

fn tab_binding(workspace: &Prototype, id: usize) -> Rc<TabBinding> {
    Rc::clone(
        workspace
            .tabs
            .get(id)
            .expect("the tab exists")
            .binding
            .as_ref()
            .expect("the tab has a live binding"),
    )
}

fn pane_focus(workspace: &Prototype, id: usize, cx: &App) -> gpui_kit::FocusHandle {
    workspace
        .tabs
        .get(id)
        .expect("the tab exists")
        .view
        .read(cx)
        .focus_handle()
}

fn assert_sessions_unchanged(
    workspace: &Prototype,
    first: &Rc<TabBinding>,
    second: &Rc<TabBinding>,
    active: usize,
) {
    assert_eq!(
        workspace
            .tabs
            .ordered()
            .map(|(id, _)| id)
            .collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert_eq!(workspace.tabs.len(), 2);
    assert!(Rc::ptr_eq(first, &tab_binding(workspace, 1)));
    assert!(Rc::ptr_eq(second, &tab_binding(workspace, 2)));
    assert_eq!(workspace.tabs.active_id(), active);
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

/// Renders once the window has no pending work left.
///
/// The strip's cards take their width from a shell's title, so the entries
/// beside them move when a shell reports one after the window first draws.
/// Measuring the target before that work lands would click the spot the entry
/// has already left.
fn render_settled(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    visual.update(|window, cx| window.render_frame(cx));
}

fn click(visual: &mut VisualTestContext, id: &'static str) {
    render_settled(visual);
    let bounds = visual
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} should be laid out"));
    let center = bounds.center();
    // Dispatch both halves of the click in one update so live shell reports
    // cannot shift the title-bar buttons between mouse-down and mouse-up.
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
    });
    render_settled(visual);
}

/// Dispatches both halves of a primary click in one update and reads the
/// workspace before the end-of-update draw can retire a wall-clock flash.
fn click_and_read<R>(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    id: &'static str,
    read: impl FnOnce(&Prototype) -> R,
) -> R {
    render_settled(visual);
    let bounds = visual
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} should be laid out"));
    let center = bounds.center();
    let root = root.clone();
    visual.update(|window, cx| {
        window.dispatch_event(
            MouseDownEvent {
                position: center,
                modifiers: Default::default(),
                button: MouseButton::Left,
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        window.dispatch_event(
            MouseUpEvent {
                position: center,
                modifiers: Default::default(),
                button: MouseButton::Left,
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
        read(root.read(cx))
    })
}

/// Dispatches a key chord in one update and reads the workspace before the
/// end-of-update draw can retire a wall-clock flash.
fn press_and_read<R>(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    chord: &str,
    read: impl FnOnce(&Prototype) -> R,
) -> R {
    render_settled(visual);
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(chord, os).expect("the test chord parses");
    let observed = visual.update(|window, cx| {
        window.dispatch_keystroke(keystroke, cx);
        read(root.read(cx))
    });
    visual.run_until_parked();
    observed
}

fn page_count(visual: &mut VisualTestContext) -> usize {
    visual.update(|window, cx| window.render_frame(cx));
    usize::from(visual.debug_bounds("tunnel-page").is_some())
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
    wait_until(&format!("the focused PTY to receive {marker}"), || {
        output(model)
            .rsplit_once(marker)
            .is_some_and(|(_, tail)| tail.trim_end().ends_with("ROUTEREADY"))
    });
}

fn wait_until(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn settled_outputs(models: &[&Terminal]) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut stable = models.iter().map(|model| output(model)).collect::<Vec<_>>();
    let mut stable_since = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(25));
        let current = models.iter().map(|model| output(model)).collect::<Vec<_>>();
        if current == stable {
            if stable_since.elapsed() >= Duration::from_millis(250) {
                return current;
            }
        } else {
            stable = current;
            stable_since = Instant::now();
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for Terminal output to settle"
        );
    }
}

/// The saved workspace with the local tabs' titles and working directories
/// blanked out. An automatic title and its saved cwd follow the directory the
/// shell's process is in, which can change between two reads for reasons the
/// page does not control; everything else must stay byte-for-byte the same.
fn without_local_titles(
    mut snapshot: Option<tterm_core::session_restore::workspace::WorkspaceSnapshot>,
) -> Option<tterm_core::session_restore::workspace::WorkspaceSnapshot> {
    if let Some(snapshot) = &mut snapshot {
        for tab in &mut snapshot.tabs {
            tab.set_title(String::new());
            if let Some(mut connection) = tab.connection.clone() {
                connection.set_cwd(None);
                tab.set_connection(Some(connection));
            }
        }
    }
    snapshot
}

#[gpui_kit::test]
fn titlebar_and_page_tab_open_one_route_and_close_returns_focus(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    let first_model = Arc::clone(&harness.first_model);
    let second_model = Arc::clone(&harness.second_model);
    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| workspace.focus_pane(1, window, cx));
    });
    send_marker(harness.visual, &first_model, "beforefirst");
    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| workspace.focus_pane(2, window, cx));
    });
    send_marker(harness.visual, &second_model, "beforesecond");
    let before = settled_outputs(&[first_model.as_ref(), second_model.as_ref()]);
    let before_workspace = harness
        .visual
        .update(|_, cx| root.read(cx).workspace_snapshot(cx));

    click(harness.visual, OPEN_BUTTON_ID);
    assert_eq!(page_count(harness.visual), 1);
    assert!(harness.visual.debug_bounds(TAB_ID).is_some());
    assert!(harness.visual.debug_bounds("session-tab-1").is_none());
    assert!(harness.visual.debug_bounds("session-tab-2").is_some());
    harness.visual.update(|_window, cx| {
        let workspace = root.read(cx);
        assert!(workspace.tunnel_page_is_open());
        assert_eq!(workspace.visible_ids(), vec![1, 2]);
        assert_eq!(workspace.tabs.active_id(), 2);
        assert_eq!(workspace.splits.split_sizes(1, &[]), Some(vec![0.35, 0.65]));
        assert_sessions_unchanged(workspace, &harness.first, &harness.second, 2);
        assert_eq!(
            without_local_titles(workspace.workspace_snapshot(cx)),
            without_local_titles(before_workspace.clone())
        );
    });

    click(harness.visual, OPEN_BUTTON_ID);
    click(harness.visual, TAB_ID);
    assert_eq!(page_count(harness.visual), 1);
    assert_eq!(
        harness
            .visual
            .update(|_, cx| root.read(cx).tabs.active_id()),
        2
    );

    click(harness.visual, CLOSE_BUTTON_ID);
    assert_eq!(page_count(harness.visual), 0);
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert!(!workspace.tunnel_page_is_open());
        assert!(pane_focus(workspace, 2, cx).is_focused(window));
        assert_eq!(workspace.visible_ids(), vec![1, 2]);
        assert_eq!(workspace.splits.split_sizes(1, &[]), Some(vec![0.35, 0.65]));
        assert_sessions_unchanged(workspace, &harness.first, &harness.second, 2);
        assert_eq!(
            without_local_titles(workspace.workspace_snapshot(cx)),
            without_local_titles(before_workspace.clone())
        );
    });
    assert_eq!(
        settled_outputs(&[first_model.as_ref(), second_model.as_ref()]),
        before
    );

    click(harness.visual, OPEN_BUTTON_ID);
    click(harness.visual, CLOSE_BUTTON_ID);
    assert_eq!(page_count(harness.visual), 0);
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert!(pane_focus(workspace, 2, cx).is_focused(window));
        assert_eq!(
            without_local_titles(workspace.workspace_snapshot(cx)),
            without_local_titles(before_workspace.clone())
        );
    });

    send_marker(harness.visual, &second_model, "afterpage");
    assert!(!output(&first_model).contains("afterpage"));
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn page_keeps_background_ptys_running_and_never_accepts_their_input(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    let first_model = Arc::clone(&harness.first_model);
    let second_model = Arc::clone(&harness.second_model);
    let background = Rc::clone(&harness.second);
    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| workspace.focus_pane(1, window, cx));
    });
    send_marker(harness.visual, &first_model, "beforeinput");
    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| workspace.focus_pane(2, window, cx));
    });

    click(harness.visual, OPEN_BUTTON_ID);
    assert_eq!(page_count(harness.visual), 1);
    harness.visual.simulate_input("leakprobe");
    harness.visual.update(|window, cx| window.render_frame(cx));
    std::thread::sleep(Duration::from_millis(250));
    assert!(!output(&first_model).contains("leakprobe"));
    assert!(!output(&second_model).contains("leakprobe"));

    let probe = if cfg!(windows) {
        "echo bgprobe\r\n"
    } else {
        "echo bgprobe\n"
    };
    background
        .session()
        .expect("the background session")
        .write_input(probe.as_bytes())
        .expect("the background PTY accepts input");
    wait_until("the hidden background session to print bgprobe", || {
        output(&second_model).contains("bgprobe")
    });
    assert!(!output(&first_model).contains("bgprobe"));
    harness
        .visual
        .update(|_, cx| assert!(root.read(cx).tunnel_page_is_open()));

    click(harness.visual, CLOSE_BUTTON_ID);
    assert_eq!(page_count(harness.visual), 0);
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert!(pane_focus(workspace, 2, cx).is_focused(window));
        assert_eq!(workspace.visible_ids(), vec![1, 2]);
    });
    send_marker(harness.visual, &second_model, "afterbackground");
    assert!(!output(&first_model).contains("afterbackground"));
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn selecting_a_session_tab_leaves_the_page_without_replacing_panes(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    let before = harness
        .visual
        .update(|_, cx| root.read(cx).workspace_snapshot(cx));

    click(harness.visual, OPEN_BUTTON_ID);
    assert_eq!(page_count(harness.visual), 1);
    click(harness.visual, "session-tab-2");
    assert_eq!(page_count(harness.visual), 0);
    // The page leaves the window but its tab stays in the strip, the way the
    // settings tab does.
    assert!(harness.visual.debug_bounds(TAB_ID).is_some());
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert!(!workspace.tunnel_page_is_open());
        assert!(workspace.tunnel_tab_is_open());
        assert_eq!(workspace.tabs.active_id(), 2);
        assert!(pane_focus(workspace, 2, cx).is_focused(window));
        assert_eq!(workspace.visible_ids(), vec![1, 2]);
        assert_eq!(workspace.splits.split_sizes(1, &[]), Some(vec![0.35, 0.65]));
        assert_sessions_unchanged(workspace, &harness.first, &harness.second, 2);
        let after = workspace.workspace_snapshot(cx).expect("snapshot");
        let before = before.expect("snapshot");
        assert_eq!(
            after
                .tabs
                .iter()
                .map(|tab| tab.id.as_str())
                .collect::<Vec<_>>(),
            before
                .tabs
                .iter()
                .map(|tab| tab.id.as_str())
                .collect::<Vec<_>>()
        );
        assert_eq!(after.groups.len(), before.groups.len());
        for (after, before) in after.groups.iter().zip(&before.groups) {
            assert_eq!(after.root, before.root);
            assert_eq!(after.zoomed_tab_id, before.zoomed_tab_id);
        }
    });

    // The kept tab brings the same page back.
    click(harness.visual, TAB_ID);
    assert_eq!(page_count(harness.visual), 1);
    harness.visual.update(|_, cx| {
        let workspace = root.read(cx);
        assert!(workspace.tunnel_page_is_open());
        assert_eq!(workspace.tabs.active_id(), 2);
    });
    click(harness.visual, OPEN_BUTTON_ID);
    assert_eq!(page_count(harness.visual), 1);
    click(harness.visual, CLOSE_BUTTON_ID);
    assert_eq!(page_count(harness.visual), 0);
    assert!(harness.visual.debug_bounds(TAB_ID).is_none());
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert!(!workspace.tunnel_tab_is_open());
        assert_eq!(workspace.tabs.active_id(), 2);
        assert!(pane_focus(workspace, 2, cx).is_focused(window));
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn a_hidden_page_tab_closes_without_touching_the_active_pane(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();

    click(harness.visual, OPEN_BUTTON_ID);
    click(harness.visual, "session-tab-2");
    assert!(harness.visual.debug_bounds(TAB_ID).is_some());
    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| workspace.close_tunnel_page(window, cx));
    });
    assert_eq!(page_count(harness.visual), 0);
    assert!(harness.visual.debug_bounds(TAB_ID).is_none());
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert!(!workspace.tunnel_tab_is_open());
        assert_eq!(workspace.tabs.active_id(), 2);
        assert!(pane_focus(workspace, 2, cx).is_focused(window));
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn naming_the_active_page_tab_flashes_it(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    let modifier = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "alt"
    };

    click(harness.visual, OPEN_BUTTON_ID);
    // Position nine is the last tab, which is the page itself.
    let flashed = press_and_read(
        harness.visual,
        &root,
        &format!("{modifier}-9"),
        |workspace| workspace.nudge.map(|(tab, _)| tab),
    );
    assert_eq!(
        flashed,
        Some(crate::app::window::remote::remote_editor_tabs::FrontTab::Tunnels),
        "the page tab owns the flash instead of a session card"
    );
    assert_eq!(page_count(harness.visual), 1);
    harness.visual.update(|_, cx| {
        assert!(root.read(cx).tunnel_page_is_open());
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn clicking_the_active_tunnel_card_or_titlebar_entry_flashes_without_reloading(
    cx: &mut TestAppContext,
) {
    let harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();

    click(harness.visual, OPEN_BUTTON_ID);
    assert_eq!(page_count(harness.visual), 1);
    let generation = harness
        .visual
        .update(|_, cx| root.read(cx).ui.tunnel_page.data_generation(cx));

    // The page tab already in front only flashes: it is not reopened or
    // refreshed, so the data generation does not move.
    assert_eq!(
        click_and_read(harness.visual, &root, TAB_ID, |workspace| {
            workspace.nudge.map(|(tab, _)| tab)
        }),
        Some(crate::app::window::remote::remote_editor_tabs::FrontTab::Tunnels)
    );
    assert_eq!(page_count(harness.visual), 1);
    harness.visual.update(|_, cx| {
        let workspace = root.read(cx);
        assert!(workspace.tunnel_page_is_open());
        assert_eq!(workspace.ui.tunnel_page.data_generation(cx), generation);
    });

    // The title-bar entry is an open/focus control, so repeating it behaves
    // like the card and the shortcut instead of refreshing the page.
    assert_eq!(
        click_and_read(harness.visual, &root, OPEN_BUTTON_ID, |workspace| {
            workspace.nudge.map(|(tab, _)| tab)
        }),
        Some(crate::app::window::remote::remote_editor_tabs::FrontTab::Tunnels)
    );
    assert_eq!(page_count(harness.visual), 1);
    harness.visual.update(|_, cx| {
        let workspace = root.read(cx);
        assert!(workspace.tunnel_page_is_open());
        assert_eq!(workspace.ui.tunnel_page.data_generation(cx), generation);
    });

    // The session card is covered by the page, so its first click still
    // selects it normally and leaves the page tab in the strip.
    click(harness.visual, "session-tab-2");
    assert_eq!(page_count(harness.visual), 0);
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert!(!workspace.tunnel_page_is_open());
        assert!(workspace.tunnel_tab_is_open());
        assert_eq!(workspace.tabs.active_id(), 2);
        assert_eq!(workspace.nudge, None);
        assert!(pane_focus(workspace, 2, cx).is_focused(window));
    });

    harness.visual.update(|window, _| window.remove_window());
}

/// One live status for a tunnel the test controls.
fn tunnel_status(id: &str, state: TunnelState) -> TunnelStatus {
    let mut status = TunnelStatus::stopped(id, TunnelTraffic::default());
    status.state = state;
    status
}

fn render_frame(visual: &mut VisualTestContext) {
    visual.update(|window, cx| window.render_frame(cx));
}

#[gpui_kit::test]
fn the_titlebar_badge_follows_running_tunnels_and_keeps_saved_connections(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();

    render_frame(harness.visual);
    assert!(
        harness.visual.debug_bounds(BADGE_ID).is_none(),
        "an idle page shows no badge"
    );

    // Tauri's `.tab-add-button` holds the plus and the saved-connections
    // entry; the strip also carries Port Forwarding, after the command
    // library, while Settings stays at the title bar's right end.
    let saved = harness
        .visual
        .debug_bounds("saved-connections-open")
        .expect("the saved-connections entry is in the strip");
    let plus = harness
        .visual
        .debug_bounds("new-shell-menu")
        .expect("the plus is in the strip");
    let tunnels = harness
        .visual
        .debug_bounds(OPEN_BUTTON_ID)
        .expect("the tunnels entry is in the strip");
    assert!(saved.left() > plus.left(), "saved connections follow +");
    assert_eq!(
        saved.center().y,
        plus.center().y,
        "both entries share the tab strip's row"
    );
    assert!(
        saved.right() <= tunnels.left(),
        "the saved-connections entry stays on the strip's side"
    );

    // The page is closed, but a status event still reaches the badge.
    harness.visual.update(|_, cx| {
        root.update(cx, |workspace, cx| {
            let running = AppEvent::Tunnel(TunnelEvent::Status(tunnel_status(
                "alpha",
                TunnelState::Running,
            )));
            assert!(workspace.ui.tunnel_page.handle_event(&running, cx));
        });
    });
    render_frame(harness.visual);
    assert_eq!(page_count(harness.visual), 0);
    assert!(
        harness.visual.debug_bounds(BADGE_ID).is_some(),
        "a running tunnel shows its count on the closed page's entry"
    );

    harness.visual.update(|_, cx| {
        root.update(cx, |workspace, cx| {
            let stopped = AppEvent::Tunnel(TunnelEvent::Status(tunnel_status(
                "alpha",
                TunnelState::Stopped,
            )));
            assert!(workspace.ui.tunnel_page.handle_event(&stopped, cx));
        });
    });
    render_frame(harness.visual);
    assert!(
        harness.visual.debug_bounds(BADGE_ID).is_none(),
        "the badge leaves with the last running tunnel"
    );

    // Both entries are on the title bar whatever route owns the window.
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    assert!(
        harness
            .visual
            .debug_bounds("saved-connections-open")
            .is_some(),
        "the settings route keeps the saved-connections entry"
    );
    assert!(
        harness.visual.debug_bounds(OPEN_BUTTON_ID).is_some(),
        "the settings route keeps the tunnels entry"
    );
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn the_titlebar_shows_the_page_buttons_and_log_library_entry(cx: &mut TestAppContext) {
    let config = AppConfig::default();
    let config = AppConfig {
        titlebar_buttons: toggle_titlebar_button(
            &config.titlebar_buttons,
            TitleBarButtonId::LogLibrary,
        ),
        ..config
    };
    let harness = harness(cx, config);

    render_frame(harness.visual);
    // The title bar shows Port Forwarding, the enabled log library and
    // Settings.
    assert!(
        harness.visual.debug_bounds(OPEN_BUTTON_ID).is_some(),
        "the title bar shows the Port Forwarding entry"
    );
    assert!(
        harness
            .visual
            .debug_bounds(SETTINGS_OPEN_BUTTON_ID)
            .is_some(),
        "the title bar shows the Settings entry"
    );
    assert!(
        harness.visual.debug_bounds("log-library-open").is_some(),
        "the title bar shows the log library entry"
    );

    // Opening the page route keeps the same entries on the title bar.
    click(harness.visual, OPEN_BUTTON_ID);
    assert_eq!(page_count(harness.visual), 1);
    assert!(
        harness.visual.debug_bounds(OPEN_BUTTON_ID).is_some(),
        "the page route keeps the Port Forwarding entry"
    );
    assert!(
        harness
            .visual
            .debug_bounds(SETTINGS_OPEN_BUTTON_ID)
            .is_some(),
        "the page route keeps the Settings entry"
    );
    assert!(
        harness.visual.debug_bounds("log-library-open").is_some(),
        "the page route keeps the log library entry"
    );

    harness.visual.update(|window, _| window.remove_window());
}
