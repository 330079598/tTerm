//! Tests for the predicted echo controller and its window wiring.
//!
//! The controller cases run against the production model and a clock the test
//! advances, so a slow link, a resize and an overdue echo need no waiting, and
//! against the escape sequences a program really sends for the alternate
//! screen, a hidden cursor and mouse tracking.
//!
//! The window cases drive the production [`Prototype`] with a real local PTY
//! that is turned into an SSH generation, and with a Connection save written
//! by a recording writer, so the mode reaches open tabs in place.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext, VisualTestContext};
use tterm_core::config::AppConfig;
use tterm_core::config::connection_file::ConnectionSettingsEdit;
use tterm_terminal::grid::{CellSize, GridSize};
use tterm_terminal::predictive_echo::{PredictionView, PredictiveEchoMode};
use tterm_terminal::terminal::{Config, Terminal};

use super::PredictiveEchoController;
use crate::config_state::ConfigState;
use crate::config_state::connection::ConnectionSettingsWriter;
use crate::terminal_demo::command::CommandSpec;
use crate::terminal_demo::runtime::{GpuiRuntime, test_runtime};
use crate::terminal_demo::window::Prototype;
use crate::terminal_demo::window::generation::GenerationKind;
use crate::terminal_demo::window::split_session_tests::make_workspace_with_config_state;

// ---------------------------------------------------------------------------
// Controller cases
// ---------------------------------------------------------------------------

/// A model wide enough for the keystrokes a smoothing test types.
fn model() -> Terminal {
    Terminal::new(
        Config {
            scrollback: 20,
            ..Config::default()
        },
        GridSize::new(80, 4),
        CellSize::new(8, 16),
    )
}

fn configured(mode: &str, threshold_ms: u16) -> AppConfig {
    AppConfig {
        predictive_echo: mode.to_string(),
        predictive_echo_threshold_ms: threshold_ms,
        ..AppConfig::default()
    }
}

/// One tab's predictor over a real model and a clock the test advances.
struct Harness {
    clock: Rc<Cell<f64>>,
    model: Terminal,
    echo: PredictiveEchoController,
}

impl Harness {
    fn new(mode: &str, threshold_ms: u16) -> Self {
        Self::with_ssh(true, mode, threshold_ms)
    }

    fn with_ssh(is_ssh: bool, mode: &str, threshold_ms: u16) -> Self {
        let clock = Rc::new(Cell::new(0.0));
        let read = Rc::clone(&clock);
        let config = configured(mode, threshold_ms);
        let echo = PredictiveEchoController::with_clock(is_ssh, &config, move || read.get());
        Self {
            clock,
            model: model(),
            echo,
        }
    }

    fn advance(&self, milliseconds: f64) {
        self.clock.set(self.clock.get() + milliseconds);
    }

    /// Types `keys` before they reach the remote and returns what is drawn.
    fn type_keys(&mut self, keys: &str) -> Option<PredictionView> {
        let screen = self.model.prediction_screen();
        self.echo
            .note_input(keys.as_bytes(), &screen, screen.state(true))
    }

    /// Types `keys` while the tab waits at a password prompt.
    fn type_at_prompt(&mut self, keys: &str) -> Option<PredictionView> {
        let screen = self.model.prediction_screen();
        self.echo
            .note_input(keys.as_bytes(), &screen, screen.state(false))
    }

    /// Types `keys` and delivers their echo `rtt_ms` later.
    fn type_and_echo(&mut self, keys: &str, rtt_ms: f64) {
        self.type_keys(keys);
        self.advance(rtt_ms);
        self.model.write(keys.as_bytes());
        self.reconcile();
    }

    /// Delivers output the remote sent and returns what should be drawn.
    fn reconcile(&mut self) -> Option<PredictionView> {
        let screen = self.model.prediction_screen();
        self.echo.on_output_parsed(&screen, screen.state(true))
    }

    fn tick(&mut self) -> Option<PredictionView> {
        let screen = self.model.prediction_screen();
        self.echo.tick(&screen)
    }
}

