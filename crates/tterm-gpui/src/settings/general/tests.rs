//! Headless tests for the General page's immediate saves.
//!
//! Each test drives the real section, clicks a control and waits for the
//! injected writer to answer, because the page's only write path is the shared
//! [`ConfigState`] save.

use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{IntoElement, Render, TestAppContext, VisualTestContext};
use tterm_core::config::bandwidth_limit::BandwidthUnit;
use tterm_core::config::general_file::GeneralSettingsEdit;
use tterm_ui::tokens::palette::{DARK, LIGHT};

use super::path_rows::{
    PathField, SFTP_EXTERNAL_EDITOR_CHOOSE_ID, SFTP_EXTERNAL_EDITOR_CLEAR_ID,
    ZMODEM_DOWNLOAD_CHOOSE_ID,
};
use super::transfer_limits::{
    SFTP_DELETE_COMMAND_THRESHOLD_INPUT_ID, SFTP_DOWNLOAD_LIMIT_INPUT_ID, SFTP_DOWNLOAD_UNIT_MB_ID,
    SFTP_PARALLELISM_INPUT_ID, SFTP_UPLOAD_LIMIT_INPUT_ID, SFTP_UPLOAD_UNIT_KB_ID,
    SFTP_UPLOAD_UNIT_MB_ID, TransferField,
};
use super::zmodem::ZMODEM_AUTO_DETECT_SWITCH_ID;
use super::*;
use crate::config_state::general::{GeneralSettingsWriter, LanguageChanged};
use crate::config_state::{CloseBehaviorWriter, ConfigState};

/// A view that renders only the General page, so a click finds its selector.
struct Probe {
    setting: Entity<GeneralSetting>,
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
    writer: GeneralSettingsWriter,
) -> (tokio::runtime::Runtime, Entity<GeneralSetting>) {
    cx.update(gpui_kit::init);
    cx.executor().allow_parking();
    let runtime = runtime();
    let config =
        cx.new(|_| ConfigState::with_general_settings_writer(config, runtime.handle(), writer));
    let locale = cx.new(|_| Locale::new(Language::En));
    let setting = cx.new(|cx| GeneralSetting::new(config, locale, DARK, None, cx));
    (runtime, setting)
}

fn close_editor(
    cx: &mut TestAppContext,
    config: AppConfig,
    writer: CloseBehaviorWriter,
) -> (tokio::runtime::Runtime, Entity<GeneralSetting>) {
    cx.update(gpui_kit::init);
    cx.executor().allow_parking();
    let runtime = runtime();
    let config =
        cx.new(|_| ConfigState::with_close_behavior_writer(config, runtime.handle(), writer));
    let locale = cx.new(|_| Locale::new(Language::En));
    let setting = cx.new(|cx| GeneralSetting::new(config, locale, DARK, None, cx));
    (runtime, setting)
}

fn show(cx: &mut TestAppContext, setting: Entity<GeneralSetting>) -> &mut VisualTestContext {
    let (_, visual) = cx.add_window_view(|_, _| Probe { setting });
    // The page gained rows since the first tests, so the window has to be tall
    // enough for a click on a lower control to land inside its bounds.
    visual.simulate_resize(gpui_kit::size(gpui_kit::px(900.0), gpui_kit::px(1_800.0)));
    visual
}

fn open(visual: &mut VisualTestContext, setting: &Entity<GeneralSetting>) {
    visual.update(|_, cx| {
        setting.update(cx, |setting, cx| setting.open_page(cx));
    });
}

fn click(visual: &mut VisualTestContext, id: &'static str) {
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

/// One field's text, asserting the page holds the fields at all.
fn transfer_text(
    visual: &mut VisualTestContext,
    setting: &Entity<GeneralSetting>,
    field: TransferField,
) -> String {
    visual.update(|_, cx| {
        setting
            .read(cx)
            .transfer_text(field, cx)
            .expect("the transfer fields exist once the page rendered")
    })
}

/// Activates the test window, so GPUI dispatches focus-in and focus-out
/// events; an inactive test window never reports a focus path change.
fn activate(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        window.activate_window();
        window.render_frame(cx);
    });
    visual.run_until_parked();
    visual.update(|window, cx| window.render_frame(cx));
}

/// Moves focus off the focused transfer field, the way tabbing away does.
fn blur_field(visual: &mut VisualTestContext, setting: &Entity<GeneralSetting>) {
    visual.update(|window, cx| {
        let focus = setting.read(cx).sftp_start_focus.clone();
        focus.focus(window, cx);
    });
}

/// Waits for the write a commit started, if it started one.
fn wait_for_save(visual: &mut VisualTestContext, setting: &Entity<GeneralSetting>) {
    wait_until(visual, |cx| !setting.read(cx).is_saving());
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

/// Clicks a control and waits for the write it starts to report back.
fn click_and_wait(
    visual: &mut VisualTestContext,
    setting: &Entity<GeneralSetting>,
    id: &'static str,
) {
    click(visual, id);
    wait_until(visual, |cx| !setting.read(cx).is_saving());
}

fn recording_general_writer(writes: Arc<Mutex<Vec<GeneralSettingsEdit>>>) -> GeneralSettingsWriter {
    Arc::new(move |edit| {
        writes.lock().expect("general writes").push(edit.clone());
        Ok(())
    })
}

type WriterLatch = Arc<(Mutex<bool>, Condvar)>;

fn release(latch: &WriterLatch) {
    let (lock, condvar) = &**latch;
    *lock.lock().expect("the writer latch") = true;
    condvar.notify_all();
}

/// Restores the shared SFTP bandwidth budgets when a test that saves a limit
/// ends, so a later test in the same process never transfers throttled.
struct UnlimitedOnDrop;

impl Drop for UnlimitedOnDrop {
    fn drop(&mut self) {
        tterm_core::sftp::internal::api::apply_bandwidth_limits(&AppConfig::default());
    }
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
fn blocked_failing_writer(entered: mpsc::Sender<()>, latch: WriterLatch) -> GeneralSettingsWriter {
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

#[gpui_kit::test]
fn clicking_a_language_card_saves_it_and_announces_the_change(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_general_writer(Arc::clone(&writes)),
    );
    let config = cx.update(|cx| setting.read(cx).config.clone());
    let events = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&events);
    cx.update(|cx| {
        cx.subscribe(&config, move |_, event: &LanguageChanged, _| {
            recorded
                .lock()
                .expect("language events")
                .push(event.language);
        })
        .detach();
    });
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click_and_wait(visual, &setting, LANGUAGE_ZH_ID);
    visual.update(|_, cx| {
        assert_eq!(setting.read(cx).values(cx).language, Language::Zh);
        assert_eq!(setting.read(cx).config.read(cx).config().language, "zh");
        assert_eq!(*events.lock().expect("language events"), [Language::Zh]);
        assert!(setting.read(cx).error().is_none());
        assert!(setting.read(cx).can_close(cx));
    });

    click_and_wait(visual, &setting, LANGUAGE_EN_ID);
    visual.update(|_, cx| {
        assert_eq!(setting.read(cx).config.read(cx).config().language, "en");
        assert_eq!(
            *events.lock().expect("language events"),
            [Language::Zh, Language::En]
        );
    });

    let edits = writes.lock().expect("general writes");
    assert_eq!(edits.len(), 2);
    assert_eq!(edits[0].language, Some(Language::Zh));
    assert_eq!(edits[1].language, Some(Language::En));
}

#[gpui_kit::test]
fn the_sftp_and_startup_controls_each_write_their_own_field(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_general_writer(Arc::clone(&writes)),
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click_and_wait(visual, &setting, SFTP_START_TERMINAL_ID);
    click_and_wait(visual, &setting, SFTP_PASTE_UPLOAD_SWITCH_ID);
    click_and_wait(visual, &setting, SFTP_EXTERNAL_AUTO_ID);
    click_and_wait(visual, &setting, SFTP_START_HOME_ID);
    click_and_wait(visual, &setting, RESTORE_ALL_SWITCH_ID);
    click_and_wait(visual, &setting, RESTORE_CONTENT_SWITCH_ID);
    click_and_wait(visual, &setting, RESUME_AGENTS_SWITCH_ID);

    visual.update(|_, cx| {
        let values = setting.read(cx).values(cx);
        assert_eq!(values.sftp_start_directory, SftpStartDirectory::Home);
        assert!(values.sftp_paste_upload);
        assert!(values.sftp_external_upload_auto);
        assert!(values.restore_all_connections);
        assert!(!values.restore_terminal_content);
        assert!(!values.resume_agent_sessions);
        assert!(setting.read(cx).error().is_none());
    });

    let edits = writes.lock().expect("general writes");
    assert_eq!(edits.len(), 7);
    assert_eq!(edits[0].sftp_start_directory.as_deref(), Some("terminal"));
    assert_eq!(edits[1].sftp_paste_upload_enabled, Some(true));
    assert_eq!(edits[2].sftp_external_upload.as_deref(), Some("auto"));
    assert_eq!(edits[3].sftp_start_directory.as_deref(), Some("home"));
    assert_eq!(
        edits[4].startup_session_restore_mode.as_deref(),
        Some("all")
    );
    assert_eq!(edits[5].restore_terminal_content, Some(false));
    assert_eq!(edits[6].resume_agent_sessions, Some(false));
}

#[gpui_kit::test]
fn the_tray_animation_switch_saves_its_own_field(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_general_writer(Arc::clone(&writes)),
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    visual.update(|_, cx| assert!(setting.read(cx).values(cx).tray_agent_animation));

    click_and_wait(visual, &setting, TRAY_ANIMATION_SWITCH_ID);

    visual.update(|_, cx| assert!(!setting.read(cx).values(cx).tray_agent_animation));
    let edits = writes.lock().expect("general writes");
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].tray_agent_animation, Some(false));
}

