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
use tterm_core::config::titlebar_buttons::{
    TitleBarButtonEntry, TitleBarButtonId, TitleBarButtonZone, buttons_in_zone,
    default_titlebar_buttons, set_titlebar_button_zone, toggle_titlebar_button,
};
use tterm_core::i18n::language::Language;
use tterm_ui::tokens::palette::{DARK, LIGHT};

use super::toolbar_buttons::{
    TITLEBAR_BUTTONS_RESET_ID, TITLEBAR_BUTTONS_SECTION_ID, titlebar_button_checkbox_id,
    titlebar_button_down_id, titlebar_button_row_id, titlebar_button_up_id,
    titlebar_button_zone_id, titlebar_zone_id,
};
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
    // The three groups stack taller than the default test window, and a click
    // must land inside the viewport rather than on a clipped row.
    visual.simulate_resize(gpui_kit::size(gpui_kit::px(1200.0), gpui_kit::px(4200.0)));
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

/// Clicks the control a generated id names, such as one shell's picker.
fn click_generated(visual: &mut VisualTestContext, id: &str) {
    let id = id.to_string();
    visual.update(|window, cx| window.click(id, cx));
}

fn render(visual: &mut VisualTestContext) {
    visual.update(|window, cx| window.render_frame(cx));
}

/// Whether the element a generated id names is on screen.
fn shown(visual: &mut VisualTestContext, id: &str) -> bool {
    visual.update(|window, cx| {
        window.render_frame(cx);
        window.try_find(id.to_string()).is_some()
    })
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

/// Clicks a control with a generated id and waits for its write to report back.
fn click_generated_and_wait(
    visual: &mut VisualTestContext,
    setting: &Entity<TabAppearanceSetting>,
    id: &str,
) {
    click_generated(visual, id);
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
fn toggling_the_hover_tooltip_switch_persists_both_values(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    render(visual);
    assert!(
        shown(visual, TOOLTIP_SWITCH_ID),
        "the hover tooltip switch is on the page"
    );
    assert!(
        shown(visual, TOOLTIP_SECTION_ID),
        "the hover tooltip group is on the page"
    );

    click_and_wait(visual, &setting, TOOLTIP_SWITCH_ID);
    visual.update(|_, cx| {
        assert!(
            setting.read(cx).config.read(cx).config().tab_hover_tooltip,
            "the shown tooltip reaches the snapshot"
        );
        assert!(setting.read(cx).error().is_none());
    });

    click_and_wait(visual, &setting, TOOLTIP_SWITCH_ID);
    visual.update(|_, cx| {
        assert!(
            !setting.read(cx).config.read(cx).config().tab_hover_tooltip,
            "the hidden tooltip reaches the snapshot"
        );
        assert!(setting.read(cx).can_close());
    });

    let edits = writes.lock().expect("tab appearance writes");
    assert_eq!(edits.len(), 2);
    assert_eq!(edits[0].tab_hover_tooltip, Some(true));
    assert_eq!(edits[1].tab_hover_tooltip, Some(false));
}

#[gpui_kit::test]
fn toggling_the_active_indicator_switch_persists_both_values(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    render(visual);
    assert!(
        shown(visual, ACTIVE_INDICATOR_SWITCH_ID),
        "the active indicator switch is on the page"
    );
    assert!(
        shown(visual, STYLE_SECTION_ID),
        "the tab style group is on the page"
    );
    assert!(
        shown(visual, STYLE_CARDS_ID) && shown(visual, STYLE_FLOATING_ID),
        "both tab style choices are on the page"
    );

    click_and_wait(visual, &setting, STYLE_FLOATING_ID);
    visual.update(|_, cx| {
        assert_eq!(
            setting.read(cx).config.read(cx).config().tab_style,
            "floating"
        );
    });
    click_and_wait(visual, &setting, STYLE_CARDS_ID);
    visual.update(|_, cx| {
        assert_eq!(setting.read(cx).config.read(cx).config().tab_style, "cards");
    });

    click_and_wait(visual, &setting, ACTIVE_INDICATOR_SWITCH_ID);
    visual.update(|_, cx| {
        assert!(
            !setting
                .read(cx)
                .config
                .read(cx)
                .config()
                .tab_active_indicator,
            "the hidden indicator reaches the snapshot"
        );
        assert!(setting.read(cx).error().is_none());
    });

    click_and_wait(visual, &setting, ACTIVE_INDICATOR_SWITCH_ID);
    visual.update(|_, cx| {
        assert!(
            setting
                .read(cx)
                .config
                .read(cx)
                .config()
                .tab_active_indicator,
            "the shown indicator reaches the snapshot"
        );
        assert!(setting.read(cx).can_close());
    });

    let edits = writes.lock().expect("tab appearance writes");
    assert_eq!(edits.len(), 4);
    assert_eq!(edits[0].tab_style.as_deref(), Some("floating"));
    assert_eq!(edits[1].tab_style.as_deref(), Some("cards"));
    assert_eq!(edits[2].tab_active_indicator, Some(false));
    assert_eq!(edits[3].tab_active_indicator, Some(true));
}

#[gpui_kit::test]
fn a_failed_hover_tooltip_write_shows_its_message_and_keeps_the_saved_choice(
    cx: &mut TestAppContext,
) {
    let (entered_tx, entered_rx) = mpsc::channel();
    let latch: WriterLatch = Arc::new((Mutex::new(false), Condvar::new()));
    let release_on_drop = ReleaseOnDrop(Arc::clone(&latch));
    let writer = blocked_failing_writer(entered_tx, Arc::clone(&latch));
    let (_runtime, setting) = editor(cx, english_config(), writer);
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click(visual, TOOLTIP_SWITCH_ID);
    entered_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the writer entered its blocking section");
    visual.update(|_, cx| {
        assert!(setting.read(cx).is_saving());
        assert!(!setting.read(cx).can_close());
    });

    release(&latch);
    wait_until(visual, |cx| !setting.read(cx).is_saving());
    visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(ERROR_ID).is_some());
    });
    visual.update(|_, cx| {
        assert_eq!(setting.read(cx).error(), Some("disk is full"));
        assert!(
            !setting.read(cx).config.read(cx).config().tab_hover_tooltip,
            "a failed write leaves the saved tooltip choice alone"
        );
        assert!(setting.read(cx).can_close());
    });

    drop(release_on_drop);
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

