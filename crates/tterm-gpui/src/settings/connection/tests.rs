//! Headless tests for the Connection page's immediate saves.
//!
//! Each test drives the real cards, clicks a control and waits for the injected
//! writer to answer, because the page's only write path is the shared
//! [`ConfigState`] save.

use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{App, IntoElement, Render, TestAppContext, VisualTestContext};
use tterm_core::config::AppConfig;
use tterm_core::config::connection_file::ConnectionSettingsEdit;
use tterm_core::config::limits::{PREDICTIVE_ECHO_THRESHOLD_MAX_MS, RECONNECT_MAX_ATTEMPTS_MAX};
use tterm_core::config::monitor_metrics::{DEFAULT_MONITOR_VISIBLE_METRICS, MonitorMetricId};
use tterm_core::i18n::keys;
use tterm_core::i18n::language::Language;
use tterm_ui::tokens::palette::DARK;

use super::monitor_metrics::{RESET_ID, checkbox_id, down_id, up_id};
use super::numeric::NumericFieldId;
use super::sudo_patterns::{FIELD_ID as SUDO_FIELD_ID, INVALID_ID as SUDO_INVALID_ID};
use super::*;
use crate::config_state::ConfigState;
use crate::config_state::connection::ConnectionSettingsWriter;

/// A view that renders only the Connection page, so a click finds its selector.
struct Probe {
    setting: Entity<ConnectionSetting>,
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

fn editor(
    cx: &mut TestAppContext,
    config: AppConfig,
    writer: ConnectionSettingsWriter,
) -> (tokio::runtime::Runtime, Entity<ConnectionSetting>) {
    cx.update(gpui_kit::init);
    cx.executor().allow_parking();
    let runtime = runtime();
    let config =
        cx.new(|_| ConfigState::with_connection_settings_writer(config, runtime.handle(), writer));
    let locale = cx.new(|_| Locale::new(Language::En));
    let setting = cx.new(|cx| ConnectionSetting::new(config, locale, DARK, cx));
    (runtime, setting)
}

fn show(cx: &mut TestAppContext, setting: Entity<ConnectionSetting>) -> &mut VisualTestContext {
    let (_, visual) = cx.add_window_view(|_, _| Probe { setting });
    // The page stacks six cards, so the window has to be tall enough for a
    // click on the last one to land inside its bounds.
    visual.simulate_resize(gpui_kit::size(gpui_kit::px(900.0), gpui_kit::px(2_400.0)));
    visual
}

fn open(visual: &mut VisualTestContext, setting: &Entity<ConnectionSetting>) {
    visual.update(|_, cx| {
        setting.update(cx, |setting, cx| setting.open_page(cx));
    });
    activate(visual);
}

/// Activates the test window, so GPUI dispatches focus-in and focus-out
/// events; an inactive test window never reports a focus path change.
fn activate(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        window.activate_window();
        window.render_frame(cx);
    });
    visual.run_until_parked();
}

fn click(visual: &mut VisualTestContext, id: impl Into<gpui_kit::ElementId>) {
    visual.update(|window, cx| window.click(id, cx));
}

fn press(visual: &mut VisualTestContext, chord: &str) {
    visual.update(|window, cx| window.render_frame(cx));
    visual.simulate_keystrokes(chord);
    visual.update(|window, cx| window.render_frame(cx));
}

/// The modifier that selects a field's whole text on this platform.
fn modifier() -> &'static str {
    if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    }
}

/// Replaces the focused field's whole text, the way a user does.
fn replace_field(visual: &mut VisualTestContext, text: &str) {
    press(visual, &format!("{}-a", modifier()));
    visual.simulate_input(text);
    visual.update(|window, cx| window.render_frame(cx));
}

