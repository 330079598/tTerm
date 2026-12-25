//! The command library, the compose bar and the broadcast manager over a real
//! multi-PTY window.
//!
//! Every session is a real local shell, so a command written to two targets
//! travels the whole path: the panel's serial queue, the application services,
//! the PTY and the parser behind each tab. The command library runs on its
//! in-memory backend, so no test reads or writes the application database.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, MouseButton, TestAppContext, VisualTestContext};
use tterm_core::i18n::language::Language;
use tterm_terminal::terminal::Terminal;

use crate::app::injection::{InjectionPayload, InjectionScope};
use crate::app::runtime::{GpuiRuntime, test_runtime};
use crate::app::window::session::session_workspace;
use crate::app::window::tools::command_tools::COMMAND_LIBRARY_BUTTON_ID;
use crate::app::window::*;
use crate::broadcast::controls::{
    BROADCAST_COMMAND_INPUT_ID, BROADCAST_CONTROLS_ID, BROADCAST_PAUSE_ID, BROADCAST_RESUME_ID,
    BROADCAST_SEND_ID, BROADCAST_START_LIVE_ID, BROADCAST_STOP_ID,
};
use crate::broadcast::panel::{
    BROADCAST_MODE_COMMAND_ID, BROADCAST_MODE_LIVE_ID, BROADCAST_PANEL_ID, BROADCAST_TARGET_PREFIX,
};
use crate::broadcast::store::LiveBroadcastState;
use crate::broadcast::{BROADCAST_DIALOG_CONFIRM_ID, BROADCAST_DIALOG_ID};
use crate::command_composer::{COMMAND_COMPOSER_ID, COMMAND_COMPOSER_INPUT_ID};
use crate::command_library::editor_dialog::{EDITOR_COMMAND_ID, EDITOR_NAME_ID, EDITOR_SAVE_ID};
use crate::command_library::variables_dialog::{VARIABLES_SUBMIT_ID, variable_input_id};
use crate::command_library::{
    COMMAND_LIBRARY_ID, COMMAND_LIBRARY_INSERT_ID, COMMAND_LIBRARY_NEW_ID,
};