/// The cells a view draws and the cursor column it leaves, or nothing at all.
fn drawn(view: Option<PredictionView>) -> (String, Option<usize>) {
    match view {
        None => (String::new(), None),
        Some(view) => (
            view.cells.iter().map(|cell| cell.char.as_str()).collect(),
            Some(view.cursor_col),
        ),
    }
}

#[test]
fn a_key_shows_once_the_line_echoed_one_and_goes_away_with_the_real_echo() {
    let mut harness = Harness::new("always", 30);
    harness.model.write(b"$ ");
    assert_eq!(
        drawn(harness.type_keys("l")),
        (String::new(), None),
        "nothing may be guessed before the first measured echo"
    );
    harness.advance(100.0);
    harness.model.write(b"l");
    assert_eq!(drawn(harness.reconcile()), (String::new(), None));

    assert_eq!(drawn(harness.type_keys("s")), ("s".to_string(), Some(4)));
    assert!(harness.echo.busy());

    harness.model.write(b"s");
    assert_eq!(
        drawn(harness.reconcile()),
        (String::new(), None),
        "the real echo replaces the guess"
    );
    assert!(!harness.echo.busy());
}

#[test]
fn auto_mode_stays_hidden_until_the_measured_round_trip_crosses_the_threshold() {
    let mut harness = Harness::new("auto", 100);
    harness.model.write(b"$ ");
    harness.type_and_echo("a", 80.0);
    assert_eq!(
        drawn(harness.type_keys("b")),
        (String::new(), None),
        "80 ms is below the 100 ms threshold"
    );

    // The echo of that key takes five times as long, which drags the smoothed
    // round trip past the threshold.
    harness.advance(400.0);
    harness.model.write(b"b");
    harness.reconcile();
    assert_eq!(drawn(harness.type_keys("c")), ("c".to_string(), Some(5)));
}

#[test]
fn a_link_near_the_threshold_keeps_its_predictions_until_it_is_clearly_faster() {
    let mut harness = Harness::new("auto", 100);
    harness.model.write(b"$ ");
    harness.type_and_echo("a", 120.0);
    // 75 ms is below the threshold but above two thirds of it, so the slow
    // mark holds.
    for _ in 0..5 {
        harness.type_and_echo("b", 75.0);
    }
    assert_eq!(drawn(harness.type_keys("c")), ("c".to_string(), Some(9)));
    harness.advance(75.0);
    harness.model.write(b"c");
    harness.reconcile();

    for _ in 0..30 {
        harness.type_and_echo("d", 40.0);
    }
    assert_eq!(
        drawn(harness.type_keys("e")),
        (String::new(), None),
        "two thirds of the threshold clears the slow mark"
    );
}

#[test]
fn off_mode_never_shows_a_prediction() {
    let mut harness = Harness::new("off", 30);
    harness.model.write(b"$ ");
    harness.type_and_echo("a", 100.0);
    assert_eq!(drawn(harness.type_keys("b")), (String::new(), None));
    assert!(!harness.echo.busy(), "an off predictor keeps no guess");
    assert!(
        !harness.echo.observes_output(),
        "an off tab does no output work"
    );
}

#[test]
fn a_local_tab_never_predicts_and_does_no_output_work() {
    let mut harness = Harness::with_ssh(false, "always", 30);
    harness.model.write(b"$ ");
    harness.model.write(b"l");
    assert_eq!(drawn(harness.type_keys("s")), (String::new(), None));
    assert_eq!(drawn(harness.reconcile()), (String::new(), None));
    assert!(!harness.echo.busy());
    assert!(!harness.echo.observes_output());
    assert!(!harness.echo.is_ticking());
}

