use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{TestAppContext, VisualTestContext};

use super::split_state::Edge;
use super::*;
use crate::terminal_demo::runtime::{GpuiRuntime, test_runtime};

mod focus_tests;
mod nested_tests;
mod sash_tests;
mod shortcut_tests;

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

/// A local command that stays alive without ever drawing.
///
/// The fixtures need a real PTY, but an interactive shell prints its own
/// prompt, which arrives after the screen a test installs, moves the cursor and
/// can overwrite the cell the test reads. A sleeping child gives the same
/// session quietly.
pub(super) fn quiet_child() -> CommandSpec {
    #[cfg(windows)]
    let (program, args) = (
        std::env::var("COMSPEC").unwrap_or_else(|_| r"C:\Windows\System32\cmd.exe".to_string()),
        vec![
            "/Q".to_string(),
            "/C".to_string(),
            "ping -n 60 127.0.0.1 >NUL".to_string(),
        ],
    );
    #[cfg(not(windows))]
    let (program, args) = (
        "/bin/sh".to_string(),
        vec!["-c".to_string(), "sleep 60".to_string()],
    );
    CommandSpec::Program { program, args }
}

fn make_workspace(
    runtime: &GpuiRuntime,
    events: UnboundedReceiver<AppEvent>,
    cx: &mut Context<Prototype>,
) -> Prototype {
    make_workspace_with(runtime, events, shell(), AppConfig::default(), cx)
}

pub(super) fn make_workspace_with(
    runtime: &GpuiRuntime,
    events: UnboundedReceiver<AppEvent>,
    command: CommandSpec,
    config: AppConfig,
    cx: &mut Context<Prototype>,
) -> Prototype {
    let handle = runtime._runtime.handle();
    let config = cx.new(|_| ConfigState::new(config, handle));
    make_workspace_with_config_state(runtime, events, command, config, cx)
}