/// Moves focus off the focused field, the way tabbing away does.
fn blur_field(visual: &mut VisualTestContext, setting: &Entity<ConnectionSetting>) {
    visual.update(|window, cx| {
        let focus = setting
            .read(cx)
            .numeric_focus(NumericFieldId::ReconnectMaxAttempts, cx)
            .expect("the numeric fields exist once the page rendered");
        focus.focus(window, cx);
    });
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

fn wait_for_save(visual: &mut VisualTestContext, setting: &Entity<ConnectionSetting>) {
    wait_until(visual, |cx| !setting.read(cx).is_saving());
}

/// The saved configuration the page shows.
fn saved(setting: &Entity<ConnectionSetting>, cx: &App) -> AppConfig {
    setting.read(cx).config.read(cx).config().clone()
}

/// Waits for a blur commit, which the focus change dispatches on a later
/// frame than the click that started it.
fn wait_for_patterns(
    visual: &mut VisualTestContext,
    setting: &Entity<ConnectionSetting>,
    expected: &[String],
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        visual.update(|window, cx| window.render_frame(cx));
        if visual.update(|_, cx| saved(setting, cx).sudo_prompt_patterns == expected) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the saved prompt patterns"
        );
        visual.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn recording_writer(writes: Arc<Mutex<Vec<ConnectionSettingsEdit>>>) -> ConnectionSettingsWriter {
    Arc::new(move |edit| {
        writes.lock().expect("connection writes").push(edit.clone());
        let mut saved = AppConfig::default();
        edit.apply_to_config(&mut saved)?;
        Ok(saved)
    })
}

type WriterLatch = Arc<(Mutex<bool>, Condvar)>;

fn release(latch: &WriterLatch) {
    let (lock, condvar) = &**latch;
    *lock.lock().expect("the writer latch") = true;
    condvar.notify_all();
}

/// Releases a blocked writer when it drops, so a failed assertion cannot hang
/// the runtime while it waits for blocking tasks to finish.
struct ReleaseOnDrop(WriterLatch);

impl Drop for ReleaseOnDrop {
    fn drop(&mut self) {
        release(&self.0);
    }
}

/// A writer that reports when it entered and fails once the test releases it.
fn blocked_failing_writer(
    entered: mpsc::Sender<()>,
    latch: WriterLatch,
) -> ConnectionSettingsWriter {
    Arc::new(move |_| {
        let _ = entered.send(());
        let (lock, condvar) = &*latch;
        let mut released = lock
            .lock()
            .map_err(|_| "the writer latch was poisoned".to_string())?;
        while !*released {
            released = condvar
                .wait(released)
                .map_err(|_| "the writer latch was poisoned".to_string())?;
        }
        Err("disk is full".to_string())
    })
}

fn stored(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

#[gpui_kit::test]
fn the_recovery_switch_saves_immediately_and_gates_the_attempt_limit(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    visual.update(|_, cx| {
        assert!(
            !setting
                .read(cx)
                .numeric_disabled(NumericFieldId::ReconnectMaxAttempts, cx),
            "the attempt limit is editable while automatic reconnect is on"
        );
    });

    click(visual, RECONNECT_SWITCH_ID);
    wait_for_save(visual, &setting);

    visual.update(|_, cx| {
        assert!(!saved(&setting, cx).reconnect_enabled);
        assert!(
            setting
                .read(cx)
                .numeric_disabled(NumericFieldId::ReconnectMaxAttempts, cx)
        );
        assert!(setting.read(cx).error().is_none());
    });
    assert_eq!(writes.lock().expect("connection writes").len(), 1);
    assert_eq!(
        writes.lock().expect("connection writes")[0].reconnect_enabled,
        Some(false)
    );
}

#[gpui_kit::test]
fn the_shell_integration_and_jump_host_switches_save_immediately(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click(visual, SSH_SHELL_INTEGRATION_SWITCH_ID);
    wait_for_save(visual, &setting);
    visual.update(|_, cx| {
        assert!(!saved(&setting, cx).ssh_shell_integration);
    });

    click(visual, SHOW_JUMP_HOST_SWITCH_ID);
    wait_for_save(visual, &setting);
    visual.update(|_, cx| {
        assert!(!saved(&setting, cx).show_jump_host_connection_info);
    });

    let edits = writes.lock().expect("connection writes");
    assert_eq!(edits.len(), 2);
    assert_eq!(edits[0].ssh_shell_integration, Some(false));
    assert_eq!(edits[1].show_jump_host_connection_info, Some(false));
}

#[gpui_kit::test]
fn the_password_feedback_switch_saves_immediately(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click(visual, PASSWORD_FEEDBACK_SWITCH_ID);
    wait_for_save(visual, &setting);

    visual.update(|_, cx| {
        assert!(!saved(&setting, cx).password_feedback);
    });
    assert_eq!(
        writes.lock().expect("connection writes")[0].password_feedback,
        Some(false)
    );
}

#[gpui_kit::test]
fn the_attempt_limit_clamps_and_restores_text_that_is_not_a_number(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click(visual, NumericFieldId::ReconnectMaxAttempts.input_id());
    replace_field(visual, "150");
    press(visual, "enter");
    wait_for_save(visual, &setting);

    visual.update(|_, cx| {
        assert_eq!(
            saved(&setting, cx).reconnect_max_attempts,
            RECONNECT_MAX_ATTEMPTS_MAX
        );
        assert_eq!(
            setting
                .read(cx)
                .numeric_text(NumericFieldId::ReconnectMaxAttempts, cx)
                .as_deref(),
            Some("99")
        );
    });

    // A draft that is not a number goes back to the saved value and writes
    // nothing new.
    click(visual, NumericFieldId::ReconnectMaxAttempts.input_id());
    replace_field(visual, "ninety");
    press(visual, "enter");
    visual.update(|window, cx| window.render_frame(cx));

    visual.update(|_, cx| {
        assert_eq!(
            setting
                .read(cx)
                .numeric_text(NumericFieldId::ReconnectMaxAttempts, cx)
                .as_deref(),
            Some("99")
        );
    });
    assert_eq!(writes.lock().expect("connection writes").len(), 1);
}

#[gpui_kit::test]
fn the_echo_threshold_only_saves_in_automatic_mode(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click(visual, PREDICTIVE_ECHO_OFF_ID);
    wait_for_save(visual, &setting);
    visual.update(|_, cx| {
        assert_eq!(saved(&setting, cx).predictive_echo, "off");
        assert!(
            setting
                .read(cx)
                .numeric_disabled(NumericFieldId::PredictiveEchoThreshold, cx),
            "the threshold only applies in automatic mode"
        );
    });

    click(visual, PREDICTIVE_ECHO_AUTO_ID);
    wait_for_save(visual, &setting);
    visual.update(|_, cx| {
        assert_eq!(saved(&setting, cx).predictive_echo, "auto");
        assert!(
            !setting
                .read(cx)
                .numeric_disabled(NumericFieldId::PredictiveEchoThreshold, cx)
        );
    });

    click(visual, NumericFieldId::PredictiveEchoThreshold.input_id());
    replace_field(visual, "9000");
    press(visual, "enter");
    wait_for_save(visual, &setting);

    visual.update(|_, cx| {
        assert_eq!(
            saved(&setting, cx).predictive_echo_threshold_ms,
            PREDICTIVE_ECHO_THRESHOLD_MAX_MS
        );
        assert_eq!(
            setting
                .read(cx)
                .numeric_text(NumericFieldId::PredictiveEchoThreshold, cx)
                .as_deref(),
            Some("2000")
        );
    });
}

#[gpui_kit::test]
fn the_monitor_interval_clamps_to_its_range(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click(visual, NumericFieldId::MonitorRefreshInterval.input_id());
    replace_field(visual, "0");
    press(visual, "enter");
    wait_for_save(visual, &setting);
    visual.update(|_, cx| {
        assert_eq!(saved(&setting, cx).monitor_refresh_interval_secs, 1);
    });

    click(visual, NumericFieldId::MonitorRefreshInterval.input_id());
    replace_field(visual, "90");
    press(visual, "enter");
    wait_for_save(visual, &setting);
    visual.update(|_, cx| {
        assert_eq!(saved(&setting, cx).monitor_refresh_interval_secs, 60);
    });

    visual.update(|_, cx| {
        assert_eq!(
            setting
                .read(cx)
                .numeric_text(NumericFieldId::MonitorRefreshInterval, cx)
                .as_deref(),
            Some("60")
        );
    });
}

#[gpui_kit::test]
fn the_prompt_patterns_fold_and_refuse_an_invalid_expression(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    visual.update(|_, cx| {
        assert!(
            !setting.read(cx).patterns_expanded(),
            "the pattern field starts folded away"
        );
    });

    click(visual, sudo_patterns::TOGGLE_ID);
    visual.update(|window, cx| window.render_frame(cx));
    visual.update(|_, cx| {
        assert!(setting.read(cx).patterns_expanded());
    });
    assert!(
        visual.debug_bounds(SUDO_FIELD_ID).is_some(),
        "expanding shows the pattern field"
    );

    // Two lines, the second of which does not compile.
    click(visual, SUDO_FIELD_ID);
    visual.simulate_input("^Password:$");
    press(visual, "enter");
    visual.simulate_input("([unclosed");
    visual.update(|window, cx| window.render_frame(cx));
    visual.update(|_, cx| {
        assert_eq!(
            setting.read(cx).patterns_error(cx).as_deref(),
            Some("([unclosed")
        );
    });
    assert!(
        visual.debug_bounds(SUDO_INVALID_ID).is_some(),
        "an invalid pattern shows the inline error"
    );

    blur_field(visual, &setting);
    visual.update(|window, cx| window.render_frame(cx));

    assert!(
        writes.lock().expect("connection writes").is_empty(),
        "an invalid pattern writes nothing"
    );
    visual.update(|_, cx| {
        assert!(saved(&setting, cx).sudo_prompt_patterns.is_empty());
        assert_eq!(
            setting.read(cx).patterns_text(cx).as_deref(),
            Some("^Password:$\n([unclosed"),
            "the refused draft stays so the user can fix the line"
        );
    });

    // Fixing the second line lets the draft save.
    click(visual, SUDO_FIELD_ID);
    replace_field(visual, "^Password:$");
    press(visual, "enter");
    visual.simulate_input("^\\[sudo\\] password for .*:$");
    blur_field(visual, &setting);
    wait_for_patterns(
        visual,
        &setting,
        &stored(&["^Password:$", "^\\[sudo\\] password for .*:$"]),
    );
    assert_eq!(
        writes.lock().expect("connection writes")[0]
            .sudo_prompt_patterns
            .as_deref()
            .map(|patterns| patterns.len()),
        Some(2)
    );
    visual.update(|window, cx| window.render_frame(cx));
    assert!(visual.debug_bounds(SUDO_INVALID_ID).is_none());
    visual.update(|_, cx| {
        assert_eq!(
            setting.read(cx).text_count(
                cx,
                keys::connection::SUDO_PROMPT_PATTERNS_SUMMARY_COUNT,
                2,
            ),
            "Prompts from sudo, sudo-rs and doas are recognized already, and 2 custom patterns are added."
        );
    });
}

#[gpui_kit::test]
fn a_failed_patterns_save_keeps_the_draft(cx: &mut TestAppContext) {
    let writer: ConnectionSettingsWriter = Arc::new(|_| Err("disk is full".to_string()));
    let (_runtime, setting) = editor(cx, english_config(), writer);
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click(visual, sudo_patterns::TOGGLE_ID);
    visual.update(|window, cx| window.render_frame(cx));
    click(visual, SUDO_FIELD_ID);
    visual.simulate_input("^Password:$");
    blur_field(visual, &setting);
    wait_until(visual, |cx| setting.read(cx).error().is_some());

    visual.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(setting.read(cx).error(), Some("disk is full"));
        assert!(saved(&setting, cx).sudo_prompt_patterns.is_empty());
        assert_eq!(
            setting.read(cx).patterns_text(cx).as_deref(),
            Some("^Password:$"),
            "a failed save keeps the text so the user can retry"
        );
    });
}

