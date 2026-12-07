//! Host wiring around the pane: the IME guard, the composition cancel on a
//! switch, the runtime font zoom and the link opener.
//!
//! These run over a real local shell in a real window, because each one is
//! about the boundary between the workspace's key handling and the focused
//! terminal view rather than about either side alone.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    EntityInputHandler as _, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px,
    size,
};
use tokio::sync::mpsc::UnboundedReceiver;
use tterm_core::config::AppConfig;
use tterm_core::events::AppEvent;
use tterm_core::i18n::language::Language;
use tterm_core::keymap::actions::KeymapActionId;
use tterm_core::keymap::config::{default_keymap_config, resolve_effective_keymap};
use tterm_platform::PlatformFuture;
use tterm_platform::open::{ApplicationChoice, OpenTargets};
use tterm_terminal::terminal::Terminal;
use tterm_terminal_view::view::TerminalView;

use super::split_session_tests::make_workspace_with;
use super::*;
use crate::config_state::general::LanguageChanged;
use crate::terminal_demo::runtime::{GpuiRuntime, test_runtime, test_runtime_with_open};

/// The URI the link tests put in the grid.
const LINK_URI: &str = "https://example.com";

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

/// Opens a workspace over `runtime` and focuses its first pane.
fn workspace<'a>(
    runtime: &mut GpuiRuntime,
    cx: &'a mut TestAppContext,
) -> (Entity<Prototype>, &'a mut VisualTestContext) {
    // A real shell writes from its own threads, so no test here can be
    // deterministic about when its output arrives.
    cx.executor().allow_parking();
    let events: UnboundedReceiver<AppEvent> = std::mem::replace(
        &mut runtime.events,
        tokio::sync::mpsc::unbounded_channel().1,
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        tterm_terminal_view::view::bind_keys(cx);
    });
    let (root, visual) = cx.add_window_view(|_, cx| {
        make_workspace_with(runtime, events, shell(), AppConfig::default(), cx)
    });
    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.initialize_workspace(window, cx)
        })
    });
    (root, visual)
}

fn redraw(visual: &mut VisualTestContext) {
    visual.update(|window, cx| window.render_frame(cx));
}

fn active_view(workspace: &Prototype) -> Entity<TerminalView> {
    workspace.tabs.active().view.clone()
}

/// The text the pane shows, for waiting on the shell's own output.
fn pane_text(model: &Arc<Terminal>) -> String {
    model
        .snapshot()
        .rows()
        .iter()
        .flat_map(|row| row.cells())
        .map(|cell| cell.ch)
        .collect()
}

/// Waits until the shell's startup output arrived and stopped.
///
/// A test that writes into the first cell must not race the shell's first
/// prompt: the shell prints it after a carriage return, which would wipe the
/// cell the link sits in.
fn wait_for_the_shell_to_settle(model: &Arc<Terminal>) {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut last = pane_text(model);
    let mut stable_since = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(10));
        let current = pane_text(model);
        if current == last {
            if !current.trim().is_empty() && stable_since.elapsed() >= Duration::from_millis(50) {
                return;
            }
        } else {
            last = current;
            stable_since = Instant::now();
        }
        assert!(
            Instant::now() < deadline,
            "the shell never finished starting"
        );
    }
}

/// Starts a live composition in `view`, the way the platform's input method
/// does while the user is still choosing a character.
fn compose(visual: &mut VisualTestContext, view: &Entity<TerminalView>) {
    visual.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.replace_and_mark_text_in_range(None, "ni", Some(1..1), window, cx);
        });
    });
    assert!(
        visual.read(|cx| view.read(cx).is_composing()),
        "the view owns a composition"
    );
}

/// The chord the shared keymap binds to `action`, named the way GPUI parses
/// keystrokes.
fn default_chord(action: KeymapActionId) -> String {
    let bindings = resolve_effective_keymap(&default_keymap_config(), cfg!(target_os = "macos"));
    let chord = bindings[&action]
        .as_ref()
        .expect("the shared keymap binds the action")[0]
        .clone();
    let chord = chord.replace(
        "mod+",
        if cfg!(target_os = "macos") {
            "cmd-"
        } else {
            "ctrl-"
        },
    );
    chord.replace('+', "-")
}