#[gpui_kit::test]
fn the_agent_logo_switch_persists_and_hides_while_icons_are_off(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    assert!(
        shown(visual, ICONS_SHELLS_LIST_ID),
        "the shell list belongs to the icons group"
    );

    click_and_wait(visual, &setting, ICONS_AGENTS_SWITCH_ID);
    visual.update(|_, cx| {
        assert!(
            !setting.read(cx).config.read(cx).config().tab_icons.agents,
            "the agent logo switch hides the agents' logos"
        );
        assert!(setting.read(cx).error().is_none());
    });

    click_and_wait(visual, &setting, ICONS_SHOW_SWITCH_ID);
    visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(!setting.read(cx).config.read(cx).config().tab_icons.enabled);
        assert!(
            window.try_find(ICONS_AGENTS_SWITCH_ID).is_none(),
            "the agent logo switch belongs to the icons group, so it hides with it"
        );
        assert!(
            window.try_find(ICONS_SHELLS_LIST_ID).is_none(),
            "the shell list hides with the switch that turns icons off"
        );
    });

    let edits = writes.lock().expect("tab appearance writes");
    assert_eq!(edits.len(), 2);
    assert_eq!(edits[0].tab_icons_agents, Some(false));
    assert_eq!(edits[1].tab_icons_enabled, Some(false));
}

