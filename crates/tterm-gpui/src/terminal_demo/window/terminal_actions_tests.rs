//! The pane actions behind the context menu and the workspace chords.
//!
//! Every case drives the production [`Prototype`] over one real local shell.
//! The shell is `sh` or `cmd`, neither of which sends shell-integration marks,
//! so the tests write the OSC 133 sequences into the model themselves and the
//! marks they assert on are exactly the ones they wrote. The bundled ConPTY on
//! Windows is the exception: it marks the prompt it draws for `cmd.exe`, which
//! a test that needs no prompt clears away first.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Context, Entity, TestAppContext, VisualTestContext, Window};
use tterm_core::config::AppConfig;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::keymap::actions::KeymapActionId;
use tterm_core::workspace::tab::TabConnection;
use tterm_terminal::mode::Modes;
use tterm_terminal::terminal::Terminal;

use super::Prototype;
use crate::terminal_demo::command::CommandSpec;
use crate::terminal_demo::runtime::{GpuiRuntime, test_runtime};
use crate::terminal_demo::session::Session;
use crate::terminal_demo::window::split_session_tests::make_workspace_with;
use crate::terminal_demo::window::terminal_actions::console_reset_stub;

/// The prompt a shell-integrated shell sends before its first command.
const PROMPT: &str = "\x1b]133;A\x1b\\";
/// The mark that says the command started running.
const OUTPUT: &str = "\x1b]133;C\x1b\\";
/// The mark that says the command finished with status 0.
const DONE: &str = "\x1b]133;D;0\x1b\\";

/// The chord the shared keymap binds to `action`, named the way GPUI parses
/// keystrokes.
fn default_chord(action: tterm_core::keymap::actions::KeymapActionId) -> String {
    let bindings = tterm_core::keymap::config::resolve_effective_keymap(
        &tterm_core::keymap::config::default_keymap_config(),
        cfg!(target_os = "macos"),
    );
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

/// A window with one real local shell.
struct Harness<'a> {
    _runtime: GpuiRuntime,
    root: Entity<Prototype>,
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

fn harness<'a>(cx: &'a mut TestAppContext, config: AppConfig) -> Harness<'a> {
    let mut runtime = test_runtime();
    let events = std::mem::replace(
        &mut runtime.events,
        tokio::sync::mpsc::unbounded_channel().1,
    );
    // A real shell writes from its own threads, so no test here can be
    // deterministic about when its first prompt arrives.
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        tterm_terminal_view::view::bind_keys(cx);
    });
    let (root, visual) =
        cx.add_window_view(|_, cx| make_workspace_with(&runtime, events, shell(), config, cx));
    Harness {
        _runtime: runtime,
        root,
        visual,
    }
}

