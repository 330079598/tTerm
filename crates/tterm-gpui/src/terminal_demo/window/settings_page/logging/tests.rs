//! Headless tests for the Logging page.
//!
//! Each test drives the real cards over an injected configuration writer and an
//! offline log backend, because the page's only write path is the shared
//! [`ConfigState`](crate::config_state::ConfigState) save and no test may touch
//! a real log directory or manager.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    App, AppContext, Context, Entity, IntoElement, Render, TestAppContext, VisualTestContext,
    Window,
};
use tterm_core::config::AppConfig;
use tterm_core::config::logging_file::LoggingSettingsEdit;
use tterm_core::events::session_log::TerminalLogStatus;
use tterm_core::i18n::language::Language;
use tterm_ui::tokens::palette::DARK;

use super::dialogs::{CANCEL_BUTTON_ID, CONFIRM_BUTTON_ID};
use super::fields::LoggingField;
use super::status::{LoggingBackend, OpenDirectoryFuture, StatusFuture};
use super::*;
use crate::config_state::ConfigState;
use crate::config_state::logging::LoggingSettingsWriter;
use crate::locale::Locale;

/// A view that renders only the Logging page, so a click finds its selector.
struct Probe {
    setting: Entity<LoggingSetting>,
}

impl Render for Probe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.setting
            .update(cx, |setting, cx| setting.section(window, cx))
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("test runtime")
}

/// The saved values every test starts from, independent of the host locale.
fn english_config() -> AppConfig {
    AppConfig {
        language: "en".to_string(),
        ..AppConfig::default()
    }
}

fn recording_writer(writes: Arc<Mutex<Vec<LoggingSettingsEdit>>>) -> LoggingSettingsWriter {
    Arc::new(move |_log, edit| {
        writes.lock().expect("logging writes").push(edit.clone());
        let mut saved = AppConfig::default();
        edit.apply_to_config(&mut saved)?;
        Ok(saved)
    })
}

fn config_state(
    cx: &mut TestAppContext,
    config: AppConfig,
    writer: LoggingSettingsWriter,
) -> (tokio::runtime::Runtime, Entity<ConfigState>) {
    cx.update(gpui_kit::init);
    cx.executor().allow_parking();
    let runtime = runtime();
    let state =
        cx.new(|_| ConfigState::with_logging_settings_writer(config, runtime.handle(), writer));
    (runtime, state)
}

fn setting_for(cx: &mut TestAppContext, state: Entity<ConfigState>) -> Entity<LoggingSetting> {
    let locale = cx.new(|_| Locale::new(Language::En));
    cx.new(|cx| LoggingSetting::new(state, locale, DARK, None, cx))
}

fn editor(
    cx: &mut TestAppContext,
    config: AppConfig,
    writer: LoggingSettingsWriter,
) -> (
    tokio::runtime::Runtime,
    Entity<ConfigState>,
    Entity<LoggingSetting>,
) {
    let (runtime, state) = config_state(cx, config, writer);
    let setting = setting_for(cx, state.clone());
    (runtime, state, setting)
}

fn show(cx: &mut TestAppContext, setting: Entity<LoggingSetting>) -> &mut VisualTestContext {
    let (_, visual) = cx.add_window_view(|_, _| Probe { setting });
    visual.simulate_resize(gpui_kit::size(gpui_kit::px(900.0), gpui_kit::px(2_400.0)));
    visual
}

fn open(visual: &mut VisualTestContext, setting: &Entity<LoggingSetting>) {
    visual.update(|_, cx| {
        setting.update(cx, |setting, cx| setting.open_page(cx));
    });
    // An inactive test window never reports focus changes, so the text fields
    // could not commit on blur without this.
    visual.update(|window, cx| {
        window.activate_window();
        window.render_frame(cx);
    });
    visual.run_until_parked();
}

fn render(visual: &mut VisualTestContext) {
    visual.update(|window, cx| window.render_frame(cx));
}

fn click(visual: &mut VisualTestContext, id: impl Into<gpui_kit::ElementId>) {
    render(visual);
    visual.update(|window, cx| window.click(id, cx));
    render(visual);
}

fn press(visual: &mut VisualTestContext, chord: &str) {
    render(visual);
    visual.simulate_keystrokes(chord);
    render(visual);
}