#[gpui_kit::test]
fn a_shell_picker_saves_its_choice_and_resets_it(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    let shells = visual.update(|_, cx| setting.read(cx).shell_keys(cx));
    assert!(
        shells.len() >= 2,
        "the platform lists at least two shells, found {:?}",
        shells
    );
    let first = shells[0].clone();
    let second = shells[1].clone();
    let first_picker = format!("{SHELL_PICKER_PREFIX}{first}");

    click_generated(visual, &format!("{ICONS_SHELL_EDIT_PREFIX}{first}"));
    render(visual);
    visual.update(|_, cx| {
        assert_eq!(setting.read(cx).editing_shell(), Some(first.as_str()));
    });
    assert!(
        shown(visual, &format!("{first_picker}-icon-server")),
        "the open shell shows its picker in place"
    );

    // The reference page keeps one editing state, so opening another shell
    // closes the first.
    click_generated(visual, &format!("{ICONS_SHELL_EDIT_PREFIX}{second}"));
    render(visual);
    visual.update(|_, cx| {
        assert_eq!(setting.read(cx).editing_shell(), Some(second.as_str()));
    });
    assert!(!shown(visual, &format!("{first_picker}-icon-server")));

    let second_picker = format!("{SHELL_PICKER_PREFIX}{second}");
    click_generated_and_wait(visual, &setting, &format!("{second_picker}-icon-server"));
    visual.update(|_, cx| {
        let saved = setting
            .read(cx)
            .config
            .read(cx)
            .config()
            .tab_icons
            .shells
            .get(&second)
            .cloned();
        assert_eq!(
            saved.and_then(|style| style.icon),
            Some("server".to_string()),
            "picking an icon saves that shell's choice"
        );
    });

    render(visual);
    click_generated_and_wait(visual, &setting, &format!("{second_picker}-reset"));
    visual.update(|_, cx| {
        assert!(
            !setting
                .read(cx)
                .config
                .read(cx)
                .config()
                .tab_icons
                .shells
                .contains_key(&second),
            "resetting drops the shell's choice"
        );
    });

    let edits = writes.lock().expect("tab appearance writes");
    assert_eq!(edits.len(), 2);
    let picked = edits[0]
        .tab_icons_shells
        .as_ref()
        .and_then(|shells| shells.get(&second).cloned().flatten());
    assert_eq!(
        picked.and_then(|style| style.icon),
        Some("server".to_string())
    );
    let reset = edits[1]
        .tab_icons_shells
        .as_ref()
        .and_then(|shells| shells.get(&second).cloned());
    assert_eq!(reset, Some(None));
}

#[gpui_kit::test]
fn the_agent_styles_and_colours_persist(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click_and_wait(visual, &setting, "settings-agent-working-dots");
    visual.update(|_, cx| {
        assert_eq!(
            setting
                .read(cx)
                .config
                .read(cx)
                .config()
                .tab_agent_indicator
                .working,
            "dots"
        );
    });

    // The crab keeps its own colours, so its colour row goes away.
    click_and_wait(visual, &setting, "settings-agent-working-crab");
    assert!(
        !shown(visual, &format!("{AGENT_WORKING_COLOR_ID}-custom")),
        "the working crab has no colour to pick"
    );
    assert!(
        shown(visual, &format!("{AGENT_WAITING_COLOR_ID}-custom")),
        "the waiting row keeps its colour row"
    );

    click_and_wait(visual, &setting, "settings-agent-waiting-crab");
    assert!(!shown(visual, &format!("{AGENT_WAITING_COLOR_ID}-custom")));

    click_and_wait(visual, &setting, "settings-agent-waiting-still");
    assert!(shown(visual, &format!("{AGENT_WAITING_COLOR_ID}-custom")));

    let replay = visual.update(|_, cx| setting.read(cx).waiting_replay());
    click_generated_and_wait(
        visual,
        &setting,
        &format!("{AGENT_WAITING_COLOR_ID}-#3b9ae1"),
    );
    visual.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(
            setting
                .read(cx)
                .config
                .read(cx)
                .config()
                .tab_agent_indicator
                .waiting_color,
            "#3b9ae1"
        );
        assert_eq!(setting.read(cx).waiting_row_value(cx), "#3b9ae1");
        assert!(
            setting.read(cx).waiting_replay() > replay,
            "a new waiting colour replays the waiting mark"
        );
    });

    let edits = writes.lock().expect("tab appearance writes");
    assert_eq!(edits.len(), 5);
    let saved = |index: usize| {
        edits[index]
            .tab_agent_indicator
            .clone()
            .expect("the edit holds the indicator")
    };
    assert_eq!(saved(0).working, "dots");
    assert_eq!(saved(1).working, "crab");
    assert_eq!(saved(2).waiting, "crab");
    assert_eq!(saved(3).waiting, "still");
    assert_eq!(saved(4).waiting_color, "#3b9ae1");
}

