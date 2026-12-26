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
use tterm_core::agents::custom::CustomAgent;
use tterm_core::agents::integration::{
    AgentIntegrationStatus, ConfigSource, IntegrationKind, IntegrationState,
};
use tterm_core::i18n::language::Language;
use tterm_ui::tokens::palette::{DARK, LIGHT};

use super::{
    CLOSE_ID, CloseCallback, DIALOG_ID, FAILED_ID, LOADING_ID, RETRY_ID, RemoteAgentBackend,
    RemoteAgentIntegrationDialog, RemoteFuture,
};
use crate::locale::{Locale, LocaleGlobal};
use crate::settings::notification::agent_row::{agent_action_id, agent_row_id};

type Responses = Arc<Mutex<Vec<Result<Vec<AgentIntegrationStatus>, String>>>>;
type Changes = Arc<Mutex<Vec<(String, bool)>>>;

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

    fn changes(&self) -> Vec<(String, bool)> {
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

    fn change_agent(&self, key: String, install: bool) -> RemoteFuture<'_, AgentIntegrationStatus> {
        if let Ok(mut changes) = self.changes.lock() {
            changes.push((key.clone(), install));
        }
        Box::pin(async move {
            Ok(AgentIntegrationStatus {
                state: if install {
                    IntegrationState::Installed
                } else {
                    IntegrationState::NotInstalled
                },
                ..status(&key)
            })
        })
    }
}

/// The six built-in agent keys in settings order.
const BUILTIN_KEYS: [&str; 5] = ["claudeCode", "codex", "openCode", "pi", "agy"];