impl Harness<'_> {
    fn tab(&self) -> usize {
        self.root
            .read_with(self.visual, |workspace, _| workspace.tabs.active_id())
    }

    fn model(&self, tab: usize) -> Arc<Terminal> {
        self.session(tab).model()
    }

    fn session(&self, tab: usize) -> Arc<Session> {
        self.root
            .read_with(self.visual, |workspace, _| {
                workspace
                    .tabs
                    .get(tab)
                    .and_then(|tab| tab.binding.as_ref())
                    .and_then(|binding| binding.session())
            })
            .expect("the tab has a live session")
    }

    fn update<R>(
        &mut self,
        run: impl FnOnce(&mut Prototype, &mut Window, &mut Context<Prototype>) -> R,
    ) -> R {
        self.visual.update(|window, cx| {
            self.root
                .update(cx, |prototype, cx| run(prototype, window, cx))
        })
    }

    fn render(&mut self) {
        self.visual.update(|window, cx| window.render_frame(cx));
    }

    fn pump(&mut self) {
        self.visual.run_until_parked();
        self.render();
    }

    /// Waits for the shell's first draw and then until its PTY has stopped
    /// repainting, so neither its prompt nor a late resize repaint can land in
    /// the middle of a transcript a test writes.
    fn settle(&mut self) {
        let model = self.model(self.tab());
        let deadline = Instant::now() + Duration::from_secs(5);
        while model.buffer_text().trim().is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
            self.pump();
        }
        let mut quiet = 0;
        let mut stable_since = Instant::now();
        for _ in 0..400 {
            let version = model.content_version();
            std::thread::sleep(Duration::from_millis(5));
            self.pump();
            if model.content_version() == version {
                quiet += 1;
            } else {
                quiet = 0;
                stable_since = Instant::now();
            }
            if quiet >= 4 && stable_since.elapsed() >= Duration::from_millis(200) {
                return;
            }
        }
        panic!("the local shell never stopped repainting");
    }

    /// Writes output the way the shell's marks would arrive.
    fn write(&mut self, text: &str) {
        let model = self.model(self.tab());
        model.write(text.as_bytes());
        self.pump();
    }

    /// Pumps the window until its toast stack holds `title`.
    fn wait_for_toast(&mut self, title: &str) -> bool {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            self.pump();
            if self.toast_titles().iter().any(|shown| shown == title) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        self.toast_titles().iter().any(|shown| shown == title)
    }

    /// Pumps until `done` holds, or the deadline passes.
    fn wait_until(&mut self, done: impl Fn() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            self.pump();
            if done() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        done()
    }

    fn clip(&self) -> Option<String> {
        self.visual
            .read(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
    }

    fn toast_titles(&self) -> Vec<String> {
        self.root.read_with(self.visual, |prototype, cx| {
            prototype
                .ui
                .toast_center
                .read(cx)
                .titles()
                .iter()
                .map(|title| (*title).to_owned())
                .collect()
        })
    }

    fn toast_description(&self, title: &str) -> Option<String> {
        self.root.read_with(self.visual, |prototype, cx| {
            prototype
                .ui
                .toast_center
                .read(cx)
                .entries()
                .iter()
                .find(|entry| entry.item.title == title)
                .and_then(|entry| entry.item.description.clone())
        })
    }

    fn text(&self, key: TranslationKey) -> String {
        self.root.read_with(self.visual, |prototype, cx| {
            prototype
                .ui
                .locale
                .read(cx)
                .text(key)
                .expect("the catalogue has the key")
        })
    }

    fn view_paused(&self, tab: usize) -> bool {
        self.root.read_with(self.visual, |workspace, cx| {
            workspace
                .tabs
                .get(tab)
                .expect("the tab exists")
                .view
                .read(cx)
                .is_keyword_highlight_paused()
        })
    }
}

#[gpui_kit::test]
fn clearing_the_history_empties_the_pane_its_marks_and_its_selection(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    harness.settle();
    let tab = harness.tab();
    let model = harness.model(tab);
    harness.write(&format!(
        "{PROMPT}echo cleared-marker\r\n{OUTPUT}cleared-marker output\r\n{DONE}"
    ));
    assert!(
        model.scroll_to_previous_prompt(),
        "the transcript carries marks to clear"
    );
    assert!(
        model.select_last_command_output(),
        "the output has a selection to clear"
    );
    assert!(model.selection_text().is_some());

    harness.update(|prototype, window, cx| prototype.clear_terminal_history(tab, window, cx));

    assert!(
        model.selection_text().is_none(),
        "the cleared rows cannot stay selected"
    );
    assert!(
        !model.scroll_to_previous_prompt(),
        "the command marks go with the rows they pointed at"
    );
    assert!(!model.has_last_command_output());
    assert!(
        !model.buffer_text().contains("cleared-marker"),
        "the scrollback is gone"
    );
    let focused = harness.visual.update(|window, cx| {
        harness
            .root
            .read(cx)
            .tabs
            .get(tab)
            .expect("the tab exists")
            .view
            .read(cx)
            .focus_handle()
            .is_focused(window)
    });
    assert!(focused, "clearing gives the keyboard back to the pane");
}

