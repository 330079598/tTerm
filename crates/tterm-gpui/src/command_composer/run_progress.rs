//! The line-by-line run above the compose bar: where it has got to, the line
//! it is on, and the retry, continue, stop and dismiss actions.
//!
//! The run itself is the core's state machine. This module translates the
//! prompt reports the terminal sends into the events that drive it, and draws the
//! strip the bar shows while a run belongs to the current tab.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, Role, Stateful, Window, div, px};
use tterm_core::composer::run::{
    ComposerPromptEvent as CoreComposerPromptEvent, ComposerRun, RunLineStatus, RunPhase,
    continue_run, is_run_active, retry_line, stop_run,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{BAN, CHECK, SQUARE, X, icon};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::spinner::spinner;
use tterm_ui::tokens::gpui::hsla;

use super::CommandComposerView;
use crate::terminal_demo::injection::ComposerPromptEvent as InjectionPromptEvent;

/// The strip's selector.
pub const COMMAND_COMPOSER_RUN_ID: &str = "command-composer-run";
/// The strip's retry button.
pub const COMMAND_COMPOSER_RUN_RETRY_ID: &str = "command-composer-run-retry";
/// The strip's continue button.
pub const COMMAND_COMPOSER_RUN_CONTINUE_ID: &str = "command-composer-run-continue";
/// The strip's stop button.
pub const COMMAND_COMPOSER_RUN_STOP_ID: &str = "command-composer-run-stop";
/// The strip's dismiss button.
pub const COMMAND_COMPOSER_RUN_DISMISS_ID: &str = "command-composer-run-dismiss";

/// The core event one terminal prompt report becomes.
///
/// The terminal also reports that a command started, which is not a prompt and
/// needs no event of its own: the run is already waiting for the prompt that
/// follows it.
pub fn translate_event(event: &InjectionPromptEvent) -> Option<CoreComposerPromptEvent> {
    match event {
        InjectionPromptEvent::Prompt { exit_code } => {
            let code =
                exit_code.map(|code| code.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32);
            Some(CoreComposerPromptEvent::Prompt {
                exit_code: code,
                started_command: None,
                status: code,
            })
        }
        InjectionPromptEvent::CommandStarted => None,
    }
}

/// Renders the run strip for the current tab, if that tab has a run.
pub(super) fn render(
    view: &mut CommandComposerView,
    cx: &mut Context<CommandComposerView>,
) -> Option<AnyElement> {
    let run = view.current_run()?.clone();
    let colors = view.theme.colors;
    let summary = summary(view, cx, &run);
    let mut strip = div()
        .id(COMMAND_COMPOSER_RUN_ID)
        .debug_selector(|| COMMAND_COMPOSER_RUN_ID.to_string())
        .flex()
        .flex_col()
        .gap(px(2.0))
        .text_size(px(11.0))
        .line_height(px(16.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .text_color(if run.phase == RunPhase::Failed {
                            hsla(colors.destructive, 1.0)
                        } else {
                            hsla(colors.muted_foreground, 1.0)
                        })
                        .child(summary),
                )
                .child(div().flex_1())
                .child(actions(view, cx, &run)),
        );
    let lines = line_list(view, &run);
    strip = strip.child(lines);
    Some(strip.into_any_element())
}

/// The marker before a line: the working spinner while it runs, and the
/// Lucide icon for its state otherwise. Only the icon carries the status
/// colour, so the line's text stays readable.
fn marker(view: &CommandComposerView, index: usize, status: RunLineStatus) -> AnyElement {
    let colors = view.theme.colors;
    let (data, color) = match status {
        RunLineStatus::Running => {
            return div()
                .debug_selector(move || format!("composer-run-spinner-{index}"))
                .flex_none()
                .flex()
                .items_center()
                .child(spinner(
                    ("composer-run-spinner", index),
                    view.working_style,
                    10.0,
                    hsla(colors.primary, 1.0),
                ))
                .into_any_element();
        }
        RunLineStatus::Pending => (SQUARE, colors.muted_foreground),
        RunLineStatus::Succeeded => (CHECK, colors.success),
        RunLineStatus::Failed => (X, colors.destructive),
        RunLineStatus::Unfinished => (BAN, colors.muted_foreground),
    };
    div()
        .flex_none()
        .flex()
        .items_center()
        .child(icon(data, hsla(color, 1.0), 12.0))
        .into_any_element()
}

/// One small action button on the strip.
fn run_button(
    view: &mut CommandComposerView,
    cx: &mut Context<CommandComposerView>,
    id: &'static str,
    label_key: tterm_core::i18n::translate::TranslationKey,
    variant: Variant,
    on_click: impl Fn(
        &mut CommandComposerView,
        &mut gpui_kit::Window,
        &mut Context<CommandComposerView>,
    ) + 'static,
) -> Stateful<gpui_kit::Div> {
    let theme = view.theme;
    let label = view.text(cx, label_key);
    button(
        id,
        "",
        variant,
        ButtonSize::Xs,
        ButtonState::default(),
        theme,
    )
    .debug_selector(move || id.to_string())
    .role(Role::Button)
    .aria_label(label.clone())
    .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)))
    .child(label)
}

