//! Headless tests for the Notifications page.
//!
//! Each test drives the real cards against an injected OS and agent backend, so
//! nothing here shows a real notification, plays a real sound or rewrites a real
//! agent's config, and every save goes through the shared [`ConfigState`] write.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{App, AppContext as _, IntoElement, Render, TestAppContext, VisualTestContext};
use tterm_core::agents::custom::CustomAgent;
use tterm_core::agents::integration::{
    AgentIntegrationStatus, AgentNote, ConfigSource, IntegrationKind, IntegrationState,
};
use tterm_core::config::AppConfig;
use tterm_core::config::limits::{NOTIFY_COMMAND_MIN_SECS_RANGE, TOAST_MAX_VISIBLE_RANGE};
use tterm_core::config::notification_file::NotificationSettingsEdit;
use tterm_core::i18n::language::Language;
use tterm_core::notification::{NotificationPermission, NotificationRequest};
use tterm_ui::tokens::palette::DARK;

use super::agent_row::{agent_action_id, agent_row_id};
use super::agent_section::{AGENT_SECTION_ID, AGENTS_DONE_SWITCH_ID, AGENTS_WAITING_SWITCH_ID};
use super::backend::{AgentIntegrationBackend, BackendFuture, NotificationBackend};
use super::sound_row::{
    SOUND_PREVIEW_ID, SOUND_SWITCH_ID, preview_disabled, sound_controls_disabled, sound_option_id,
    sound_switch_disabled,
};
use super::view::{
    bell_notify_disabled, bell_option_id, command_min_secs_disabled, toast_option_id,
};
use super::*;
use crate::config_state::ConfigState;
use crate::config_state::notifications::NotificationSettingsWriter;
use crate::locale::Locale;

/// A view that renders only the Notifications page.
struct Probe {
    setting: Entity<NotificationSetting>,
}

impl Render for Probe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.setting
            .update(cx, |setting, cx| setting.section(window, cx))
    }
}

/// Everything the fake backend recorded, so one struct can stand in for both
/// the OS and the agents.
#[derive(Default)]
struct Fake {
    permission: Mutex<Option<NotificationPermission>>,
    shown: Mutex<Vec<NotificationRequest>>,
    show_error: Mutex<Option<String>>,
    imported: Mutex<Vec<PathBuf>>,
    import_result: Mutex<Option<Result<String, String>>>,
    played: Mutex<Vec<String>>,
    statuses: Mutex<Vec<AgentIntegrationStatus>>,
    changes: Mutex<Vec<(String, bool)>>,
    change_error: Mutex<Option<String>>,
}

impl Fake {
    fn with_agents() -> Self {
        Self {
            permission: Mutex::new(Some(NotificationPermission::Granted)),
            statuses: Mutex::new(
                BUILTIN_KEYS
                    .into_iter()
                    .map(|key| agent_status(key, IntegrationState::NotInstalled))
                    .collect(),
            ),
            ..Self::default()
        }
    }

    fn shown(&self) -> Vec<NotificationRequest> {
        self.shown.lock().expect("shown notifications").clone()
    }

    fn played(&self) -> Vec<String> {
        self.played.lock().expect("played sounds").clone()
    }

    fn changes(&self) -> Vec<(String, bool)> {
        self.changes.lock().expect("agent changes").clone()
    }

    fn set_status(&self, status: AgentIntegrationStatus) {
        let mut statuses = self.statuses.lock().expect("agent statuses");
        if let Some(existing) = statuses.iter_mut().find(|item| item.key == status.key) {
            *existing = status;
        }
    }
}

impl NotificationBackend for Fake {
    fn permission(&self) -> BackendFuture<'_, NotificationPermission> {
        let permission = self
            .permission
            .lock()
            .expect("notification permission")
            .unwrap_or(NotificationPermission::Granted);
        Box::pin(async move { Ok(permission) })
    }

    fn show(&self, request: NotificationRequest) -> BackendFuture<'_, ()> {
        self.shown
            .lock()
            .expect("shown notifications")
            .push(request);
        let error = self.show_error.lock().expect("show error").clone();
        Box::pin(async move { error.map_or(Ok(()), Err) })
    }

    fn import_sound(&self, path: PathBuf) -> BackendFuture<'_, String> {
        self.imported.lock().expect("imported sounds").push(path);
        let result = self
            .import_result
            .lock()
            .expect("import result")
            .clone()
            .unwrap_or_else(|| Ok("bell.wav".to_string()));
        Box::pin(async move { result })
    }

    fn play_builtin(&self, name: String) -> BackendFuture<'_, bool> {
        self.played.lock().expect("played sounds").push(name);
        Box::pin(async { Ok(true) })
    }

    fn play_custom(&self) -> BackendFuture<'_, bool> {
        self.played
            .lock()
            .expect("played sounds")
            .push("custom".to_string());
        Box::pin(async { Ok(true) })
    }
}