/// The height of the caret's candidate rectangle, which follows the measured
/// cell height and therefore the font size.
fn candidate_height(visual: &mut VisualTestContext, view: &Entity<TerminalView>) -> f32 {
    let bounds = gpui_kit::Bounds::new(point(px(0.), px(0.)), size(px(800.), px(600.)));
    visual
        .update(|window, cx| {
            view.update(cx, |view, cx| {
                view.bounds_for_range(0..0, bounds, window, cx)
            })
        })
        .expect("the pane has a frame")
        .size
        .height
        .as_f32()
}

#[gpui_kit::test]
fn a_composing_pane_keeps_the_workspace_chords_and_its_focus(cx: &mut TestAppContext) {
    let mut runtime = test_runtime();
    let (root, visual) = workspace(&mut runtime, cx);
    let (first, view) = visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.new_tab(window, cx);
            workspace.select_tab(1, window, cx);
            (workspace.tabs.active_id(), active_view(workspace))
        })
    });
    redraw(visual);
    compose(visual, &view);

    // Ctrl+Tab is a workspace chord the pane must keep while it composes.
    visual.simulate_keystrokes("ctrl-tab");
    redraw(visual);
    visual.update(|window, cx| {
        assert_eq!(
            root.read(cx).tabs.active_id(),
            first,
            "the chord must not switch tabs under a live composition"
        );
        assert!(
            view.read(cx).is_composing(),
            "the key reached the pane, which still owns the preedit"
        );
        assert!(
            view.read(cx).focus_handle().is_focused(window),
            "focus never moved away from the composing pane"
        );
    });

    // Escape belongs to the composition too, not to whatever closes next.
    visual.simulate_keystrokes("escape");
    redraw(visual);
    visual.update(|window, cx| {
        assert_eq!(root.read(cx).tabs.active_id(), first);
        assert!(view.read(cx).is_composing());
        assert!(view.read(cx).focus_handle().is_focused(window));
        assert!(
            root.read(cx).tabs.active().view.read(cx).is_composing(),
            "no other pane took the preedit over"
        );
    });
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn switching_tabs_cancels_the_outgoing_composition(cx: &mut TestAppContext) {
    let mut runtime = test_runtime();
    let (root, visual) = workspace(&mut runtime, cx);
    let (first, second, first_view) = visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.new_tab(window, cx);
            let second = workspace.tabs.active_id();
            workspace.select_tab(1, window, cx);
            (workspace.tabs.active_id(), second, active_view(workspace))
        })
    });
    redraw(visual);
    assert_ne!(first, second);
    compose(visual, &first_view);

    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| workspace.select_tab(second, window, cx));
    });
    redraw(visual);
    visual.update(|window, cx| {
        assert!(
            !first_view.read(cx).is_composing(),
            "the pane the window left dropped its preedit"
        );
        let active = root.read(cx).tabs.active().view.clone();
        assert!(
            active.read(cx).focus_handle().is_focused(window),
            "the new pane owns the keyboard"
        );
        assert!(!active.read(cx).is_composing());
    });
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn the_zoom_chords_change_the_cell_and_reset_returns_to_the_configured_size(
    cx: &mut TestAppContext,
) {
    let mut runtime = test_runtime();
    let (root, visual) = workspace(&mut runtime, cx);
    let view = visual.read(|cx| active_view(root.read(cx)));
    redraw(visual);
    let configured = candidate_height(visual, &view);

    visual.simulate_keystrokes(&default_chord(KeymapActionId::TerminalZoomIn));
    redraw(visual);
    let zoomed = candidate_height(visual, &view);
    assert!(
        zoomed > configured,
        "zoom in grows the cell the candidate rectangle follows: {configured} -> {zoomed}"
    );

    visual.simulate_keystrokes(&default_chord(KeymapActionId::TerminalZoomOut));
    redraw(visual);
    assert_eq!(
        candidate_height(visual, &view),
        configured,
        "zoom out returns to the configured size"
    );

    visual.simulate_keystrokes(&default_chord(KeymapActionId::TerminalZoomIn));
    visual.simulate_keystrokes(&default_chord(KeymapActionId::TerminalZoomIn));
    redraw(visual);
    assert!(candidate_height(visual, &view) > zoomed);
    visual.simulate_keystrokes(&default_chord(KeymapActionId::TerminalZoomReset));
    redraw(visual);
    assert_eq!(
        candidate_height(visual, &view),
        configured,
        "reset returns to the configured size"
    );
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn a_language_switch_reaches_every_open_link_hint(cx: &mut TestAppContext) {
    let mut runtime = test_runtime();
    let (root, visual) = workspace(&mut runtime, cx);
    let view = visual.read(|cx| active_view(root.read(cx)));
    redraw(visual);
    let english = visual.read(|cx| view.read(cx).link_open_hint().to_string());
    assert!(
        english.contains("Click to open"),
        "the pane starts with the English hint: {english}"
    );

    let config = visual.read(|cx| root.read(cx).factory.config.clone());
    visual.update(|_, cx| {
        config.update(cx, |_, cx| {
            cx.emit(LanguageChanged {
                language: Language::Zh,
            })
        });
    });
    let chinese = visual.read(|cx| view.read(cx).link_open_hint().to_string());
    assert!(
        chinese.contains("点击打开"),
        "the accepted language change reaches the open pane: {chinese}"
    );
    assert_ne!(english, chinese);
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn a_modifier_click_opens_the_link_through_the_platform_adapter(cx: &mut TestAppContext) {
    let recorder = Arc::new(RecordingOpen::default());
    let mut runtime = test_runtime_with_open(Arc::clone(&recorder) as Arc<dyn OpenTargets>);
    let (root, visual) = workspace(&mut runtime, cx);
    let view = visual.read(|cx| active_view(root.read(cx)));
    // Clear the shell's prompt so the first cell is the link.
    let model = visual.read(|cx| view.read(cx).model());
    wait_for_the_shell_to_settle(&model);
    model.write(format!("\x1b[2J\x1b[H{LINK_URI}").as_bytes());
    redraw(visual);

    let bounds = visual
        .read(|cx| view.read(cx).bounds())
        .expect("the pane is laid out");
    // The default page padding is six logical pixels on the left, so this is
    // the middle of the first cell.
    let position = point(bounds.origin.x + px(10.0), bounds.origin.y + px(8.0));
    visual.simulate_mouse_down(position, MouseButton::Left, link_modifiers());
    visual.simulate_mouse_up(position, MouseButton::Left, link_modifiers());
    visual.run_until_parked();

    assert_eq!(recorder.urls(), vec![LINK_URI.to_string()]);
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn a_failed_link_open_reaches_the_user_as_a_toast(cx: &mut TestAppContext) {
    let recorder = Arc::new(RecordingOpen::failing());
    let mut runtime = test_runtime_with_open(Arc::clone(&recorder) as Arc<dyn OpenTargets>);
    let (root, visual) = workspace(&mut runtime, cx);
    let view = visual.read(|cx| active_view(root.read(cx)));
    let model = visual.read(|cx| view.read(cx).model());
    wait_for_the_shell_to_settle(&model);
    model.write(format!("[2J[H{LINK_URI}").as_bytes());
    redraw(visual);

    let bounds = visual
        .read(|cx| view.read(cx).bounds())
        .expect("the pane is laid out");
    let position = point(bounds.origin.x + px(10.0), bounds.origin.y + px(8.0));
    visual.simulate_mouse_down(position, MouseButton::Left, link_modifiers());
    visual.simulate_mouse_up(position, MouseButton::Left, link_modifiers());
    visual.run_until_parked();
    redraw(visual);

    assert!(
        visual.debug_bounds("toast-item-1").is_some(),
        "a link that cannot open has to tell the user instead of failing silently"
    );
    assert!(recorder.urls().is_empty());
    visual.update(|window, _| window.remove_window());
}

/// The platform's link modifier: Command on macOS and Control elsewhere.
fn link_modifiers() -> Modifiers {
    Modifiers {
        platform: cfg!(target_os = "macos"),
        control: !cfg!(target_os = "macos"),
        ..Default::default()
    }
}

/// Records every URL the panes hand to the platform.
#[derive(Default)]
struct RecordingOpen {
    urls: Mutex<Vec<String>>,
    /// Whether an open reports the platform's failure instead of succeeding.
    fail: bool,
}

impl RecordingOpen {
    /// An opener whose every attempt fails, so the failure notice is shown.
    fn failing() -> Self {
        Self {
            urls: Mutex::default(),
            fail: true,
        }
    }

    fn urls(&self) -> Vec<String> {
        self.urls
            .lock()
            .expect("the recording opener is not poisoned")
            .clone()
    }
}

impl OpenTargets for RecordingOpen {
    fn open_url(&self, url: String) -> PlatformFuture<'_, ()> {
        if self.fail {
            return Box::pin(async { Err("no browser is available".to_string()) });
        }
        self.urls
            .lock()
            .expect("the recording opener is not poisoned")
            .push(url);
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
