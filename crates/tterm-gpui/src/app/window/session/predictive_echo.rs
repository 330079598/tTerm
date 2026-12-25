//! The predicted echo of typing at a remote shell.
//!
//! Ported from `src/components/TerminalTab/predictiveEcho.ts`. What is typed into an
//! SSH session shows at the cursor before the remote's echo comes back, once
//! the link is measurably slow, and goes away again as soon as the real echo
//! arrives or turns out different. The predictor itself lives in
//! [`tterm_terminal::predictive_echo`]; this module owns its per-tab lifetime:
//! the typed bytes, the screen it reads, the live settings, and the expiry
//! timer that ticks only while a guess waits for its echo.
//!
//! A local shell echoes at once, so a local tab registers no input observer
//! and every entry point returns before capturing the screen.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::{Context, Task};
use tokio::sync::mpsc;
use tterm_core::config::AppConfig;
use tterm_terminal::predictive_echo::{
    PredictionScreen, PredictionView, PredictiveEcho, PredictiveEchoMode, PredictiveEchoState,
};
use tterm_terminal::terminal::Terminal;

use super::super::{Prototype, WindowTab};
use crate::app::binding::TabBinding;
use crate::app::injection::ObserverId;
use crate::app::session::Session;

#[cfg(test)]
mod tests;

/// How often guesses are checked for an overdue echo while any wait for one.
///
/// The timer is the only periodic work the predictor asks for, and it stops as
/// soon as no guess waits, so an idle tab schedules nothing.
const TICK_INTERVAL: Duration = Duration::from_millis(100);

/// One tab's predictor and the state that decides whether it may draw.
///
/// Replacing a generation or closing a tab drops the controller, and its
/// [`Drop`] removes the input observer it registered, so no observer outlives
/// the view it served.
pub(in crate::app::window) struct PredictiveEchoController {
    /// The predictor, its mode and its measured round trip.
    echo: PredictiveEcho,
    /// The mode the current predictions use, kept beside the predictor so a
    /// tab that is off does no screen work on output.
    mode: PredictiveEchoMode,
    /// Whether what is typed goes through SSH rather than a local PTY.
    is_ssh: bool,
    /// The column count of the last screen the predictor read, so a resize
    /// that moved the guessed line is noticed before the next key.
    last_cols: Option<usize>,
    /// Whether the last screen the predictor read was the normal one, so
    /// leaving it for the alternate screen resets the guesses.
    was_normal: bool,
    /// Whether the mode allows any guess, shared with the input observer.
    ///
    /// The observer reads it before it captures a screen, so a tab configured
    /// off costs no snapshot on the input path.
    enabled: Arc<AtomicBool>,
    /// The generation whose input the observer receives.
    session: Option<Arc<Session>>,
    /// The observer registered beside AgentResume's and the password prompt's.
    input_observer: Option<ObserverId>,
    /// The expiry timer, present only while a guess waits for its echo.
    tick_task: Option<Task<()>>,
}

impl Drop for PredictiveEchoController {
    fn drop(&mut self) {
        if let (Some(session), Some(observer)) = (self.session.take(), self.input_observer.take()) {
            session.remove_input_observer(observer);
        }
    }
}

impl PredictiveEchoController {
    /// Creates the predictor a tab opens with.
    pub(in crate::app::window) fn new(is_ssh: bool, config: &AppConfig) -> Self {
        Self::new_with_start(is_ssh, config, Instant::now())
    }

    /// Creates the predictor over the `start` instant the input observer shares.
    ///
    /// The observer timestamps the bytes it sees go out, so it and the
    /// predictor must measure from the same instant or the measured round trip
    /// carries whatever offset separates the two clocks.
    pub(in crate::app::window) fn new_with_start(
        is_ssh: bool,
        config: &AppConfig,
        start: Instant,
    ) -> Self {
        Self::with_now(is_ssh, config, move || {
            start.elapsed().as_secs_f64() * 1000.0
        })
    }

    /// Creates the predictor of a tab whose session never started.
    ///
    /// Nothing can echo in a dead generation, so the controller only keeps the
    /// tab's shape uniform.
    pub(in crate::app::window) fn idle(config: &AppConfig) -> Self {
        Self::new(false, config)
    }