#[test]
fn a_password_prompt_rules_out_its_row_until_the_line_ends() {
    for ending in ["\r", "\u{0003}", "\u{0004}"] {
        let mut harness = Harness::new("always", 30);
        harness.model.write(b"Password: ");
        assert_eq!(drawn(harness.type_at_prompt("p")), (String::new(), None));
        assert_eq!(
            drawn(harness.type_keys("s")),
            (String::new(), None),
            "{ending:?} still belongs to the masked row"
        );

        harness.type_keys(ending);
        harness.model.write(b"\r\n$ ");
        harness.type_and_echo("l", 100.0);
        assert_eq!(
            drawn(harness.type_keys("s")),
            ("s".to_string(), Some(4)),
            "{ending:?} ends the line and lets the next one be predicted"
        );
    }
}

#[test]
fn leaving_the_normal_screen_drops_the_guess() {
    let mut harness = Harness::new("always", 30);
    harness.model.write(b"$ ");
    harness.type_and_echo("l", 100.0);
    assert_eq!(drawn(harness.type_keys("s")), ("s".to_string(), Some(4)));

    harness.model.write(b"\x1b[?1049h");
    assert_eq!(drawn(harness.reconcile()), (String::new(), None));
    assert!(!harness.echo.busy());
}

#[test]
fn a_program_that_hides_the_cursor_gets_no_guess() {
    let mut harness = Harness::new("always", 30);
    harness.model.write(b"$ ");
    harness.type_and_echo("l", 100.0);
    harness.model.write(b"\x1b[?25l");
    assert_eq!(drawn(harness.type_keys("s")), (String::new(), None));
}

#[test]
fn a_program_that_tracks_the_mouse_gets_no_guess() {
    let mut harness = Harness::new("always", 30);
    harness.model.write(b"$ ");
    harness.type_and_echo("l", 100.0);
    harness.model.write(b"\x1b[?1000h");
    assert_eq!(drawn(harness.type_keys("s")), (String::new(), None));
}

#[test]
fn a_grid_resize_drops_the_guess_placed_on_the_old_columns() {
    let mut harness = Harness::new("always", 30);
    harness.model.write(b"$ ");
    harness.type_and_echo("l", 100.0);
    assert_eq!(drawn(harness.type_keys("s")), ("s".to_string(), Some(4)));

    harness
        .model
        .resize(GridSize::new(40, 4), CellSize::new(8, 16));
    assert_eq!(drawn(harness.reconcile()), (String::new(), None));
    assert!(!harness.echo.busy());
}

#[test]
fn an_overdue_guess_expires_and_leaves_the_predictor_idle() {
    let mut harness = Harness::new("always", 30);
    harness.model.write(b"$ ");
    harness.type_and_echo("l", 100.0);
    assert_eq!(drawn(harness.type_keys("s")), ("s".to_string(), Some(4)));
    assert!(harness.echo.busy());

    // The timeout is two seconds, or four round trips when those are longer.
    harness.advance(3000.0);
    assert_eq!(drawn(harness.tick()), (String::new(), None));
    assert!(!harness.echo.busy());
}

#[test]
fn bytes_that_are_not_utf8_drop_the_guess_instead_of_placing_it() {
    let mut harness = Harness::new("always", 30);
    harness.model.write(b"$ ");
    harness.type_and_echo("l", 100.0);
    assert_eq!(drawn(harness.type_keys("s")), ("s".to_string(), Some(4)));

    let screen = harness.model.prediction_screen();
    assert_eq!(
        drawn(
            harness
                .echo
                .note_input(&[0x80, 0x81], &screen, screen.state(true))
        ),
        (String::new(), None)
    );
    assert!(!harness.echo.busy());
}

// ---------------------------------------------------------------------------
// Window wiring
// ---------------------------------------------------------------------------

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

/// A window with one real local shell and a Connection writer a test controls.
struct WindowHarness<'a> {
    _runtime: GpuiRuntime,
    root: Entity<Prototype>,
    config: Entity<ConfigState>,
    visual: &'a mut VisualTestContext,
    writes: Arc<Mutex<Vec<ConnectionSettingsEdit>>>,
}

