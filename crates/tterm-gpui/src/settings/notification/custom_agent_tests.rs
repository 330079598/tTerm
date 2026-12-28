//! Headless tests for adding, editing and deleting custom agents on the
//! Notifications page.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    App, Context, Entity, IntoElement, Render, TestAppContext, VisualTestContext, Window,
};
use tterm_core::agents::custom::{
    CustomAgent, CustomAgentIntegration, HookEventMapping, HookTransport, JsonHookSchema,
};
use tterm_core::agents::integration::transport::protocol_snippet;
use tterm_core::agents::integration::{
    AgentIntegrationStatus, ConfigSource, IntegrationKind, IntegrationState,
};
use tterm_core::config::AppConfig;
use tterm_core::i18n::language::Language;
use tterm_ui::tokens::palette::DARK;

use super::backend::{AgentIntegrationBackend, BackendFuture, OfflineNotificationBackend};
use super::custom_agent_editor::{
    CUSTOM_AGENT_ADD_ID, CUSTOM_AGENT_COLOR_ID, CUSTOM_AGENT_EDITOR_ID, CUSTOM_AGENT_ERROR_ID,
    CUSTOM_AGENT_ID_BADGE_ID, CUSTOM_AGENT_MODE_HOOKS_ID, CUSTOM_AGENT_MODE_PLUGIN_ID,
    CUSTOM_AGENT_SCHEMA_FLAT_ID, CUSTOM_AGENT_TRANSPORT_TTY_JSON_ID, custom_agent_icon_id,
};
use super::*;
use crate::config_state::ConfigState;
use crate::locale::Locale;

struct Probe {
    setting: Entity<NotificationSetting>,
}

impl Render for Probe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Match the real SettingsPage panel by constraining the section to the
        // viewport width; without `w_full()`, long hint rows (such as Linux's
        // local-shell banner) stretch every card past the window's right edge
        // and clip right-aligned buttons like Add and Edit out of view.
        gpui_kit::div().w_full().child(
            self.setting
                .update(cx, |setting, cx| setting.section(window, cx)),
        )
    }
}

/// A backend that derives one status per configured custom agent.
struct FakeAgents;

impl AgentIntegrationBackend for FakeAgents {
    fn statuses(
        &self,
        custom_agents: BTreeMap<String, CustomAgent>,
    ) -> BackendFuture<'_, Vec<AgentIntegrationStatus>> {
        let statuses = custom_agents
            .iter()
            .map(|(key, agent)| custom_status(key, agent))
            .collect();
        Box::pin(async move { Ok(statuses) })
    }

    fn change(
        &self,
        _key: String,
        _install: bool,
        _custom_agents: BTreeMap<String, CustomAgent>,
    ) -> BackendFuture<'_, AgentIntegrationStatus> {
        Box::pin(async { Err("not used in these tests".to_string()) })
    }
}

fn custom_status(key: &str, agent: &CustomAgent) -> AgentIntegrationStatus {
    let (kind, preview) = match &agent.integration {
        Some(CustomAgentIntegration::JsonHooks { file, .. }) => {
            (IntegrationKind::Hooks, format!("hooks in {file}"))
        }
        Some(CustomAgentIntegration::PluginFile { content, .. }) => {
            (IntegrationKind::Plugin, content.clone())
        }
        None => (IntegrationKind::Manual, protocol_snippet(&agent.id)),
    };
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
        kind,
        state: IntegrationState::NotInstalled,
        detected: true,
        config_dir: format!("/home/me/{key}"),
        config_path: format!("/home/me/{key}/config"),
        config_source: ConfigSource::Default,
        preview,
        error: None,
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("test runtime")
}

type Writes = Arc<Mutex<Vec<BTreeMap<String, CustomAgent>>>>;