#[gpui_kit::test]
fn a_reset_recovers_the_alternate_screen_and_keeps_the_scrollback(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    harness.settle();
    let tab = harness.tab();
    let model = harness.model(tab);
    harness.write("scrollback-marker\r\n\x1b[?1049h\x1b[?1000h");
    assert!(model.modes().contains(Modes::ALT_SCREEN));
    assert!(model.modes().contains(Modes::MOUSE_REPORT_CLICK));

    harness.update(|prototype, window, cx| prototype.reset_terminal(tab, window, cx));

    assert!(
        !model.modes().contains(Modes::ALT_SCREEN),
        "the normal screen comes back"
    );
    assert!(
        !model.modes().contains(Modes::MOUSE_REPORT_CLICK),
        "a program cannot leave mouse reporting on"
    );
    assert!(
        model.buffer_text().contains("scrollback-marker"),
        "a soft reset keeps the scrollback"
    );
}

#[gpui_kit::test]
fn a_reset_at_a_prompt_asks_the_shell_to_redraw_instead_of_reporting(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    harness.settle();
    let tab = harness.tab();
    let model = harness.model(tab);
    // No C mark, so the shell counts as one that starts its commands on
    // Enter, and the final prompt leaves it waiting at the prompt.
    harness.write(&format!("{PROMPT}echo one\r\n{DONE}{PROMPT}"));
    assert!(model.is_at_prompt(), "the shell waits at its prompt");

    let seen: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&seen);
    let observer = Arc::new(move |bytes: &[u8]| {
        recorded
            .lock()
            .expect("the recorded input")
            .extend_from_slice(bytes);
    });
    let session = harness.session(tab);
    let observer_id = session.add_input_observer(observer);

    harness.update(|prototype, window, cx| {
        // The test binary is not tterm, so it cannot run the ConPTY helper
        // the console reset starts; the stub lets the rest of the reset run.
        console_reset_stub::set(Ok(()));
        prototype.reset_terminal(tab, window, cx);
    });

    assert!(
        harness.wait_until(|| seen.lock().expect("the recorded input").contains(&0x0c)),
        "a shell at its prompt takes Ctrl-L as a redraw"
    );
    let done = harness.text(keys::terminal_context::RESET_DONE_TITLE);
    assert!(
        !harness.toast_titles().contains(&done),
        "a redrawn prompt needs no report"
    );
    session.remove_input_observer(observer_id);
}

#[gpui_kit::test]
fn a_reset_away_from_a_prompt_reports_it_and_points_ssh_at_shell_integration(
    cx: &mut TestAppContext,
) {
    let mut harness = harness(cx, AppConfig::default());
    harness.settle();
    let tab = harness.tab();
    let model = harness.model(tab);
    // Output marks without a following prompt: the shell is running a command.
    harness.write(&format!("{PROMPT}echo two\r\n{OUTPUT}two\r\n"));
    assert!(!model.is_at_prompt());
    let connection: TabConnection = serde_json::from_value(serde_json::json!({
        "type": "ssh",
        "host": "example.com",
        "sshShellIntegration": false,
    }))
    .expect("a saved SSH connection");
    harness.update(|prototype, _, _| {
        prototype
            .tabs
            .get_mut(tab)
            .expect("the tab exists")
            .saved
            .set_connection(Some(connection));
    });

    harness.update(|prototype, window, cx| {
        console_reset_stub::set(Ok(()));
        prototype.reset_terminal(tab, window, cx);
    });

    let title = harness.text(keys::terminal_context::RESET_DONE_TITLE);
    assert!(
        harness.wait_for_toast(&title),
        "a reset that cannot redraw says it finished"
    );
    let description = harness
        .toast_description(&title)
        .expect("the report has a description");
    let expected = format!(
        "{} {}",
        harness.text(keys::terminal_context::RESET_DONE_DESCRIPTION),
        harness.text(keys::terminal_context::RESET_SHELL_INTEGRATION_HINT)
    );
    assert_eq!(description, expected);
}