#[gpui_kit::test]
fn choosing_a_close_behavior_persists_it(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&writes);
    let writer: CloseBehaviorWriter = Arc::new(move |behavior| {
        recorded.lock().expect("close writes").push(behavior);
        Ok(())
    });
    let (_runtime, setting) = close_editor(cx, english_config(), writer);
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click_and_wait(visual, &setting, CLOSE_TRAY_ID);
    visual.update(|_, cx| {
        assert_eq!(
            setting.read(cx).values(cx).close_behavior,
            CloseBehavior::Tray
        );
        assert_eq!(
            setting.read(cx).config.read(cx).config().close_behavior,
            "tray"
        );
    });
    click_and_wait(visual, &setting, CLOSE_QUIT_ID);
    visual.update(|_, cx| {
        assert_eq!(
            setting.read(cx).config.read(cx).config().close_behavior,
            "quit"
        );
    });
    assert_eq!(
        *writes.lock().expect("close writes"),
        [CloseBehavior::Tray, CloseBehavior::Quit]
    );
}

#[gpui_kit::test]
fn a_new_palette_repaints_the_page_without_touching_the_saved_values(cx: &mut TestAppContext) {
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_general_writer(Arc::new(Mutex::new(Vec::new()))),
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    visual.update(|_, cx| {
        setting.update(cx, |setting, cx| setting.set_theme(LIGHT, cx));
    });
    visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(LANGUAGE_SECTION_ID).is_some());
        assert_eq!(setting.read(cx).values(cx).language, Language::En);
        assert!(setting.read(cx).can_close(cx));
    });
}

#[gpui_kit::test]
fn search_titles_focus_their_control_and_an_unknown_title_is_refused(cx: &mut TestAppContext) {
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_general_writer(Arc::new(Mutex::new(Vec::new()))),
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    visual.update(|window, cx| {
        setting.update(cx, |setting, cx| {
            let language = setting.text(cx, keys::general::LANGUAGE_TITLE);
            let close = setting.text(cx, keys::general::CLOSE_BEHAVIOR);
            assert!(setting.focus_search_result(&language, window, cx));
            assert!(setting.focus_search_result(&close, window, cx));
            assert!(!setting.focus_search_result("no such setting", window, cx));
        });
    });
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

    click(visual, LANGUAGE_ZH_ID);
    entered_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the writer entered its blocking section");
    visual.update(|_, cx| {
        assert!(setting.read(cx).is_saving());
        assert!(!setting.read(cx).can_close(cx));
        assert!(!setting.update(cx, |setting, cx| setting.close_page(cx)));
        assert!(setting.read(cx).is_open());
    });

    release(&latch);
    wait_until(visual, |cx| !setting.read(cx).is_saving());
    visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(ERROR_ID).is_some());
    });
    visual.update(|_, cx| {
        assert_eq!(setting.read(cx).error(), Some("disk is full"));
        assert_eq!(setting.read(cx).values(cx).language, Language::En);
        assert_eq!(setting.read(cx).config.read(cx).config().language, "en");
        assert!(setting.read(cx).can_close(cx));
    });

    drop(release_on_drop);
}

/// The snapshot the page last published, so a commit can be read without
/// borrowing the entity inside an assertion closure.
fn saved_config(visual: &mut VisualTestContext, setting: &Entity<GeneralSetting>) -> AppConfig {
    visual.update(|_, cx| setting.read(cx).config.read(cx).config().clone())
}

/// One bandwidth field's unit.
fn saved_unit(
    visual: &mut VisualTestContext,
    setting: &Entity<GeneralSetting>,
    field: TransferField,
) -> Option<BandwidthUnit> {
    visual.update(|_, cx| setting.read(cx).transfer_unit(field, cx))
}

#[gpui_kit::test]
fn the_transfer_rows_show_the_saved_values(cx: &mut TestAppContext) {
    let config = AppConfig {
        language: "en".to_string(),
        sftp_download_limit_kib: 2048,
        ..AppConfig::default()
    };
    let (_runtime, setting) = editor(
        cx,
        config,
        recording_general_writer(Arc::new(Mutex::new(Vec::new()))),
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(SFTP_PARALLELISM_INPUT_ID).is_some());
        assert!(window.try_find(SFTP_UPLOAD_LIMIT_INPUT_ID).is_some());
        assert!(window.try_find(SFTP_DOWNLOAD_LIMIT_INPUT_ID).is_some());
        assert!(
            window
                .try_find(SFTP_DELETE_COMMAND_THRESHOLD_INPUT_ID)
                .is_some()
        );
    });
    assert_eq!(
        transfer_text(visual, &setting, TransferField::Parallelism),
        "4",
        "the default channel count"
    );
    assert_eq!(
        transfer_text(visual, &setting, TransferField::Upload),
        "0",
        "0 KiB/s means unlimited"
    );
    assert_eq!(
        transfer_text(visual, &setting, TransferField::Download),
        "2",
        "a whole megabyte rate reads in MB/s"
    );
    assert_eq!(
        transfer_text(visual, &setting, TransferField::DeleteCommandThreshold),
        "300",
        "the default delete-command threshold"
    );
    assert_eq!(
        saved_unit(visual, &setting, TransferField::Upload),
        Some(BandwidthUnit::Kb)
    );
    assert_eq!(
        saved_unit(visual, &setting, TransferField::Download),
        Some(BandwidthUnit::Mb)
    );
}

