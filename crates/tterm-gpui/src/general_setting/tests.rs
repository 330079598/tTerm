//! Headless tests for the General page's immediate saves.
//!
//! Each test drives the real section, clicks a control and waits for the
//! injected writer to answer, because the page's only write path is the shared
//! [`ConfigState`] save.

use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{IntoElement, Render, TestAppContext, VisualTestContext};
use tterm_core::config::general_file::GeneralSettingsEdit;
use tterm_ui::tokens::palette::{DARK, LIGHT};

use super::*;
use crate::config_state::general::{GeneralSettingsWriter, LanguageChanged};
use crate::config_state::{CloseBehaviorWriter, ConfigState};

/// A view that renders only the General page, so a click finds its selector.
struct Probe {
    setting: Entity<GeneralSetting>,
}

impl Render for Probe {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.setting.update(cx, |setting, cx| setting.section(cx))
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
