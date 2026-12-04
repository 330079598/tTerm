//! Headless tests for the Tab Appearance section's immediate saves.
//!
//! Each test drives the real section, clicks or types into a control and waits
//! for the injected writer to answer, because the only write path is the
//! shared [`ConfigState`] save.

use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{IntoElement, Render, TestAppContext, VisualTestContext};
use tterm_core::config::tab_appearance_file::TabAppearanceEdit;
use tterm_core::i18n::language::Language;
use tterm_ui::tokens::palette::{DARK, LIGHT};

use super::*;
use crate::config_state::tab_appearance::TabAppearanceWriter;

/// A view that renders only the Tab Appearance section, so a click finds its
/// selector.
struct Probe {
    setting: Entity<TabAppearanceSetting>,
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

/// A config that already shows the standard width field.
fn standard_config() -> AppConfig {
    AppConfig {
        language: "en".to_string(),
        tab_width_mode: STANDARD_WIDTH_MODE.to_string(),
        ..AppConfig::default()
    }
}

fn editor(
    cx: &mut TestAppContext,
    config: AppConfig,
    writer: TabAppearanceWriter,
) -> (tokio::runtime::Runtime, Entity<TabAppearanceSetting>) {
    cx.update(gpui_kit::init);
    cx.executor().allow_parking();
    let runtime = runtime();
    let config =
        cx.new(|_| ConfigState::with_tab_appearance_writer(config, runtime.handle(), writer));
    let locale = cx.new(|_| Locale::new(Language::En));
    let setting = cx.new(|cx| TabAppearanceSetting::new(config, locale, DARK, cx));
    (runtime, setting)
}

fn show(cx: &mut TestAppContext, setting: Entity<TabAppearanceSetting>) -> &mut VisualTestContext {
    let (_, visual) = cx.add_window_view(|_, _| Probe { setting });
    visual
}

fn open(visual: &mut VisualTestContext, setting: &Entity<TabAppearanceSetting>) {
    visual.update(|window, cx| {
        setting.update(cx, |setting, cx| setting.open_page(window, cx));
    });
}

fn click(visual: &mut VisualTestContext, id: &'static str) {
    visual.update(|window, cx| window.click(id, cx));
}

fn modifier() -> &'static str {
    if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    }
}

fn press(visual: &mut VisualTestContext, chord: &str) {
    visual.update(|window, cx| window.render_frame(cx));
    visual.simulate_keystrokes(chord);
    visual.update(|window, cx| window.render_frame(cx));
}

/// Selects the field's whole text and types over it, the way a user replaces
/// the saved width.
fn replace_field(visual: &mut VisualTestContext, text: &str) {
    press(visual, &format!("{}-a", modifier()));
    visual.simulate_input(text);
    visual.update(|window, cx| window.render_frame(cx));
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
    setting: &Entity<TabAppearanceSetting>,
    id: &'static str,
) {
    click(visual, id);
    wait_until(visual, |cx| !setting.read(cx).is_saving());
}

fn width_field_text(setting: &TabAppearanceSetting, cx: &App) -> String {
    setting
        .width_input
        .as_ref()
        .map(|input| input.read(cx).value().to_string())
        .unwrap_or_default()
}