#[gpui_kit::test]
fn the_last_visible_metric_cannot_be_turned_off(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let config = AppConfig {
        monitor_visible_metrics: stored(&["cpu"]),
        ..english_config()
    };
    let (_runtime, setting) = editor(cx, config, recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click(visual, checkbox_id(MonitorMetricId::Cpu));
    visual.update(|window, cx| window.render_frame(cx));

    visual.update(|_, cx| {
        assert_eq!(
            saved(&setting, cx).monitor_visible_metrics,
            stored(&["cpu"])
        );
    });
    assert!(
        writes.lock().expect("connection writes").is_empty(),
        "the bar would show nothing with no metric selected"
    );

    // An unselected metric can still be added.
    click(visual, checkbox_id(MonitorMetricId::Uptime));
    wait_for_save(visual, &setting);
    visual.update(|_, cx| {
        assert_eq!(
            saved(&setting, cx).monitor_visible_metrics,
            stored(&["cpu", "uptime"])
        );
    });

    // With two selected, the first one can be turned off again.
    click(visual, checkbox_id(MonitorMetricId::Cpu));
    wait_for_save(visual, &setting);
    visual.update(|_, cx| {
        assert_eq!(
            saved(&setting, cx).monitor_visible_metrics,
            stored(&["uptime"])
        );
    });
}

#[gpui_kit::test]
fn monitor_preset_and_metric_drag_save_independent_settings(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    let hit = |visual: &mut VisualTestContext, id: &'static str| {
        visual.update(|window, cx| window.render_frame(cx));
        visual
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("missing {id}"))
            .center()
    };
    let left = gpui_kit::MouseButton::Left;
    for id in ["settings-monitor-presets", "settings-monitor-presets-15"] {
        let point = hit(visual, id);
        visual.simulate_mouse_down(point, left, Default::default());
        visual.simulate_mouse_up(point, left, Default::default());
        visual.run_until_parked();
    }
    wait_for_save(visual, &setting);
    visual.update(|_, cx| assert_eq!(saved(&setting, cx).monitor_refresh_interval_secs, 15));
    let source = hit(visual, "metric-grip-cpu");
    let target = hit(visual, "metric-grip-network");
    visual.simulate_mouse_down(source, left, Default::default());
    visual.simulate_mouse_move(target, Some(left), Default::default());
    visual.simulate_mouse_up(target, left, Default::default());
    wait_for_save(visual, &setting);
    visual.update(|_, cx| {
        let values = saved(&setting, cx);
        assert_eq!(
            values.monitor_visible_metrics,
            stored(&["memory", "network", "cpu", "ip", "latency", "disk"])
        );
        assert_eq!(values.monitor_refresh_interval_secs, 15);
    });
    assert_eq!(writes.lock().unwrap().len(), 2);
}

