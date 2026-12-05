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

use super::transfer_limits::{
    SFTP_DOWNLOAD_LIMIT_INPUT_ID, SFTP_DOWNLOAD_UNIT_MB_ID, SFTP_PARALLELISM_INPUT_ID,
    SFTP_UPLOAD_LIMIT_INPUT_ID, SFTP_UPLOAD_UNIT_KB_ID, SFTP_UPLOAD_UNIT_MB_ID, TransferField,
};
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
    let setting = cx.new(|cx| GeneralSetting::new(config, locale, DARK, cx));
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
    let setting = cx.new(|cx| GeneralSetting::new(config, locale, DARK, cx));
    (runtime, setting)
}

fn show(cx: &mut TestAppContext, setting: Entity<GeneralSetting>) -> &mut VisualTestContext {
    let (_, visual) = cx.add_window_view(|_, _| Probe { setting });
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
        assert!(setting.read(cx).can_close());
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
        assert!(setting.read(cx).can_close());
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
        assert!(!setting.read(cx).can_close());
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
        assert!(setting.read(cx).can_close());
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