    /// Creates the predictor over a clock a test controls.
    #[cfg(test)]
    pub(in crate::app::window) fn with_clock(
        is_ssh: bool,
        config: &AppConfig,
        now: impl Fn() -> f64 + 'static,
    ) -> Self {
        Self::with_now(is_ssh, config, now)
    }

    /// Creates the predictor over `now`, in milliseconds since it started.
    fn with_now(is_ssh: bool, config: &AppConfig, now: impl Fn() -> f64 + 'static) -> Self {
        let mode = PredictiveEchoMode::from_config(&config.predictive_echo);
        Self {
            echo: PredictiveEcho::new(now, mode, f64::from(config.predictive_echo_threshold_ms)),
            mode,
            is_ssh,
            enabled: Arc::new(AtomicBool::new(mode != PredictiveEchoMode::Off)),
            last_cols: None,
            // A session opens on the normal screen, so entering the alternate
            // one later is a change the predictor resets on.
            was_normal: true,
            session: None,
            input_observer: None,
            tick_task: None,
        }
    }

    /// Replaces the configured mode and threshold, keeping the measurements.
    pub(in crate::app::window) fn configure(
        &mut self,
        mode: PredictiveEchoMode,
        threshold_ms: f64,
    ) {
        self.mode = mode;
        self.echo.configure(mode, threshold_ms);
        // The observer checks this before it captures a screen, so it must see
        // the new mode before the next keystroke reaches it.
        self.enabled
            .store(mode != PredictiveEchoMode::Off, Ordering::Release);
    }