#[gpui_kit::test]
fn reordering_and_resetting_the_metrics_write_the_new_order(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click(visual, down_id(MonitorMetricId::Cpu));
    wait_for_save(visual, &setting);
    visual.update(|_, cx| {
        assert_eq!(
            saved(&setting, cx).monitor_visible_metrics,
            stored(&["memory", "cpu", "network", "ip", "latency", "disk"])
        );
    });

    click(visual, up_id(MonitorMetricId::Cpu));
    wait_for_save(visual, &setting);
    visual.update(|_, cx| {
        assert_eq!(
            saved(&setting, cx).monitor_visible_metrics,
            DEFAULT_MONITOR_VISIBLE_METRICS
                .iter()
                .map(|metric| metric.as_str().to_owned())
                .collect::<Vec<_>>()
        );
    });

    click(visual, checkbox_id(MonitorMetricId::Load));
    wait_for_save(visual, &setting);

    click(visual, RESET_ID);
    wait_for_save(visual, &setting);

    visual.update(|_, cx| {
        assert_eq!(
            saved(&setting, cx).monitor_visible_metrics,
            DEFAULT_MONITOR_VISIBLE_METRICS
                .iter()
                .map(|metric| metric.as_str().to_owned())
                .collect::<Vec<_>>()
        );
    });
    assert_eq!(writes.lock().expect("connection writes").len(), 4);
}