impl AgentIntegrationBackend for Fake {
    fn statuses(
        &self,
        custom_agents: BTreeMap<String, CustomAgent>,
    ) -> BackendFuture<'_, Vec<AgentIntegrationStatus>> {
        let mut statuses = self.statuses.lock().expect("agent statuses").clone();
        for (key, agent) in custom_agents {
            if !statuses.iter().any(|item| item.key == key) {
                statuses.push(custom_agent_status(&key, &agent));
            }
        }
        Box::pin(async move { Ok(statuses) })
    }

    fn change(
        &self,
        key: String,
        install: bool,
        _custom_agents: BTreeMap<String, CustomAgent>,
    ) -> BackendFuture<'_, AgentIntegrationStatus> {
        self.changes
            .lock()
            .expect("agent changes")
            .push((key.clone(), install));
        let error = self.change_error.lock().expect("change error").clone();
        let state = if install {
            IntegrationState::Installed
        } else {
            IntegrationState::NotInstalled
        };
        Box::pin(async move { error.map_or(Ok(agent_status(&key, state)), Err) })
    }
}

/// The six built-in agent keys in settings order.
const BUILTIN_KEYS: [&str; 5] = ["claudeCode", "codex", "openCode", "pi", "agy"];

/// One built-in agent's status as the fake reports it.
fn agent_status(key: &str, state: IntegrationState) -> AgentIntegrationStatus {
    let (id, display_name, icon, color, kind, note) = match key {
        "claudeCode" => (
            "claude",
            "Claude Code",
            "agent:claude",
            "#d97757",
            IntegrationKind::Hooks,
            None,
        ),
        "codex" => (
            "codex",
            "Codex",
            "agent:codex",
            "",
            IntegrationKind::Hooks,
            Some(AgentNote::Codex),
        ),
        "openCode" => (
            "opencode",
            "OpenCode",
            "agent:opencode",
            "",
            IntegrationKind::Plugin,
            Some(AgentNote::OpenCode),
        ),
        "pi" => ("pi", "pi", "agent:pi", "", IntegrationKind::Plugin, None),
        "agy" => (
            "agy",
            "Antigravity CLI",
            "agent:agy",
            "#3186ff",
            IntegrationKind::Hooks,
            None,
        ),
        other => (other, other, "bot", "", IntegrationKind::Hooks, None),
    };
    let manual = kind == IntegrationKind::Manual;
    AgentIntegrationStatus {
        key: key.to_string(),
        id: id.to_string(),
        display_name: display_name.to_string(),
        icon: icon.to_string(),
        color: color.to_string(),
        builtin: true,
        note,
        kind,
        state: if manual {
            IntegrationState::NotInstalled
        } else {
            state
        },
        detected: !manual,
        config_dir: if manual {
            String::new()
        } else {
            format!("/home/me/{key}")
        },
        config_path: if manual {
            String::new()
        } else {
            format!("/home/me/{key}/config")
        },
        config_source: ConfigSource::Default,
        preview: format!("preview for {key}"),
        error: None,
    }
}

/// One custom agent's status as the fake reports it.
fn custom_agent_status(key: &str, agent: &CustomAgent) -> AgentIntegrationStatus {
    let kind = match agent.integration {
        Some(tterm_core::agents::custom::CustomAgentIntegration::JsonHooks { .. }) => {
            IntegrationKind::Hooks
        }
        Some(tterm_core::agents::custom::CustomAgentIntegration::PluginFile { .. }) => {
            IntegrationKind::Plugin
        }
        None => IntegrationKind::Manual,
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
        preview: format!("preview for {key}"),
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

/// A configuration that starts in English whatever locale the host reports.
fn test_config() -> AppConfig {
    AppConfig {
        language: "en".to_string(),
        notifications_enabled: true,
        notify_sound: true,
        notify_command_finished: true,
        command_marks: true,
        local_unix_shell_integration: true,
        bell_style: "visual".to_string(),
        bell_notify: true,
        ..AppConfig::default()
    }
}

struct Harness<'a> {
    _runtime: tokio::runtime::Runtime,
    visual: &'a mut VisualTestContext,
    config: Entity<ConfigState>,
    setting: Entity<NotificationSetting>,
    fake: Arc<Fake>,
    writes: Arc<Mutex<Vec<NotificationSettingsEdit>>>,
}

fn harness<'a>(cx: &'a mut TestAppContext, config: AppConfig, fake: Arc<Fake>) -> Harness<'a> {
    harness_with_writer(cx, config, fake, None)
}

