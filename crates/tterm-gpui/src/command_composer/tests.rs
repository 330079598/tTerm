//! The compose bar's tests: its keys, its history, the confirm before a
//! guarded send, both send targets, and the line-by-line runs.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, MouseButton, TestAppContext, VisualTestContext, px, size};
use tterm_core::command_library::recent::RecentCommand;
use tterm_core::composer::run::{ComposerPromptEvent, RunPhase};
use tterm_core::i18n::language::Language;
use tterm_ui::tokens::palette::DARK;

use super::run_progress::{
    COMMAND_COMPOSER_RUN_CONTINUE_ID, COMMAND_COMPOSER_RUN_DISMISS_ID,
    COMMAND_COMPOSER_RUN_RETRY_ID, COMMAND_COMPOSER_RUN_STOP_ID, translate_event,
};
use super::*;
use crate::app::injection::ComposerPromptEvent as InjectionPromptEvent;
use crate::locale::Locale;

/// What the bar asked the shell to do.
#[derive(Default)]
struct ComposerLog {
    singles: RefCell<Vec<String>>,
    raws: RefCell<Vec<Vec<u8>>>,
    broadcasts: RefCell<Vec<String>>,
    recent: RefCell<Vec<String>>,
    closes: Cell<usize>,
    subscriptions: Cell<usize>,
}

fn hooks(log: Rc<ComposerLog>) -> ComposerHooks {
    let single_log = log.clone();
    let raw_log = log.clone();
    let broadcast_log = log.clone();
    let recent_log = log.clone();
    let close_log = log.clone();
    let subscribe_log = log.clone();
    let prompts = Rc::new(tokio::sync::broadcast::channel(8).0);
    ComposerHooks {
        on_send_single: Rc::new(move |text, _, _| {
            single_log.singles.borrow_mut().push(text);
            Ok(())
        }),
        on_send_raw: Rc::new(move |bytes, _, _| {
            raw_log.raws.borrow_mut().push(bytes);
            Ok(())
        }),
        on_send_broadcast: Rc::new(move |command, _, _| {
            broadcast_log.broadcasts.borrow_mut().push(command);
            true
        }),
        on_subscribe_prompts: Some(Rc::new(move |_, _| {
            subscribe_log
                .subscriptions
                .set(subscribe_log.subscriptions.get() + 1);
            Some(prompts.subscribe())
        })),
        on_record_recent: Some(Rc::new(move |command, _| {
            recent_log.recent.borrow_mut().push(command);
        })),
        on_close: Some(Rc::new(move |_, _| {
            close_log.closes.set(close_log.closes.get() + 1);
        })),
    }
}

struct Harness<'a> {
    _root: Entity<gpui_kit::base::Root>,
    composer: Entity<CommandComposerView>,
    log: Rc<ComposerLog>,
    visual: &'a mut VisualTestContext,
}

impl<'a> Harness<'a> {
    fn new(cx: &'a mut TestAppContext) -> Self {
        cx.update(gpui_kit::init);
        let log = Rc::new(ComposerLog::default());
        let hooks = hooks(log.clone());
        let mut built = None;
        let (root, visual) = cx.add_window_view(|window, cx| {
            let locale = cx.new(|_| Locale::new(Language::En));
            let composer = cx.new(|cx| CommandComposerView::new(locale, DARK, hooks, cx));
            built = Some(composer.clone());
            gpui_kit::base::Root::new(composer, window, cx)
        });
        visual.simulate_resize(size(px(1000.0), px(500.0)));
        let mut harness = Self {
            _root: root,
            composer: built.expect("the bar is built with the window"),
            log,
            visual,
        };
        harness.set_target(Some(target(true, true)));
        harness
    }

    fn render(&mut self) {
        self.visual.update(|window, cx| window.render_frame(cx));
    }