fn status(key: &str) -> AgentIntegrationStatus {
    let (id, name, icon, color, kind) = match key {
        "claudeCode" => (
            "claude",
            "Claude Code",
            "agent:claude",
            "#d97757",
            IntegrationKind::Hooks,
        ),
        "codex" => ("codex", "Codex", "agent:codex", "", IntegrationKind::Hooks),
        "openCode" => (
            "opencode",
            "OpenCode",
            "agent:opencode",
            "",
            IntegrationKind::Plugin,
        ),
        "pi" => ("pi", "pi", "agent:pi", "", IntegrationKind::Plugin),
        "agy" => (
            "agy",
            "Antigravity CLI",
            "agent:agy",
            "#3186ff",
            IntegrationKind::Hooks,
        ),
        _ => (key, key, "bot", "", IntegrationKind::Hooks),
    };
    AgentIntegrationStatus {
        key: key.to_string(),
        id: id.to_string(),
        display_name: name.to_string(),
        icon: icon.to_string(),
        color: color.to_string(),
        builtin: true,
        note: None,
        kind,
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
    BUILTIN_KEYS.into_iter().map(status).collect()
}

fn custom_status(key: &str, agent: &CustomAgent) -> AgentIntegrationStatus {
    AgentIntegrationStatus {
        key: key.to_string(),
        id: agent.id.clone(),
        display_name: agent.display_name.clone(),
        icon: if agent.icon.is_empty() {
            "bot".to_string()
        } else {
            agent.icon.clone()
        },
        color: agent.color.clone(),
        builtin: false,
        note: None,
        kind: IntegrationKind::Manual,
        state: IntegrationState::NotInstalled,
        detected: false,
        config_dir: String::new(),
        config_path: String::new(),
        config_source: ConfigSource::Default,
        preview: format!("protocol snippet for {key}"),
        error: None,
    }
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
            .debug_bounds(Box::leak(agent_row_id("claudeCode").into_boxed_str()))
            .is_some()
    });
    for key in BUILTIN_KEYS {
        let selector: &'static str = Box::leak(agent_row_id(key).into_boxed_str());
        assert!(visual.debug_bounds(selector).is_some(), "{key} has a row");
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
            .debug_bounds(Box::leak(agent_row_id("claudeCode").into_boxed_str()))
            .is_some()
    });

    click(visual, &agent_action_id("claudeCode", "install"));
    pump_until(visual, "the installed row", |visual| {
        visual
            .debug_bounds(Box::leak(
                agent_action_id("claudeCode", "uninstall").into_boxed_str(),
            ))
            .is_some()
    });
    assert_eq!(backend.changes(), [("claudeCode".to_string(), true)]);
    assert_eq!(
        visual.update(|_, cx| harness.read(cx).dialog.read(cx).statuses()[0].state),
        IntegrationState::Installed
    );

    click(visual, &agent_action_id("claudeCode", "uninstall"));
    pump_until(visual, "the removed row", |visual| {
        visual
            .debug_bounds(Box::leak(
                agent_action_id("claudeCode", "install").into_boxed_str(),
            ))
            .is_some()
    });
    assert_eq!(
        backend.changes(),
        [
            ("claudeCode".to_string(), true),
            ("claudeCode".to_string(), false)
        ]
    );
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn opening_a_row_shows_what_the_dialog_writes(cx: &mut TestAppContext) {
    let backend = MockBackend::with_responses(vec![Ok(statuses())]);
    let (_, _, visual) = open_dialog(cx, Arc::new(backend));
    pump_until(visual, "the agent list", |visual| {
        visual
            .debug_bounds(Box::leak(agent_row_id("claudeCode").into_boxed_str()))
            .is_some()
    });
    assert!(
        visual
            .debug_bounds(Box::leak(
                agent_action_id("claudeCode", "preview").into_boxed_str(),
            ))
            .is_none(),
        "the preview starts closed"
    );
    click(visual, &agent_action_id("claudeCode", "changes"));
    assert!(
        visual
            .debug_bounds(Box::leak(
                agent_action_id("claudeCode", "preview").into_boxed_str(),
            ))
            .is_some(),
        "the row shows the file content"
    );
    // The remote place keeps the page's local config-folder picker out of it.
    assert!(
        visual
            .debug_bounds(Box::leak(
                agent_action_id("claudeCode", "choose").into_boxed_str(),
            ))
            .is_none(),
        "a remote agent's directory comes from the server"
    );
    click(visual, &agent_action_id("claudeCode", "changes"));
    assert!(
        visual
            .debug_bounds(Box::leak(
                agent_action_id("claudeCode", "preview").into_boxed_str(),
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
            .debug_bounds(Box::leak(agent_row_id("claudeCode").into_boxed_str()))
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
            key: String,
            _install: bool,
        ) -> RemoteFuture<'_, AgentIntegrationStatus> {
            Box::pin(async move { Ok(status(&key)) })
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

#[gpui_kit::test]
fn a_custom_agent_renders_with_its_badge_and_protocol_preview(cx: &mut TestAppContext) {
    let custom: CustomAgent = serde_json::from_value(serde_json::json!({
        "id": "my-agent",
        "displayName": "My Agent",
        "icon": "rocket",
        "color": "#aabbcc"
    }))
    .expect("a custom agent");
    let custom_row = custom_status("my-agent", &custom);
    let backend = MockBackend::with_responses(vec![Ok(vec![custom_row])]);
    let (_, _, visual) = open_dialog(cx, Arc::new(backend));
    pump_until(visual, "the custom agent row", |visual| {
        visual
            .debug_bounds(Box::leak(agent_row_id("my-agent").into_boxed_str()))
            .is_some()
    });
    assert!(
        visual
            .debug_bounds(Box::leak(
                "settings-notifications-agent-my-agent-custom-badge"
                    .to_string()
                    .into_boxed_str(),
            ))
            .is_some(),
        "the custom agent carries its badge"
    );
    click(visual, &agent_action_id("my-agent", "changes"));
    assert!(
        visual
            .debug_bounds(Box::leak(
                agent_action_id("my-agent", "preview").into_boxed_str(),
            ))
            .is_some(),
        "the protocol preview opens"
    );
    click(visual, &agent_action_id("my-agent", "copy"));
    assert_eq!(
        visual.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text())),
        Some(custom_status("my-agent", &custom).preview)
    );
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn set_theme_updates_the_open_dialog_palette(cx: &mut TestAppContext) {
    let backend = MockBackend::with_responses(vec![Ok(statuses())]);
    let (harness, _, visual) = open_dialog(cx, Arc::new(backend));
    assert_eq!(
        visual.update(|_, cx| harness.read(cx).dialog.read(cx).theme()),
        DARK
    );
    visual.update(|_, cx| {
        let dialog = harness.read(cx).dialog.clone();
        dialog.update(cx, |dialog, cx| dialog.set_theme(LIGHT, cx));
    });
    assert_eq!(
        visual.update(|_, cx| harness.read(cx).dialog.read(cx).theme()),
        LIGHT
    );
    visual.update(|window, _| window.remove_window());
}