/// Whether the run holds the bar for the current tab.
pub fn holds_the_bar(view: &CommandComposerView) -> bool {
    view.current_run()
        .is_some_and(|run| is_run_active(Some(run)))
}

impl CommandComposerView {
    /// Whether a line-by-line run is waiting on the shell in the current tab.
    pub fn is_run_active(&self) -> bool {
        self.current_run()
            .is_some_and(|run| is_run_active(Some(run)))
    }

    /// The run the current tab is in the middle of, if any.
    pub fn current_run(&self) -> Option<&ComposerRun> {
        let tab_id = self.target.as_ref()?.tab_id.as_str();
        self.runs.get(tab_id)
    }

    /// Translates one shell prompt report into a run advancement.
    ///
    /// A run that is still running after the event sends its next line; the
    /// bar's window is supplied by the caller, which drains the reports at the
    /// start of a frame.
    pub fn handle_prompt_event(
        &mut self,
        tab_id: &str,
        event: &CoreComposerPromptEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(run) = self.runs.get(tab_id).cloned() else {
            return;
        };
        let next = tterm_core::composer::run::prompt_reached(&run, event);
        let advances = next.phase == RunPhase::Running
            && (run.phase != RunPhase::Running || next.current != run.current);
        let finished = next.phase != RunPhase::Running;
        self.runs.insert(tab_id.to_owned(), next);
        if advances
            && !self.send_run_line(tab_id, window, cx)
            && let Some(run) = self.runs.get_mut(tab_id)
        {
            *run = stop_run(run);
        }
        if finished {
            self.notice = None;
        }
        cx.notify();
    }

    /// Applies the prompt reports that arrived since the last frame.
    pub fn drain_prompt_events(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending_prompts.is_empty() {
            return;
        }
        let pending = std::mem::take(&mut self.pending_prompts);
        for (tab_id, event) in pending {
            self.handle_prompt_event(&tab_id, &event, window, cx);
        }
    }

    /// Sends the tab's running line through the single-send hook.
    pub(super) fn send_run_line(
        &mut self,
        tab_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(run) = self.runs.get(tab_id) else {
            return false;
        };
        let Some(line) = run.lines.get(run.current.max(0) as usize) else {
            return false;
        };
        let text = line.text.clone();
        match (self.hooks.on_send_single)(text, window, cx) {
            Ok(()) => true,
            Err(error) => {
                self.notice = Some((tab_id.to_owned(), error));
                false
            }
        }
    }

    /// Retypes the failed line and sends it again.
    fn retry_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab_id) = self.current_tab_id() else {
            return;
        };
        let Some(run) = self.runs.get(&tab_id) else {
            return;
        };
        let next = retry_line(run);
        self.runs.insert(tab_id.clone(), next);
        self.send_run_line(&tab_id, window, cx);
        cx.notify();
    }

    /// Leaves the failed line and runs the next one.
    fn continue_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab_id) = self.current_tab_id() else {
            return;
        };
        let Some(run) = self.runs.get(&tab_id) else {
            return;
        };
        let next = continue_run(run);
        self.runs.insert(tab_id.clone(), next);
        self.send_run_line(&tab_id, window, cx);
        cx.notify();
    }

    /// Stops sending lines; the running one carries on in the shell.
    fn stop_run(&mut self, cx: &mut Context<Self>) {
        let Some(tab_id) = self.current_tab_id() else {
            return;
        };
        if let Some(run) = self.runs.get(&tab_id) {
            let next = stop_run(run);
            self.runs.insert(tab_id, next);
        }
        cx.notify();
    }

    /// Drops the finished or stopped run from the bar.
    fn dismiss_run(&mut self, cx: &mut Context<Self>) {
        let Some(tab_id) = self.current_tab_id() else {
            return;
        };
        self.runs.remove(&tab_id);
        self.notice = None;
        cx.notify();
    }
}