    fn selector(id: &str) -> &'static str {
        Box::leak(id.to_owned().into_boxed_str())
    }

    fn find(&mut self, id: &str) -> bool {
        self.render();
        self.visual.debug_bounds(Self::selector(id)).is_some()
    }

    fn click(&mut self, id: &str) -> bool {
        self.render();
        let Some(bounds) = self.visual.debug_bounds(Self::selector(id)) else {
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
        assert!(self.click(id), "{id} is on screen");
    }

    fn press(&mut self, chord: &str) {
        self.render();
        for key in chord.split(' ') {
            self.visual.update(|window, cx| window.press(key, cx));
        }
        self.render();
    }

    fn type_text(&mut self, text: &str) {
        self.render();
        self.visual.simulate_input(text);
        self.render();
    }

    fn open(&mut self) {
        let composer = self.composer.clone();
        self.visual
            .update(|window, cx| composer.update(cx, |composer, cx| composer.open(window, cx)));
        self.render();
    }

    fn load(&mut self, text: &str, guarded: bool) {
        let composer = self.composer.clone();
        self.visual.update(|window, cx| {
            composer.update(cx, |composer, cx| {
                composer.load_text(text, guarded, window, cx)
            })
        });
        self.render();
    }

    fn stage_mcp(&mut self, command: &str, focus: bool) -> Result<(), String> {
        let composer = self.composer.clone();
        let command = command.to_owned();
        let result = self.visual.update(|window, cx| {
            composer.update(cx, |composer, cx| {
                composer.stage_mcp_draft(command, focus, window, cx)
            })
        });
        self.render();
        result
    }

    fn set_target(&mut self, target: Option<ComposerTargetInfo>) {
        let composer = self.composer.clone();
        self.visual
            .update(|_, cx| composer.update(cx, |composer, cx| composer.set_target(target, cx)));
        self.render();
    }

    fn set_recent(&mut self, history: &[&str]) {
        let recent = history
            .iter()
            .enumerate()
            .map(|(index, text)| RecentCommand {
                id: format!("recent-{index}"),
                command_text: (*text).to_owned(),
                profile_id: None,
                profile_name: None,
                last_used_at: index as i64,
                use_count: 1,
            })
            .collect();
        let composer = self.composer.clone();
        self.visual.update(|_, cx| {
            composer.update(cx, |composer, cx| composer.set_recent_commands(recent, cx))
        });
        self.render();
    }

    /// Restores the flags a previous session left, without saving them.
    fn restore_flags(&mut self, open: bool, line_by_line: bool) {
        let composer = self.composer.clone();
        self.visual.update(|_, cx| {
            composer.update(cx, |composer, _| {
                composer.restore_flags_for_test(open, line_by_line)
            })
        });
    }

    fn set_line_by_line(&mut self, checked: bool) {
        let composer = self.composer.clone();
        self.visual.update(|_, cx| {
            composer.update(cx, |composer, cx| composer.set_line_by_line(checked, cx))
        });
        self.render();
    }

    fn read<R>(&mut self, f: impl FnOnce(&CommandComposerView) -> R) -> R {
        self.composer
            .read_with(self.visual, |composer, _| f(composer))
    }

    fn text(&mut self) -> String {
        self.read(|composer| composer.text_value().to_owned())
    }

    fn prompt(&mut self, tab_id: &str, exit_code: Option<i32>) {
        let event = ComposerPromptEvent::Prompt {
            exit_code,
            started_command: None,
            status: exit_code,
        };
        let composer = self.composer.clone();
        let tab = tab_id.to_owned();
        self.visual.update(|window, cx| {
            composer.update(cx, |composer, cx| {
                composer.handle_prompt_event(&tab, &event, window, cx)
            })
        });
        self.render();
    }

    fn phase(&mut self) -> Option<RunPhase> {
        self.read(|composer| composer.current_run().map(|run| run.phase))
    }
}

fn target(can_send: bool, marks: bool) -> ComposerTargetInfo {
    ComposerTargetInfo {
        tab_id: "tab-1".to_owned(),
        title: "Office".to_owned(),
        can_send,
        is_remote: true,
        has_command_marks: marks,
    }
}

/// The modifier that selects a field's whole text on this platform.
fn modifier_a() -> &'static str {
    if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    }
}

fn clear(harness: &mut Harness<'_>) {
    harness.click_or_panic(COMMAND_COMPOSER_INPUT_ID);
    harness.press(modifier_a());
    harness.press("backspace");
}