#[gpui_kit::test]
fn a_failed_write_shows_its_message_and_a_pending_write_keeps_the_page_open(
    cx: &mut TestAppContext,
) {
    let (entered_tx, entered_rx) = mpsc::channel();
    let latch: WriterLatch = Arc::new((Mutex::new(false), Condvar::new()));
    let release_on_drop = ReleaseOnDrop(Arc::clone(&latch));
    let writer = blocked_failing_writer(entered_tx, Arc::clone(&latch));
    let (_runtime, setting) = editor(cx, english_config(), writer);
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click(visual, PASSWORD_FEEDBACK_SWITCH_ID);
    entered_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the writer entered its blocking section");
    visual.update(|_, cx| {
        assert!(setting.read(cx).is_saving());
        assert!(!setting.read(cx).can_close());
        assert!(!setting.update(cx, |setting, cx| setting.close_page(cx)));
        assert!(setting.read(cx).is_open());
    });

    release(&latch);
    wait_for_save(visual, &setting);

    visual.update(|window, cx| window.render_frame(cx));
    assert!(visual.debug_bounds(ERROR_ID).is_some());
    visual.update(|_, cx| {
        assert_eq!(setting.read(cx).error(), Some("disk is full"));
        // The refused write leaves the saved switch alone.
        assert!(saved(&setting, cx).password_feedback);
        assert!(setting.read(cx).can_close());
    });
    drop(release_on_drop);
}