#[gpui_kit::test]
fn the_parallelism_field_commits_clamped_values_on_enter_and_blur(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_general_writer(Arc::clone(&writes)),
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    activate(visual);

    click(visual, SFTP_PARALLELISM_INPUT_ID);
    replace_field(visual, "8");
    press(visual, "enter");
    wait_for_save(visual, &setting);
    assert_eq!(saved_config(visual, &setting).sftp_transfer_parallelism, 8);
    assert_eq!(
        transfer_text(visual, &setting, TransferField::Parallelism),
        "8"
    );

    replace_field(visual, "0");
    press(visual, "enter");
    wait_for_save(visual, &setting);
    assert_eq!(
        saved_config(visual, &setting).sftp_transfer_parallelism,
        1,
        "a count below the accepted range is clamped"
    );
    assert_eq!(
        transfer_text(visual, &setting, TransferField::Parallelism),
        "1"
    );

    replace_field(visual, "32");
    press(visual, "enter");
    wait_for_save(visual, &setting);
    assert_eq!(
        saved_config(visual, &setting).sftp_transfer_parallelism,
        16,
        "a count above the accepted range is clamped"
    );
    assert_eq!(
        transfer_text(visual, &setting, TransferField::Parallelism),
        "16"
    );

    replace_field(visual, "abc");
    press(visual, "enter");
    visual.update(|_, cx| assert!(!setting.read(cx).is_saving()));
    assert_eq!(
        transfer_text(visual, &setting, TransferField::Parallelism),
        "16",
        "text that is not a number restores the saved count"
    );

    // A draft that normalizes to the saved count starts no write.
    replace_field(visual, "16");
    press(visual, "enter");
    visual.update(|_, cx| assert!(!setting.read(cx).is_saving()));

    // Leaving the field commits the draft too.
    replace_field(visual, "10");
    blur_field(visual, &setting);
    wait_for_save(visual, &setting);
    assert_eq!(saved_config(visual, &setting).sftp_transfer_parallelism, 10);
    assert_eq!(
        transfer_text(visual, &setting, TransferField::Parallelism),
        "10"
    );

    let edits = writes.lock().expect("general writes");
    assert_eq!(edits.len(), 4);
    assert_eq!(edits[0].sftp_transfer_parallelism, Some(8));
    assert_eq!(edits[1].sftp_transfer_parallelism, Some(1));
    assert_eq!(edits[2].sftp_transfer_parallelism, Some(16));
    assert_eq!(edits[3].sftp_transfer_parallelism, Some(10));
}

#[gpui_kit::test]
fn the_delete_command_threshold_commits_clamped_values_on_enter_and_blur(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_general_writer(Arc::clone(&writes)),
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    activate(visual);

    click(visual, SFTP_DELETE_COMMAND_THRESHOLD_INPUT_ID);
    replace_field(visual, "500");
    press(visual, "enter");
    wait_for_save(visual, &setting);
    assert_eq!(
        saved_config(visual, &setting).sftp_delete_command_threshold,
        500
    );
    assert_eq!(
        transfer_text(visual, &setting, TransferField::DeleteCommandThreshold),
        "500"
    );

    replace_field(visual, "0");
    press(visual, "enter");
    wait_for_save(visual, &setting);
    assert_eq!(
        saved_config(visual, &setting).sftp_delete_command_threshold,
        1,
        "a threshold below the accepted range is clamped"
    );
    assert_eq!(
        transfer_text(visual, &setting, TransferField::DeleteCommandThreshold),
        "1"
    );

    replace_field(visual, "20000");
    press(visual, "enter");
    wait_for_save(visual, &setting);
    assert_eq!(
        saved_config(visual, &setting).sftp_delete_command_threshold,
        10_000,
        "a threshold above the accepted range is clamped"
    );
    assert_eq!(
        transfer_text(visual, &setting, TransferField::DeleteCommandThreshold),
        "10000"
    );

    replace_field(visual, "abc");
    press(visual, "enter");
    visual.update(|_, cx| assert!(!setting.read(cx).is_saving()));
    assert_eq!(
        transfer_text(visual, &setting, TransferField::DeleteCommandThreshold),
        "10000",
        "text that is not a number restores the saved threshold"
    );

    // A draft that normalizes to the saved threshold starts no write.
    replace_field(visual, "10000");
    press(visual, "enter");
    visual.update(|_, cx| assert!(!setting.read(cx).is_saving()));

    // Leaving the field commits the draft too.
    replace_field(visual, "150");
    blur_field(visual, &setting);
    wait_for_save(visual, &setting);
    assert_eq!(
        saved_config(visual, &setting).sftp_delete_command_threshold,
        150
    );
    assert_eq!(
        transfer_text(visual, &setting, TransferField::DeleteCommandThreshold),
        "150"
    );

    let edits = writes.lock().expect("general writes");
    assert_eq!(edits.len(), 4);
    assert_eq!(edits[0].sftp_delete_command_threshold, Some(500));
    assert_eq!(edits[1].sftp_delete_command_threshold, Some(1));
    assert_eq!(edits[2].sftp_delete_command_threshold, Some(10_000));
    assert_eq!(edits[3].sftp_delete_command_threshold, Some(150));
}