#[gpui_kit::test]
fn search_results_focus_the_hover_tooltip_switch(cx: &mut TestAppContext) {
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_writer(Arc::new(Mutex::new(Vec::new()))),
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    render(visual);

    visual.update(|window, cx| {
        setting.update(cx, |setting, cx| {
            for key in [
                keys::tab_appearance::TAB_HOVER_TOOLTIP,
                keys::tab_appearance::TAB_HOVER_TOOLTIP_SHOW,
            ] {
                let title = setting.text(cx, key);
                assert!(
                    setting.focus_search_result(&title, window, cx),
                    "{} must focus the tooltip switch",
                    key.as_str()
                );
                assert_eq!(
                    window.focused(cx),
                    Some(setting.tooltip_show_focus.clone()),
                    "{} must focus the switch it names",
                    key.as_str()
                );
            }
        });
    });
}

#[gpui_kit::test]
fn search_results_focus_the_active_indicator_switch(cx: &mut TestAppContext) {
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_writer(Arc::new(Mutex::new(Vec::new()))),
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    render(visual);

    visual.update(|window, cx| {
        setting.update(cx, |setting, cx| {
            for (key, expected) in [
                (
                    keys::tab_appearance::TAB_STYLE,
                    setting.tab_style_focus.clone(),
                ),
                (
                    keys::tab_appearance::TAB_STYLE_MODE,
                    setting.tab_style_focus.clone(),
                ),
                (
                    keys::tab_appearance::TAB_ACTIVE_INDICATOR_SHOW,
                    setting.active_indicator_show_focus.clone(),
                ),
            ] {
                let title = setting.text(cx, key);
                assert!(
                    setting.focus_search_result(&title, window, cx),
                    "{} must focus its tab style control",
                    key.as_str()
                );
                assert_eq!(
                    window.focused(cx),
                    Some(expected),
                    "{} must focus the control it names",
                    key.as_str()
                );
            }
        });
    });
}

#[gpui_kit::test]
fn search_results_focus_the_icon_and_badge_controls(cx: &mut TestAppContext) {
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_writer(Arc::new(Mutex::new(Vec::new()))),
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    render(visual);

    visual.update(|window, cx| {
        setting.update(cx, |setting, cx| {
            let cases: [(TranslationKey, FocusHandle); 5] = [
                (
                    keys::tab_appearance::TAB_ICONS_AGENTS,
                    setting.icons_agents_focus.clone(),
                ),
                (
                    keys::tab_appearance::TAB_ICONS_BY_SHELL,
                    setting.icons_shells_focus.clone(),
                ),
                (
                    keys::tab_appearance::AGENT_INDICATOR_TITLE,
                    setting.agent_working_focus.clone(),
                ),
                (
                    keys::tab_appearance::AGENT_INDICATOR_WORKING,
                    setting.agent_working_focus.clone(),
                ),
                (
                    keys::tab_appearance::AGENT_INDICATOR_WAITING,
                    setting.agent_waiting_focus.clone(),
                ),
            ];
            for (key, expected) in cases {
                let title = setting.text(cx, key);
                assert!(
                    setting.focus_search_result(&title, window, cx),
                    "{} must focus a control",
                    key.as_str()
                );
                assert_eq!(
                    window.focused(cx),
                    Some(expected),
                    "{} must focus its own control",
                    key.as_str()
                );
            }
        });
    });
}