#[gpui_kit::test]
fn the_bar_opens_loads_and_asks_before_a_guarded_send(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    assert!(!harness.read(CommandComposerView::is_open));
    assert!(!harness.find(COMMAND_COMPOSER_ID));

    harness.open();
    assert!(harness.read(CommandComposerView::is_open));
    assert!(harness.find(COMMAND_COMPOSER_ID));
    assert!(harness.find(COMMAND_COMPOSER_INPUT_ID));

    harness.load("dropdb production", true);
    assert!(harness.read(CommandComposerView::is_guarded));
    harness.press("enter");
    assert!(harness.find(COMMAND_COMPOSER_CONFIRM_ID));
    assert!(harness.log.singles.borrow().is_empty());

    harness.click_or_panic(COMMAND_COMPOSER_CONFIRM_CANCEL_ID);
    assert!(!harness.find(COMMAND_COMPOSER_CONFIRM_ID));
    assert!(harness.log.singles.borrow().is_empty());

    harness.press("enter");
    harness.click_or_panic(COMMAND_COMPOSER_CONFIRM_ACCEPT_ID);
    assert_eq!(
        harness.log.singles.borrow().as_slice(),
        ["dropdb production"]
    );
    assert_eq!(&*harness.log.recent.borrow(), &["dropdb production"]);
    assert_eq!(harness.text(), "");
    assert!(!harness.read(CommandComposerView::is_guarded));
}

#[gpui_kit::test]
fn enter_sends_and_shift_enter_adds_a_line(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.open();
    harness.click_or_panic(COMMAND_COMPOSER_INPUT_ID);
    harness.type_text("echo one");
    harness.press("shift-enter");
    harness.type_text("echo two");
    assert_eq!(harness.text(), "echo one\necho two");

    harness.press("enter");
    assert_eq!(
        harness.log.singles.borrow().as_slice(),
        ["echo one\necho two"]
    );
    assert_eq!(harness.text(), "");
}

#[gpui_kit::test]
fn the_suggestion_is_taken_with_right_and_history_with_up_and_down(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.set_recent(&["git status", "git log --oneline", "uptime"]);
    harness.open();
    harness.click_or_panic(COMMAND_COMPOSER_INPUT_ID);
    harness.type_text("git");
    assert!(harness.find(COMMAND_COMPOSER_SUGGESTION_ID));

    harness.press("right");
    assert_eq!(harness.text(), "git status");
    assert!(!harness.find(COMMAND_COMPOSER_SUGGESTION_ID));

    clear(&mut harness);
    harness.type_text("git");
    harness.press("end");
    assert_eq!(harness.text(), "git status");

    clear(&mut harness);
    harness.type_text("git");
    harness.press("up");
    assert_eq!(harness.text(), "git status");
    harness.press("up");
    assert_eq!(harness.text(), "git log --oneline");
    harness.press("down");
    assert_eq!(harness.text(), "git status");
    harness.press("down");
    assert_eq!(
        harness.text(),
        "git",
        "the draft comes back past the newest"
    );
}

#[gpui_kit::test]
fn the_pane_broadcast_and_control_keys_reach_their_hooks(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    let composer = harness.composer.clone();
    harness.visual.update(|_, cx| {
        composer.update(cx, |composer, cx| {
            composer.set_broadcast_target_count(2, cx)
        })
    });
    harness.open();
    harness.type_text("uptime");
    harness.press("enter");
    assert_eq!(harness.log.singles.borrow().as_slice(), ["uptime"]);
    assert!(harness.log.broadcasts.borrow().is_empty());

    harness.click_or_panic(COMMAND_COMPOSER_TARGET_BROADCAST_ID);
    harness.type_text("ls -la");
    harness.press("enter");
    assert_eq!(harness.log.broadcasts.borrow().as_slice(), ["ls -la"]);
    assert_eq!(harness.log.singles.borrow().as_slice(), ["uptime"]);
    assert_eq!(&*harness.log.recent.borrow(), &["uptime", "ls -la"]);

    harness.click_or_panic(COMMAND_COMPOSER_INPUT_ID);
    harness.press("ctrl-c");
    assert_eq!(harness.log.raws.borrow().as_slice(), [vec![3]]);
    if !cfg!(target_os = "macos") {
        harness.press("ctrl-d");
        assert_eq!(harness.log.raws.borrow().as_slice(), [vec![3], vec![4]]);
    }
}