    /// The flag the input observer checks before it captures a screen.
    fn enabled_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.enabled)
    }

    /// Notes bytes the user typed, before they are sent.
    ///
    /// `state` carries the model's mode bits and whether typing may echo here.
    /// Only tests call this: the input observer knows when the bytes went out
    /// and uses [`PredictiveEchoController::note_input_at`] instead.
    #[cfg(test)]
    pub(in crate::app::window) fn note_input(
        &mut self,
        bytes: &[u8],
        screen: &impl PredictionScreen,
        state: PredictiveEchoState,
    ) -> Option<PredictionView> {
        if !self.is_ssh {
            return None;
        }
        let text = self.input_text(bytes, screen, state.normal_screen)?;
        self.echo.note_input(text, screen, state)
    }

    /// Notes bytes the user typed at `at_ms`, the instant they went out.
    ///
    /// The input observer passes the time it captured before the bytes reached
    /// SSH, so the measured round trip is not shortened by however long the
    /// bytes waited in the window's task queue before they were predicted.
    pub(in crate::app::window) fn note_input_at(
        &mut self,
        bytes: &[u8],
        screen: &impl PredictionScreen,
        state: PredictiveEchoState,
        at_ms: f64,
    ) -> Option<PredictionView> {
        if !self.is_ssh {
            return None;
        }
        let text = self.input_text(bytes, screen, state.normal_screen)?;
        self.echo.note_input_at(text, screen, state, at_ms)
    }

    /// Drops the guesses a moved screen makes stale, then decodes the bytes.
    ///
    /// Returns none for bytes that are not UTF-8: a paste that split a
    /// character cannot be placed cell by cell.
    fn input_text<'a>(
        &mut self,
        bytes: &'a [u8],
        screen: &impl PredictionScreen,
        normal: bool,
    ) -> Option<&'a str> {
        if self.resized_or_switched(screen, normal) {
            // A resize renumbers the columns the guesses were placed on, and
            // the alternate screen belongs to another program entirely.
            self.echo.reset(screen);
        }
        self.track(screen, normal);
        match std::str::from_utf8(bytes) {
            Ok(text) => Some(text),
            Err(_) => {
                // The guesses cannot be placed on a partial character, so they
                // are dropped rather than placed wrongly.
                self.echo.reset(screen);
                None
            }
        }
    }

    /// Checks the guesses against the model after its output was parsed.
    pub(in crate::app::window) fn on_output_parsed(
        &mut self,
        screen: &impl PredictionScreen,
        state: PredictiveEchoState,
    ) -> Option<PredictionView> {
        if !self.is_ssh {
            return None;
        }
        let normal = state.normal_screen;
        let view = if self.resized_or_switched(screen, normal) {
            self.echo.reset(screen)
        } else {
            self.echo.on_output_parsed(screen)
        };
        self.track(screen, normal);
        view
    }

    /// Drops every guess, as a resize, a buffer change or a prompt asks for.
    pub(in crate::app::window) fn reset(
        &mut self,
        screen: &impl PredictionScreen,
    ) -> Option<PredictionView> {
        if !self.is_ssh {
            return None;
        }
        self.echo.reset(screen)
    }

    /// Expires overdue guesses and returns what should be drawn.
    ///
    /// A resize or a switch to the alternate screen is checked here as well as
    /// on typing, because the rows the guesses were placed on are already gone
    /// by the time the next key arrives.
    pub(in crate::app::window) fn tick(
        &mut self,
        screen: &impl PredictionScreen,
        state: PredictiveEchoState,
    ) -> Option<PredictionView> {
        if !self.is_ssh {
            return None;
        }
        let normal = state.normal_screen;
        let view = if self.resized_or_switched(screen, normal) {
            self.echo.reset(screen)
        } else {
            self.echo.tick(screen)
        };
        self.track(screen, normal);
        view
    }

    /// The prediction the current mode allows, without checking for echoes.
    pub(in crate::app::window) fn render(
        &mut self,
        screen: &impl PredictionScreen,
    ) -> Option<PredictionView> {
        if !self.is_ssh {
            return None;
        }
        self.echo.render(screen)
    }

    /// Whether any guess still waits for an echo or the line is in doubt.
    pub(in crate::app::window) fn busy(&self) -> bool {
        self.echo.busy()
    }

    /// Whether this tab types through SSH.
    pub(in crate::app::window) fn is_ssh(&self) -> bool {
        self.is_ssh
    }

    /// Whether parsed output could change a guess.
    ///
    /// A local tab and a tab with nothing waiting reconcile nothing, so the
    /// output wake skips the screen capture for them.
    pub(in crate::app::window) fn observes_output(&self) -> bool {
        self.is_ssh && self.mode != PredictiveEchoMode::Off && self.echo.busy()
    }

    /// Whether a timer currently wakes for an overdue echo.
    pub(in crate::app::window) fn is_ticking(&self) -> bool {
        self.tick_task.as_ref().is_some_and(|task| !task.is_ready())
    }

    /// Drops the expiry timer, which cancels its loop.
    pub(in crate::app::window) fn stop_tick(&mut self) {
        self.tick_task = None;
    }

    /// The mode the current predictions use.
    #[cfg(test)]
    pub(in crate::app::window) fn mode(&self) -> PredictiveEchoMode {
        self.mode
    }

    /// Whether the screen rearranged the line the guesses sit on.
    fn resized_or_switched(&self, screen: &impl PredictionScreen, normal: bool) -> bool {
        self.last_cols.is_some_and(|cols| cols != screen.cols()) || (!normal && self.was_normal)
    }

    /// Remembers the screen the next key is placed on.
    fn track(&mut self, screen: &impl PredictionScreen, normal: bool) {
        self.last_cols = Some(screen.cols());
        self.was_normal = normal;
    }
}

/// What the model showed when the observer saw the user's bytes.
///
/// The observer runs before the write reaches SSH, so this snapshot predates
/// the echo the prediction will be reconciled against. The mode bits are
/// captured beside the screen because `can_predict` depends on the tab's
/// password prompt and is only known when the window updates.
pub(in crate::app::window) struct ObservedInput<S: PredictionScreen> {
    bytes: Vec<u8>,
    at_ms: f64,
    screen: S,
    state: PredictiveEchoState,
    content_version: u64,
}