fn saved_titlebar_buttons(setting: &TabAppearanceSetting, cx: &App) -> Vec<TitleBarButtonEntry> {
    setting.config.read(cx).config().titlebar_buttons.clone()
}

fn titlebar_entry(entries: &[TitleBarButtonEntry], id: TitleBarButtonId) -> &TitleBarButtonEntry {
    entries
        .iter()
        .find(|entry| TitleBarButtonId::parse(&entry.id) == Some(id))
        .expect("the title bar button entry exists")
}

fn titlebar_zone_order(
    entries: &[TitleBarButtonEntry],
    zone: TitleBarButtonZone,
) -> Vec<TitleBarButtonId> {
    buttons_in_zone(entries, zone)
        .into_iter()
        .filter_map(|entry| TitleBarButtonId::parse(&entry.id))
        .collect()
}

fn titlebar_bounds(visual: &mut VisualTestContext, id: &str) -> gpui_kit::Bounds<gpui_kit::Pixels> {
    let selector: &'static str = Box::leak(id.to_string().into_boxed_str());
    render(visual);
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{id} should be laid out"))
}

fn drag_titlebar(
    visual: &mut VisualTestContext,
    from: gpui_kit::Point<gpui_kit::Pixels>,
    to: gpui_kit::Point<gpui_kit::Pixels>,
) {
    visual.update(|window, cx| window.drag(from, to, cx));
    render(visual);
}

#[gpui_kit::test]
fn titlebar_buttons_section_toggles_visibility_and_persists(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    render(visual);
    assert!(
        shown(visual, TITLEBAR_BUTTONS_SECTION_ID),
        "the title bar buttons group is on the page"
    );

    let command_library = titlebar_button_checkbox_id(TitleBarButtonId::CommandLibrary);
    click_generated_and_wait(visual, &setting, &command_library);
    visual.update(|_, cx| {
        let entries = saved_titlebar_buttons(setting.read(cx), cx);
        assert!(
            !titlebar_entry(&entries, TitleBarButtonId::CommandLibrary).visible,
            "unchecking Command library hides it"
        );
        assert!(setting.read(cx).error().is_none());
    });

    let log_library = titlebar_button_checkbox_id(TitleBarButtonId::LogLibrary);
    click_generated_and_wait(visual, &setting, &log_library);
    visual.update(|_, cx| {
        let entries = saved_titlebar_buttons(setting.read(cx), cx);
        assert!(
            !titlebar_entry(&entries, TitleBarButtonId::LogLibrary).visible,
            "unchecking Log library hides it"
        );
        assert!(setting.read(cx).can_close());
    });

    let edits = writes.lock().expect("tab appearance writes");
    assert_eq!(edits.len(), 2);
    let first = edits[0]
        .titlebar_buttons
        .clone()
        .expect("the first edit holds the buttons");
    assert!(!titlebar_entry(&first, TitleBarButtonId::CommandLibrary).visible);
    let second = edits[1]
        .titlebar_buttons
        .clone()
        .expect("the second edit holds the buttons");
    assert!(!titlebar_entry(&second, TitleBarButtonId::LogLibrary).visible);
}

#[gpui_kit::test]
fn settings_button_checkbox_is_locked_visible(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    render(visual);

    let settings = titlebar_button_checkbox_id(TitleBarButtonId::Settings);
    click_generated(visual, &settings);
    render(visual);
    visual.update(|_, cx| {
        assert!(!setting.read(cx).is_saving());
        let entries = saved_titlebar_buttons(setting.read(cx), cx);
        assert!(
            titlebar_entry(&entries, TitleBarButtonId::Settings).visible,
            "Settings can never be hidden"
        );
    });
    assert!(
        writes.lock().expect("tab appearance writes").is_empty(),
        "the locked Settings checkbox writes nothing"
    );
}