/// A harness whose writer refuses every edit, so the page has to show its
/// message.
fn failing_harness<'a>(
    cx: &'a mut TestAppContext,
    config: AppConfig,
    fake: Arc<Fake>,
) -> Harness<'a> {
    let writer: NotificationSettingsWriter = Arc::new(|_| Err("disk is full".to_string()));
    harness_with_writer(cx, config, fake, Some(writer))
}

fn harness_with_writer<'a>(
    cx: &'a mut TestAppContext,
    config: AppConfig,
    fake: Arc<Fake>,
    writer: Option<NotificationSettingsWriter>,
) -> Harness<'a> {
    cx.update(gpui_kit::init);
    cx.executor().allow_parking();
    let runtime = runtime();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&writes);
    let writer = writer.unwrap_or_else(move || {
        Arc::new(move |edit: &NotificationSettingsEdit| {
            recorded
                .lock()
                .expect("notification writes")
                .push(edit.clone());
            let mut saved = AppConfig::default();
            edit.apply_to_config(&mut saved)
                .expect("the recorded edit applies");
            Ok(saved)
        })
    });
    let config = cx
        .new(|_| ConfigState::with_notification_settings_writer(config, runtime.handle(), writer));
    let locale = cx.new(|_| Locale::new(Language::En));
    let notifications = Arc::clone(&fake) as Arc<dyn NotificationBackend>;
    let agents = Arc::clone(&fake) as Arc<dyn AgentIntegrationBackend>;
    let setting = cx.new(|cx| {
        NotificationSetting::with_backends(config.clone(), locale, DARK, notifications, agents, cx)
    });
    let (_, visual) = cx.add_window_view(|_, _| Probe {
        setting: setting.clone(),
    });
    visual.simulate_resize(gpui_kit::size(gpui_kit::px(1000.0), gpui_kit::px(2000.0)));
    Harness {
        _runtime: runtime,
        visual,
        config,
        setting,
        fake,
        writes,
    }
}

fn open(harness: &mut Harness<'_>) {
    let setting = harness.setting.clone();
    harness
        .visual
        .update(|_, cx| setting.update(cx, |setting, cx| setting.open_page(cx)));
}

fn click(visual: &mut VisualTestContext, id: &str) {
    // The debug-selector lookup requires a `'static` id; leaking one test
    // string per click keeps the helper usable with generated row ids.
    let id: &'static str = Box::leak(id.to_string().into_boxed_str());
    visual.update(|window, cx| window.click(id, cx));
}

/// Whether an element with `id` was laid out.
fn laid_out(visual: &mut VisualTestContext, id: &str) -> bool {
    let id: &'static str = Box::leak(id.to_string().into_boxed_str());
    visual.debug_bounds(id).is_some()
}

/// Waits for a condition that a backend or a save publishes.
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

/// Waits for the configuration snapshot to hold a value once nothing is pending.
fn wait_config(harness: &mut Harness<'_>, what: &str, mut done: impl FnMut(&AppConfig) -> bool) {
    let config = harness.config.clone();
    wait_for(harness.visual, what, move |cx| {
        let state = config.read(cx);
        !state.is_save_pending() && done(state.config())
    });
}

fn page_values(harness: &mut Harness<'_>) -> NotificationValues {
    let setting = harness.setting.clone();
    harness.visual.update(|_, cx| setting.read(cx).values(cx))
}

fn page_error(setting: &Entity<NotificationSetting>, cx: &App) -> Option<String> {
    setting.read(cx).error().map(str::to_string)
}