/// Attaches the predictive echo a new generation needs.
///
/// An SSH session registers an input observer beside AgentResume's and the
/// password prompt's, so those keep seeing the bytes they stop on. The input
/// path notifies its observers before it writes, so the observer captures the
/// screen and the send time here rather than in the window's update: the RTT
/// it measures then starts when the keys left, not when a queued task ran.
pub(in crate::app::window) fn attach_predictive_echo(
    tab_id: usize,
    binding: &TabBinding,
    is_ssh: bool,
    config: &AppConfig,
    cx: &mut Context<Prototype>,
) -> PredictiveEchoController {
    let start = Instant::now();
    let mut controller = PredictiveEchoController::new_with_start(is_ssh, config, start);
    if !is_ssh {
        return controller;
    }
    let Some(session) = binding.session() else {
        return controller;
    };
    let model = session.model();
    let enabled = controller.enabled_flag();
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let observer = Arc::new(move |bytes: &[u8]| {
        if bytes.is_empty() || !enabled.load(Ordering::Acquire) {
            return;
        }
        let at_ms = start.elapsed().as_secs_f64() * 1000.0;
        let screen = model.prediction_screen();
        let state = screen.state(true);
        let content_version = screen.content_version();
        let _ = sender.send(ObservedInput {
            bytes: bytes.to_vec(),
            at_ms,
            screen,
            state,
            content_version,
        });
    });
    let input_observer = session.add_input_observer(observer);
    controller.session = Some(Arc::clone(&session));
    controller.input_observer = Some(input_observer);
    cx.spawn(async move |prototype, cx| {
        while let Some(observed) = receiver.recv().await {
            let updated = prototype.update(cx, |prototype, cx| {
                prototype.note_observed_predictive_echo_input(tab_id, observed, cx);
            });
            if updated.is_err() {
                break;
            }
        }
    })
    .detach();
    controller
}

/// Whether what is typed at this tab's cursor may echo at a line editor.
///
/// It takes an SSH session with no password prompt at the cursor: a prompt
/// that masks its input would draw the typed keys where the password is.
fn can_predict(tab: &WindowTab) -> bool {
    tab.predictive_echo.is_ssh() && !tab.password_prompt.is_at_password_prompt()
}

/// The model of a tab's current generation, when it has one.
fn session_model(tab: &WindowTab) -> Option<Arc<Terminal>> {
    let binding = tab.binding.as_ref()?;
    let session = binding.session()?;
    Some(session.model())
}

impl Prototype {
    /// Notes what the user typed into `tab_id` and shows its predicted echo.
    ///
    /// Only tests call this; the keyboard reaches the predictor through the
    /// generation's input observer, which knows when the bytes went out.
    #[cfg(test)]
    pub(in crate::app::window) fn note_predictive_echo_input(
        &mut self,
        tab_id: usize,
        bytes: &[u8],
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get_mut(tab_id) else {
            return;
        };
        let can_predict = can_predict(tab);
        let Some(model) = session_model(tab) else {
            return;
        };
        let screen = model.prediction_screen();
        let prediction = tab
            .predictive_echo
            .note_input(bytes, &screen, screen.state(can_predict));
        tab.view
            .update(cx, |view, cx| view.set_predictive_echo(prediction, cx));
        self.ensure_predictive_echo_tick(tab_id, cx);
    }

    /// Notes bytes the input observer saw go out and shows their prediction.
    ///
    /// The snapshot the observer took predates the write, so on a link fast
    /// enough for the echo to land before this update runs, the model has
    /// already moved past it. Reconciling against the live screen first keeps
    /// that echo from leaving a guess behind that nothing will clear.
    pub(in crate::app::window) fn note_observed_predictive_echo_input<S: PredictionScreen>(
        &mut self,
        tab_id: usize,
        observed: ObservedInput<S>,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get_mut(tab_id) else {
            return;
        };
        let can_predict = can_predict(tab);
        let Some(model) = session_model(tab) else {
            return;
        };
        let state = PredictiveEchoState {
            can_predict,
            ..observed.state
        };
        let mut prediction = tab.predictive_echo.note_input_at(
            &observed.bytes,
            &observed.screen,
            state,
            observed.at_ms,
        );
        if tab.predictive_echo.observes_output() {
            let live_screen = model.prediction_screen();
            if live_screen.content_version() != observed.content_version {
                prediction = tab
                    .predictive_echo
                    .on_output_parsed(&live_screen, live_screen.state(can_predict));
            }
        }
        tab.view
            .update(cx, |view, cx| view.set_predictive_echo(prediction, cx));
        self.ensure_predictive_echo_tick(tab_id, cx);
    }