#[gpui_kit::test]
fn moving_a_button_between_zones_persists_and_updates_zone_order(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    render(visual);

    let command_library = TitleBarButtonId::CommandLibrary;
    let zone = titlebar_button_zone_id(command_library);
    click_generated_and_wait(visual, &setting, &zone);
    visual.update(|_, cx| {
        let entries = saved_titlebar_buttons(setting.read(cx), cx);
        assert_eq!(
            titlebar_entry(&entries, command_library).zone,
            TitleBarButtonZone::Right
        );
        let right = titlebar_zone_order(&entries, TitleBarButtonZone::Right);
        assert_eq!(right.last(), Some(&command_library));
        let after_tabs = titlebar_zone_order(&entries, TitleBarButtonZone::AfterTabs);
        assert!(!after_tabs.contains(&command_library));
    });

    click_generated_and_wait(visual, &setting, &zone);
    visual.update(|_, cx| {
        let entries = saved_titlebar_buttons(setting.read(cx), cx);
        assert_eq!(
            titlebar_entry(&entries, command_library).zone,
            TitleBarButtonZone::AfterTabs
        );
        assert_eq!(
            titlebar_zone_order(&entries, TitleBarButtonZone::AfterTabs).last(),
            Some(&command_library),
            "a button moved back lands at the end of its new zone"
        );
    });

    let edits = writes.lock().expect("tab appearance writes");
    assert_eq!(edits.len(), 2);
    assert_eq!(
        titlebar_entry(
            edits[0].titlebar_buttons.as_ref().expect("buttons saved"),
            command_library
        )
        .zone,
        TitleBarButtonZone::Right
    );
    assert_eq!(
        titlebar_entry(
            edits[1].titlebar_buttons.as_ref().expect("buttons saved"),
            command_library
        )
        .zone,
        TitleBarButtonZone::AfterTabs
    );
}

#[gpui_kit::test]
fn moving_buttons_up_and_down_reorders_within_the_zone_and_respects_edges(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    render(visual);

    let broadcast = TitleBarButtonId::Broadcast;
    let broadcast_up = titlebar_button_up_id(broadcast);
    click_generated_and_wait(visual, &setting, &broadcast_up);
    visual.update(|_, cx| {
        let entries = saved_titlebar_buttons(setting.read(cx), cx);
        let order = titlebar_zone_order(&entries, TitleBarButtonZone::AfterTabs);
        assert_eq!(
            &order[..5],
            &[
                TitleBarButtonId::SavedConnections,
                TitleBarButtonId::CommandLibrary,
                TitleBarButtonId::Tunnels,
                TitleBarButtonId::Broadcast,
                TitleBarButtonId::Transfers,
            ]
        );
    });
    click_generated_and_wait(visual, &setting, &broadcast_up);
    visual.update(|_, cx| {
        let entries = saved_titlebar_buttons(setting.read(cx), cx);
        let order = titlebar_zone_order(&entries, TitleBarButtonZone::AfterTabs);
        assert_eq!(
            &order[..5],
            &[
                TitleBarButtonId::SavedConnections,
                TitleBarButtonId::CommandLibrary,
                TitleBarButtonId::Broadcast,
                TitleBarButtonId::Tunnels,
                TitleBarButtonId::Transfers,
            ]
        );
    });

    // The first item cannot move up and the last cannot move down.
    let first_up = titlebar_button_up_id(TitleBarButtonId::SavedConnections);
    click_generated(visual, &first_up);
    render(visual);
    visual.update(|_, cx| assert!(!setting.read(cx).is_saving()));
    let last_down = titlebar_button_down_id(TitleBarButtonId::ReopenClosedTab);
    click_generated(visual, &last_down);
    render(visual);
    visual.update(|_, cx| {
        assert!(!setting.read(cx).is_saving());
        let entries = saved_titlebar_buttons(setting.read(cx), cx);
        let order = titlebar_zone_order(&entries, TitleBarButtonZone::AfterTabs);
        assert_eq!(
            &order[..5],
            &[
                TitleBarButtonId::SavedConnections,
                TitleBarButtonId::CommandLibrary,
                TitleBarButtonId::Broadcast,
                TitleBarButtonId::Tunnels,
                TitleBarButtonId::Transfers,
            ],
            "edge controls leave the order alone"
        );
        assert_eq!(order.last(), Some(&TitleBarButtonId::ReopenClosedTab));
    });

    let first_down = titlebar_button_down_id(TitleBarButtonId::SavedConnections);
    click_generated_and_wait(visual, &setting, &first_down);
    visual.update(|_, cx| {
        let entries = saved_titlebar_buttons(setting.read(cx), cx);
        let order = titlebar_zone_order(&entries, TitleBarButtonZone::AfterTabs);
        assert_eq!(
            &order[..5],
            &[
                TitleBarButtonId::CommandLibrary,
                TitleBarButtonId::SavedConnections,
                TitleBarButtonId::Broadcast,
                TitleBarButtonId::Tunnels,
                TitleBarButtonId::Transfers,
            ]
        );
    });

    let edits = writes.lock().expect("tab appearance writes");
    assert_eq!(edits.len(), 3, "the edge clicks write nothing");
}