fn test_shell() -> CommandSpec {
    #[cfg(windows)]
    let (program, args) = (
        "cmd.exe",
        vec![
            "/d".into(),
            "/q".into(),
            "/k".into(),
            "prompt".into(),
            "MULTIREADY".into(),
        ],
    );
    #[cfg(not(windows))]
    let (program, args) = (
        "/usr/bin/env",
        vec![
            "PS1=MULTIREADY".into(),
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
    let queue = state::SaveQueue::start(handle, Arc::new(|_| Ok(())));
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

/// The chord that opens a window surface, in GPUI's keystroke syntax.
fn chord(key: &str) -> String {
    let modifier = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    format!("{modifier}-shift-{key}")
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
            let workspace = cx.new(|cx| make_workspace(&runtime, events, cx));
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
        f: impl FnOnce(&mut Prototype, &mut Window, &mut Context<Prototype>) -> R,
    ) -> R {
        self.render();
        let workspace = self.workspace.clone();
        self.visual
            .update(|window, cx| workspace.update(cx, |workspace, cx| f(workspace, window, cx)))
    }

    fn read<R>(&mut self, f: impl FnOnce(&Prototype, &App) -> R) -> R {
        let workspace = self.workspace.clone();
        self.visual.update(|_, cx| f(workspace.read(cx), cx))
    }

    fn active_id(&mut self) -> usize {
        self.read(|workspace, _| workspace.tabs.active_id())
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
                    .open(id, test_shell(), &workspace.ui.locale, cx)
            });
            let id = workspace.tabs.active_id();
            workspace.splits.open(id);
            workspace.refresh_panes(previous, window, cx);
            id
        })
    }

    /// Selects a tab and puts the keyboard back in its term.
    fn focus_pane(&mut self, id: usize) {
        self.update(|workspace, window, cx| {
            workspace.select_tab(id, window, cx);
            workspace.focus_active_view(window, cx);
        });
        self.render();
    }

    fn render(&mut self) {
        self.visual.update(|window, cx| window.render_frame(cx));
    }

    fn click(&mut self, id: &str) -> bool {
        let Some(bounds) = self.bounds(id) else {
            return false;
        };
        let center = bounds.center();
        self.visual
            .simulate_mouse_down(center, MouseButton::Left, Default::default());
        self.visual
            .simulate_mouse_up(center, MouseButton::Left, Default::default());
        self.render();
        true
    }

    fn click_or_panic(&mut self, id: &str) {
        let id = id.to_owned();
        assert!(self.click(&id), "{id} is on screen");
    }

    /// Clicks a field and types into it, as the command dialogs expect.
    fn type_into(&mut self, id: &str, text: &str) {
        self.click_or_panic(id);
        self.visual.simulate_input(text);
        self.render();
    }

    fn press(&mut self, keys: &str) {
        self.render();
        self.visual.simulate_keystrokes(keys);
        self.render();
    }

    fn shown(&mut self, id: &str) -> bool {
        self.bounds(id).is_some()
    }

    /// `debug_bounds` takes a `'static` selector; the tests build row ids at
    /// run time, so the selector is leaked for this one lookup.
    fn bounds(&mut self, id: &str) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
        let selector: &'static str = Box::leak(id.to_owned().into_boxed_str());
        self.render();
        self.visual.debug_bounds(selector)
    }

    fn pane_focused(&mut self, id: usize) -> bool {
        let workspace = self.workspace.clone();
        self.visual.update(|window, cx| {
            let tab = workspace.read(cx).tabs.get(id).expect("the tab exists");
            tab.view.read(cx).focus_handle().is_focused(window)
        })
    }

    fn wait_until(&mut self, what: &str, mut condition: impl FnMut(&mut Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if condition(self) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            self.visual.run_until_parked();
            self.render();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn wait_output(&mut self, id: usize, marker: &str) {
        let marker = marker.to_owned();
        self.wait_until("the term to print the marker", |harness| {
            output(&harness.model(id)).contains(&marker)
        });
    }

    /// Types `text` one key at a time, as a user at the keyboard would.
    fn type_into_pane(&mut self, text: &str) {
        let keys = text
            .chars()
            .map(|character| match character {
                ' ' => "space".to_owned(),
                character => character.to_string(),
            })
            .collect::<Vec<_>>()
            .join(" ");
        self.press(&keys);
    }

    /// Waits for the broadcast store to report `state`.
    fn wait_broadcast_state(&mut self, state: LiveBroadcastState) {
        self.wait_until("the live broadcast state", |harness| {
            harness.read(|workspace, cx| {
                workspace
                    .ui
                    .broadcast
                    .manager
                    .read(cx)
                    .live_state_for_test()
            }) == state
        });
    }
}

/// Opens the broadcast panel and selects `ids` in command mode.
fn select_broadcast_targets(harness: &mut Harness<'_>, ids: &[usize]) {
    harness.press(&chord("b"));
    assert!(
        harness.shown(BROADCAST_PANEL_ID),
        "the shortcut opens the broadcast panel"
    );
    assert!(harness.shown(BROADCAST_MODE_COMMAND_ID));
    for id in ids {
        let tab_id = harness.tab_id(*id);
        harness.click_or_panic(&format!("{BROADCAST_TARGET_PREFIX}{tab_id}"));
    }
}

/// Switches the open panel to live mode and starts the broadcast from `source`.
fn start_live_broadcast(harness: &mut Harness<'_>, source: usize) {
    harness.click_or_panic(BROADCAST_MODE_LIVE_ID);
    harness.click_or_panic(BROADCAST_START_LIVE_ID);
    assert!(
        harness.shown(BROADCAST_DIALOG_ID),
        "starting a live broadcast asks for confirmation first"
    );
    harness.click_or_panic(BROADCAST_DIALOG_CONFIRM_ID);
    harness.wait_broadcast_state(LiveBroadcastState::Active);
    assert!(
        !harness.shown(BROADCAST_PANEL_ID),
        "the panel closes once the broadcast runs"
    );
    assert_eq!(
        harness.active_id(),
        source,
        "the live source becomes the active tab"
    );
    assert!(
        harness.shown(BROADCAST_CONTROLS_ID),
        "the source pane shows the live banner"
    );
}

#[gpui_kit::test]
fn command_library_creates_fills_variables_and_inserts_into_live_pty(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    let pane = harness.active_id();

    assert!(
        harness.click(COMMAND_LIBRARY_BUTTON_ID),
        "the title bar's command library button is laid out"
    );
    assert!(harness.shown(COMMAND_LIBRARY_ID));

    // Create the command through the library's own editor, which turns the
    // placeholder into a required variable.
    harness.click_or_panic(COMMAND_LIBRARY_NEW_ID);
    harness.type_into(EDITOR_NAME_ID, "Greet");
    harness.type_into(EDITOR_COMMAND_ID, "echo LIB_{{msg}}");
    harness.click_or_panic(EDITOR_SAVE_ID);
    assert!(harness.shown(COMMAND_LIBRARY_INSERT_ID));

    harness.click_or_panic(COMMAND_LIBRARY_INSERT_ID);
    assert!(
        harness.shown(VARIABLES_SUBMIT_ID),
        "a command with variables asks for them before it is inserted"
    );
    harness.type_into(&variable_input_id("msg"), "OK");
    harness.click_or_panic(VARIABLES_SUBMIT_ID);

    harness.wait_output(pane, "LIB_OK");
    assert!(
        !harness.shown(COMMAND_LIBRARY_ID),
        "the library closes after the insert"
    );
    assert!(
        harness.pane_focused(pane),
        "the inserted command returns the keyboard to the term"
    );

    // The shortcut opens the same library, and Escape returns the keyboard.
    harness.press(&chord("p"));
    assert!(harness.shown(COMMAND_LIBRARY_ID));
    harness.press("escape");
    assert!(!harness.shown(COMMAND_LIBRARY_ID));
    assert!(harness.pane_focused(pane));
}

#[gpui_kit::test]
fn command_composer_toggles_sends_command_and_escape_restores_focus(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    let pane = harness.active_id();
    harness.focus_pane(pane);
    assert!(harness.pane_focused(pane));

    harness.press(&chord("."));
    assert!(
        harness.shown(COMMAND_COMPOSER_ID),
        "the composer shortcut opens the bar"
    );
    assert!(harness.shown(COMMAND_COMPOSER_INPUT_ID));
    harness.visual.simulate_input("echo composerok");
    harness.render();
    harness.press("enter");

    harness.wait_output(pane, "composerok");
    assert!(
        harness.shown(COMMAND_COMPOSER_ID),
        "the bar stays open for the next command"
    );

    harness.press("escape");
    assert!(
        harness.shown(COMMAND_COMPOSER_ID),
        "Escape keeps the bar and its text, as the WebView's compose bar does"
    );
    assert!(
        harness.pane_focused(pane),
        "Escape returns the keyboard to the term"
    );

    // The toggle chord also closes the bar while its own field owns the
    // keyboard, and focus returns to the term.
    harness.click_or_panic(COMMAND_COMPOSER_INPUT_ID);
    harness.press(&chord("."));
    assert!(!harness.shown(COMMAND_COMPOSER_ID));
    assert!(harness.pane_focused(pane));
}

#[gpui_kit::test]
fn broadcast_command_and_live_mode_deliver_to_multiple_live_ptys(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    let source = harness.active_id();
    let target = harness.add_tab();
    harness.focus_pane(source);

    select_broadcast_targets(&mut harness, &[source, target]);
    harness.click_or_panic(BROADCAST_COMMAND_INPUT_ID);
    harness.visual.simulate_input("echo bcastcmd");
    harness.render();
    harness.click_or_panic(BROADCAST_SEND_ID);
    harness.wait_until("both command targets to print", |harness| {
        output(&harness.model(source)).contains("bcastcmd")
            && output(&harness.model(target)).contains("bcastcmd")
    });

    start_live_broadcast(&mut harness, source);
    harness.focus_pane(source);
    harness.type_into_pane("liveboth");
    harness.wait_until("both live targets to print", |harness| {
        output(&harness.model(source)).contains("liveboth")
            && output(&harness.model(target)).contains("liveboth")
    });

    // Pausing lets the source type for itself only.
    harness.click_or_panic(BROADCAST_PAUSE_ID);
    harness.wait_broadcast_state(LiveBroadcastState::Paused);
    assert!(harness.shown(BROADCAST_RESUME_ID));
    harness.focus_pane(source);
    harness.type_into_pane("pausedsrc");
    harness.wait_output(source, "pausedsrc");
    harness.visual.run_until_parked();
    harness.render();
    assert!(
        !output(&harness.model(target)).contains("pausedsrc"),
        "a paused broadcast leaves the target alone"
    );

    harness.click_or_panic(BROADCAST_RESUME_ID);
    harness.wait_broadcast_state(LiveBroadcastState::Active);
    harness.focus_pane(source);
    harness.type_into_pane("resumedok");
    harness.wait_until("both resumed targets to print", |harness| {
        output(&harness.model(source)).contains("resumedok")
            && output(&harness.model(target)).contains("resumedok")
    });

    harness.click_or_panic(BROADCAST_STOP_ID);
    harness.wait_broadcast_state(LiveBroadcastState::Idle);
    assert!(
        !harness.shown(BROADCAST_CONTROLS_ID),
        "stopping takes the source banner away"
    );
    harness.focus_pane(source);
    harness.type_into_pane("afterstop");
    harness.wait_output(source, "afterstop");
    harness.visual.run_until_parked();
    harness.render();
    assert!(
        !output(&harness.model(target)).contains("afterstop"),
        "a stopped broadcast leaves the target alone"
    );
}

#[gpui_kit::test]
fn sftp_local_only_cd_never_fans_out_to_live_broadcast_targets(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    let source = harness.active_id();
    let target = harness.add_tab();
    harness.focus_pane(source);
    select_broadcast_targets(&mut harness, &[source, target]);
    start_live_broadcast(&mut harness, source);

    let tab_id = harness.tab_id(source);
    let source_binding = harness.read(|workspace, _| workspace.tab_binding(&tab_id));
    let source_binding = source_binding.expect("the source tab has a binding");
    source_binding
        .inject_input(
            InjectionPayload::CdDirectory("/tmp/cdprobe"),
            InjectionScope::LocalOnly,
        )
        .expect("the source session accepts the local directory change");

    harness.wait_output(source, "cdprobe");
    harness.visual.run_until_parked();
    harness.render();
    assert!(
        !output(&harness.model(target)).contains("cdprobe"),
        "a local-only directory change never reaches a broadcast target"
    );
    assert!(
        harness.shown(BROADCAST_CONTROLS_ID),
        "the broadcast still runs after the local-only input"
    );
}
