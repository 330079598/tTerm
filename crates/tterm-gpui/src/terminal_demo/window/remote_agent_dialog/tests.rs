//! The remote-agent dialog: loading, failing, retrying, changing an agent and
//! closing on Escape.
//!
//! Every case runs the real dialog over a fake backend in a real window, so
//! the selectors, the buttons and the Escape key behave as they do in the app.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui_kit::prelude::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    Context, Entity, Modifiers, Render, TestAppContext, VisualTestContext, Window, div,
};
use tterm_core::agent_integration::{
    AGENTS, Agent, AgentIntegrationStatus, ConfigSource, IntegrationKind, IntegrationState,
};
use tterm_core::i18n::language::Language;
use tterm_ui::tokens::palette::DARK;

use super::{
    CLOSE_ID, CloseCallback, DIALOG_ID, FAILED_ID, LOADING_ID, RETRY_ID, RemoteAgentBackend,
    RemoteAgentIntegrationDialog, RemoteFuture,
};
use crate::locale::{Locale, LocaleGlobal};
use crate::notification_setting::agent_row::{agent_action_id, agent_row_id};

type Responses = Arc<Mutex<Vec<Result<Vec<AgentIntegrationStatus>, String>>>>;
type Changes = Arc<Mutex<Vec<(Agent, bool)>>>;

/// A backend whose answers a test sets up in advance.
#[derive(Clone, Default)]
struct MockBackend {
    responses: Responses,
    changes: Changes,
}

impl MockBackend {
    fn with_responses(responses: Vec<Result<Vec<AgentIntegrationStatus>, String>>) -> Self {
        Self {
            responses: Arc::new(Mutex::new(responses)),
            changes: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn changes(&self) -> Vec<(Agent, bool)> {
        self.changes
            .lock()
            .map(|changes| changes.clone())
            .unwrap_or_default()
    }
}

impl RemoteAgentBackend for MockBackend {
    fn load_statuses(&self) -> RemoteFuture<'_, Vec<AgentIntegrationStatus>> {
        let next = self
            .responses
            .lock()
            .ok()
            .and_then(|mut responses| (!responses.is_empty()).then(|| responses.remove(0)));
        Box::pin(async move { next.unwrap_or_else(|| Ok(statuses())) })
    }

    fn change_agent(
        &self,
        agent: Agent,
        install: bool,
    ) -> RemoteFuture<'_, AgentIntegrationStatus> {
        if let Ok(mut changes) = self.changes.lock() {
            changes.push((agent, install));
        }
        Box::pin(async move {
            Ok(AgentIntegrationStatus {
                state: if install {
                    IntegrationState::Installed
                } else {
                    IntegrationState::NotInstalled
                },
                ..status(agent)
            })
        })
    }
}

fn status(agent: Agent) -> AgentIntegrationStatus {
    AgentIntegrationStatus {
        agent,
        kind: IntegrationKind::Hooks,
        state: IntegrationState::NotInstalled,
        detected: true,
        config_dir: "/home/dev/.claude".to_string(),
        config_path: "/home/dev/.claude/settings.json".to_string(),
        config_source: ConfigSource::Environment,
        preview: "{\"hooks\": {}}".to_string(),
        error: None,
    }
}

fn statuses() -> Vec<AgentIntegrationStatus> {
    AGENTS.into_iter().map(status).collect()
}

/// The window's content: the dialog and the record of its close callback.
struct Harness {
    dialog: Entity<RemoteAgentIntegrationDialog>,
}

impl Render for Harness {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.dialog.clone())
    }
}