#[gpui_kit::test]
fn a_line_by_line_run_advances_pauses_retries_continues_and_stops(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.open();
    harness.click_or_panic(COMMAND_COMPOSER_LINE_BY_LINE_ID);
    harness.load("echo one\necho two\necho three", false);
    harness.press("enter");

    assert_eq!(harness.log.singles.borrow().as_slice(), ["echo one"]);
    assert_eq!(harness.phase(), Some(RunPhase::Running));
    assert_eq!(harness.log.subscriptions.get(), 1);

    harness.prompt("tab-1", Some(0));
    assert_eq!(
        harness.log.singles.borrow().as_slice(),
        ["echo one", "echo two"]
    );

    harness.prompt("tab-1", Some(0));
    assert_eq!(
        harness.log.singles.borrow().as_slice(),
        ["echo one", "echo two", "echo three"]
    );

    harness.prompt("tab-1", Some(0));
    assert_eq!(harness.phase(), Some(RunPhase::Done));
    assert_eq!(
        harness.log.singles.borrow().len(),
        3,
        "a finished run sends nothing more"
    );

    harness.click_or_panic(COMMAND_COMPOSER_RUN_DISMISS_ID);
    assert!(harness.read(|composer| composer.current_run().is_none()));
}

#[gpui_kit::test]
fn a_failed_line_holds_the_run_until_retry_continue_or_stop(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.open();
    harness.click_or_panic(COMMAND_COMPOSER_LINE_BY_LINE_ID);
    harness.load("false\necho two\necho three", false);
    harness.press("enter");
    assert_eq!(harness.log.singles.borrow().as_slice(), ["false"]);

    harness.prompt("tab-1", Some(1));
    assert_eq!(harness.phase(), Some(RunPhase::Failed));
    assert_eq!(harness.log.singles.borrow().len(), 1);

    harness.click_or_panic(COMMAND_COMPOSER_RUN_RETRY_ID);
    assert_eq!(harness.log.singles.borrow().as_slice(), ["false", "false"]);
    assert_eq!(harness.phase(), Some(RunPhase::Running));

    harness.prompt("tab-1", Some(2));
    assert_eq!(harness.phase(), Some(RunPhase::Failed));
    harness.click_or_panic(COMMAND_COMPOSER_RUN_CONTINUE_ID);
    assert_eq!(
        harness.log.singles.borrow().as_slice(),
        ["false", "false", "echo two"]
    );
    assert_eq!(harness.phase(), Some(RunPhase::Running));

    harness.click_or_panic(COMMAND_COMPOSER_RUN_STOP_ID);
    assert_eq!(harness.phase(), Some(RunPhase::Stopped));
    harness.prompt("tab-1", Some(0));
    assert_eq!(
        harness.log.singles.borrow().len(),
        3,
        "a stopped run sends nothing more"
    );
    harness.click_or_panic(COMMAND_COMPOSER_RUN_DISMISS_ID);
    assert!(harness.read(|composer| composer.current_run().is_none()));
}

#[gpui_kit::test]
fn a_run_needs_a_shell_that_marks_its_prompts(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.set_target(Some(target(true, false)));
    harness.open();
    harness.click_or_panic(COMMAND_COMPOSER_LINE_BY_LINE_ID);
    harness.load("echo one\necho two", false);
    harness.press("enter");

    assert!(harness.log.singles.borrow().is_empty());
    assert!(harness.find(COMMAND_COMPOSER_NOTICE_ID));
    assert!(harness.read(|composer| composer.current_run().is_none()));
}

#[gpui_kit::test]
fn escape_returns_focus_to_the_terminal_without_closing_the_bar(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.open();
    harness.type_text("uptime");
    harness.press("escape");
    assert!(
        harness.read(CommandComposerView::is_open),
        "Escape keeps the bar open, as the WebView's compose bar does"
    );
    assert_eq!(
        harness.log.closes.get(),
        1,
        "Escape returns the keyboard through the focus hook"
    );
    assert!(harness.find(COMMAND_COMPOSER_ID));
    assert_eq!(
        harness.text(),
        "uptime",
        "the text is kept for the next send"
    );
}