/// Replaces the focused field's whole text, the way a user does.
fn replace_field(visual: &mut VisualTestContext, text: &str) {
    press(
        visual,
        if cfg!(target_os = "macos") {
            "cmd-a"
        } else {
            "ctrl-a"
        },
    );
    visual.simulate_input(text);
    render(visual);
}

fn wait_until(visual: &mut VisualTestContext, mut condition: impl FnMut(&App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if visual.update(|_, cx| condition(cx)) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for the save");
        visual.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn wait_for_save(visual: &mut VisualTestContext, setting: &Entity<LoggingSetting>) {
    wait_until(visual, |cx| !setting.read(cx).is_saving());
}

/// The saved configuration the page shows.
fn saved(config: &Entity<ConfigState>, cx: &App) -> AppConfig {
    config.read(cx).config().clone()
}

fn written(writes: &Arc<Mutex<Vec<LoggingSettingsEdit>>>) -> Vec<LoggingSettingsEdit> {
    writes.lock().expect("logging writes").clone()
}

#[gpui_kit::test]
fn the_page_shows_the_saved_values(cx: &mut TestAppContext) {
    let (_runtime, _config, setting) = editor(
        cx,
        AppConfig {
            terminal_log_name_template: "{host}/{date}".to_string(),
            terminal_log_max_file_size_mb: 64,
            terminal_log_retention_days: 7,
            terminal_log_max_total_mb: 1_024,
            ..english_config()
        },
        recording_writer(Arc::new(Mutex::new(Vec::new()))),
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    visual.update(|_, cx| {
        let setting = setting.read(cx);
        assert_eq!(
            setting
                .field_text(LoggingField::NameTemplate, cx)
                .as_deref(),
            Some("{host}/{date}")
        );
        assert_eq!(
            setting.field_text(LoggingField::MaxFileSize, cx).as_deref(),
            Some("64")
        );
        assert_eq!(
            setting
                .field_text(LoggingField::RetentionDays, cx)
                .as_deref(),
            Some("7")
        );
        assert_eq!(
            setting.field_text(LoggingField::MaxTotalMb, cx).as_deref(),
            Some("1024")
        );
        assert!(setting.status().is_none());
    });
}

#[gpui_kit::test]
fn the_page_saves_through_a_writer_installed_after_it_was_built(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let unused: LoggingSettingsWriter = Arc::new(|_log, _edit| Err("not used".to_string()));
    let (_runtime, config) = config_state(cx, english_config(), unused);
    cx.update(|app| {
        config.update(app, |config, _| {
            config.set_logging_settings_writer(recording_writer(Arc::clone(&writes)));
        });
    });
    let setting = setting_for(cx, config.clone());
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click(visual, ENABLED_SWITCH_ID);
    wait_for_save(visual, &setting);

    visual.update(|_, cx| {
        assert!(saved(&config, cx).terminal_log_enabled);
        assert!(setting.read(cx).error().is_none());
    });
    let edits = written(&writes);
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].terminal_log_enabled, Some(true));
}

#[gpui_kit::test]
fn input_recording_waits_for_the_confirmation_before_it_writes(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, config, setting) =
        editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click(visual, RECORD_INPUT_SWITCH_ID);
    render(visual);
    visual.update(|_, cx| {
        let setting = setting.read(cx);
        assert!(setting.confirming_record_input());
        assert!(!saved(&config, cx).terminal_log_record_input);
    });
    assert!(written(&writes).is_empty(), "the switch writes nothing");

    click(visual, CONFIRM_BUTTON_ID);
    wait_for_save(visual, &setting);

    visual.update(|_, cx| {
        assert!(!setting.read(cx).confirming_record_input());
        assert!(saved(&config, cx).terminal_log_record_input);
    });
    let edits = written(&writes);
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].terminal_log_record_input, Some(true));
    assert!(edits[0].record_input_confirmed);
}

#[gpui_kit::test]
fn cancelling_the_confirmation_keeps_input_recording_off(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, config, setting) =
        editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click(visual, RECORD_INPUT_SWITCH_ID);
    render(visual);
    click(visual, CANCEL_BUTTON_ID);
    render(visual);

    visual.update(|_, cx| {
        let setting = setting.read(cx);
        assert!(!setting.confirming_record_input());
        assert!(!saved(&config, cx).terminal_log_record_input);
    });
    assert!(written(&writes).is_empty());
}