fn window_harness<'a>(cx: &'a mut TestAppContext, config: AppConfig) -> WindowHarness<'a> {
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
    let recorded = Arc::clone(&writes);
    let writer: ConnectionSettingsWriter = Arc::new(move |edit| {
        recorded
            .lock()
            .expect("the recorded writes")
            .push(edit.clone());
        let mut saved = AppConfig::default();
        edit.apply_to_config(&mut saved)?;
        Ok(saved)
    });
    let handle = runtime._runtime.handle();
    let config = cx.update(|cx| {
        cx.new(|_| ConfigState::with_connection_settings_writer(config, handle, writer))
    });
    let (root, visual) = cx.add_window_view(|_, cx| {
        make_workspace_with_config_state(&runtime, events, shell(), config.clone(), cx)
    });
    WindowHarness {
        _runtime: runtime,
        root,
        config,
        visual,
        writes,
    }
}

impl WindowHarness<'_> {
    fn tab_id(&self) -> usize {
        self.root
            .read_with(self.visual, |workspace, _| workspace.tabs.active_id())
    }

    fn render(&mut self) {
        self.visual.update(|window, cx| window.render_frame(cx));
    }

    fn pump(&mut self) {
        self.visual.run_until_parked();
        self.render();
    }

    fn advance(&mut self, duration: Duration) {
        self.visual.executor().advance_clock(duration);
        self.pump();
    }

    /// Saves one Connection edit and waits for the window to follow it.
    async fn save(&mut self, edit: ConnectionSettingsEdit) {
        let saved = self.visual.update(|_, cx| {
            self.config
                .update(cx, |state, cx| state.save_connection_settings(edit, cx))
        });
        let result = saved.await;
        assert!(result.is_ok(), "the recorded edit is accepted: {result:?}");
        self.pump();
    }

    fn model(&self, tab_id: usize) -> Arc<Terminal> {
        self.root.read_with(self.visual, |workspace, _| {
            workspace
                .tabs
                .get(tab_id)
                .and_then(|tab| tab.binding.as_ref())
                .and_then(|binding| binding.session())
                .expect("a session")
                .model()
        })
    }

    fn session_nonce(&self, tab_id: usize) -> u32 {
        self.root.read_with(self.visual, |workspace, _| {
            workspace
                .tabs
                .get(tab_id)
                .and_then(|tab| tab.binding.as_ref())
                .and_then(|binding| binding.session())
                .expect("a session")
                .session_nonce()
        })
    }

    fn mode(&self, tab_id: usize) -> PredictiveEchoMode {
        self.root.read_with(self.visual, |workspace, _| {
            workspace
                .tabs
                .get(tab_id)
                .expect("the tab")
                .predictive_echo
                .mode()
        })
    }

    fn ticking(&self, tab_id: usize) -> bool {
        self.root.read_with(self.visual, |workspace, _| {
            workspace
                .tabs
                .get(tab_id)
                .expect("the tab")
                .predictive_echo
                .is_ticking()
        })
    }

    fn prediction(&self, tab_id: usize) -> Option<PredictionView> {
        self.root.read_with(self.visual, |workspace, cx| {
            workspace
                .tabs
                .get(tab_id)?
                .view
                .read(cx)
                .predictive_echo()
                .cloned()
        })
    }

    /// Turns the tab into an SSH generation over the same local PTY.
    fn install_ssh_generation(&mut self, tab_id: usize) {
        let installed = self.visual.update(|_, cx| {
            self.root.update(cx, |workspace, cx| {
                let binding = workspace
                    .tabs
                    .get(tab_id)
                    .and_then(|tab| tab.binding.clone())
                    .expect("a binding");
                workspace.install_generation(tab_id, binding, GenerationKind::Ssh, cx)
            })
        });
        assert!(installed, "the generation installs over the live session");
        self.pump();
    }

    /// Waits for the shell's first draw and for it to go quiet.
    ///
    /// The wait is capped, so a shell that draws nothing only costs a short
    /// pause instead of a failed test.
    fn settle_shell(&mut self, tab_id: usize) {
        let model = self.model(tab_id);
        let deadline = Instant::now() + Duration::from_secs(2);
        while screen_text(&model).trim().is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_millis(50));
    }

    /// Types `keys` at the tab's cursor without sending them.
    fn type_keys(&mut self, tab_id: usize, keys: &str) {
        let bytes = keys.as_bytes().to_vec();
        self.visual.update(|_, cx| {
            self.root.update(cx, |workspace, cx| {
                workspace.note_predictive_echo_input(tab_id, &bytes, cx);
            });
        });
    }

    /// Delivers the remote's echo of `keys`.
    fn echo(&mut self, tab_id: usize, keys: &str) {
        self.model(tab_id).write(keys.as_bytes());
        self.visual.update(|_, cx| {
            self.root.update(cx, |workspace, cx| {
                workspace.observe_predictive_echo_output(tab_id, cx);
            });
        });
    }
}