#[gpui_kit::test]
fn a_single_command_replaces_a_finished_run_strip(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.open();
    harness.click_or_panic(COMMAND_COMPOSER_LINE_BY_LINE_ID);
    harness.load("echo one\necho two", false);
    harness.press("enter");
    harness.prompt("tab-1", Some(0));
    harness.prompt("tab-1", Some(0));
    assert_eq!(harness.phase(), Some(RunPhase::Done));

    harness.click_or_panic(COMMAND_COMPOSER_INPUT_ID);
    harness.type_text("uptime");
    harness.press("enter");
    assert_eq!(
        harness.log.singles.borrow().as_slice(),
        ["echo one", "echo two", "uptime"]
    );
    assert!(
        harness.read(|composer| composer.current_run().is_none()),
        "sending one command dismisses the finished run strip"
    );
}

#[test]
fn injection_prompt_events_translate_to_the_core_events() {
    let prompt = translate_event(&InjectionPromptEvent::Prompt { exit_code: Some(7) });
    assert_eq!(
        prompt,
        Some(ComposerPromptEvent::Prompt {
            exit_code: Some(7),
            started_command: None,
            status: Some(7),
        })
    );
    assert_eq!(
        translate_event(&InjectionPromptEvent::Prompt { exit_code: None }),
        Some(ComposerPromptEvent::Prompt {
            exit_code: None,
            started_command: None,
            status: None,
        })
    );
    assert_eq!(
        translate_event(&InjectionPromptEvent::CommandStarted),
        None,
        "the start of a command is not the prompt that ends one"
    );
}

#[gpui_kit::test]
fn a_bar_restored_open_builds_its_field_on_the_first_frame(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.restore_flags(true, false);

    assert!(harness.find(COMMAND_COMPOSER_ID), "the restored bar draws");
    assert!(
        harness.find(COMMAND_COMPOSER_INPUT_ID),
        "a bar restored open has its text field before the first frame finishes"
    );
}

#[gpui_kit::test]
fn the_line_by_line_switch_and_setter_update_the_flag(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.open();

    harness.click_or_panic(COMMAND_COMPOSER_LINE_BY_LINE_ID);
    assert!(
        harness.read(|composer| composer.line_by_line),
        "clicking the switch turns line-by-line on"
    );

    harness.click_or_panic(COMMAND_COMPOSER_LINE_BY_LINE_ID);
    assert!(
        !harness.read(|composer| composer.line_by_line),
        "clicking it again turns line-by-line off"
    );

    harness.set_line_by_line(true);
    assert!(harness.read(|composer| composer.line_by_line));
    harness.set_line_by_line(false);
    assert!(!harness.read(|composer| composer.line_by_line));
}

#[gpui_kit::test]
fn an_mcp_staged_draft_is_guarded_and_never_overwrites_user_text(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness
        .stage_mcp("sudo systemctl restart app", false)
        .expect("empty composer accepts the stage");
    assert!(harness.read(CommandComposerView::is_open));
    assert_eq!(harness.text(), "sudo systemctl restart app");
    assert!(harness.read(CommandComposerView::is_guarded));
    assert!(harness.log.singles.borrow().is_empty());

    harness
        .stage_mcp("echo replaced", false)
        .expect("an unchanged staged draft can be replaced");
    assert_eq!(harness.text(), "echo replaced");
    assert!(harness.read(CommandComposerView::is_guarded));

    harness.click_or_panic(COMMAND_COMPOSER_INPUT_ID);
    harness.type_text(" && id");
    assert_eq!(harness.text(), "echo replaced && id");
    let error = harness
        .stage_mcp("rm -rf /", false)
        .expect_err("user-edited text is never overwritten");
    assert!(error.contains("clear or send"), "{error}");
    assert_eq!(harness.text(), "echo replaced && id");
    assert!(harness.log.singles.borrow().is_empty());

    harness.press("enter");
    assert!(harness.find(COMMAND_COMPOSER_CONFIRM_ID));
    assert!(harness.log.singles.borrow().is_empty());
}