/// Opens the workspace with the configuration entity a test controls.
pub(super) fn make_workspace_with_config_state(
    runtime: &GpuiRuntime,
    events: UnboundedReceiver<AppEvent>,
    command: CommandSpec,
    config: Entity<ConfigState>,
    cx: &mut Context<Prototype>,
) -> Prototype {
    let keymap = Rc::new(KeymapRouter::new(
        &config.read(cx).config().keymap,
        cfg!(target_os = "macos"),
    ));
    let locale = cx.new(|_| Locale::new(Language::En));
    LocaleGlobal::set(cx, locale.clone());
    let handle = runtime._runtime.handle();
    let queue = state::SaveQueue::start(handle, Arc::new(|_| Ok(())));
    let geometry = cx.new(|_| WindowGeometry::new(None, Default::default(), queue));
    Prototype::new(
        cx,
        PrototypeStartup {
            command,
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

fn check_visible(
    workspace: &Prototype,
    visible: &[usize],
    focused: usize,
    window: &Window,
    cx: &App,
) {
    assert_eq!(workspace.visible_ids(), visible);
    assert_eq!(workspace.tabs.active_id(), focused);
    for (id, tab) in workspace.tabs.ordered() {
        let session = tab.binding.as_ref().unwrap().session().unwrap();
        let view = tab.view.read(cx);
        assert_eq!(view.is_visible(), visible.contains(&id));
        assert_eq!(session.is_visible(), view.is_visible());
        assert_eq!(view.focus_handle().is_focused(window), id == focused);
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
    let deadline = Instant::now() + Duration::from_secs(15);
    while !output(model).contains(marker) {
        assert!(
            Instant::now() < deadline,
            "focused PTY did not receive {marker}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn render_until_dot(visual: &mut VisualTestContext, selector: &'static str, present: bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        visual.run_until_parked();
        visual.update(|window, cx| window.render_frame(cx));
        if visual.debug_bounds(selector).is_some() == present {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{selector} presence did not become {present}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[gpui_kit::test]
fn a_background_tab_shows_a_bell_dot_until_it_is_entered(cx: &mut TestAppContext) {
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
    let services = Arc::clone(&runtime.services);
    let (root, visual) = cx.add_window_view(|_, cx| make_workspace(&runtime, events, cx));
    let (background_id, background_nonce, active_id, active_nonce) = visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.new_tab(window, cx);
            let background = workspace.tabs.active_id();
            let background_nonce = workspace
                .tabs
                .active()
                .binding
                .as_ref()
                .unwrap()
                .session()
                .unwrap()
                .session_nonce();
            workspace.select_tab(1, window, cx);
            let active = workspace.tabs.active_id();
            let active_nonce = workspace
                .tabs
                .active()
                .binding
                .as_ref()
                .unwrap()
                .session()
                .unwrap()
                .session_nonce();
            (background, background_nonce, active, active_nonce)
        })
    });
    let background_dot: &'static str =
        Box::leak(format!("tab-attention-dot-gpui-{background_id}").into_boxed_str());
    let active_dot: &'static str =
        Box::leak(format!("tab-attention-dot-gpui-{active_id}").into_boxed_str());
    visual.update(|window, cx| window.render_frame(cx));
    assert!(visual.debug_bounds(background_dot).is_none());
    assert!(visual.debug_bounds(active_dot).is_none());

    for (tab_id, session_nonce) in [
        (format!("gpui-{active_id}"), active_nonce),
        (format!("gpui-{background_id}"), background_nonce),
    ] {
        services
            .shared
            .events
            .emit(AppEvent::Terminal(
                tterm_core::events::terminal::TerminalEvent::Bell {
                    tab_id,
                    session_nonce,
                },
            ))
            .expect("emit a bell");
    }
    render_until_dot(visual, background_dot, true);
    assert!(
        visual.debug_bounds(active_dot).is_none(),
        "the visible tab's bell must not leave a dot"
    );

    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.select_tab(background_id, window, cx);
        });
        window.render_frame(cx);
    });
    assert!(
        visual.debug_bounds(background_dot).is_none(),
        "entering the tab answers its bell"
    );
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn split_panes_keep_live_sessions_and_route_input_only_to_the_focused_view(
    cx: &mut TestAppContext,
) {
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
    let (root, visual) = cx.add_window_view(|_, cx| make_workspace(&runtime, events, cx));
    let (first, second) = visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.tabs.push(|id| {
                workspace
                    .factory
                    .open(id, shell(), &workspace.ui.locale, cx)
            });
            workspace.select_tab(1, window, cx);
            workspace.split_tab(2, 1, Edge::Right, window, cx);
            check_visible(workspace, &[1, 2], 2, window, cx);
            let session = |id| {
                workspace
                    .tabs
                    .get(id)
                    .unwrap()
                    .binding
                    .as_ref()
                    .unwrap()
                    .session()
                    .unwrap()
            };
            (session(1), session(2))
        })
    });
    send_marker(visual, &second.model(), "betapane");
    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.focus_pane(1, window, cx);
            check_visible(workspace, &[1, 2], 1, window, cx);
        })
    });
    send_marker(visual, &first.model(), "alphapane");
    assert!(!output(&first.model()).contains("betapane"));
    assert!(!output(&second.model()).contains("alphapane"));
    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.new_tab(window, cx);
            check_visible(workspace, &[3], 3, window, cx);
            workspace.select_tab(2, window, cx);
            check_visible(workspace, &[1, 2], 2, window, cx);
            let session = |id| {
                workspace
                    .tabs
                    .get(id)
                    .unwrap()
                    .binding
                    .as_ref()
                    .unwrap()
                    .session()
                    .unwrap()
            };
            assert!(Arc::ptr_eq(&first, &session(1)) && Arc::ptr_eq(&second, &session(2)));
            workspace.close_tab(2, window, cx);
            check_visible(workspace, &[1], 1, window, cx);
            assert!(workspace.factory.sessions.tab("gpui-2").is_none());
        })
    });
    send_marker(visual, &first.model(), "survivorpane");
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn active_tab_title_readback_does_not_wait_for_a_render(cx: &mut TestAppContext) {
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
    let (root, visual) = cx.add_window_view(|_, cx| make_workspace(&runtime, events, cx));
    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.tabs.push(|id| {
                workspace
                    .factory
                    .open(id, shell(), &workspace.ui.locale, cx)
            });
            let first = "first tab title".to_string();
            let second = "second tab title".to_string();
            // A name the user gave the tab is what the window shows, and it is
            // read straight from the active tab.
            for (id, title) in [(1, &first), (2, &second)] {
                let tab = workspace.tabs.get_mut(id).expect("the tab exists");
                tab.saved.set_title(title.clone());
                tab.saved.set_auto_title(Some(false));
                tab.custom_title = true;
            }
            // Switching reads the new active tab directly; no render occurs here.
            workspace.select_tab(1, window, cx);
            assert_eq!(workspace.logical_window_title(cx), first);
            #[cfg(all(feature = "automation", debug_assertions))]
            assert_eq!(workspace.automation_state(cx), format!("title={first}"));
            workspace.select_tab(2, window, cx);
            assert_eq!(workspace.logical_window_title(cx), second);
            #[cfg(all(feature = "automation", debug_assertions))]
            assert_eq!(workspace.automation_state(cx), format!("title={second}"));
            workspace.select_tab(1, window, cx);
            assert_eq!(workspace.logical_window_title(cx), first);
            #[cfg(all(feature = "automation", debug_assertions))]
            assert_eq!(workspace.automation_state(cx), format!("title={first}"));
        });
    });
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn a_split_pane_in_sight_ignores_a_bell_while_a_background_tab_marks_it(cx: &mut TestAppContext) {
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
    let services = Arc::clone(&runtime.services);
    let (root, visual) = cx.add_window_view(|_, cx| make_workspace(&runtime, events, cx));
    let nonces = visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.new_tab(window, cx);
            workspace.new_tab(window, cx);
            workspace.select_tab(1, window, cx);
            workspace.split_tab(2, 1, Edge::Right, window, cx);
            assert_eq!(workspace.visible_ids(), vec![1, 2]);
            assert_eq!(workspace.tabs.active_id(), 2);

            let session_nonce = |id| {
                workspace
                    .tabs
                    .get(id)
                    .expect("the tab exists")
                    .binding
                    .as_ref()
                    .expect("the tab has a binding")
                    .session()
                    .expect("the tab has a session")
                    .session_nonce()
            };
            [1usize, 2, 3].map(session_nonce)
        })
    });
    let attention = |visual: &mut VisualTestContext, id: usize| {
        visual.update(|_, cx| {
            root.read(cx)
                .tabs
                .get(id)
                .and_then(|tab| tab.binding.as_ref())
                .and_then(|binding| binding.attention())
        })
    };
    let dot = |id: usize| -> &'static str {
        Box::leak(format!("tab-attention-dot-gpui-{id}").into_boxed_str())
    };
    let bell = |id: usize| {
        services
            .shared
            .events
            .emit(AppEvent::Terminal(
                tterm_core::events::terminal::TerminalEvent::Bell {
                    tab_id: format!("gpui-{id}"),
                    session_nonce: nonces[id - 1],
                },
            ))
            .expect("emit a bell");
    };

    visual.update(|window, cx| window.render_frame(cx));
    for id in 1..=3 {
        assert_eq!(attention(visual, id), None);
        assert!(visual.debug_bounds(dot(id)).is_none());
    }

    for id in 1..=3 {
        bell(id);
    }
    render_until_dot(visual, dot(3), true);

    assert_eq!(
        attention(visual, 1),
        None,
        "a visible pane that is not focused must not mark its tab"
    );
    assert_eq!(
        attention(visual, 2),
        None,
        "the focused pane must not mark its tab"
    );
    assert_eq!(
        attention(visual, 3),
        Some(tterm_core::workspace::tab_attention::TabAttentionLevel::Bell)
    );
    assert!(visual.debug_bounds(dot(1)).is_none());
    assert!(visual.debug_bounds(dot(2)).is_none());

    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| workspace.select_tab(3, window, cx));
        window.render_frame(cx);
    });
    render_until_dot(visual, dot(3), false);
    assert_eq!(
        attention(visual, 3),
        None,
        "entering the tab must answer its bell"
    );
    assert_eq!(attention(visual, 1), None);
    assert_eq!(attention(visual, 2), None);
    visual.update(|window, _| window.remove_window());
}