#[gpui_kit::test]
fn restore_defaults_resets_the_customized_titlebar_layout(cx: &mut TestAppContext) {
    let defaults = default_titlebar_buttons();
    let hidden = toggle_titlebar_button(&defaults, TitleBarButtonId::CommandLibrary);
    let custom = set_titlebar_button_zone(
        &hidden,
        TitleBarButtonId::CollapsedTabs,
        TitleBarButtonZone::AfterTabs,
    );
    let config = AppConfig {
        language: "en".to_string(),
        titlebar_buttons: custom,
        ..AppConfig::default()
    };
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(cx, config, recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    render(visual);
    click_and_wait(visual, &setting, TITLEBAR_BUTTONS_RESET_ID);
    visual.update(|_, cx| {
        assert_eq!(
            saved_titlebar_buttons(setting.read(cx), cx),
            default_titlebar_buttons(),
            "Restore defaults brings back the starting layout"
        );
    });

    {
        let edits = writes.lock().expect("tab appearance writes");
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].titlebar_buttons, Some(default_titlebar_buttons()));
    }

    // Once the layout is the default the reset control is disabled and inert.
    click(visual, TITLEBAR_BUTTONS_RESET_ID);
    render(visual);
    visual.update(|_, cx| assert!(!setting.read(cx).is_saving()));
    assert_eq!(writes.lock().expect("tab appearance writes").len(), 1);
}

#[gpui_kit::test]
fn search_results_focus_the_titlebar_buttons_group(cx: &mut TestAppContext) {
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_writer(Arc::new(Mutex::new(Vec::new()))),
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    render(visual);

    visual.update(|window, cx| {
        setting.update(cx, |setting, cx| {
            let title = setting.text(cx, keys::tab_appearance::TITLEBAR_BUTTONS);
            assert!(setting.focus_search_result(&title, window, cx));
            assert_eq!(
                window.focused(cx),
                Some(setting.titlebar_buttons_focus.clone())
            );
        });
    });
}

#[gpui_kit::test]
fn dragging_a_titlebar_button_onto_a_row_in_its_zone_reorders_and_persists(
    cx: &mut TestAppContext,
) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    render(visual);

    let saved = titlebar_button_row_id(TitleBarButtonId::SavedConnections);
    let tunnels = titlebar_button_row_id(TitleBarButtonId::Tunnels);
    let from = titlebar_bounds(visual, &saved).center();
    let to = titlebar_bounds(visual, &tunnels).center();
    drag_titlebar(visual, from, to);
    wait_until(visual, |cx| !setting.read(cx).is_saving());

    let expected = [
        TitleBarButtonId::CommandLibrary,
        TitleBarButtonId::Tunnels,
        TitleBarButtonId::SavedConnections,
        TitleBarButtonId::Transfers,
    ];
    visual.update(|_, cx| {
        let entries = saved_titlebar_buttons(setting.read(cx), cx);
        assert_eq!(
            &titlebar_zone_order(&entries, TitleBarButtonZone::AfterTabs)[..4],
            &expected
        );
    });

    let edits = writes.lock().expect("tab appearance writes");
    assert_eq!(edits.len(), 1);
    let saved_edit = edits[0].titlebar_buttons.as_ref().expect("buttons saved");
    assert_eq!(
        &titlebar_zone_order(saved_edit, TitleBarButtonZone::AfterTabs)[..4],
        &expected
    );
}