#[gpui_kit::test]
fn the_bandwidth_fields_commit_in_both_units_and_switch_without_saving(cx: &mut TestAppContext) {
    let _unlimited = UnlimitedOnDrop;
    let writes = Arc::new(Mutex::new(Vec::new()));
    let config = AppConfig {
        language: "en".to_string(),
        sftp_upload_limit_kib: 100,
        ..AppConfig::default()
    };
    let (_runtime, setting) = editor(cx, config, recording_general_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    activate(visual);

    assert_eq!(
        transfer_text(visual, &setting, TransferField::Upload),
        "100"
    );
    assert_eq!(
        transfer_text(visual, &setting, TransferField::Download),
        "0"
    );

    // Switching units keeps the rate and only changes how it reads.
    click(visual, SFTP_UPLOAD_UNIT_MB_ID);
    assert_eq!(
        transfer_text(visual, &setting, TransferField::Upload),
        "0.1"
    );
    assert_eq!(
        saved_unit(visual, &setting, TransferField::Upload),
        Some(BandwidthUnit::Mb)
    );
    assert!(writes.lock().expect("general writes").is_empty());

    // An untouched, rounded display of the saved rate must not re-save it:
    // 100 KiB/s shown as "0.1" MB/s would otherwise become 102 KiB/s.
    click(visual, SFTP_UPLOAD_LIMIT_INPUT_ID);
    press(visual, "enter");
    visual.update(|_, cx| assert!(!setting.read(cx).is_saving()));
    click(visual, SFTP_DOWNLOAD_LIMIT_INPUT_ID);
    visual.update(|_, cx| assert!(!setting.read(cx).is_saving()));
    assert_eq!(
        transfer_text(visual, &setting, TransferField::Upload),
        "0.1"
    );
    assert_eq!(saved_config(visual, &setting).sftp_upload_limit_kib, 100);
    assert!(writes.lock().expect("general writes").is_empty());

    // Back in KB/s, a typed rate commits on Enter.
    click(visual, SFTP_UPLOAD_UNIT_KB_ID);
    click(visual, SFTP_UPLOAD_LIMIT_INPUT_ID);
    replace_field(visual, "512");
    press(visual, "enter");
    wait_for_save(visual, &setting);
    assert_eq!(saved_config(visual, &setting).sftp_upload_limit_kib, 512);
    assert_eq!(
        transfer_text(visual, &setting, TransferField::Upload),
        "512"
    );

    // The download field commits a megabyte rate on blur.
    click(visual, SFTP_DOWNLOAD_UNIT_MB_ID);
    click(visual, SFTP_DOWNLOAD_LIMIT_INPUT_ID);
    replace_field(visual, "2");
    click(visual, SFTP_UPLOAD_LIMIT_INPUT_ID);
    wait_for_save(visual, &setting);
    assert_eq!(
        saved_config(visual, &setting).sftp_download_limit_kib,
        2048,
        "2 MB/s stores 2048 KiB/s"
    );
    assert_eq!(
        transfer_text(visual, &setting, TransferField::Download),
        "2"
    );
    assert_eq!(
        saved_unit(visual, &setting, TransferField::Download),
        Some(BandwidthUnit::Mb)
    );

    // Text that is not a number restores the saved rate without writing.
    click(visual, SFTP_UPLOAD_LIMIT_INPUT_ID);
    replace_field(visual, "abc");
    click(visual, SFTP_DOWNLOAD_LIMIT_INPUT_ID);
    visual.update(|_, cx| assert!(!setting.read(cx).is_saving()));
    assert_eq!(
        transfer_text(visual, &setting, TransferField::Upload),
        "512"
    );

    let edits = writes.lock().expect("general writes");
    assert_eq!(edits.len(), 2);
    assert_eq!(edits[0].sftp_upload_limit_kib, Some(512));
    assert_eq!(edits[1].sftp_download_limit_kib, Some(2048));
}

#[gpui_kit::test]
fn search_titles_focus_each_transfer_field(cx: &mut TestAppContext) {
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_general_writer(Arc::new(Mutex::new(Vec::new()))),
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    visual.update(|window, cx| {
        for (field, key) in [
            (
                TransferField::Parallelism,
                keys::general::SFTP_TRANSFER_PARALLELISM,
            ),
            (TransferField::Upload, keys::general::SFTP_UPLOAD_LIMIT),
            (TransferField::Download, keys::general::SFTP_DOWNLOAD_LIMIT),
            (
                TransferField::DeleteCommandThreshold,
                keys::general::SFTP_DELETE_COMMAND_THRESHOLD,
            ),
        ] {
            let title = setting.read(cx).text(cx, key);
            assert!(
                setting.update(cx, |setting, cx| {
                    setting.focus_search_result(&title, window, cx)
                }),
                "the search title {} names a transfer field",
                key.as_str()
            );
            let focus = setting
                .read(cx)
                .transfer_focus(field, cx)
                .expect("the transfer fields exist once focused");
            assert!(
                focus.is_focused(window),
                "{} should focus its own field",
                key.as_str()
            );
        }
    });
}

// The System integration rows read and change the platform's shell command and
// folder menu. Every test drives them through an injected backend, so nothing
// here installs anything into the machine that runs the suite.

use super::system_integration::{
    FOLDER_MENU_SWITCH_ID, IntegrationFuture, IntegrationKind, IntegrationState,
    SECTION_ID as SYSTEM_INTEGRATION_SECTION_ID, SHELL_COMMAND_RETRY_ID, SHELL_COMMAND_SWITCH_ID,
    SystemIntegrationBackend,
};

/// What the fake integration backend recorded and answers.
#[derive(Default)]
struct FakeIntegration {
    /// The answer `load_status` gives for each kind, or the error it reports.
    shell: Mutex<Option<Result<IntegrationState, String>>>,
    folder: Mutex<Option<Result<IntegrationState, String>>>,
    shell_changes: Mutex<Vec<(bool, String)>>,
    folder_changes: Mutex<Vec<bool>>,
    change_error: Mutex<Option<String>>,
}

impl FakeIntegration {
    fn offered(installed: bool) -> Self {
        let state = IntegrationState {
            supported: true,
            installed,
        };
        Self {
            shell: Mutex::new(Some(Ok(state))),
            folder: Mutex::new(Some(Ok(state))),
            ..Self::default()
        }
    }

    fn unsupported() -> Self {
        let state = IntegrationState {
            supported: false,
            installed: false,
        };
        Self {
            shell: Mutex::new(Some(Ok(state))),
            folder: Mutex::new(Some(Ok(state))),
            ..Self::default()
        }
    }

    fn failing_reads() -> Self {
        Self {
            shell: Mutex::new(Some(Err("the home folder is missing".to_string()))),
            folder: Mutex::new(Some(Err("the home folder is missing".to_string()))),
            ..Self::default()
        }
    }

    fn shell_changes(&self) -> Vec<(bool, String)> {
        self.shell_changes.lock().expect("shell changes").clone()
    }

    fn folder_changes(&self) -> Vec<bool> {
        self.folder_changes.lock().expect("folder changes").clone()
    }
}

impl SystemIntegrationBackend for FakeIntegration {
    fn load_status(&self, kind: IntegrationKind) -> IntegrationFuture<'_> {
        let answer = match kind {
            IntegrationKind::ShellCommand => self.shell.lock().expect("shell status").clone(),
            IntegrationKind::FolderMenu => self.folder.lock().expect("folder status").clone(),
        };
        Box::pin(
            async move { answer.unwrap_or_else(|| Err("the read never answered".to_string())) },
        )
    }

    fn set_shell(&self, installed: bool, admin_prompt: String) -> IntegrationFuture<'_> {
        self.shell_changes
            .lock()
            .expect("shell changes")
            .push((installed, admin_prompt));
        let error = self.change_error.lock().expect("change error").clone();
        Box::pin(async move {
            if let Some(error) = error {
                return Err(error);
            }
            Ok(IntegrationState {
                supported: true,
                installed,
            })
        })
    }

    fn set_folder(&self, installed: bool) -> IntegrationFuture<'_> {
        self.folder_changes
            .lock()
            .expect("folder changes")
            .push(installed);
        let error = self.change_error.lock().expect("change error").clone();
        Box::pin(async move {
            if let Some(error) = error {
                return Err(error);
            }
            Ok(IntegrationState {
                supported: true,
                installed,
            })
        })
    }
}

/// A General page whose System integration backend a test owns.
fn integration_editor(
    cx: &mut TestAppContext,
    backend: Arc<FakeIntegration>,
) -> (tokio::runtime::Runtime, Entity<GeneralSetting>) {
    cx.update(gpui_kit::init);
    cx.executor().allow_parking();
    let runtime = runtime();
    let config = cx.new(|_| {
        ConfigState::with_general_settings_writer(
            english_config(),
            runtime.handle(),
            Arc::new(|_| Ok(())),
        )
    });
    let locale = cx.new(|_| Locale::new(Language::En));
    let setting = cx.new(|cx| {
        GeneralSetting::with_system_integration_backend(config, locale, DARK, backend, cx)
    });
    (runtime, setting)
}

/// Waits for one System integration row to finish reading or changing.
fn wait_integration(
    visual: &mut VisualTestContext,
    setting: &Entity<GeneralSetting>,
    kind: IntegrationKind,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if visual.update(|_, cx| {
            let page = setting.read(cx);
            !page.is_system_integration_busy(cx)
                && (page.system_integration_state(kind, cx).is_some()
                    || page.system_integration_load_error(kind, cx).is_some())
        }) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the system integration status"
        );
        visual.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn row_state(
    visual: &mut VisualTestContext,
    setting: &Entity<GeneralSetting>,
    kind: IntegrationKind,
) -> Option<IntegrationState> {
    visual.update(|_, cx| setting.read(cx).system_integration_state(kind, cx))
}