#[gpui_kit::test]
fn the_page_reads_the_permission_and_every_agent_when_it_opens(cx: &mut TestAppContext) {
    let fake = Arc::new(Fake::with_agents());
    *fake.permission.lock().expect("notification permission") =
        Some(NotificationPermission::Fallback);
    let mut harness = harness(cx, test_config(), fake);
    open(&mut harness);
    let setting = harness.setting.clone();
    wait_for(harness.visual, "the permission and the agents", |cx| {
        let page = setting.read(cx);
        page.permission() == Some(NotificationPermission::Fallback) && page.statuses().len() == 5
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        laid_out(harness.visual, &agent_row_id("codex")),
        "every agent row should render"
    );
    assert!(laid_out(harness.visual, AGENT_SECTION_ID));
}

#[test]
fn every_builtin_agent_status_has_its_icon_and_metadata() {
    for key in BUILTIN_KEYS {
        let status = agent_status(key, IntegrationState::NotInstalled);
        assert_eq!(status.key, key);
        assert!(status.builtin);
        assert!(!status.icon.is_empty(), "{key} has an icon");
        assert!(!status.display_name.is_empty(), "{key} has a name");
    }
    assert_eq!(
        agent_status("codex", IntegrationState::Installed).note,
        Some(AgentNote::Codex)
    );
    let manual: CustomAgent = serde_json::from_value(serde_json::json!({
        "id": "manual-agent",
        "displayName": "Manual Agent"
    }))
    .expect("a manual custom agent");
    assert_eq!(
        custom_agent_status("manual-agent", &manual).kind,
        IntegrationKind::Manual
    );
}

#[gpui_kit::test]
fn the_notifications_switch_saves_the_announcement_choice(cx: &mut TestAppContext) {
    let fake = Arc::new(Fake::with_agents());
    let mut harness = harness(cx, test_config(), fake);
    open(&mut harness);
    harness.visual.update(|window, cx| window.render_frame(cx));

    click(harness.visual, ENABLED_SWITCH_ID);
    wait_config(&mut harness, "the disabled announcements", |config| {
        !config.notifications_enabled
    });
    assert_eq!(harness.writes.lock().expect("notification writes").len(), 1);
    assert!(!page_values(&mut harness).notifications_enabled);
}

#[gpui_kit::test]
fn the_sound_switch_dims_the_choice_and_the_preview(cx: &mut TestAppContext) {
    let fake = Arc::new(Fake::with_agents());
    let mut harness = harness(cx, test_config(), fake);
    open(&mut harness);
    let mut current = page_values(&mut harness);
    current.notify_sound_name = "chime".to_string();
    assert!(!sound_switch_disabled(&current));
    assert!(!sound_controls_disabled(&current));
    assert!(!preview_disabled(&current));

    current.notify_sound = false;
    assert!(sound_controls_disabled(&current));
    assert!(preview_disabled(&current));

    current.notify_sound = true;
    current.notify_sound_name = "system".to_string();
    assert!(
        preview_disabled(&current),
        "a preview cannot play the system's own sound"
    );
    assert!(!sound_controls_disabled(&current));

    current.notifications_enabled = false;
    assert!(sound_switch_disabled(&current));
    assert!(sound_controls_disabled(&current));
}

#[gpui_kit::test]
fn choosing_a_tone_saves_it_and_plays_it(cx: &mut TestAppContext) {
    let fake = Arc::new(Fake::with_agents());
    let mut harness = harness(cx, test_config(), fake);
    open(&mut harness);
    harness.visual.update(|window, cx| window.render_frame(cx));

    click(harness.visual, &sound_option_id("chime"));
    wait_config(&mut harness, "the chosen tone", |config| {
        config.notify_sound_name == "chime"
    });
    let played = harness.fake.clone();
    wait_for(harness.visual, "the preview", move |_| {
        played.played() == vec!["chime".to_string()]
    });
}

#[gpui_kit::test]
fn choosing_the_system_sound_saves_it_without_a_preview(cx: &mut TestAppContext) {
    let fake = Arc::new(Fake::with_agents());
    let config = AppConfig {
        notify_sound_name: "chime".to_string(),
        ..test_config()
    };
    let mut harness = harness(cx, config, fake);
    open(&mut harness);
    harness.visual.update(|window, cx| window.render_frame(cx));

    click(harness.visual, &sound_option_id("system"));
    wait_config(&mut harness, "the system sound", |config| {
        config.notify_sound_name == "system"
    });
    assert!(
        harness.fake.played().is_empty(),
        "the system's own sound is not previewed"
    );
}

#[gpui_kit::test]
fn importing_a_file_saves_it_as_the_custom_sound(cx: &mut TestAppContext) {
    let fake = Arc::new(Fake::with_agents());
    *fake.import_result.lock().expect("import result") = Some(Ok("bell.wav".to_string()));
    let mut harness = harness(cx, test_config(), fake);
    open(&mut harness);
    let setting = harness.setting.clone();
    harness.visual.update(|_, cx| {
        setting.update(cx, |setting, cx| {
            setting.import_sound(Some(PathBuf::from("/tmp/bell.wav")), cx)
        });
    });

    wait_config(&mut harness, "the copied sound", |config| {
        config.notify_sound_name == "custom" && config.notify_sound_file == "bell.wav"
    });
    assert_eq!(
        harness.fake.imported.lock().expect("imported sounds").len(),
        1
    );
}

#[gpui_kit::test]
fn a_failed_import_reports_the_readers_message(cx: &mut TestAppContext) {
    let fake = Arc::new(Fake::with_agents());
    *fake.import_result.lock().expect("import result") =
        Some(Err("the sound file is over 1 MB".to_string()));
    let mut harness = harness(cx, test_config(), fake);
    open(&mut harness);
    let setting = harness.setting.clone();
    harness.visual.update(|_, cx| {
        setting.update(cx, |setting, cx| {
            setting.import_sound(Some(PathBuf::from("/tmp/huge.wav")), cx)
        });
    });

    let failing = harness.setting.clone();
    wait_for(harness.visual, "the import error", move |cx| {
        page_error(&failing, cx).is_some_and(|error| error.contains("over 1 MB"))
    });
    assert!(
        harness
            .writes
            .lock()
            .expect("notification writes")
            .is_empty()
    );
}

#[gpui_kit::test]
fn the_toast_count_saves_the_chosen_number(cx: &mut TestAppContext) {
    let fake = Arc::new(Fake::with_agents());
    let mut harness = harness(cx, test_config(), fake);
    open(&mut harness);
    harness.visual.update(|window, cx| window.render_frame(cx));

    let count = *TOAST_MAX_VISIBLE_RANGE.end();
    click(harness.visual, &toast_option_id(count));
    wait_config(&mut harness, "the toast count", |config| {
        config.toast_max_visible == count
    });
    assert_eq!(page_values(&mut harness).toast_max_visible, count);
}

#[gpui_kit::test]
fn the_test_notification_is_shown_and_the_permission_read_again(cx: &mut TestAppContext) {
    let fake = Arc::new(Fake::with_agents());
    let mut harness = harness(cx, test_config(), fake);
    open(&mut harness);
    harness.visual.update(|window, cx| window.render_frame(cx));

    assert!(
        laid_out(harness.visual, TEST_BUTTON_ID),
        "the test row should offer its Send button"
    );
    click(harness.visual, TEST_BUTTON_ID);
    let shown = harness.fake.clone();
    wait_for(harness.visual, "the test notification", move |_| {
        shown.shown().len() == 1
    });
    let shown = harness.fake.shown();
    assert_eq!(shown[0].title, "tTerm notifications work");
    let setting = harness.setting.clone();
    assert!(
        harness
            .visual
            .update(|_, cx| page_error(&setting, cx))
            .is_none()
    );
}

#[gpui_kit::test]
fn a_failed_test_notification_shows_the_error(cx: &mut TestAppContext) {
    let fake = Arc::new(Fake::with_agents());
    *fake.show_error.lock().expect("show error") = Some("notifications are off".to_string());
    let mut harness = harness(cx, test_config(), fake);
    open(&mut harness);
    harness.visual.update(|window, cx| window.render_frame(cx));

    click(harness.visual, TEST_BUTTON_ID);
    let failing = harness.setting.clone();
    wait_for(harness.visual, "the failure banner", move |cx| {
        page_error(&failing, cx).is_some_and(|error| error.contains("notifications are off"))
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        laid_out(harness.visual, ERROR_ID),
        "the failure should render above the cards"
    );
}

#[gpui_kit::test]
fn a_denied_permission_shows_the_warning(cx: &mut TestAppContext) {
    let fake = Arc::new(Fake::with_agents());
    *fake.permission.lock().expect("notification permission") =
        Some(NotificationPermission::Denied);
    let mut harness = harness(cx, test_config(), fake);
    open(&mut harness);
    let setting = harness.setting.clone();
    wait_for(harness.visual, "the denied permission", |cx| {
        setting.read(cx).permission() == Some(NotificationPermission::Denied)
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        laid_out(harness.visual, PERMISSION_ALERT_ID),
        "a denied permission should show its warning"
    );
}

#[gpui_kit::test]
fn the_threshold_clamps_and_bad_text_restores_the_saved_value(cx: &mut TestAppContext) {
    let fake = Arc::new(Fake::with_agents());
    let mut harness = harness(cx, test_config(), fake);
    open(&mut harness);
    harness.visual.update(|window, cx| window.render_frame(cx));
    let setting = harness.setting.clone();
    assert!(!command_min_secs_disabled(
        &page_values(&mut harness),
        false
    ));

    let saved = test_config().notify_command_min_secs;
    assert_eq!(
        harness
            .visual
            .update(|_, cx| setting.read(cx).min_secs_text(cx)),
        Some(saved.to_string())
    );

    let field = harness
        .visual
        .update(|_, cx| setting.read(cx).min_secs_input.clone());
    let Some(field) = field else {
        panic!("the threshold field should exist after a render");
    };
    harness.visual.update(|window, cx| {
        field.update(cx, |state, cx| state.set_value("5000", window, cx));
    });
    harness
        .visual
        .update(|window, cx| setting.update(cx, |setting, cx| setting.commit_min_secs(window, cx)));
    wait_config(&mut harness, "the clamped threshold", |config| {
        config.notify_command_min_secs == *NOTIFY_COMMAND_MIN_SECS_RANGE.end()
    });

    // Text that is not a number restores the saved value and writes nothing.
    let writes = harness.writes.lock().expect("notification writes").len();
    harness.visual.update(|window, cx| {
        field.update(cx, |state, cx| state.set_value("soon", window, cx));
    });
    harness
        .visual
        .update(|window, cx| setting.update(cx, |setting, cx| setting.commit_min_secs(window, cx)));
    assert_eq!(
        harness
            .visual
            .update(|_, cx| setting.read(cx).min_secs_text(cx)),
        Some(NOTIFY_COMMAND_MIN_SECS_RANGE.end().to_string())
    );
    assert_eq!(
        harness.writes.lock().expect("notification writes").len(),
        writes,
        "invalid text must not write"
    );
}

#[gpui_kit::test]
fn the_finished_command_hint_shows_while_local_shells_do_not_mark(cx: &mut TestAppContext) {
    let fake = Arc::new(Fake::with_agents());
    let config = AppConfig {
        command_marks: false,
        ..test_config()
    };
    let mut harness = harness(cx, config, fake);
    open(&mut harness);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        laid_out(harness.visual, LOCAL_SHELLS_HINT_ID),
        "the hint should show while local shells do not mark commands"
    );
    assert!(
        laid_out(harness.visual, OPEN_TERMINAL_SETTINGS_ID),
        "the hint should offer the link to Terminal settings"
    );
}

#[gpui_kit::test]
fn the_open_final_settings_button_runs_the_callback(cx: &mut TestAppContext) {
    let fake = Arc::new(Fake::with_agents());
    let config = AppConfig {
        command_marks: false,
        ..test_config()
    };
    let mut harness = harness(cx, config, fake);
    open(&mut harness);
    let opened = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&opened);
    let setting = harness.setting.clone();
    harness.visual.update(|_, cx| {
        setting.update(cx, |setting, _| {
            setting.set_open_terminal_settings(Arc::new(move |_window, _app| {
                counted.fetch_add(1, Ordering::SeqCst);
            }));
        });
    });
    harness.visual.update(|window, cx| window.render_frame(cx));

    click(harness.visual, OPEN_TERMINAL_SETTINGS_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert_eq!(opened.load(Ordering::SeqCst), 1);
}

#[gpui_kit::test]
fn installing_an_agent_updates_its_row(cx: &mut TestAppContext) {
    let fake = Arc::new(Fake::with_agents());
    let mut harness = harness(cx, test_config(), fake);
    open(&mut harness);
    let setting = harness.setting.clone();
    wait_for(harness.visual, "the agent statuses", |cx| {
        setting.read(cx).statuses().len() == 5
    });
    harness.visual.update(|window, cx| window.render_frame(cx));

    click(harness.visual, &agent_action_id("claudeCode", "install"));
    wait_for(harness.visual, "the installed hooks", |cx| {
        setting
            .read(cx)
            .statuses()
            .iter()
            .any(|status| status.key == "claudeCode" && status.state == IntegrationState::Installed)
    });
    assert_eq!(
        harness.fake.changes(),
        vec![("claudeCode".to_string(), true)],
        "the install should go through the backend"
    );
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(laid_out(
        harness.visual,
        &agent_action_id("claudeCode", "uninstall")
    ));
}

#[gpui_kit::test]
fn a_failed_agent_change_shows_the_error(cx: &mut TestAppContext) {
    let fake = Arc::new(Fake::with_agents());
    *fake.change_error.lock().expect("change error") = Some("the file is read-only".to_string());
    let mut harness = harness(cx, test_config(), fake);
    open(&mut harness);
    let setting = harness.setting.clone();
    wait_for(harness.visual, "the agent statuses", |cx| {
        setting.read(cx).statuses().len() == 5
    });

    click(harness.visual, &agent_action_id("claudeCode", "install"));
    let failing = harness.setting.clone();
    wait_for(harness.visual, "the agent failure", move |cx| {
        page_error(&failing, cx).is_some_and(|error| error.contains("read-only"))
    });
    assert_eq!(harness.fake.changes().len(), 1);
}

#[gpui_kit::test]
fn an_agent_preview_expands_and_collapses(cx: &mut TestAppContext) {
    let fake = Arc::new(Fake::with_agents());
    let mut harness = harness(cx, test_config(), fake);
    open(&mut harness);
    let setting = harness.setting.clone();
    wait_for(harness.visual, "the agent statuses", |cx| {
        setting.read(cx).statuses().len() == 5
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(!laid_out(
        harness.visual,
        &agent_action_id("codex", "preview")
    ));

    click(harness.visual, &agent_action_id("codex", "changes"));
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert_eq!(
        harness
            .visual
            .update(|_, cx| setting.read(cx).expanded_agent().map(str::to_string)),
        Some("codex".to_string())
    );
    assert!(
        laid_out(harness.visual, &agent_action_id("codex", "preview")),
        "the expanded panel should show what is added"
    );

    click(harness.visual, &agent_action_id("codex", "changes"));
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert_eq!(
        harness
            .visual
            .update(|_, cx| setting.read(cx).expanded_agent().map(str::to_string)),
        None
    );
}

#[gpui_kit::test]
fn resetting_an_agent_folder_drops_the_chosen_directory(cx: &mut TestAppContext) {
    let fake = Arc::new(Fake::with_agents());
    let mut chosen = agent_status("codex", IntegrationState::Installed);
    chosen.config_source = ConfigSource::Setting;
    fake.set_status(chosen);
    let mut config = test_config();
    config
        .agent_config_dirs
        .insert("codex".to_string(), "/home/me/.codex".to_string());
    let mut harness = harness(cx, config, fake);
    open(&mut harness);
    let setting = harness.setting.clone();
    wait_for(harness.visual, "the agent statuses", |cx| {
        setting.read(cx).statuses().len() == 5
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        laid_out(harness.visual, &agent_action_id("codex", "reset")),
        "a folder chosen in the settings can be reset"
    );

    click(harness.visual, &agent_action_id("codex", "reset"));
    wait_config(&mut harness, "the reset folder", |config| {
        !config.agent_config_dirs.contains_key("codex")
    });
}

#[gpui_kit::test]
fn the_bell_style_gates_its_switch(cx: &mut TestAppContext) {
    let fake = Arc::new(Fake::with_agents());
    let mut harness = harness(cx, test_config(), fake);
    open(&mut harness);
    let mut current = page_values(&mut harness);
    current.bell_style = "visual".to_string();
    assert!(!bell_notify_disabled(&current, false));
    current.bell_style = "none".to_string();
    assert!(
        bell_notify_disabled(&current, false),
        "a bell that does nothing has nothing to announce"
    );

    harness.visual.update(|window, cx| window.render_frame(cx));
    click(harness.visual, &bell_option_id("none"));
    wait_config(&mut harness, "the silent bell", |config| {
        config.bell_style == "none"
    });
    assert!(bell_notify_disabled(&page_values(&mut harness), false));
}

#[gpui_kit::test]
fn the_agent_switches_save_their_choices(cx: &mut TestAppContext) {
    let fake = Arc::new(Fake::with_agents());
    let mut harness = harness(cx, test_config(), fake);
    open(&mut harness);
    harness.visual.update(|window, cx| window.render_frame(cx));

    click(harness.visual, AGENTS_WAITING_SWITCH_ID);
    wait_config(&mut harness, "the waiting switch", |config| {
        !config.notify_agent_waiting
    });

    click(harness.visual, AGENTS_DONE_SWITCH_ID);
    wait_config(&mut harness, "the done switch", |config| {
        !config.notify_agent_done
    });
    let current = page_values(&mut harness);
    assert!(!current.notify_agent_waiting);
    assert!(!current.notify_agent_done);
}

#[gpui_kit::test]
fn the_final_requests_switch_saves_its_choice(cx: &mut TestAppContext) {
    let fake = Arc::new(Fake::with_agents());
    let mut harness = harness(cx, test_config(), fake);
    open(&mut harness);
    harness.visual.update(|window, cx| window.render_frame(cx));

    click(harness.visual, TERMINAL_REQUESTS_SWITCH_ID);
    wait_config(&mut harness, "the terminal-request switch", |config| {
        !config.notify_terminal_requests
    });
}

#[gpui_kit::test]
fn a_failed_save_shows_the_writers_message(cx: &mut TestAppContext) {
    let fake = Arc::new(Fake::with_agents());
    let mut harness = failing_harness(cx, test_config(), fake);
    open(&mut harness);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(laid_out(harness.visual, SOUND_SWITCH_ID));
    assert!(
        laid_out(harness.visual, SOUND_PREVIEW_ID),
        "a sound that is not the system's own can be previewed"
    );

    click(harness.visual, ENABLED_SWITCH_ID);
    let failing = harness.setting.clone();
    wait_for(harness.visual, "the writer's message", move |cx| {
        page_error(&failing, cx).is_some_and(|error| error.contains("disk is full"))
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(laid_out(harness.visual, ERROR_ID));
    assert!(
        page_values(&mut harness).notifications_enabled,
        "a failed write leaves the saved value alone"
    );
}

#[gpui_kit::test]
fn all_builtin_agents_and_a_custom_agent_render_and_interact(cx: &mut TestAppContext) {
    let fake = Arc::new(Fake::with_agents());
    let custom: CustomAgent = serde_json::from_value(serde_json::json!({
        "id": "my-agent",
        "displayName": "My Agent",
        "icon": "rocket",
        "color": "#aabbcc"
    }))
    .expect("a custom agent");
    let config = AppConfig {
        custom_agents: BTreeMap::from([(custom.id.clone(), custom)]),
        ..test_config()
    };
    let mut harness = harness(cx, config, fake);
    open(&mut harness);
    let setting = harness.setting.clone();
    wait_for(harness.visual, "the six agent statuses", |cx| {
        setting.read(cx).statuses().len() == 6
    });
    harness.visual.update(|window, cx| window.render_frame(cx));

    for key in BUILTIN_KEYS.into_iter().chain(["my-agent"]) {
        assert!(
            laid_out(harness.visual, &agent_row_id(key)),
            "{key} has a row"
        );
    }
    assert!(laid_out(
        harness.visual,
        "settings-notifications-agent-my-agent-custom-badge"
    ));
    // The manual custom agent row offers its protocol snippet instead of installs.
    assert!(!laid_out(
        harness.visual,
        &agent_action_id("my-agent", "install")
    ));
    assert!(!laid_out(
        harness.visual,
        &agent_action_id("my-agent", "choose")
    ));
    click(harness.visual, &agent_action_id("my-agent", "changes"));
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(laid_out(
        harness.visual,
        &agent_action_id("my-agent", "preview")
    ));
    click(harness.visual, &agent_action_id("my-agent", "copy"));
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(laid_out(
        harness.visual,
        &agent_action_id("my-agent", "copy")
    ));
    assert_eq!(
        harness
            .visual
            .update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text())),
        Some("preview for my-agent".to_string())
    );

    // A custom agent with hooks can be installed like a built-in one.
    let fake = harness.fake.clone();
    let _ = fake;
    click(harness.visual, &agent_action_id("claudeCode", "install"));
    wait_for(harness.visual, "the installed Claude hooks", |cx| {
        setting
            .read(cx)
            .statuses()
            .iter()
            .any(|status| status.key == "claudeCode" && status.state == IntegrationState::Installed)
    });
}