#[gpui_kit::test]
fn search_titles_focus_their_control(cx: &mut TestAppContext) {
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_writer(Arc::new(Mutex::new(Vec::new()))),
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    visual.update(|window, cx| {
        let threshold = setting
            .read(cx)
            .text(cx, keys::CONNECTION_PREDICTIVE_ECHO_THRESHOLD);
        let section = setting.update(cx, |setting, cx| {
            setting.focus_search_result(&threshold, window, cx)
        });
        assert_eq!(section, Some(ConnectionSection::Typing.index()));
        assert!(
            setting
                .read(cx)
                .numeric_focus(NumericFieldId::PredictiveEchoThreshold, cx)
                .is_some_and(|focus| focus.is_focused(window)),
            "the echo threshold field takes focus"
        );

        let patterns = setting.read(cx).text(cx, keys::CONNECTION_SUDO_PATTERNS);
        let section = setting.update(cx, |setting, cx| {
            setting.focus_search_result(&patterns, window, cx)
        });
        assert_eq!(section, Some(ConnectionSection::Sudo.index()));
        assert!(
            setting.read(cx).patterns_expanded(),
            "the prompt pattern result opens the folded field"
        );

        let unknown = setting.update(cx, |setting, cx| {
            setting.focus_search_result("no such setting", window, cx)
        });
        assert_eq!(unknown, None);
    });
}

#[gpui_kit::test]
fn recording_choices_reveal_only_applicable_controls_and_keep_local_preferences(
    cx: &mut TestAppContext,
) {
    use crate::server_monitor::archive::{Recording, install_test_recorder};
    use tterm_core::monitor::archive::recording::Mode;
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (rt, setting) = editor(cx, english_config(), recording_writer(writes.clone()));
    cx.update(|cx| install_test_recorder(rt.handle(), Mode::Live, cx));
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    let shown = |visual: &mut VisualTestContext, id: &'static str| {
        visual.update(|window, cx| window.render_frame(cx));
        visual.debug_bounds(id)
    };
    let hit = |visual: &mut VisualTestContext, id: &'static str| {
        let p = shown(visual, id)
            .unwrap_or_else(|| panic!("missing {id}"))
            .center();
        let left = gpui_kit::MouseButton::Left;
        visual.simulate_mouse_down(p, left, Default::default());
        visual.simulate_mouse_up(p, left, Default::default());
        visual.run_until_parked();
    };
    assert!(shown(visual, "recording-retention").is_none());
    assert!(shown(visual, "recording-interval").is_none());
    for (choice, mode) in [
        ("recording-mode-1", Mode::Foreground),
        ("recording-mode-2", Mode::Continuous),
    ] {
        hit(visual, "recording-mode");
        hit(visual, choice);
        wait_until(visual, |cx| {
            !setting.read(cx).is_saving() && cx.global::<Recording>().0.defaults.mode == mode
        });
        assert!(shown(visual, "recording-retention").is_some());
        assert_eq!(
            shown(visual, "recording-interval").is_some(),
            mode == Mode::Continuous
        );
    }
    hit(visual, "recording-interval");
    hit(visual, "recording-interval-3");
    wait_until(visual, |cx| {
        cx.global::<Recording>().0.defaults.seconds == 120
    });
    assert!(writes.lock().unwrap().is_empty());
}
