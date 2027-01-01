//! Run only commands reviewed for this particular session.
use crate::app::binding::scoped::ConnectionState;
use crate::app::window::Prototype;
use gpui_kit::{Context, PromptButton, PromptLevel, Window};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};
use tterm_core::i18n::keys;
use tterm_core::login_script::{LoginScriptRunner, LoginScriptRunnerOptions, parse_login_script};
use tterm_terminal::sudo_prompt::match_password_prompt_with_context;

impl Prototype {
    /// Backups may contain executable text. Unattended restores never type it.
    pub(super) fn review_startup_commands(
        &self,
        id: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(id) else {
            return;
        };
        let Some(connection) = tab.saved.connection.as_ref() else {
            return;
        };
        let lines = parse_login_script(connection.login_script.as_deref());
        if lines.is_empty() || connection.profile_id.is_none() {
            return;
        }
        let Some(binding) = tab.binding.as_ref().filter(|b| b.capabilities().shell) else {
            return;
        };
        let Some(session) = binding.session() else {
            return;
        };
        let locale = self.ui.locale.read(cx);
        let text = |key| locale.text(key).unwrap_or_else(|_| key.as_str().to_owned());
        let title = format!(
            "{} · {}",
            text(if binding.is_ssh() {
                keys::CONNECTION_LOGIN_SCRIPT
            } else {
                keys::LOCAL_START_COMMANDS
            }),
            tab.saved.title
        );
        let buttons = [
            PromptButton::cancel(text(keys::COMMON_CANCEL)),
            PromptButton::new(text(keys::COMMON_OK)),
        ];
        let answer = window.prompt(
            PromptLevel::Warning,
            &title,
            Some(&lines.join("\n")),
            &buttons,
            cx,
        );
        let binding = Rc::downgrade(binding);
        cx.spawn(async move |_, cx| {
            if !matches!(answer.await, Ok(1)) || !session.is_live() {
                return;
            }
            let interrupted = Arc::new(AtomicBool::new(false));
            let stop = interrupted.clone();
            let observer = session.add_input_observer(Arc::new(move |bytes| {
                if !bytes.is_empty() {
                    stop.store(true, Ordering::Release);
                }
            }));
            let mut script = Script::new(lines);
            let started = Instant::now();
            let model = session.model();
            let mut version = None;
            while session.is_live() && !script.runner.done() && !interrupted.load(Ordering::Acquire)
            {
                cx.background_executor()
                    .timer(Duration::from_millis(75))
                    .await;
                let Some(binding) = binding.upgrade() else {
                    break;
                };
                if interrupted.load(Ordering::Acquire)
                    || !session.is_live()
                    || !binding.session().is_some_and(|s| Arc::ptr_eq(&s, &session))
                {
                    break;
                }
                if binding.is_ssh()
                    && binding.scoped_state().connection_state() != ConnectionState::Connected
                {
                    continue;
                }
                let now = started.elapsed().as_millis() as u64;
                let next = model.content_version();
                if version != Some(next) {
                    version = Some(next);
                    let context = model.prompt_context();
                    let password = match_password_prompt_with_context(
                        &context.line,
                        &context.preceding_lines,
                        None,
                        &[],
                    )
                    .is_some();
                    script.output(context.line, password, now);
                }
                if let Some(command) = script.due(now) {
                    if session
                        .write_input(format!("{command}\r").as_bytes())
                        .is_err()
                    {
                        break;
                    }
                    // Our own local write notifies the observer synchronously.
                    interrupted.store(false, Ordering::Release);
                }
            }
            session.remove_input_observer(observer);
        })
        .detach();
    }
}

struct Script {
    runner: LoginScriptRunner,
    line: Rc<RefCell<String>>,
    blocked: Rc<Cell<bool>>,
    command: Rc<RefCell<Option<String>>>,
}

impl Script {
    fn new(lines: Vec<String>) -> Self {
        let command = Rc::new(RefCell::new(None));
        let line = Rc::new(RefCell::new(String::new()));
        let blocked = Rc::new(Cell::new(true));
        let output = command.clone();
        let cursor = line.clone();
        let waiting = blocked.clone();
        let runner = LoginScriptRunner::new(
            LoginScriptRunnerOptions {
                lines,
                send: Box::new(move |text| *output.borrow_mut() = Some(text.to_owned())),
                read_cursor_line: Box::new(move || cursor.borrow().clone()),
                is_at_password_prompt: Box::new(move || waiting.get()),
                prompt_idle_ms: None,
                fallback_idle_ms: None,
            },
            0,
        );
        Self {
            runner,
            line,
            blocked,
            command,
        }
    }

    fn output(&mut self, line: String, password: bool, now: u64) {
        self.blocked.set(password || line.trim().is_empty());
        *self.line.borrow_mut() = line;
        self.runner.note_output(now);
    }

    fn due(&mut self, now: u64) -> Option<String> {
        self.runner.fire_due(now);
        self.command.borrow_mut().take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn waits_between_commands_and_never_answers_a_password_prompt() {
        let mut script = Script::new(parse_login_script(Some("cd /srv\r\n\necho ok")));
        assert_eq!(script.due(2000), None);
        script.output("$ ".into(), false, 2100);
        assert_eq!(script.due(2350).as_deref(), Some("cd /srv"));
        assert_eq!(script.due(4300), None);
        script.output("Password:".into(), true, 4400);
        assert_eq!(script.due(6100), None);
        script.output("$ ".into(), false, 6300);
        assert_eq!(script.due(6550).as_deref(), Some("echo ok"));
        assert!(script.runner.done());
    }
}