#[gpui_kit::test]
fn command_navigation_jumps_between_prompts_and_yields_without_one(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    harness.settle();
    let tab = harness.tab();
    let model = harness.model(tab);
    // The bundled ConPTY on Windows marks the prompt it draws for `cmd.exe`
    // itself, so the transcript starts from no known prompt on every platform.
    model.clear_history();
    // Reset the mark tracker after the transcript is cleared so no prompt mark
    // that arrived with the shell's startup survives into the assertion.
    model.set_command_marks_enabled(false);
    model.set_command_marks_enabled(true);
    assert!(
        !harness.update(|prototype, _, cx| prototype.scroll_to_previous_command(tab, cx)),
        "without a prompt the chord stays with the shell"
    );
    assert!(!harness.update(|prototype, _, cx| prototype.scroll_to_next_command(tab, cx)));

    let mut transcript = String::new();
    for command in 0..3 {
        transcript.push_str(PROMPT);
        transcript.push_str(&format!("echo {command}\r\n"));
        transcript.push_str(OUTPUT);
        for line in 0..30 {
            transcript.push_str(&format!("out-{command}-{line}\r\n"));
        }
        transcript.push_str(DONE);
    }
    harness.write(&transcript);

    assert!(
        harness.update(|prototype, _, cx| prototype.scroll_to_previous_command(tab, cx)),
        "a marked transcript has prompts to jump to"
    );
    assert!(
        model.snapshot().display_offset() > 0,
        "the previous prompt scrolled the viewport back"
    );
    assert!(
        harness.update(|prototype, _, cx| prototype.scroll_to_next_command(tab, cx)),
        "the next prompt is known too"
    );
    assert!(
        model.snapshot().display_offset() == 0,
        "the last jump returns to the bottom"
    );
}

#[gpui_kit::test]
fn copying_a_command_output_selects_it_and_writes_the_clipboard(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    harness.settle();
    let tab = harness.tab();
    let model = harness.model(tab);
    assert!(
        !harness.update(|prototype, _, cx| prototype.copy_last_command_output(tab, cx)),
        "no finished command means the chord stays with the shell"
    );

    harness.write(&format!(
        "{PROMPT}echo copied\r\n{OUTPUT}copied-output\r\n{DONE}"
    ));
    assert!(harness.update(|prototype, _, cx| prototype.copy_last_command_output(tab, cx)));
    assert_eq!(harness.clip().as_deref(), Some("copied-output"));
    assert_eq!(
        model.selection_text().as_deref(),
        Some("copied-output"),
        "the output the user copied stays selected"
    );
}

#[gpui_kit::test]
fn copying_an_empty_command_output_reports_it_instead_of_the_clipboard(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    harness.settle();
    let tab = harness.tab();
    harness.visual.update(|_, cx| {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("held".into()));
    });
    harness.write(&format!("{PROMPT}true\r\n{OUTPUT}{DONE}"));

    assert!(
        harness.update(|prototype, _, cx| prototype.copy_last_command_output(tab, cx)),
        "a finished command still consumes the chord"
    );
    let empty = harness.text(keys::terminal_context::COMMAND_OUTPUT_EMPTY);
    assert!(
        harness.toast_titles().contains(&empty),
        "an empty output is reported"
    );
    assert_eq!(
        harness.clip().as_deref(),
        Some("held"),
        "an empty output never clears the clipboard"
    );
}

#[gpui_kit::test]
fn saving_a_selection_opens_the_library_editor_prefilled(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    harness.settle();
    let tab = harness.tab();
    let saved = harness.update(|prototype, window, cx| {
        prototype.save_selected_command(tab, Some("  docker ps \n".to_owned()), window, cx)
    });
    assert!(saved, "a trimmed selection is a command to save");
    let (open, command) = harness.root.read_with(harness.visual, |prototype, cx| {
        let library = prototype.ui.command_tools.library.read(cx);
        (
            library.is_open(),
            library.editor_command_text().map(str::to_owned),
        )
    });
    assert!(open, "the library opens for the draft");
    assert_eq!(command.as_deref(), Some("docker ps"));

    let empty = harness.update(|prototype, window, cx| {
        prototype.save_selected_command(tab, Some("   ".to_owned()), window, cx)
    });
    assert!(!empty, "there is no command in an empty selection");
}