fn screen_text(model: &Terminal) -> String {
    model
        .snapshot()
        .rows()
        .iter()
        .flat_map(|row| row.cells())
        .map(|cell| cell.ch)
        .collect()
}

#[gpui_kit::test]
async fn a_connection_edit_changes_the_mode_of_open_tabs_without_restarting_them(
    cx: &mut TestAppContext,
) {
    let mut harness = window_harness(cx, AppConfig::default());
    harness.render();
    let tab_id = harness.tab_id();
    let model = harness.model(tab_id);
    let nonce = harness.session_nonce(tab_id);
    assert_eq!(harness.mode(tab_id), PredictiveEchoMode::Auto);

    harness
        .save(ConnectionSettingsEdit {
            predictive_echo: Some("off".to_string()),
            ..ConnectionSettingsEdit::default()
        })
        .await;
    assert_eq!(harness.mode(tab_id), PredictiveEchoMode::Off);

    harness
        .save(ConnectionSettingsEdit {
            predictive_echo: Some("always".to_string()),
            predictive_echo_threshold_ms: Some(80),
            ..ConnectionSettingsEdit::default()
        })
        .await;
    assert_eq!(harness.mode(tab_id), PredictiveEchoMode::Always);
    assert_eq!(
        harness.session_nonce(tab_id),
        nonce,
        "the edit keeps the running generation"
    );
    assert!(
        Arc::ptr_eq(&model, &harness.model(tab_id)),
        "the edit keeps the model of the running generation"
    );
    assert_eq!(harness.writes.lock().expect("the recorded writes").len(), 2);
}

#[gpui_kit::test]
fn the_expiry_timer_runs_only_while_a_guess_waits_for_its_echo(cx: &mut TestAppContext) {
    let config = configured("always", 30);
    let mut harness = window_harness(cx, config);
    harness.render();
    let tab_id = harness.tab_id();
    harness.install_ssh_generation(tab_id);
    harness.settle_shell(tab_id);
    // The test draws the prompt it predicts on, so the shell's own output is
    // not part of the screen it reads.
    harness.model(tab_id).write(b"\x1b[2J\x1b[H$ ");
    harness.pump();
    assert!(!harness.ticking(tab_id), "an idle tab schedules no timer");

    harness.type_keys(tab_id, "l");
    assert!(harness.ticking(tab_id), "a waiting guess arms the timer");
    assert_eq!(drawn(harness.prediction(tab_id)), (String::new(), None));

    harness.echo(tab_id, "l");
    assert!(
        !harness.ticking(tab_id),
        "the confirmed guess stops the timer"
    );

    harness.type_keys(tab_id, "s");
    assert_eq!(
        drawn(harness.prediction(tab_id)),
        ("s".to_string(), Some(4)),
        "the pane draws the predicted echo"
    );
    assert!(harness.ticking(tab_id));

    harness.echo(tab_id, "s");
    assert_eq!(drawn(harness.prediction(tab_id)), (String::new(), None));
    assert!(!harness.ticking(tab_id));

    harness.advance(Duration::from_millis(500));
    assert!(
        !harness.ticking(tab_id),
        "nothing re-arms the timer once the guesses are gone"
    );
}