fn open_dialog(
    cx: &mut TestAppContext,
    backend: Arc<dyn RemoteAgentBackend>,
) -> (Entity<Harness>, Rc<Cell<usize>>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        tterm_ui::init(cx);
        let locale = cx.new(|_| Locale::new(Language::En));
        LocaleGlobal::set(cx, locale);
    });
    let closed = Rc::new(Cell::new(0));
    let closed_by_dialog = Rc::clone(&closed);
    let (harness, visual) = cx.add_window_view(move |window, cx| {
        let locale = LocaleGlobal::get(cx).expect("the test installed a locale");
        let close_count = Rc::clone(&closed_by_dialog);
        let counter = Rc::clone(&close_count);
        let close: CloseCallback = Rc::new(move |_, _| counter.set(counter.get() + 1));
        let dialog = cx.new(|cx| {
            RemoteAgentIntegrationDialog::new(
                DARK,
                locale,
                "build.example.com".to_string(),
                Arc::clone(&backend),
                close,
                cx,
            )
        });
        window.focus(&dialog.read(cx).focus_handle(), cx);
        Harness { dialog }
    });
    (harness, closed, visual)
}

fn redraw(visual: &mut gpui_kit::VisualTestContext) {
    visual.update(|window, cx| window.render_frame(cx));
}

