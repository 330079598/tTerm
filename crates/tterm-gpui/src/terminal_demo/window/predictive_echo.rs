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
use std::time::{Duration, Instant};

use gpui_kit::{Context, Task};
use tokio::sync::mpsc;
use tterm_core::config::AppConfig;
use tterm_terminal::predictive_echo::{
    PredictionScreen, PredictionView, PredictiveEcho, PredictiveEchoMode, PredictiveEchoState,
};
use tterm_terminal::terminal::Terminal;

use super::{Prototype, WindowTab};
use crate::terminal_demo::binding::TabBinding;
use crate::terminal_demo::injection::ObserverId;
use crate::terminal_demo::session::Session;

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
pub(super) struct PredictiveEchoController {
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
    pub(super) fn new(is_ssh: bool, config: &AppConfig) -> Self {
        let start = Instant::now();
        Self::with_now(is_ssh, config, move || {
            start.elapsed().as_secs_f64() * 1000.0
        })
    }

    /// Creates the predictor of a tab whose session never started.
    ///
    /// Nothing can echo in a dead generation, so the controller only keeps the
    /// tab's shape uniform.
    pub(super) fn idle(config: &AppConfig) -> Self {
        Self::new(false, config)
    }

    /// Creates the predictor over a clock a test controls.
    #[cfg(test)]
    pub(super) fn with_clock(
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
    pub(super) fn configure(&mut self, mode: PredictiveEchoMode, threshold_ms: f64) {
        self.mode = mode;
        self.echo.configure(mode, threshold_ms);
    }

    /// Notes bytes the user typed, before they are sent.
    ///
    /// `state` carries the model's mode bits and whether typing may echo here.
    pub(super) fn note_input(
        &mut self,
        bytes: &[u8],
        screen: &impl PredictionScreen,
        state: PredictiveEchoState,
    ) -> Option<PredictionView> {
        if !self.is_ssh {
            return None;
        }
        if self.resized_or_switched(screen, state.normal_screen) {
            // A resize renumbers the columns the guesses were placed on, and
            // the alternate screen belongs to another program entirely.
            self.echo.reset(screen);
        }
        self.track(screen, state.normal_screen);
        let Ok(text) = std::str::from_utf8(bytes) else {
            // A paste that split a character cannot be placed cell by cell, so
            // the guesses are dropped rather than placed wrongly.
            self.echo.reset(screen);
            return None;
        };
        self.echo.note_input(text, screen, state)
    }

    /// Checks the guesses against the model after its output was parsed.
    pub(super) fn on_output_parsed(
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
    pub(super) fn reset(&mut self, screen: &impl PredictionScreen) -> Option<PredictionView> {
        if !self.is_ssh {
            return None;
        }
        self.echo.reset(screen)
    }

    /// Expires overdue guesses and returns what should be drawn.
    pub(super) fn tick(&mut self, screen: &impl PredictionScreen) -> Option<PredictionView> {
        if !self.is_ssh {
            return None;
        }
        self.echo.tick(screen)
    }

    /// The prediction the current mode allows, without checking for echoes.
    pub(super) fn render(&mut self, screen: &impl PredictionScreen) -> Option<PredictionView> {
        if !self.is_ssh {
            return None;
        }
        self.echo.render(screen)
    }

    /// Whether any guess still waits for an echo or the line is in doubt.
    pub(super) fn busy(&self) -> bool {
        self.echo.busy()
    }

    /// Whether this tab types through SSH.
    pub(super) fn is_ssh(&self) -> bool {
        self.is_ssh
    }

    /// Whether parsed output could change a guess.
    ///
    /// A local tab and a tab with nothing waiting reconcile nothing, so the
    /// output wake skips the screen capture for them.
    pub(super) fn observes_output(&self) -> bool {
        self.is_ssh && self.mode != PredictiveEchoMode::Off && self.echo.busy()
    }

    /// Whether a timer currently wakes for an overdue echo.
    pub(super) fn is_ticking(&self) -> bool {
        self.tick_task.as_ref().is_some_and(|task| !task.is_ready())
    }

    /// Drops the expiry timer, which cancels its loop.
    pub(super) fn stop_tick(&mut self) {
        self.tick_task = None;
    }

    /// The mode the current predictions use.
    #[cfg(test)]
    pub(super) fn mode(&self) -> PredictiveEchoMode {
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

/// Attaches the predictive echo a new generation needs.
///
/// An SSH session registers an input observer beside AgentResume's and the
/// password prompt's, so those keep seeing the bytes they stop on. The
/// observer only forwards the bytes; the predictor reads them on the window's
/// own update, where the model and the view are reachable.
pub(super) fn attach_predictive_echo(
    tab_id: usize,
    binding: &TabBinding,
    is_ssh: bool,
    config: &AppConfig,
    cx: &mut Context<Prototype>,
) -> PredictiveEchoController {
    let mut controller = PredictiveEchoController::new(is_ssh, config);
    if !is_ssh {
        return controller;
    }
    let Some(session) = binding.session() else {
        return controller;
    };
    let (sender, mut receiver) = mpsc::unbounded_channel::<Vec<u8>>();
    let observer = Arc::new(move |bytes: &[u8]| {
        if bytes.is_empty() {
            return;
        }
        let _ = sender.send(bytes.to_vec());
    });
    let input_observer = session.add_input_observer(observer);
    controller.session = Some(Arc::clone(&session));
    controller.input_observer = Some(input_observer);
    cx.spawn(async move |prototype, cx| {
        while let Some(bytes) = receiver.recv().await {
            let updated = prototype.update(cx, |prototype, cx| {
                prototype.note_predictive_echo_input(tab_id, &bytes, cx);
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
    pub(super) fn note_predictive_echo_input(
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

    /// Reconciles `tab_id`'s guesses with what its output just drew.
    ///
    /// It runs for a hidden tab too: the echo it waits for arrives whether or
    /// not the pane is in sight, and a guess that confirmed while hidden must
    /// not survive to be drawn later.
    pub(super) fn observe_predictive_echo_output(&mut self, tab_id: usize, cx: &mut Context<Self>) {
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
    pub(super) fn clear_predictive_echo(&mut self, tab_id: usize, cx: &mut Context<Self>) {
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
    pub(super) fn sync_predictive_echo_config(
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
        let Some(model) = session_model(tab) else {
            return false;
        };
        let screen = model.prediction_screen();
        let prediction = tab.predictive_echo.tick(&screen);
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