fn recording_writer(writes: Arc<Mutex<Vec<TabAppearanceEdit>>>) -> TabAppearanceWriter {
    Arc::new(move |edit| {
        writes
            .lock()
            .expect("tab appearance writes")
            .push(edit.clone());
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
fn blocked_failing_writer(entered: mpsc::Sender<()>, latch: WriterLatch) -> TabAppearanceWriter {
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
fn standard_width_reveals_the_field_and_commits_clamped_values(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click_and_wait(visual, &setting, WIDTH_STANDARD_ID);
    visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find(STANDARD_WIDTH_INPUT_ID).is_some(),
            "choosing the standard mode must reveal its width field"
        );
        assert_eq!(
            setting.read(cx).config.read(cx).config().tab_width_mode,
            "standard"
        );
        assert_eq!(width_field_text(setting.read(cx), cx), "120");
    });

    click(visual, STANDARD_WIDTH_INPUT_ID);
    replace_field(visual, "180");
    press(visual, "enter");
    wait_until(visual, |cx| !setting.read(cx).is_saving());
    visual.update(|_, cx| {
        assert_eq!(
            setting.read(cx).config.read(cx).config().tab_standard_width,
            180
        );
        assert_eq!(width_field_text(setting.read(cx), cx), "180");
    });

    replace_field(visual, "50");
    press(visual, "enter");
    wait_until(visual, |cx| !setting.read(cx).is_saving());
    visual.update(|_, cx| {
        assert_eq!(
            setting.read(cx).config.read(cx).config().tab_standard_width,
            80,
            "a width below the accepted range is clamped"
        );
        assert_eq!(width_field_text(setting.read(cx), cx), "80");
    });

    replace_field(visual, "abc");
    press(visual, "enter");
    visual.update(|_, cx| {
        assert!(!setting.read(cx).is_saving());
        assert_eq!(
            width_field_text(setting.read(cx), cx),
            "80",
            "a value that is not a number restores the saved width"
        );
    });

    let edits = writes.lock().expect("tab appearance writes");
    assert_eq!(edits.len(), 3);
    assert_eq!(edits[0].tab_width_mode.as_deref(), Some("standard"));
    assert_eq!(edits[1].tab_standard_width, Some(180));
    assert_eq!(edits[2].tab_standard_width, Some(80));
}

#[gpui_kit::test]
fn toggling_the_icon_switch_persists_both_values(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click_and_wait(visual, &setting, ICONS_SHOW_SWITCH_ID);
    visual.update(|_, cx| {
        assert!(!setting.read(cx).config.read(cx).config().tab_icons.enabled);
        assert!(setting.read(cx).error().is_none());
    });

    click_and_wait(visual, &setting, ICONS_SHOW_SWITCH_ID);
    visual.update(|_, cx| {
        assert!(setting.read(cx).config.read(cx).config().tab_icons.enabled);
        assert!(setting.read(cx).can_close());
    });

    let edits = writes.lock().expect("tab appearance writes");
    assert_eq!(edits.len(), 2);
    assert_eq!(edits[0].tab_icons_enabled, Some(false));
    assert_eq!(edits[1].tab_icons_enabled, Some(true));
}

#[gpui_kit::test]
fn a_failed_width_write_shows_its_message_and_a_pending_write_keeps_the_page_open(
    cx: &mut TestAppContext,
) {
    let (entered_tx, entered_rx) = mpsc::channel();
    let latch: WriterLatch = Arc::new((Mutex::new(false), Condvar::new()));
    let release_on_drop = ReleaseOnDrop(Arc::clone(&latch));
    let writer = blocked_failing_writer(entered_tx, Arc::clone(&latch));
    let (_runtime, setting) = editor(cx, standard_config(), writer);
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click(visual, STANDARD_WIDTH_INPUT_ID);
    replace_field(visual, "180");
    press(visual, "enter");
    entered_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the writer entered its blocking section");
    visual.update(|_, cx| {
        assert!(setting.read(cx).is_saving());
        assert!(!setting.read(cx).can_close());
        assert!(!setting.update(cx, |setting, cx| setting.close_page(cx)));
        assert!(setting.read(cx).open);
    });

    release(&latch);
    wait_until(visual, |cx| !setting.read(cx).is_saving());
    visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(ERROR_ID).is_some());
    });
    visual.update(|_, cx| {
        assert_eq!(setting.read(cx).error(), Some("disk is full"));
        assert_eq!(
            setting.read(cx).config.read(cx).config().tab_standard_width,
            AppConfig::default().tab_standard_width
        );
        assert_eq!(
            width_field_text(setting.read(cx), cx),
            "120",
            "a failed write puts the saved width back in the field"
        );
        assert!(setting.read(cx).can_close());
        assert!(setting.update(cx, |setting, cx| setting.close_page(cx)));
        assert!(!setting.read(cx).open);
    });

    drop(release_on_drop);
}

#[gpui_kit::test]
fn search_titles_focus_their_control_and_an_unknown_title_is_refused(cx: &mut TestAppContext) {
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_writer(Arc::new(Mutex::new(Vec::new()))),
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    // Adaptive mode has no width field, so its result lands on the mode choice.
    visual.update(|window, cx| {
        setting.update(cx, |setting, cx| {
            let title = setting.text(cx, keys::tab_appearance::TAB_STANDARD_WIDTH);
            assert!(setting.focus_search_result(&title, window, cx));
            assert_eq!(window.focused(cx), Some(setting.width_mode_focus.clone()));
        });
    });

    click_and_wait(visual, &setting, WIDTH_STANDARD_ID);
    visual.update(|window, cx| {
        setting.update(cx, |setting, cx| {
            for key in [
                keys::tab_appearance::TAB_WIDTH,
                keys::tab_appearance::TAB_WIDTH_MODE,
                keys::tab_appearance::TAB_ICONS_TITLE,
                keys::tab_appearance::TAB_ICONS_SHOW,
            ] {
                let title = setting.text(cx, key);
                assert!(
                    setting.focus_search_result(&title, window, cx),
                    "{} must focus its control",
                    key.as_str()
                );
            }
            let title = setting.text(cx, keys::tab_appearance::TAB_STANDARD_WIDTH);
            assert!(setting.focus_search_result(&title, window, cx));
            let field = setting
                .width_input
                .as_ref()
                .expect("the width field exists");
            assert_eq!(
                window.focused(cx),
                Some(field.read(cx).presentation().focus_handle().clone()),
                "the standard width result focuses the field it names"
            );
            assert!(!setting.focus_search_result("no such setting", window, cx));
        });
    });
}

#[gpui_kit::test]
fn a_new_palette_repaints_the_page_without_touching_the_saved_values(cx: &mut TestAppContext) {
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_writer(Arc::new(Mutex::new(Vec::new()))),
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    visual.update(|_, cx| {
        setting.update(cx, |setting, cx| setting.set_theme(LIGHT, cx));
    });
    visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(WIDTH_SECTION_ID).is_some());
        assert!(window.try_find(ICONS_SECTION_ID).is_some());
        assert_eq!(
            setting.read(cx).config.read(cx).config().tab_width_mode,
            "adaptive"
        );
        assert!(setting.read(cx).can_close());
    });
}