fn pump_until(
    visual: &mut gpui_kit::VisualTestContext,
    what: &str,
    mut condition: impl FnMut(&mut gpui_kit::VisualTestContext) -> bool,
) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        visual.run_until_parked();
        redraw(visual);
        if condition(visual) {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn click(visual: &mut gpui_kit::VisualTestContext, selector: &str) {
    let selector: &'static str = Box::leak(selector.to_string().into_boxed_str());
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is laid out"));
    visual.simulate_click(bounds.center(), Modifiers::default());
    redraw(visual);
}

#[gpui_kit::test]
fn a_failed_load_offers_a_retry_that_lists_the_agents(cx: &mut TestAppContext) {
    let backend = MockBackend::with_responses(vec![
        Err("The connection dropped".to_string()),
        Ok(statuses()),
    ]);
    let (harness, _, visual) = open_dialog(cx, Arc::new(backend));
    pump_until(visual, "the load failure", |visual| {
        visual.update(|_, cx| harness.read(cx).dialog.read(cx).load_error().is_some())
    });
    assert!(visual.debug_bounds(FAILED_ID).is_some());
    assert!(
        visual.debug_bounds(RETRY_ID).is_some(),
        "the failure offers Retry"
    );
    assert_eq!(
        visual.update(|_, cx| harness
            .read(cx)
            .dialog
            .read(cx)
            .load_error()
            .map(str::to_string)),
        Some("The connection dropped".to_string())
    );

    click(visual, RETRY_ID);
    pump_until(visual, "the retried agent list", |visual| {
        visual
            .debug_bounds(Box::leak(agent_row_id(Agent::ClaudeCode).into_boxed_str()))
            .is_some()
    });
    for agent in AGENTS {
        let selector: &'static str = Box::leak(agent_row_id(agent).into_boxed_str());
        assert!(
            visual.debug_bounds(selector).is_some(),
            "{} has a row",
            agent.display_name()
        );
    }
    assert!(visual.debug_bounds(FAILED_ID).is_none());
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn installing_and_removing_an_agent_updates_its_row(cx: &mut TestAppContext) {
    let backend = MockBackend::with_responses(vec![Ok(statuses())]);
    let (harness, _, visual) = open_dialog(cx, Arc::new(backend.clone()));
    pump_until(visual, "the agent list", |visual| {
        visual
            .debug_bounds(Box::leak(agent_row_id(Agent::ClaudeCode).into_boxed_str()))
            .is_some()
    });

    click(visual, &agent_action_id(Agent::ClaudeCode, "install"));
    pump_until(visual, "the installed row", |visual| {
        visual
            .debug_bounds(Box::leak(
                agent_action_id(Agent::ClaudeCode, "uninstall").into_boxed_str(),
            ))
            .is_some()
    });
    assert_eq!(backend.changes(), [(Agent::ClaudeCode, true)]);
    assert_eq!(
        visual.update(|_, cx| harness.read(cx).dialog.read(cx).statuses()[0].state),
        IntegrationState::Installed
    );

    click(visual, &agent_action_id(Agent::ClaudeCode, "uninstall"));
    pump_until(visual, "the removed row", |visual| {
        visual
            .debug_bounds(Box::leak(
                agent_action_id(Agent::ClaudeCode, "install").into_boxed_str(),
            ))
            .is_some()
    });
    assert_eq!(
        backend.changes(),
        [(Agent::ClaudeCode, true), (Agent::ClaudeCode, false)]
    );
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn opening_a_row_shows_what_the_dialog_writes(cx: &mut TestAppContext) {
    let backend = MockBackend::with_responses(vec![Ok(statuses())]);
    let (_, _, visual) = open_dialog(cx, Arc::new(backend));
    pump_until(visual, "the agent list", |visual| {
        visual
            .debug_bounds(Box::leak(agent_row_id(Agent::ClaudeCode).into_boxed_str()))
            .is_some()
    });
    assert!(
        visual
            .debug_bounds(Box::leak(
                agent_action_id(Agent::ClaudeCode, "preview").into_boxed_str(),
            ))
            .is_none(),
        "the preview starts closed"
    );
    click(visual, &agent_action_id(Agent::ClaudeCode, "changes"));
    assert!(
        visual
            .debug_bounds(Box::leak(
                agent_action_id(Agent::ClaudeCode, "preview").into_boxed_str(),
            ))
            .is_some(),
        "the row shows the file content"
    );
    // The remote place keeps the page's local config-folder picker out of it.
    assert!(
        visual
            .debug_bounds(Box::leak(
                agent_action_id(Agent::ClaudeCode, "choose").into_boxed_str(),
            ))
            .is_none(),
        "a remote agent's directory comes from the server"
    );
    click(visual, &agent_action_id(Agent::ClaudeCode, "changes"));
    assert!(
        visual
            .debug_bounds(Box::leak(
                agent_action_id(Agent::ClaudeCode, "preview").into_boxed_str(),
            ))
            .is_none(),
        "the row closes again"
    );
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn escape_and_the_close_button_dismiss_the_dialog(cx: &mut TestAppContext) {
    let backend = MockBackend::with_responses(vec![Ok(statuses())]);
    let (_, closed, visual) = open_dialog(cx, Arc::new(backend));
    pump_until(visual, "the agent list", |visual| {
        visual
            .debug_bounds(Box::leak(agent_row_id(Agent::ClaudeCode).into_boxed_str()))
            .is_some()
    });

    visual.simulate_keystrokes("escape");
    redraw(visual);
    assert_eq!(closed.get(), 1, "Escape closes the dialog");

    click(visual, CLOSE_ID);
    assert_eq!(closed.get(), 2, "the Close button closes it too");
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn the_dialog_shows_its_loading_state_until_the_host_answers(cx: &mut TestAppContext) {
    /// A backend that never answers, so the loading line stays up.
    struct PendingBackend;

    impl RemoteAgentBackend for PendingBackend {
        fn load_statuses(&self) -> RemoteFuture<'_, Vec<AgentIntegrationStatus>> {
            Box::pin(async {
                std::future::pending::<Result<Vec<AgentIntegrationStatus>, String>>().await
            })
        }

        fn change_agent(
            &self,
            agent: Agent,
            _install: bool,
        ) -> RemoteFuture<'_, AgentIntegrationStatus> {
            Box::pin(async move { Ok(status(agent)) })
        }
    }

    let (harness, _, visual) = open_dialog(cx, Arc::new(PendingBackend));
    visual.update(|_, cx| {
        assert!(harness.read(cx).dialog.read(cx).is_loading());
    });
    assert!(visual.debug_bounds(LOADING_ID).is_some());
    assert!(visual.debug_bounds(DIALOG_ID).is_some());
    visual.update(|window, _| window.remove_window());
}