#[gpui_kit::test]
fn an_invalid_template_keeps_its_draft_without_a_write(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, config, setting) =
        editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click(visual, LoggingField::NameTemplate.input_id());
    replace_field(visual, "   ");
    press(visual, "enter");
    render(visual);

    visual.update(|_, cx| {
        let setting = setting.read(cx);
        assert!(
            setting.field_error(LoggingField::NameTemplate).is_some(),
            "the field shows why it was refused"
        );
        assert_eq!(
            setting
                .field_text(LoggingField::NameTemplate, cx)
                .as_deref(),
            Some("   ")
        );
        assert_eq!(
            saved(&config, cx).terminal_log_name_template,
            AppConfig::default().terminal_log_name_template
        );
    });
    assert!(written(&writes).is_empty());
}

#[gpui_kit::test]
fn a_maximum_file_size_saves_the_normalized_number(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, config, setting) =
        editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click(visual, LoggingField::MaxFileSize.input_id());
    replace_field(visual, " 128 ");
    press(visual, "enter");
    wait_for_save(visual, &setting);

    visual.update(|_, cx| {
        assert_eq!(saved(&config, cx).terminal_log_max_file_size_mb, 128);
        assert_eq!(
            setting
                .read(cx)
                .field_text(LoggingField::MaxFileSize, cx)
                .as_deref(),
            Some("128")
        );
    });
    let edits = written(&writes);
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].terminal_log_max_file_size_mb, Some(128));
}

#[gpui_kit::test]
fn the_format_choice_saves_the_stored_value(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, config, setting) =
        editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click(visual, format_selector(LogFormat::Plain));
    wait_for_save(visual, &setting);

    visual.update(|_, cx| {
        assert_eq!(saved(&config, cx).terminal_log_format, "plain");
    });
    let edits = written(&writes);
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].terminal_log_format.as_deref(), Some("plain"));
}

#[gpui_kit::test]
fn a_failed_write_shows_the_writers_message(cx: &mut TestAppContext) {
    let writer: LoggingSettingsWriter = Arc::new(|_log, _edit| Err("disk is full".to_string()));
    let (_runtime, config, setting) = editor(cx, english_config(), writer);
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click(visual, COMPRESS_SWITCH_ID);
    wait_for_save(visual, &setting);

    visual.update(|_, cx| {
        assert_eq!(setting.read(cx).error(), Some("disk is full"));
        assert!(!saved(&config, cx).terminal_log_compress);
    });
}

/// A backend that reports one fixed status, so the card's figures can be read
/// without services or a real manager.
struct FixedStatus;

impl LoggingBackend for FixedStatus {
    fn status(&self) -> StatusFuture<'_> {
        Box::pin(async {
            Ok(Some(TerminalLogStatus {
                enabled: true,
                directory: "D:\\logs".to_string(),
                active_sessions: 3,
                recording_tab_ids: Vec::new(),
                total_size_bytes: 2 * 1024 * 1024,
                last_error: None,
            }))
        })
    }

    fn retry(&self) -> StatusFuture<'_> {
        self.status()
    }

    fn open_directory(&self, _directory: PathBuf) -> OpenDirectoryFuture<'_> {
        Box::pin(async { Ok(()) })
    }
}

#[gpui_kit::test]
fn the_status_card_reads_the_manager_through_the_backend(cx: &mut TestAppContext) {
    let (_runtime, _config, setting) = editor(
        cx,
        english_config(),
        recording_writer(Arc::new(Mutex::new(Vec::new()))),
    );
    let visual = show(cx, setting.clone());
    visual.update(|_, cx| {
        setting.update(cx, |setting, _| setting.set_backend(Arc::new(FixedStatus)));
    });
    open(visual, &setting);
    wait_until(visual, |cx| setting.read(cx).status().is_some());

    visual.update(|_, cx| {
        let status = setting.read(cx).status().expect("the status was read");
        assert_eq!(status.active_sessions, 3);
        assert_eq!(status.total_size_bytes, 2 * 1024 * 1024);
        assert_eq!(setting.read(cx).directory(cx), "D:\\logs");
    });
}