#[gpui_kit::test]
fn the_system_integration_status_is_read_when_the_page_opens(cx: &mut TestAppContext) {
    let backend = Arc::new(FakeIntegration::offered(false));
    let (_runtime, setting) = integration_editor(cx, Arc::clone(&backend));
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    wait_integration(visual, &setting, IntegrationKind::ShellCommand);
    wait_integration(visual, &setting, IntegrationKind::FolderMenu);

    visual.update(|window, cx| window.render_frame(cx));
    assert_eq!(
        row_state(visual, &setting, IntegrationKind::ShellCommand),
        Some(IntegrationState {
            supported: true,
            installed: false
        })
    );
    assert_eq!(
        row_state(visual, &setting, IntegrationKind::FolderMenu),
        Some(IntegrationState {
            supported: true,
            installed: false
        })
    );
    assert!(visual.debug_bounds(SYSTEM_INTEGRATION_SECTION_ID).is_some());
    assert!(visual.debug_bounds(SHELL_COMMAND_SWITCH_ID).is_some());
    assert!(visual.debug_bounds(FOLDER_MENU_SWITCH_ID).is_some());
}

#[gpui_kit::test]
fn toggling_the_shell_command_installs_it(cx: &mut TestAppContext) {
    let backend = Arc::new(FakeIntegration::offered(false));
    let (_runtime, setting) = integration_editor(cx, Arc::clone(&backend));
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    wait_integration(visual, &setting, IntegrationKind::ShellCommand);

    click(visual, SHELL_COMMAND_SWITCH_ID);
    wait_integration(visual, &setting, IntegrationKind::ShellCommand);
    assert_eq!(
        row_state(visual, &setting, IntegrationKind::ShellCommand),
        Some(IntegrationState {
            supported: true,
            installed: true
        })
    );
    let changes = backend.shell_changes();
    assert_eq!(changes.len(), 1);
    assert!(changes[0].0, "the switch installs the command");
    assert!(
        !changes[0].1.is_empty(),
        "the change carries the administrator prompt the catalogue holds"
    );
}

#[gpui_kit::test]
fn toggling_the_folder_menu_installs_it(cx: &mut TestAppContext) {
    let backend = Arc::new(FakeIntegration::offered(false));
    let (_runtime, setting) = integration_editor(cx, Arc::clone(&backend));
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    wait_integration(visual, &setting, IntegrationKind::FolderMenu);

    click(visual, FOLDER_MENU_SWITCH_ID);
    wait_integration(visual, &setting, IntegrationKind::FolderMenu);
    assert_eq!(backend.folder_changes(), vec![true]);
    assert_eq!(
        row_state(visual, &setting, IntegrationKind::FolderMenu),
        Some(IntegrationState {
            supported: true,
            installed: true
        })
    );
}

#[gpui_kit::test]
fn a_failed_read_shows_retry_and_reads_again(cx: &mut TestAppContext) {
    let backend = Arc::new(FakeIntegration::failing_reads());
    let (_runtime, setting) = integration_editor(cx, Arc::clone(&backend));
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    wait_integration(visual, &setting, IntegrationKind::ShellCommand);
    visual.update(|window, cx| window.render_frame(cx));
    assert!(visual.debug_bounds(SHELL_COMMAND_RETRY_ID).is_some());
    assert!(visual.debug_bounds(SHELL_COMMAND_SWITCH_ID).is_none());

    // The retry reads the same status again, and this time it answers.
    *backend.shell.lock().expect("shell status") = Some(Ok(IntegrationState {
        supported: true,
        installed: true,
    }));
    click(visual, SHELL_COMMAND_RETRY_ID);
    wait_integration(visual, &setting, IntegrationKind::ShellCommand);
    assert_eq!(
        row_state(visual, &setting, IntegrationKind::ShellCommand),
        Some(IntegrationState {
            supported: true,
            installed: true
        })
    );
    visual.update(|window, cx| window.render_frame(cx));
    assert!(
        visual
            .update(|_, cx| setting
                .read(cx)
                .system_integration_load_error(IntegrationKind::ShellCommand, cx))
            .is_none()
    );
    assert!(visual.debug_bounds(SHELL_COMMAND_SWITCH_ID).is_some());
    assert!(visual.debug_bounds(SHELL_COMMAND_RETRY_ID).is_none());
}

#[gpui_kit::test]
fn an_unsupported_platform_hides_the_section(cx: &mut TestAppContext) {
    let backend = Arc::new(FakeIntegration::unsupported());
    let (_runtime, setting) = integration_editor(cx, backend);
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    wait_integration(visual, &setting, IntegrationKind::ShellCommand);

    visual.update(|window, cx| window.render_frame(cx));
    assert!(
        visual.debug_bounds(SYSTEM_INTEGRATION_SECTION_ID).is_none(),
        "a platform that offers neither integration shows no section"
    );
    assert!(visual.debug_bounds(FOLDER_MENU_SWITCH_ID).is_none());
}

#[gpui_kit::test]
fn a_failed_change_reports_its_message(cx: &mut TestAppContext) {
    let backend = Arc::new(FakeIntegration::offered(false));
    *backend.change_error.lock().expect("change error") =
        Some("the folder menu could not be written".to_string());
    let (_runtime, setting) = integration_editor(cx, Arc::clone(&backend));
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    wait_integration(visual, &setting, IntegrationKind::FolderMenu);

    click(visual, FOLDER_MENU_SWITCH_ID);
    wait_integration(visual, &setting, IntegrationKind::FolderMenu);
    assert!(
        visual
            .update(|_, cx| setting.read(cx).system_integration_error(cx))
            .is_some_and(|error| error.contains("could not be written")),
        "a failed change should report the writer's message"
    );
    visual.update(|window, cx| window.render_frame(cx));
    assert!(
        visual
            .debug_bounds(super::system_integration::ERROR_ID)
            .is_some()
    );
}

#[gpui_kit::test]
fn the_system_integration_titles_focus_their_switches(cx: &mut TestAppContext) {
    let backend = Arc::new(FakeIntegration::offered(false));
    let (_runtime, setting) = integration_editor(cx, backend);
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    wait_integration(visual, &setting, IntegrationKind::ShellCommand);

    visual.update(|window, cx| {
        for (key, kind) in [
            (
                keys::system_integration::SHELL_COMMAND,
                IntegrationKind::ShellCommand,
            ),
            (
                keys::system_integration::FOLDER_MENU,
                IntegrationKind::FolderMenu,
            ),
        ] {
            let title = setting.read(cx).text(cx, key);
            assert!(
                setting.update(cx, |setting, cx| {
                    setting.focus_search_result(&title, window, cx)
                }),
                "{} names a System integration row",
                key.as_str()
            );
            assert!(
                setting
                    .read(cx)
                    .system_integration_focus(kind, cx)
                    .is_focused(window)
            );
        }
    });
}

// The Maintenance rows and the Clear Session confirmation. Every test drives
// them through an injected backend, so nothing here deletes the database of the
// machine that runs the suite.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::maintenance::{
    CONFIRM_ACCEPT_ID, CONFIRM_CANCEL_ID, CONFIRM_DIALOG_ID, ERROR_ID as MAINTENANCE_ERROR_ID,
    MaintenanceBackend, MaintenanceFuture,
};

/// A Maintenance backend a test owns: it counts the calls it received, answers
/// with the failures it was given and can hold the delete open.
#[derive(Default)]
struct FakeMaintenance {
    cleared: AtomicUsize,
    restarted: AtomicUsize,
    clear_error: Mutex<Option<String>>,
    restart_error: Mutex<Option<String>>,
    /// Kept until the delete awaits it, so the busy state stays observable.
    gate: Mutex<Option<tokio::sync::oneshot::Receiver<()>>>,
}

impl FakeMaintenance {
    fn new() -> Self {
        Self::default()
    }