/// The state line: how far the run has got, or why it stopped.
fn summary(
    view: &mut CommandComposerView,
    cx: &mut Context<CommandComposerView>,
    run: &ComposerRun,
) -> String {
    let total = run.lines.len();
    let current = run.current.max(0) as usize + 1;
    let failed = run
        .lines
        .iter()
        .filter(|line| line.status == RunLineStatus::Failed)
        .count();
    let pending = run
        .lines
        .iter()
        .filter(|line| line.status == RunLineStatus::Pending)
        .count();
    match run.phase {
        RunPhase::Running => view.text_arguments(
            cx,
            keys::composer::RUN_RUNNING,
            &[
                ("current", ArgumentValue::Number(current as f64)),
                ("total", ArgumentValue::Number(total as f64)),
            ],
        ),
        RunPhase::Failed => {
            let code = run
                .lines
                .get(run.current.max(0) as usize)
                .and_then(|line| line.exit_code)
                .unwrap_or(0);
            view.text_arguments(
                cx,
                keys::composer::RUN_FAILED,
                &[
                    ("current", ArgumentValue::Number(current as f64)),
                    ("total", ArgumentValue::Number(total as f64)),
                    ("code", ArgumentValue::Number(f64::from(code))),
                ],
            )
        }
        RunPhase::Done => {
            if failed > 0 {
                view.text_arguments(
                    cx,
                    keys::composer::RUN_DONE_WITH_FAILURES,
                    &[("count", ArgumentValue::Number(failed as f64))],
                )
            } else {
                view.text_arguments(
                    cx,
                    keys::composer::RUN_DONE,
                    &[("count", ArgumentValue::Number(total as f64))],
                )
            }
        }
        RunPhase::Stopped => view.text_arguments(
            cx,
            keys::composer::RUN_STOPPED,
            &[("count", ArgumentValue::Number(pending as f64))],
        ),
    }
}

/// The retry, continue, stop and dismiss buttons the phase offers.
fn actions(
    view: &mut CommandComposerView,
    cx: &mut Context<CommandComposerView>,
    run: &ComposerRun,
) -> Div {
    let mut row = div().flex().items_center().gap(px(4.0));
    if run.phase == RunPhase::Failed {
        row = row
            .child(run_button(
                view,
                cx,
                COMMAND_COMPOSER_RUN_RETRY_ID,
                keys::composer::RUN_RETRY,
                Variant::Outline,
                |this, window, cx| this.retry_run(window, cx),
            ))
            .child(run_button(
                view,
                cx,
                COMMAND_COMPOSER_RUN_CONTINUE_ID,
                keys::composer::RUN_CONTINUE,
                Variant::Outline,
                |this, window, cx| this.continue_run(window, cx),
            ));
    }
    if matches!(run.phase, RunPhase::Running | RunPhase::Failed) {
        row = row.child(run_button(
            view,
            cx,
            COMMAND_COMPOSER_RUN_STOP_ID,
            keys::composer::RUN_STOP,
            Variant::Outline,
            |this, _, cx| this.stop_run(cx),
        ));
    }
    if matches!(run.phase, RunPhase::Done | RunPhase::Stopped) {
        row = row.child(run_button(
            view,
            cx,
            COMMAND_COMPOSER_RUN_DISMISS_ID,
            keys::composer::RUN_DISMISS,
            Variant::Ghost,
            |this, _, cx| this.dismiss_run(cx),
        ));
    }
    row
}

/// One row per line, with its state marker.
fn line_list(view: &CommandComposerView, run: &ComposerRun) -> impl IntoElement {
    let colors = view.theme.colors;
    let mut lines = div()
        .id("command-composer-run-lines")
        .flex()
        .flex_col()
        .gap(px(1.0))
        .max_h(px(112.0))
        .font_family("monospace");
    for (index, line) in run.lines.iter().enumerate() {
        let color = match line.status {
            RunLineStatus::Pending | RunLineStatus::Unfinished => {
                hsla(colors.muted_foreground, 1.0)
            }
            RunLineStatus::Running | RunLineStatus::Succeeded | RunLineStatus::Failed => {
                hsla(colors.foreground, 1.0)
            }
        };
        lines = lines.child(
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .text_color(color)
                .child(marker(view, index, line.status))
                .child(
                    div()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .child(line.text.clone()),
                ),
        );
    }
    ScrollContainer::with_vertical_scrollbar("command-composer-run-lines-scroll", lines)
}