struct Harness<'a> {
    _runtime: tokio::runtime::Runtime,
    visual: &'a mut VisualTestContext,
    config: Entity<ConfigState>,
    setting: Entity<NotificationSetting>,
    writes: Writes,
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
    cx.update(gpui_kit::init);
    cx.executor().allow_parking();
    let runtime = runtime();
    let writes: Writes = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&writes);
    let writer = Arc::new(move |agents: BTreeMap<String, CustomAgent>| {
        recorded.lock().expect("writes").push(agents.clone());
        Ok(AppConfig {
            language: "en".to_string(),
            custom_agents: agents,
            ..AppConfig::default()
        })
    });
    let config = cx.new(|_| {
        ConfigState::with_custom_agents_writer(
            AppConfig {
                language: "en".to_string(),
                local_unix_shell_integration: false,
                ..config
            },
            runtime.handle(),
            writer,
        )
    });
    let locale = cx.new(|_| Locale::new(Language::En));
    let agents = Arc::new(FakeAgents) as Arc<dyn AgentIntegrationBackend>;
    let notifications = Arc::new(OfflineNotificationBackend);
    let setting = cx.new(|cx| {
        NotificationSetting::with_backends(config.clone(), locale, DARK, notifications, agents, cx)
    });
    let (_, visual) = cx.add_window_view(|_, _| Probe {
        setting: setting.clone(),
    });
    // Leave room for the extra local-shell hint row Linux shows above the
    // Agents card so its Add and Edit controls stay inside the viewport.
    visual.simulate_resize(gpui_kit::size(gpui_kit::px(1200.0), gpui_kit::px(3600.0)));
    visual.update(|window, cx| {
        setting.update(cx, |setting, cx| setting.open_page(cx));
        window.render_frame(cx);
    });
    visual.run_until_parked();
    visual.update(|window, cx| window.render_frame(cx));
    Harness {
        _runtime: runtime,
        visual,
        config,
        setting,
        writes,
    }
}

fn click(visual: &mut VisualTestContext, id: &str) {
    let id: &'static str = Box::leak(id.to_string().into_boxed_str());
    visual.update(|window, cx| window.render_frame(cx));
    visual.update(|window, cx| window.click(id, cx));
}

fn laid_out(visual: &mut VisualTestContext, id: &str) -> bool {
    let id: &'static str = Box::leak(id.to_string().into_boxed_str());
    visual.update(|window, cx| window.render_frame(cx));
    visual.debug_bounds(id).is_some()
}