    /// Reconciles `tab_id`'s guesses with what its output just drew.
    ///
    /// It runs for a hidden tab too: the echo it waits for arrives whether or
    /// not the pane is in sight, and a guess that confirmed while hidden must
    /// not survive to be drawn later.
    pub(in crate::app::window) fn observe_predictive_echo_output(
        &mut self,
        tab_id: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get_mut(tab_id) else {
            return;
        };
        if !tab.predictive_echo.observes_output() {
            return;
        }
        let can_predict = can_predict(tab);
        let Some(model) = session_model(tab) else {
            return;
        };
        let screen = model.prediction_screen();
        let prediction = tab
            .predictive_echo
            .on_output_parsed(&screen, screen.state(can_predict));
        tab.view
            .update(cx, |view, cx| view.set_predictive_echo(prediction, cx));
        self.ensure_predictive_echo_tick(tab_id, cx);
    }

    /// Drops `tab_id`'s guesses and clears what its pane draws.
    ///
    /// A password prompt calls this as it opens, so nothing typed before it
    /// stays predicted over the prompt row.
    pub(in crate::app::window) fn clear_predictive_echo(
        &mut self,
        tab_id: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get_mut(tab_id) else {
            return;
        };
        let prediction = match session_model(tab) {
            Some(model) => {
                let screen = model.prediction_screen();
                tab.predictive_echo.reset(&screen)
            }
            None => None,
        };
        tab.view
            .update(cx, |view, cx| view.set_predictive_echo(prediction, cx));
        self.ensure_predictive_echo_tick(tab_id, cx);
    }

    /// Applies a Connection settings edit to every open tab in place.
    ///
    /// The predictor keeps its measurements across an edit, so a tab that was
    /// already measuring a slow link shows or hides its guesses at once
    /// instead of waiting for the next keystroke.
    pub(in crate::app::window) fn sync_predictive_echo_config(
        &mut self,
        mode: PredictiveEchoMode,
        threshold_ms: f64,
        cx: &mut Context<Self>,
    ) {
        let ids: Vec<usize> = self.tabs.ordered().map(|(id, _)| id).collect();
        for id in ids {
            let Some(tab) = self.tabs.get_mut(id) else {
                continue;
            };
            tab.predictive_echo.configure(mode, threshold_ms);
            if let Some(model) = session_model(tab) {
                let screen = model.prediction_screen();
                let prediction = tab.predictive_echo.render(&screen);
                tab.view
                    .update(cx, |view, cx| view.set_predictive_echo(prediction, cx));
            }
            self.ensure_predictive_echo_tick(id, cx);
        }
    }

    /// Expires `tab_id`'s overdue guesses and returns whether any still wait.
    fn tick_predictive_echo(&mut self, tab_id: usize, cx: &mut Context<Self>) -> bool {
        let Some(tab) = self.tabs.get_mut(tab_id) else {
            return false;
        };
        let can_predict = can_predict(tab);
        let Some(model) = session_model(tab) else {
            return false;
        };
        let screen = model.prediction_screen();
        let prediction = tab.predictive_echo.tick(&screen, screen.state(can_predict));
        tab.view
            .update(cx, |view, cx| view.set_predictive_echo(prediction, cx));
        tab.predictive_echo.busy()
    }

    /// Runs the expiry timer exactly while `tab_id` waits for an echo.
    fn ensure_predictive_echo_tick(&mut self, tab_id: usize, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(tab_id) else {
            return;
        };
        if !tab.predictive_echo.busy() {
            // An idle tab keeps no timer, which is what makes prediction cost
            // nothing once every guess has been confirmed or dropped.
            tab.predictive_echo.stop_tick();
            return;
        }
        if tab.predictive_echo.is_ticking() {
            return;
        }
        tab.predictive_echo.tick_task = Some(cx.spawn(async move |prototype, cx| {
            loop {
                cx.background_executor().timer(TICK_INTERVAL).await;
                let mut waiting = false;
                let updated = prototype.update(cx, |prototype, cx| {
                    waiting = prototype.tick_predictive_echo(tab_id, cx);
                });
                if updated.is_err() || !waiting {
                    break;
                }
            }
            // The loop ends only when no guess waits any more, so the tab
            // drops the handle that kept it running.
            let _ = prototype.update(cx, |prototype, _| {
                if let Some(tab) = prototype.tabs.get_mut(tab_id) {
                    tab.predictive_echo.stop_tick();
                }
            });
        }));
    }
}