    /// A backend whose delete waits for the returned sender.
    fn blocked() -> (Arc<Self>, tokio::sync::oneshot::Sender<()>) {
        let (sender, gate) = tokio::sync::oneshot::channel();
        let fake = Self {
            gate: Mutex::new(Some(gate)),
            ..Self::default()
        };
        (Arc::new(fake), sender)
    }

    fn cleared(&self) -> usize {
        self.cleared.load(Ordering::SeqCst)
    }

    fn restarted(&self) -> usize {
        self.restarted.load(Ordering::SeqCst)
    }
}

impl MaintenanceBackend for FakeMaintenance {
    fn clear_session(&self) -> MaintenanceFuture<'_> {
        self.cleared.fetch_add(1, Ordering::SeqCst);
        let error = self.clear_error.lock().expect("clear error").clone();
        let gate = self.gate.lock().ok().and_then(|mut gate| gate.take());
        Box::pin(async move {
            if let Some(gate) = gate {
                let _ = gate.await;
            }
            match error {
                Some(message) => Err(message),
                None => Ok(()),
            }
        })
    }

    fn restart(&self) -> Result<(), String> {
        self.restarted.fetch_add(1, Ordering::SeqCst);
        match self.restart_error.lock().expect("restart error").clone() {
            Some(message) => Err(message),
            None => Ok(()),
        }
    }
}

/// A view that renders the page and the confirmation above it, the way the
/// settings page mounts the dialog over its scroll view.
struct MaintenanceProbe {
    setting: Entity<GeneralSetting>,
}

impl Render for MaintenanceProbe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let section = self
            .setting
            .update(cx, |setting, cx| setting.section(window, cx));
        let dialog = self
            .setting
            .update(cx, |setting, cx| setting.maintenance_dialog(cx));
        gpui_kit::div()
            .relative()
            .size_full()
            .child(section)
            .children(dialog)
    }
}

fn maintenance_editor(
    cx: &mut TestAppContext,
    backend: Arc<dyn MaintenanceBackend>,
) -> (tokio::runtime::Runtime, Entity<GeneralSetting>) {
    cx.update(gpui_kit::init);
    cx.executor().allow_parking();
    let runtime = runtime();
    let config = cx.new(|_| {
        ConfigState::with_general_settings_writer(
            english_config(),
            runtime.handle(),
            Arc::new(|_| Ok(())),
        )
    });
    let locale = cx.new(|_| Locale::new(Language::En));
    let setting =
        cx.new(|cx| GeneralSetting::with_maintenance_backend(config, locale, DARK, backend, cx));
    (runtime, setting)
}

fn show_maintenance(
    cx: &mut TestAppContext,
    setting: Entity<GeneralSetting>,
) -> &mut VisualTestContext {
    let (_, visual) = cx.add_window_view(|_, _| MaintenanceProbe { setting });
    // The Maintenance section is the page's last one, so the window has to be
    // tall enough for a click on its rows to land inside their bounds.
    visual.simulate_resize(gpui_kit::size(gpui_kit::px(900.0), gpui_kit::px(2_400.0)));
    visual
}

fn redraw(visual: &mut VisualTestContext) {
    visual.update(|window, cx| window.render_frame(cx));
}