fn wait_for(visual: &mut VisualTestContext, what: &str, mut done: impl FnMut(&App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if visual.update(|_, cx| done(cx)) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        visual.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn wait_saved(harness: &mut Harness<'_>, writes: usize) {
    let config = harness.config.clone();
    let recorded = Arc::clone(&harness.writes);
    wait_for(harness.visual, "the custom agent save", move |cx| {
        let state = config.read(cx);
        !state.is_save_pending() && recorded.lock().expect("writes").len() >= writes
    });
}

fn saved_agents(
    visual: &mut VisualTestContext,
    config: &Entity<ConfigState>,
) -> BTreeMap<String, CustomAgent> {
    let config = config.clone();
    visual.update(|_, app| config.read(app).config().custom_agents.clone())
}

struct Inputs {
    id: Entity<InputState>,
    name: Entity<InputState>,
    executables: Entity<InputState>,
    resume: Entity<InputState>,
    env: Entity<InputState>,
    dir: Entity<InputState>,
    file: Entity<InputState>,
    events: Entity<InputState>,
    plugin_path: Entity<InputState>,
    plugin_content: Entity<TextareaState>,
}

fn inputs(visual: &mut VisualTestContext, setting: &Entity<NotificationSetting>) -> Inputs {
    let setting = setting.clone();
    visual.update(|_, cx| {
        let editor = setting
            .read(cx)
            .custom_agent_editor()
            .expect("the editor should be open");
        Inputs {
            id: editor.id_input.clone(),
            name: editor.name_input.clone(),
            executables: editor.executables_input.clone(),
            resume: editor.resume_input.clone(),
            env: editor.env_input.clone(),
            dir: editor.dir_input.clone(),
            file: editor.file_input.clone(),
            events: editor.events_input.clone(),
            plugin_path: editor.plugin_path_input.clone(),
            plugin_content: editor.plugin_content_input.clone(),
        }
    })
}

fn set_value(visual: &mut VisualTestContext, input: &Entity<InputState>, value: &str) {
    let input = input.clone();
    let value = value.to_string();
    visual.update(|window, cx| {
        input.update(cx, |state, cx| state.set_value(value.clone(), window, cx));
    });
}

fn set_textarea_value(visual: &mut VisualTestContext, input: &Entity<TextareaState>, value: &str) {
    let input = input.clone();
    let value = value.to_string();
    visual.update(|window, cx| {
        input.update(cx, |state, cx| state.set_value(value.clone(), window, cx));
    });
}

fn save(visual: &mut VisualTestContext, setting: &Entity<NotificationSetting>) {
    let setting = setting.clone();
    visual.update(|_, cx| {
        setting.update(cx, |setting, cx| setting.save_custom_agent_editor(cx));
    });
}

fn editor_open(visual: &mut VisualTestContext, setting: &Entity<NotificationSetting>) -> bool {
    let setting = setting.clone();
    visual.update(|_, cx| setting.read(cx).custom_agent_editor().is_some())
}

fn editor_error(
    visual: &mut VisualTestContext,
    setting: &Entity<NotificationSetting>,
) -> Option<String> {
    let setting = setting.clone();
    visual.update(|_, cx| {
        setting
            .read(cx)
            .custom_agent_editor()
            .and_then(|editor| editor.error.clone())
    })
}

fn open_add(visual: &mut VisualTestContext) {
    click(visual, CUSTOM_AGENT_ADD_ID);
}

#[gpui_kit::test]
fn a_manual_custom_agent_saves_and_renders_with_its_badge_and_protocol(cx: &mut TestAppContext) {
    let mut h = harness(cx, AppConfig::default());
    open_add(h.visual);
    assert!(laid_out(h.visual, CUSTOM_AGENT_EDITOR_ID));
    let fields = inputs(h.visual, &h.setting);
    set_value(h.visual, &fields.id, "my-agent");
    set_value(h.visual, &fields.name, "My Agent");
    set_value(h.visual, &fields.executables, "my-agent, ma");
    click(h.visual, &custom_agent_icon_id("rocket"));
    save(h.visual, &h.setting);
    wait_saved(&mut h, 1);
    let setting = h.setting.clone();
    wait_for(h.visual, "the saved editor to close", move |cx| {
        setting.read(cx).custom_agent_editor().is_none()
    });
    let saved = saved_agents(h.visual, &h.config);
    assert_eq!(saved["my-agent"].display_name, "My Agent");
    assert_eq!(saved["my-agent"].icon, "rocket");
    assert_eq!(saved["my-agent"].executables, ["my-agent", "ma"]);
    assert!(saved["my-agent"].integration.is_none());

    let setting = h.setting.clone();
    wait_for(h.visual, "the custom agent row", |cx| {
        setting
            .read(cx)
            .statuses()
            .iter()
            .any(|status| status.key == "my-agent")
    });
    assert!(laid_out(h.visual, &agent_row::agent_row_id("my-agent")));
    assert!(laid_out(
        h.visual,
        "settings-notifications-agent-my-agent-custom-badge"
    ));
    click(h.visual, &agent_action::changes("my-agent"));
    assert!(laid_out(h.visual, &agent_action::preview("my-agent")));
    let setting = h.setting.clone();
    let preview = h.visual.update(|_, cx| {
        setting
            .read(cx)
            .statuses()
            .iter()
            .find(|status| status.key == "my-agent")
            .map(|status| status.preview.clone())
            .unwrap_or_default()
    });
    assert!(preview.contains("--agent-report my-agent"), "{preview}");
}

mod agent_action {
    use super::super::agent_row::agent_action_id;

    pub(super) fn changes(key: &str) -> String {
        agent_action_id(key, "changes")
    }

    pub(super) fn preview(key: &str) -> String {
        agent_action_id(key, "preview")
    }

    pub(super) fn edit(key: &str) -> String {
        agent_action_id(key, "edit")
    }

    pub(super) fn delete(key: &str) -> String {
        agent_action_id(key, "delete")
    }
}

#[gpui_kit::test]
fn json_hooks_agents_persist_the_exact_integration_fields(cx: &mut TestAppContext) {
    let mut h = harness(cx, AppConfig::default());
    open_add(h.visual);
    click(h.visual, CUSTOM_AGENT_MODE_HOOKS_ID);
    let fields = inputs(h.visual, &h.setting);
    set_value(h.visual, &fields.id, "hooks-nested");
    set_value(h.visual, &fields.name, "Hooks Nested");
    set_value(h.visual, &fields.executables, "hooks-nested");
    set_value(h.visual, &fields.resume, "hooks-nested --resume {session}");
    set_value(h.visual, &fields.env, "HOOKS_NESTED_HOME");
    set_value(h.visual, &fields.dir, ".config/hooks-nested");
    set_value(h.visual, &fields.file, "settings.json");
    set_value(h.visual, &fields.events, "onStart=processing, onStop=done");
    save(h.visual, &h.setting);
    wait_saved(&mut h, 1);
    let saved = saved_agents(h.visual, &h.config);
    let Some(CustomAgentIntegration::JsonHooks {
        config_dir_env,
        under_variable,
        default_dir,
        file,
        schema,
        transport,
        process_name,
        include_version,
        events,
    }) = saved["hooks-nested"].integration.clone()
    else {
        panic!("nested hooks integration");
    };
    assert_eq!(config_dir_env, "HOOKS_NESTED_HOME");
    assert!(under_variable.is_empty());
    assert_eq!(default_dir, [".config", "hooks-nested"]);
    assert_eq!(file, "settings.json");
    assert_eq!(schema, JsonHookSchema::NestedGroups);
    assert_eq!(transport, HookTransport::PosixTtyWalk);
    assert_eq!(process_name, "");
    assert!(!include_version);
    assert_eq!(
        events,
        [
            HookEventMapping {
                event: "onStart".into(),
                state: "processing".into(),
            },
            HookEventMapping {
                event: "onStop".into(),
                state: "done".into(),
            },
        ]
    );

    open_add(h.visual);
    click(h.visual, CUSTOM_AGENT_MODE_HOOKS_ID);
    click(h.visual, CUSTOM_AGENT_SCHEMA_FLAT_ID);
    click(h.visual, CUSTOM_AGENT_TRANSPORT_TTY_JSON_ID);
    let fields = inputs(h.visual, &h.setting);
    set_value(h.visual, &fields.id, "hooks-flat");
    set_value(h.visual, &fields.name, "Hooks Flat");
    set_value(h.visual, &fields.dir, ".hooks-flat");
    set_value(h.visual, &fields.file, "hooks.json");
    set_value(h.visual, &fields.events, "afterSubmit=done");
    save(h.visual, &h.setting);
    wait_saved(&mut h, 2);
    let saved = saved_agents(h.visual, &h.config);
    let Some(CustomAgentIntegration::JsonHooks {
        schema,
        transport,
        events,
        ..
    }) = saved["hooks-flat"].integration.clone()
    else {
        panic!("flat hooks integration");
    };
    assert_eq!(schema, JsonHookSchema::FlatCommands);
    assert_eq!(transport, HookTransport::PosixTtyWalkJsonStdout);
    assert_eq!(events[0].event, "afterSubmit");
    assert_eq!(events[0].state, "done");
}

#[gpui_kit::test]
fn a_plugin_custom_agent_requires_the_report_marker(cx: &mut TestAppContext) {
    let mut h = harness(cx, AppConfig::default());
    open_add(h.visual);
    click(h.visual, CUSTOM_AGENT_MODE_PLUGIN_ID);
    let fields = inputs(h.visual, &h.setting);
    set_value(h.visual, &fields.id, "plugin-agent");
    set_value(h.visual, &fields.name, "Plugin Agent");
    set_value(h.visual, &fields.env, "PLUGIN_HOME");
    set_value(h.visual, &fields.dir, ".plugin");
    set_value(h.visual, &fields.plugin_path, "plugins/agent.js");
    set_textarea_value(
        h.visual,
        &fields.plugin_content,
        "console.log('missing marker')",
    );
    save(h.visual, &h.setting);
    assert!(editor_open(h.visual, &h.setting));
    let error = editor_error(h.visual, &h.setting).unwrap_or_default();
    assert!(error.contains("]777;tterm-agent;"), "{error}");
    assert!(laid_out(h.visual, CUSTOM_AGENT_ERROR_ID));
    assert!(h.writes.lock().expect("writes").is_empty());

    let content = "// plugin\nexport default function report() {\n  console.log(']777;tterm-agent;plugin-agent;done');\n}\n";
    set_textarea_value(h.visual, &fields.plugin_content, content);
    save(h.visual, &h.setting);
    wait_saved(&mut h, 1);
    let saved = saved_agents(h.visual, &h.config);
    let Some(CustomAgentIntegration::PluginFile {
        config_dir_env,
        default_dir,
        path,
        content: saved_content,
        ..
    }) = saved["plugin-agent"].integration.clone()
    else {
        panic!("plugin integration");
    };
    assert_eq!(config_dir_env, "PLUGIN_HOME");
    assert_eq!(default_dir, [".plugin"]);
    assert_eq!(path, ["plugins", "agent.js"]);
    assert_eq!(saved_content, content);
}

#[gpui_kit::test]
fn resume_argv_with_spaces_and_quotes_round_trips_through_the_editor(cx: &mut TestAppContext) {
    let original = CustomAgent {
        id: "my-agent".to_string(),
        display_name: "My Agent".to_string(),
        icon: "bot".to_string(),
        color: String::new(),
        executables: vec!["my-agent".to_string()],
        packages: Vec::new(),
        headless_subcommands: Vec::new(),
        headless_flags: Vec::new(),
        value_options: Vec::new(),
        reports_stops: false,
        prefer_report_cwd: false,
        resume_argv: vec![
            "my-agent".to_string(),
            "--resume".to_string(),
            "{session}".to_string(),
            "--model".to_string(),
            "my model".to_string(),
            "--label".to_string(),
            "say \"hi\"".to_string(),
        ],
        integration: None,
    };
    let config = AppConfig {
        custom_agents: BTreeMap::from([(original.id.clone(), original.clone())]),
        ..AppConfig::default()
    };
    let mut h = harness(cx, config);
    let setting = h.setting.clone();
    wait_for(h.visual, "the custom agent row", |cx| {
        setting
            .read(cx)
            .statuses()
            .iter()
            .any(|status| status.key == "my-agent")
    });
    click(h.visual, &agent_action::edit("my-agent"));
    let fields = inputs(h.visual, &h.setting);
    let resume_value = h
        .visual
        .update(|_, cx| fields.resume.read(cx).value().to_string());
    assert_eq!(
        resume_value,
        "my-agent --resume {session} --model \"my model\" --label \"say \\\"hi\\\"\""
    );
    set_value(h.visual, &fields.name, "Renamed Agent");
    save(h.visual, &h.setting);
    wait_saved(&mut h, 1);
    let saved = saved_agents(h.visual, &h.config);
    assert_eq!(saved["my-agent"].display_name, "Renamed Agent");
    assert_eq!(saved["my-agent"].resume_argv, original.resume_argv);

    open_add(h.visual);
    let fields = inputs(h.visual, &h.setting);
    set_value(h.visual, &fields.id, "typed-agent");
    set_value(h.visual, &fields.name, "Typed Agent");
    set_value(
        h.visual,
        &fields.resume,
        "typed-agent --resume {session} --model \"my model\"",
    );
    save(h.visual, &h.setting);
    wait_saved(&mut h, 2);
    let saved = saved_agents(h.visual, &h.config);
    assert_eq!(
        saved["typed-agent"].resume_argv,
        [
            "typed-agent",
            "--resume",
            "{session}",
            "--model",
            "my model"
        ]
    );
}

#[gpui_kit::test]
fn invalid_reserved_and_duplicate_ids_keep_the_editor_open_without_writing(
    cx: &mut TestAppContext,
) {
    let mut h = harness(cx, AppConfig::default());
    open_add(h.visual);
    let fields = inputs(h.visual, &h.setting);
    set_value(h.visual, &fields.name, "Custom Agent");

    for reserved in ["claude", "agy"] {
        set_value(h.visual, &fields.id, reserved);
        save(h.visual, &h.setting);
        assert!(editor_open(h.visual, &h.setting));
        let error = editor_error(h.visual, &h.setting).unwrap_or_default();
        assert!(error.contains("reserved"), "{reserved}: {error}");
    }

    set_value(h.visual, &fields.id, "Bad_ID");
    save(h.visual, &h.setting);
    assert!(editor_open(h.visual, &h.setting));
    assert!(editor_error(h.visual, &h.setting).is_some());
    assert!(h.writes.lock().expect("writes").is_empty());

    set_value(h.visual, &fields.id, "fine-id");
    set_value(h.visual, &fields.name, "Fine Agent");
    save(h.visual, &h.setting);
    wait_saved(&mut h, 1);

    open_add(h.visual);
    let duplicate = inputs(h.visual, &h.setting);
    set_value(h.visual, &duplicate.id, "fine-id");
    set_value(h.visual, &duplicate.name, "Duplicate Agent");
    save(h.visual, &h.setting);
    assert!(editor_open(h.visual, &h.setting));
    let error = editor_error(h.visual, &h.setting).unwrap_or_default();
    assert!(error.contains("already in use"), "{error}");
    assert_eq!(h.writes.lock().expect("writes").len(), 1);
}

#[gpui_kit::test]
fn editing_preserves_unshown_fields_and_deleting_removes_the_custom_agent(cx: &mut TestAppContext) {
    let original = CustomAgent {
        id: "my-agent".to_string(),
        display_name: "Original Name".to_string(),
        icon: "bot".to_string(),
        color: "#aabbcc".to_string(),
        executables: vec!["my-agent".to_string()],
        packages: vec!["@example/my-agent".to_string()],
        headless_subcommands: vec!["run".to_string()],
        headless_flags: vec!["--json".to_string()],
        value_options: vec!["--model".to_string()],
        reports_stops: true,
        prefer_report_cwd: true,
        resume_argv: vec![
            "my-agent".to_string(),
            "--resume".to_string(),
            "{session}".to_string(),
        ],
        integration: Some(CustomAgentIntegration::JsonHooks {
            config_dir_env: "MY_AGENT_HOME".to_string(),
            under_variable: vec!["custom".to_string()],
            default_dir: vec![".my-agent".to_string()],
            file: "settings.json".to_string(),
            schema: JsonHookSchema::NestedGroups,
            transport: HookTransport::PosixTtyWalk,
            process_name: "my-agent-proc".to_string(),
            include_version: true,
            events: vec![HookEventMapping {
                event: "onStop".to_string(),
                state: "done".to_string(),
            }],
        }),
    };
    let config = AppConfig {
        custom_agents: BTreeMap::from([(original.id.clone(), original.clone())]),
        ..AppConfig::default()
    };
    let mut h = harness(cx, config);
    let setting = h.setting.clone();
    wait_for(h.visual, "the custom agent row", |cx| {
        setting
            .read(cx)
            .statuses()
            .iter()
            .any(|status| status.key == "my-agent")
    });
    click(h.visual, &agent_action::edit("my-agent"));
    assert!(laid_out(h.visual, CUSTOM_AGENT_EDITOR_ID));
    assert!(laid_out(h.visual, CUSTOM_AGENT_ID_BADGE_ID));
    let fields = inputs(h.visual, &h.setting);
    set_value(h.visual, &fields.name, "Renamed Agent");
    save(h.visual, &h.setting);
    wait_saved(&mut h, 1);
    let saved = saved_agents(h.visual, &h.config);
    let edited = &saved["my-agent"];
    assert_eq!(edited.display_name, "Renamed Agent");
    assert_eq!(edited.packages, ["@example/my-agent"]);
    assert_eq!(edited.headless_subcommands, ["run"]);
    assert_eq!(edited.headless_flags, ["--json"]);
    assert_eq!(edited.value_options, ["--model"]);
    assert!(edited.reports_stops);
    assert!(edited.prefer_report_cwd);
    let Some(CustomAgentIntegration::JsonHooks {
        under_variable,
        process_name,
        include_version,
        default_dir,
        file,
        events,
        ..
    }) = edited.integration.clone()
    else {
        panic!("hooks preserved");
    };
    assert_eq!(under_variable, ["custom"]);
    assert_eq!(process_name, "my-agent-proc");
    assert!(include_version);
    assert_eq!(default_dir, [".my-agent"]);
    assert_eq!(file, "settings.json");
    assert_eq!(events[0].event, "onStop");

    let setting = h.setting.clone();
    wait_for(h.visual, "the refreshed custom agent row", |cx| {
        setting
            .read(cx)
            .statuses()
            .iter()
            .any(|status| status.key == "my-agent")
    });
    click(h.visual, &agent_action::delete("my-agent"));
    wait_saved(&mut h, 2);
    let setting = h.setting.clone();
    wait_for(h.visual, "the deleted custom agent", |cx| {
        setting
            .read(cx)
            .statuses()
            .iter()
            .all(|status| status.key != "my-agent")
    });
    assert!(!saved_agents(h.visual, &h.config).contains_key("my-agent"));
    assert!(!laid_out(h.visual, &agent_row::agent_row_id("my-agent")));
}

fn color_picker_open(
    visual: &mut VisualTestContext,
    setting: &Entity<NotificationSetting>,
) -> bool {
    let setting = setting.clone();
    visual.update(|_, cx| {
        setting
            .read(cx)
            .custom_agent_editor()
            .is_some_and(|editor| editor.color_row.read(cx).picker_open())
    })
}

#[gpui_kit::test]
fn a_custom_colour_typed_into_the_picker_is_saved_with_the_agent(cx: &mut TestAppContext) {
    // The picker's Enter and Escape bindings come from the shared widgets.
    cx.update(tterm_ui::init);
    let mut h = harness(cx, AppConfig::default());
    open_add(h.visual);
    let fields = inputs(h.visual, &h.setting);
    set_value(h.visual, &fields.id, "tinted");
    set_value(h.visual, &fields.name, "Tinted");
    set_value(h.visual, &fields.executables, "tinted");

    let custom = format!("{CUSTOM_AGENT_COLOR_ID}-custom");
    click(h.visual, &custom);
    assert!(color_picker_open(h.visual, &h.setting));
    h.visual.simulate_keystrokes("secondary-a");
    h.visual.simulate_input("#ff6600");
    h.visual.simulate_keystrokes("enter");
    h.visual.run_until_parked();
    assert!(!color_picker_open(h.visual, &h.setting));
    assert!(
        editor_open(h.visual, &h.setting),
        "Enter closes only the picker"
    );

    // Escape with the picker open closes the picker and keeps the draft.
    click(h.visual, &custom);
    let setting = h.setting.clone();
    let consumed = h.visual.update(|window, cx| {
        setting.update(cx, |setting, cx| {
            setting.dismiss_custom_agent_editor(window, cx)
        })
    });
    assert!(consumed);
    assert!(editor_open(h.visual, &h.setting));
    assert!(!color_picker_open(h.visual, &h.setting));

    save(h.visual, &h.setting);
    wait_saved(&mut h, 1);
    assert_eq!(saved_agents(h.visual, &h.config)["tinted"].color, "#ff6600");
}