#[gpui_kit::test]
fn saving_without_a_selection_changes_nothing(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    harness.settle();
    let tab = harness.tab();
    harness.model(tab).clear_selection();
    let saved = harness
        .update(|prototype, window, cx| prototype.save_selected_command(tab, None, window, cx));
    assert!(!saved, "the chord stays with the shell");
    let open = harness.root.read_with(harness.visual, |prototype, cx| {
        prototype.ui.command_tools.library.read(cx).is_open()
    });
    assert!(!open, "the library stays closed");
}

#[gpui_kit::test]
fn finding_in_the_library_opens_it_with_the_query(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    harness.settle();
    harness.update(|prototype, window, cx| {
        prototype.find_in_command_library(Some("docker".to_owned()), window, cx)
    });
    let (open, query) = harness.root.read_with(harness.visual, |prototype, cx| {
        let library = prototype.ui.command_tools.library.read(cx);
        (library.is_open(), library.search_text().to_owned())
    });
    assert!(open, "the library opens for the search");
    assert_eq!(query, "docker");
}

#[gpui_kit::test]
fn the_highlight_toggle_pauses_only_the_clicked_pane(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    harness.settle();
    let first = harness.tab();
    let second = harness.update(|prototype, window, cx| {
        prototype.new_tab(window, cx);
        prototype.tabs.active_id()
    });
    assert_ne!(first, second);
    assert!(!harness.view_paused(first));

    harness.update(|prototype, _, cx| prototype.toggle_tab_keyword_highlight(first, cx));
    assert!(harness.view_paused(first), "the clicked pane pauses");
    assert!(
        !harness.view_paused(second),
        "the other pane keeps its highlights"
    );

    harness.update(|prototype, _, cx| prototype.toggle_tab_keyword_highlight(first, cx));
    assert!(!harness.view_paused(first), "the second press resumes");
}

#[gpui_kit::test]
fn saving_the_contents_asks_for_a_destination(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    harness.settle();
    let tab = harness.tab();
    harness.write("contents-marker\r\n");
    harness.update(|prototype, window, cx| prototype.save_terminal_contents(tab, window, cx));
    assert!(
        harness.visual.did_prompt_for_new_path(),
        "the save asks the user where to write"
    );
}

#[gpui_kit::test]
fn typing_enter_starts_a_command_for_a_shell_without_c_marks(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    harness.settle();
    let tab = harness.tab();
    let model = harness.model(tab);
    // Prompt and status marks only: a shell that sends no C mark starts its
    // command when Enter reaches it.
    harness.write(&format!("{PROMPT}echo one\r\n{DONE}{PROMPT}"));
    assert!(model.is_at_prompt(), "the shell waits at its prompt");

    let session = harness.session(tab);
    let input = session.input();
    input(b"\r");

    assert!(
        !model.is_at_prompt(),
        "Enter told the marks a command started"
    );
}

#[gpui_kit::test]
fn the_clear_chord_clears_the_focused_pane(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    harness.settle();
    let tab = harness.tab();
    let model = harness.model(tab);
    harness.write(&format!(
        "{PROMPT}echo chord-marker\r\n{OUTPUT}chord-marker\r\n{DONE}"
    ));
    assert!(model.buffer_text().contains("chord-marker"));
    harness.update(|prototype, window, cx| prototype.focus_active_view(window, cx));
    harness.render();

    harness
        .visual
        .simulate_keystrokes(&default_chord(KeymapActionId::TerminalClear));
    harness.pump();

    assert!(
        !model.buffer_text().contains("chord-marker"),
        "the workspace chord reaches the pane it belongs to"
    );
}