#[gpui_kit::test]
fn dragging_a_titlebar_button_onto_a_row_in_the_other_zone_moves_it_before_the_target(
    cx: &mut TestAppContext,
) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    render(visual);

    let command_library = TitleBarButtonId::CommandLibrary;
    let updates = TitleBarButtonId::Updates;
    let from = titlebar_bounds(visual, &titlebar_button_row_id(command_library)).center();
    let to = titlebar_bounds(visual, &titlebar_button_row_id(updates)).center();
    drag_titlebar(visual, from, to);
    wait_until(visual, |cx| !setting.read(cx).is_saving());

    visual.update(|_, cx| {
        let entries = saved_titlebar_buttons(setting.read(cx), cx);
        assert_eq!(
            titlebar_entry(&entries, command_library).zone,
            TitleBarButtonZone::Right
        );
        assert_eq!(
            titlebar_zone_order(&entries, TitleBarButtonZone::Right),
            vec![
                TitleBarButtonId::CollapsedTabs,
                TitleBarButtonId::TabPicker,
                command_library,
                updates,
                TitleBarButtonId::Settings,
            ]
        );
        assert!(
            !titlebar_zone_order(&entries, TitleBarButtonZone::AfterTabs)
                .contains(&command_library)
        );
    });

    let edits = writes.lock().expect("tab appearance writes");
    assert_eq!(edits.len(), 1);
    let saved_edit = edits[0].titlebar_buttons.as_ref().expect("buttons saved");
    assert_eq!(
        titlebar_zone_order(saved_edit, TitleBarButtonZone::Right),
        vec![
            TitleBarButtonId::CollapsedTabs,
            TitleBarButtonId::TabPicker,
            command_library,
            updates,
            TitleBarButtonId::Settings,
        ]
    );
}

#[gpui_kit::test]
fn dragging_a_titlebar_button_onto_the_other_zone_container_appends_to_it(cx: &mut TestAppContext) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    render(visual);

    let command_library = TitleBarButtonId::CommandLibrary;
    let from = titlebar_bounds(visual, &titlebar_button_row_id(command_library)).center();
    let zone_bounds = titlebar_bounds(visual, titlebar_zone_id(TitleBarButtonZone::Right));
    let to = gpui_kit::point(
        zone_bounds.origin.x + gpui_kit::px(24.0),
        zone_bounds.origin.y + gpui_kit::px(8.0),
    );
    drag_titlebar(visual, from, to);
    wait_until(visual, |cx| !setting.read(cx).is_saving());

    let expected = vec![
        TitleBarButtonId::CollapsedTabs,
        TitleBarButtonId::TabPicker,
        TitleBarButtonId::Updates,
        TitleBarButtonId::Settings,
        command_library,
    ];
    visual.update(|_, cx| {
        let entries = saved_titlebar_buttons(setting.read(cx), cx);
        assert_eq!(
            titlebar_entry(&entries, command_library).zone,
            TitleBarButtonZone::Right
        );
        assert_eq!(
            titlebar_zone_order(&entries, TitleBarButtonZone::Right),
            expected
        );
        assert!(
            !titlebar_zone_order(&entries, TitleBarButtonZone::AfterTabs)
                .contains(&command_library)
        );
    });

    let edits = writes.lock().expect("tab appearance writes");
    assert_eq!(edits.len(), 1);
    let saved_edit = edits[0].titlebar_buttons.as_ref().expect("buttons saved");
    assert_eq!(
        titlebar_zone_order(saved_edit, TitleBarButtonZone::Right),
        expected
    );
}