fn wait_for_maintenance(visual: &mut VisualTestContext, mut done: impl FnMut(&App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if visual.update(|_, cx| done(cx)) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the maintenance backend"
        );
        visual.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[gpui_kit::test]
fn the_maintenance_section_shows_the_clear_session_and_about_rows(cx: &mut TestAppContext) {
    let backend = Arc::new(FakeMaintenance::new());
    let (_runtime, setting) =
        maintenance_editor(cx, Arc::clone(&backend) as Arc<dyn MaintenanceBackend>);
    let visual = show_maintenance(cx, setting.clone());
    open(visual, &setting);
    redraw(visual);

    assert!(
        visual
            .debug_bounds(super::maintenance::SECTION_ID)
            .is_some()
    );
    assert!(
        visual
            .debug_bounds(super::maintenance::CLEAR_SESSION_ROW_ID)
            .is_some()
    );
    assert!(
        visual
            .debug_bounds(super::maintenance::ABOUT_ROW_ID)
            .is_some()
    );
    assert!(
        visual
            .debug_bounds(GENERAL_CLEAR_SESSION_BUTTON_ID)
            .is_some()
    );
    assert!(visual.debug_bounds(GENERAL_ABOUT_BUTTON_ID).is_some());
}

#[gpui_kit::test]
fn clicking_about_asks_the_window_for_the_dialog(cx: &mut TestAppContext) {
    let backend = Arc::new(FakeMaintenance::new());
    let (_runtime, setting) = maintenance_editor(cx, backend);
    let events = Arc::new(AtomicUsize::new(0));
    let recorded = Arc::clone(&events);
    cx.update(|cx| {
        cx.subscribe(&setting, move |_, event: &GeneralSettingEvent, _| {
            assert_eq!(*event, GeneralSettingEvent::OpenAbout);
            recorded.fetch_add(1, Ordering::SeqCst);
        })
        .detach();
    });
    let visual = show_maintenance(cx, setting.clone());
    open(visual, &setting);

    click(visual, GENERAL_ABOUT_BUTTON_ID);
    assert_eq!(
        events.load(Ordering::SeqCst),
        1,
        "the About row asks for the dialog"
    );
}

#[gpui_kit::test]
fn clearing_the_session_asks_first_and_cancel_or_escape_keeps_it(cx: &mut TestAppContext) {
    let backend = Arc::new(FakeMaintenance::new());
    let (_runtime, setting) =
        maintenance_editor(cx, Arc::clone(&backend) as Arc<dyn MaintenanceBackend>);
    let visual = show_maintenance(cx, setting.clone());
    open(visual, &setting);

    click(visual, GENERAL_CLEAR_SESSION_BUTTON_ID);
    redraw(visual);
    visual.update(|_, cx| assert!(setting.read(cx).confirm_open()));
    assert!(visual.debug_bounds(CONFIRM_DIALOG_ID).is_some());

    click(visual, CONFIRM_CANCEL_ID);
    visual.update(|_, cx| {
        assert!(!setting.read(cx).confirm_open(), "Cancel dismisses it");
        assert_eq!(backend.cleared(), 0, "Cancel clears nothing");
    });
    redraw(visual);

    click(visual, GENERAL_CLEAR_SESSION_BUTTON_ID);
    redraw(visual);
    visual.update(|_, cx| assert!(setting.read(cx).confirm_open()));
    press(visual, "escape");
    visual.update(|window, cx| {
        assert!(!setting.read(cx).confirm_open(), "Escape dismisses it");
        assert!(
            setting.read(cx).clear_session_focus().is_focused(window),
            "the keyboard goes back to the Clear Session button"
        );
        assert_eq!(backend.cleared(), 0, "Escape clears nothing");
    });
}

#[gpui_kit::test]
fn confirming_clears_the_session_and_restarts_once(cx: &mut TestAppContext) {
    let backend = Arc::new(FakeMaintenance::new());
    let (_runtime, setting) =
        maintenance_editor(cx, Arc::clone(&backend) as Arc<dyn MaintenanceBackend>);
    let visual = show_maintenance(cx, setting.clone());
    open(visual, &setting);

    click(visual, GENERAL_CLEAR_SESSION_BUTTON_ID);
    redraw(visual);
    click(visual, CONFIRM_ACCEPT_ID);
    wait_for_maintenance(visual, |cx| {
        !setting.read(cx).is_clearing() && !setting.read(cx).confirm_open()
    });

    assert_eq!(backend.cleared(), 1);
    assert_eq!(backend.restarted(), 1);
    visual.update(|_, cx| {
        assert!(setting.read(cx).maintenance_error().is_none());
        assert!(setting.read(cx).can_close(cx));
    });
}

#[gpui_kit::test]
fn a_blocked_delete_disables_the_confirmation_and_a_second_click_does_nothing(
    cx: &mut TestAppContext,
) {
    let (backend, release) = FakeMaintenance::blocked();
    let (_runtime, setting) =
        maintenance_editor(cx, Arc::clone(&backend) as Arc<dyn MaintenanceBackend>);
    let visual = show_maintenance(cx, setting.clone());
    open(visual, &setting);

    click(visual, GENERAL_CLEAR_SESSION_BUTTON_ID);
    redraw(visual);
    click(visual, CONFIRM_ACCEPT_ID);
    visual.run_until_parked();
    visual.update(|_, cx| {
        assert!(setting.read(cx).is_clearing());
        assert!(setting.read(cx).confirm_open());
        assert!(
            !setting.read(cx).can_close(cx),
            "a delete in flight keeps the route open"
        );
    });

    // A second confirm while the first is still running starts no second delete.
    click(visual, CONFIRM_ACCEPT_ID);
    visual.run_until_parked();
    assert_eq!(backend.cleared(), 1);

    release.send(()).expect("the delete is still waiting");
    wait_for_maintenance(visual, |cx| {
        !setting.read(cx).is_clearing() && !setting.read(cx).confirm_open()
    });
    assert_eq!(backend.cleared(), 1);
    assert_eq!(backend.restarted(), 1);
}

#[gpui_kit::test]
fn a_failed_delete_shows_its_message_and_enables_the_button_again(cx: &mut TestAppContext) {
    let backend = Arc::new(FakeMaintenance::new());
    *backend.clear_error.lock().expect("clear error") = Some("the database is locked".to_string());
    let (_runtime, setting) =
        maintenance_editor(cx, Arc::clone(&backend) as Arc<dyn MaintenanceBackend>);
    let visual = show_maintenance(cx, setting.clone());
    open(visual, &setting);

    click(visual, GENERAL_CLEAR_SESSION_BUTTON_ID);
    redraw(visual);
    click(visual, CONFIRM_ACCEPT_ID);
    wait_for_maintenance(visual, |cx| setting.read(cx).maintenance_error().is_some());
    redraw(visual);

    visual.update(|_, cx| {
        assert_eq!(
            setting.read(cx).maintenance_error(),
            Some("the database is locked")
        );
        assert!(!setting.read(cx).is_clearing());
        assert!(setting.read(cx).confirm_open(), "the dialog stays up");
        assert_eq!(backend.restarted(), 0, "a failed delete restarts nothing");
    });
    assert!(
        visual.debug_bounds(MAINTENANCE_ERROR_ID).is_some(),
        "the failure is visible in the confirmation"
    );

    // The button works again: a second confirm asks the backend once more.
    *backend.clear_error.lock().expect("clear error") = None;
    click(visual, CONFIRM_ACCEPT_ID);
    wait_for_maintenance(visual, |cx| !setting.read(cx).confirm_open());
    assert_eq!(backend.cleared(), 2);
    assert_eq!(backend.restarted(), 1);
}

#[gpui_kit::test]
fn a_failed_restart_reports_its_message_after_the_delete(cx: &mut TestAppContext) {
    let backend = Arc::new(FakeMaintenance::new());
    *backend.restart_error.lock().expect("restart error") =
        Some("the process manager refused".to_string());
    let (_runtime, setting) =
        maintenance_editor(cx, Arc::clone(&backend) as Arc<dyn MaintenanceBackend>);
    let visual = show_maintenance(cx, setting.clone());
    open(visual, &setting);

    click(visual, GENERAL_CLEAR_SESSION_BUTTON_ID);
    redraw(visual);
    click(visual, CONFIRM_ACCEPT_ID);
    wait_for_maintenance(visual, |cx| setting.read(cx).maintenance_error().is_some());
    redraw(visual);

    visual.update(|_, cx| {
        assert_eq!(
            setting.read(cx).maintenance_error(),
            Some("the process manager refused")
        );
        assert!(!setting.read(cx).confirm_open());
    });
    assert!(
        visual.debug_bounds(MAINTENANCE_ERROR_ID).is_some(),
        "the failure is visible in the section"
    );
}

#[gpui_kit::test]
fn the_maintenance_titles_focus_their_buttons(cx: &mut TestAppContext) {
    let backend = Arc::new(FakeMaintenance::new());
    let (_runtime, setting) = maintenance_editor(cx, backend);
    let visual = show_maintenance(cx, setting.clone());
    open(visual, &setting);

    visual.update(|window, cx| {
        let targets = {
            let page = setting.read(cx);
            [
                (
                    keys::about::SETTINGS_MAINTENANCE,
                    page.text(cx, keys::about::SETTINGS_MAINTENANCE),
                    page.clear_session_focus().clone(),
                ),
                (
                    keys::about::SETTINGS_CLEAR_SESSION,
                    page.text(cx, keys::about::SETTINGS_CLEAR_SESSION),
                    page.clear_session_focus().clone(),
                ),
                (
                    keys::about::SETTINGS_ABOUT,
                    page.text(cx, keys::about::SETTINGS_ABOUT),
                    page.about_focus().clone(),
                ),
            ]
        };
        for (key, title, focus) in targets {
            assert!(
                setting.update(cx, |setting, cx| {
                    setting.focus_search_result(&title, window, cx)
                }),
                "{} names a maintenance row",
                key.as_str()
            );
            assert!(
                focus.is_focused(window),
                "{} focuses its own button",
                key.as_str()
            );
        }
    });
}

// The external editor and ZMODEM rows ask the platform's file dialog for a
// path. The test harness records the prompt, so each scenario answers it
// without opening a dialog on the machine running the suite.

use std::path::PathBuf;

/// An editor whose maintenance backend and General writer a test owns, so the
/// throttling row can save and restart the page without touching the machine.
fn restart_editor(
    cx: &mut TestAppContext,
    backend: Arc<dyn MaintenanceBackend>,
    writer: GeneralSettingsWriter,
) -> (tokio::runtime::Runtime, Entity<GeneralSetting>) {
    cx.update(gpui_kit::init);
    cx.executor().allow_parking();
    let runtime = runtime();
    let config = cx.new(|_| {
        ConfigState::with_general_settings_writer(english_config(), runtime.handle(), writer)
    });
    let locale = cx.new(|_| Locale::new(Language::En));
    let setting =
        cx.new(|cx| GeneralSetting::with_maintenance_backend(config, locale, DARK, backend, cx));
    (runtime, setting)
}

#[gpui_kit::test]
fn the_external_editor_row_picks_a_program_and_clears_it(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_general_writer(Arc::clone(&writes)),
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click(visual, SFTP_EXTERNAL_EDITOR_CHOOSE_ID);
    assert!(
        visual.did_prompt_for_paths(),
        "Choose must open the platform's file dialog"
    );
    visual.simulate_path_prompt_response(|options| {
        assert!(options.files, "an editor is a program file");
        assert!(!options.directories, "an editor is not a directory");
        assert!(!options.multiple, "one editor takes one program");
        Some(vec![PathBuf::from("/usr/bin/code")])
    });
    wait_until(visual, |cx| {
        setting
            .read(cx)
            .path_value(PathField::SftpExternalEditor, cx)
            == "/usr/bin/code"
    });
    visual.update(|_, cx| {
        assert!(setting.read(cx).error().is_none());
        assert!(
            setting.read(cx).path_picker_open().is_none(),
            "the answered dialog must release the picker"
        );
    });

    click(visual, SFTP_EXTERNAL_EDITOR_CLEAR_ID);
    wait_until(visual, |cx| {
        setting
            .read(cx)
            .path_value(PathField::SftpExternalEditor, cx)
            .is_empty()
    });

    let edits = writes.lock().expect("general writes");
    assert_eq!(edits.len(), 2);
    assert_eq!(
        edits[0].sftp_external_editor.as_deref(),
        Some("/usr/bin/code")
    );
    assert_eq!(edits[1].sftp_external_editor.as_deref(), Some(""));
}

#[gpui_kit::test]
fn cancelling_the_external_editor_dialog_keeps_the_saved_program(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let config = AppConfig {
        sftp_external_editor: "code".to_string(),
        ..english_config()
    };
    let (_runtime, setting) = editor(cx, config, recording_general_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click(visual, SFTP_EXTERNAL_EDITOR_CHOOSE_ID);
    assert!(visual.did_prompt_for_paths());
    visual.simulate_path_prompt_response(|_options| None);
    wait_until(visual, |cx| setting.read(cx).path_picker_open().is_none());

    visual.update(|_, cx| {
        assert_eq!(
            setting
                .read(cx)
                .path_value(PathField::SftpExternalEditor, cx),
            "code",
            "cancelling must leave the saved program alone"
        );
        assert!(!setting.read(cx).is_saving());
    });
    assert!(writes.lock().expect("general writes").is_empty());
}

#[gpui_kit::test]
fn the_zmodem_switch_and_download_directory_each_save(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_general_writer(Arc::clone(&writes)),
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click_and_wait(visual, &setting, ZMODEM_AUTO_DETECT_SWITCH_ID);
    visual.update(|_, cx| {
        assert!(!setting.read(cx).values(cx).zmodem_auto_detect_enabled);
        assert!(
            !setting
                .read(cx)
                .config
                .read(cx)
                .config()
                .zmodem_auto_detect_enabled
        );
    });

    click(visual, ZMODEM_DOWNLOAD_CHOOSE_ID);
    assert!(visual.did_prompt_for_paths());
    visual.simulate_path_prompt_response(|options| {
        assert!(!options.files, "a download folder is a directory");
        assert!(options.directories, "the row picks a folder");
        assert!(!options.multiple);
        Some(vec![PathBuf::from("/tmp/zmodem")])
    });
    wait_until(visual, |cx| {
        setting
            .read(cx)
            .path_value(PathField::ZmodemDownloadDirectory, cx)
            == "/tmp/zmodem"
    });

    // Clearing returns the row to the platform's Downloads folder.
    click(visual, super::path_rows::ZMODEM_DOWNLOAD_CLEAR_ID);
    wait_until(visual, |cx| {
        setting
            .read(cx)
            .path_value(PathField::ZmodemDownloadDirectory, cx)
            .is_empty()
    });

    let edits = writes.lock().expect("general writes");
    assert_eq!(edits.len(), 3);
    assert_eq!(edits[0].zmodem_auto_detect_enabled, Some(false));
    assert_eq!(
        edits[1].zmodem_download_directory.as_deref(),
        Some("/tmp/zmodem")
    );
    assert_eq!(edits[2].zmodem_download_directory.as_deref(), Some(""));
}

#[gpui_kit::test]
fn background_throttling_saves_and_asks_for_a_restart(cx: &mut TestAppContext) {
    let backend = Arc::new(FakeMaintenance::new());
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = restart_editor(
        cx,
        backend.clone(),
        recording_general_writer(Arc::clone(&writes)),
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    visual.update(|_, cx| {
        assert_eq!(
            setting.read(cx).values(cx).background_throttling,
            "throttle"
        );
        assert!(!setting.read(cx).background_throttling_needs_restart(cx));
    });

    visual.update(|_, cx| {
        setting.update(cx, |setting, cx| {
            setting.save_background_throttling("suspend", cx)
        });
    });
    wait_for_save(visual, &setting);
    visual.update(|_, cx| {
        assert_eq!(
            setting
                .read(cx)
                .config
                .read(cx)
                .config()
                .background_throttling,
            "suspend"
        );
        assert!(setting.read(cx).background_throttling_needs_restart(cx));
        assert!(setting.read(cx).background_restart_error().is_none());
    });

    visual.update(|_, cx| {
        setting.update(cx, |setting, cx| setting.restart_now(cx));
    });
    assert_eq!(backend.restarted(), 1);

    // Saving the policy the page opened with retires the restart row.
    visual.update(|_, cx| {
        setting.update(cx, |setting, cx| {
            setting.save_background_throttling("throttle", cx)
        });
    });
    wait_for_save(visual, &setting);
    visual.update(|_, cx| {
        assert!(!setting.read(cx).background_throttling_needs_restart(cx));
        assert!(setting.read(cx).error().is_none());
    });

    let edits = writes.lock().expect("general writes");
    assert_eq!(edits.len(), 2);
    assert_eq!(edits[0].background_throttling.as_deref(), Some("suspend"));
    assert_eq!(edits[1].background_throttling.as_deref(), Some("throttle"));
}

#[gpui_kit::test]
fn a_failed_restart_shows_its_message_beside_the_restart_row(cx: &mut TestAppContext) {
    let backend = Arc::new(FakeMaintenance::new());
    *backend.restart_error.lock().expect("restart error") = Some("no process control".to_string());
    let (_runtime, setting) = restart_editor(
        cx,
        backend.clone(),
        recording_general_writer(Arc::new(Mutex::new(Vec::new()))),
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    visual.update(|_, cx| {
        setting.update(cx, |setting, cx| {
            setting.save_background_throttling("disabled", cx)
        });
    });
    wait_for_save(visual, &setting);
    visual.update(|_, cx| {
        setting.update(cx, |setting, cx| setting.restart_now(cx));
    });
    visual.update(|_, cx| {
        assert_eq!(
            setting.read(cx).background_restart_error(),
            Some("no process control")
        );
        // The failure belongs to the restart row, not to the settings write.
        assert!(setting.read(cx).error().is_none());
        assert!(setting.read(cx).can_close(cx));
    });

    visual.update(|_, cx| {
        setting.update(cx, |setting, cx| {
            setting.save_background_throttling("throttle", cx)
        });
    });
    wait_for_save(visual, &setting);
    visual.update(|_, cx| {
        assert!(setting.read(cx).background_restart_error().is_none());
    });
}

#[gpui_kit::test]
fn search_titles_focus_the_editor_zmodem_and_throttling_rows(cx: &mut TestAppContext) {
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_general_writer(Arc::new(Mutex::new(Vec::new()))),
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    visual.update(|window, cx| {
        let targets = {
            let page = setting.read(cx);
            [
                (
                    keys::general::SFTP_EXTERNAL_EDITOR,
                    page.external_editor_focus().clone(),
                ),
                (
                    keys::general::ZMODEM_TITLE,
                    page.zmodem_auto_detect_focus().clone(),
                ),
                (
                    keys::general::ZMODEM_AUTO_DETECT,
                    page.zmodem_auto_detect_focus().clone(),
                ),
                (
                    keys::general::ZMODEM_DOWNLOAD_DIRECTORY,
                    page.zmodem_download_focus().clone(),
                ),
                (
                    keys::general::BACKGROUND_THROTTLING,
                    page.background_throttling_focus().clone(),
                ),
            ]
        };
        for (key, focus) in targets {
            let title = setting.read(cx).text(cx, key);
            assert!(
                setting.update(cx, |setting, cx| {
                    setting.focus_search_result(&title, window, cx)
                }),
                "{} names a row on the page",
                key.as_str()
            );
            assert!(
                focus.is_focused(window),
                "{} focuses its own row",
                key.as_str()
            );
        }
    });
}
