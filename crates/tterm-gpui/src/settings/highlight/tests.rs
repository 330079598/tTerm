//! Headless tests for the Highlighting page's edits and dialogs.
//!
//! Each test drives the real section inside a `base::Root`, clicks a control
//! and waits for the injected writer to answer, because the page's only write
//! path is the shared [`ConfigState`] save.

use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{IntoElement, Render, TestAppContext, VisualTestContext, div, px, size};
use tterm_core::config::AppConfig;
use tterm_core::config::keyword_highlight::KeywordHighlightConfig as Persisted;
use tterm_core::i18n::language::Language;
use tterm_core::keyword_highlight::{BUILTIN_HIGHLIGHT_SET_ID, highlight_sets};
use tterm_terminal::keyword_highlight::{HighlightRule, builtin_highlight_set};
use tterm_terminal::palette::{Rgba, TerminalPalette};
use tterm_ui::tokens::palette::{DARK, LIGHT};

use super::color_picker::{HIGHLIGHT_BG_NONE_ID, HIGHLIGHT_FG_CUSTOM_INPUT_ID, swatch_id};
use super::custom_picker::{custom_area_id, custom_cancel_id, custom_done_id, custom_toggle_id};
use super::dialogs::{
    HIGHLIGHT_DIALOG_ACCEPT_ID, HIGHLIGHT_DIALOG_CANCEL_ID, HIGHLIGHT_DIALOG_INPUT_ID,
};
use super::preview::{
    HIGHLIGHT_PREVIEW_ID, HIGHLIGHT_PREVIEW_SAMPLE_ID, HIGHLIGHT_PREVIEW_SECTION_ID,
};
use super::rule_editor::{
    HIGHLIGHT_CASE_SENSITIVE_ID, HIGHLIGHT_KIND_KEYWORD_ID, HIGHLIGHT_KIND_REGEX_ID,
    HIGHLIGHT_PATTERN_ERROR_ID, HIGHLIGHT_PATTERN_INPUT_ID, HIGHLIGHT_WHOLE_WORD_ID,
};
use super::rule_list::{
    HIGHLIGHT_NO_RULES_ID, HIGHLIGHT_RULES_ID, rule_delete_id, rule_move_down_id, rule_move_up_id,
    rule_row_id, rule_select_id, rule_toggle_id,
};
use super::*;
use crate::config_state::ConfigState;
use crate::config_state::keyword_highlight::KeywordHighlightWriter;
use crate::locale::Locale;
use tterm_ui::components::hsl_area::hex_of_hsl;

/// A view that renders only the Highlighting page and its dialog layer, so a
/// click finds its selector.
struct Probe {
    setting: Entity<HighlightSetting>,
}

impl Probe {
    fn new(setting: Entity<HighlightSetting>, cx: &mut Context<Self>) -> Self {
        cx.observe(&setting, |_, _, cx| cx.notify()).detach();
        Self { setting }
    }
}

impl Render for Probe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let section = self
            .setting
            .update(cx, |setting, cx| setting.section(window, cx));
        let overlay = self
            .setting
            .update(cx, |setting, cx| setting.overlay(window, cx));
        div()
            .relative()
            .size_full()
            .child(section)
            .children(overlay)
    }
}

type Writes = Arc<Mutex<Vec<Persisted>>>;

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("test runtime")
}

fn english_config() -> AppConfig {
    AppConfig {
        language: "en".to_string(),
        ..AppConfig::default()
    }
}

fn recording_writer(writes: Writes) -> KeywordHighlightWriter {
    Arc::new(move |config| {
        writes
            .lock()
            .expect("highlight writes")
            .push(config.clone());
        Ok(config.clone())
    })
}

fn editor(
    cx: &mut TestAppContext,
    config: AppConfig,
    writer: KeywordHighlightWriter,
) -> (
    tokio::runtime::Runtime,
    Entity<ConfigState>,
    Entity<HighlightSetting>,
) {
    cx.update(gpui_kit::init);
    cx.executor().allow_parking();
    let runtime = runtime();
    let config =
        cx.new(|_| ConfigState::with_keyword_highlight_writer(config, runtime.handle(), writer));
    let locale = cx.new(|_| Locale::new(Language::En));
    let setting = cx.new(|cx| {
        HighlightSetting::new(config.clone(), locale, DARK, TerminalPalette::default(), cx)
    });
    (runtime, config, setting)
}

/// Shows the page in a window tall enough that every section is on screen.
fn show(cx: &mut TestAppContext, setting: Entity<HighlightSetting>) -> &mut VisualTestContext {
    let (_, visual) = cx.add_window_view(|window, cx| {
        let probe = cx.new(|cx| Probe::new(setting.clone(), cx));
        gpui_kit::base::Root::new(probe, window, cx)
    });
    visual.simulate_resize(size(px(1000.0), px(3000.0)));
    visual.update(|window, cx| window.render_frame(cx));
    visual
}

/// Invalidates the window's root view and draws a frame, because a page
/// notification alone does not repaint the `base::Root` wrapper in a headless
/// window.
fn repaint(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        if let Some(Some(root)) = window.root::<gpui_kit::base::Root>() {
            root.update(cx, |_, cx| cx.notify());
        }
        window.render_frame(cx);
    });
}

fn open(visual: &mut VisualTestContext, setting: &Entity<HighlightSetting>) {
    visual.update(|_, cx| {
        setting.update(cx, |setting, cx| setting.open_page(cx));
    });
}

fn click(visual: &mut VisualTestContext, id: impl Into<gpui_kit::ElementId>) {
    repaint(visual);
    visual.update(|window, cx| window.click(id, cx));
}

fn press(visual: &mut VisualTestContext, chord: &str) {
    repaint(visual);
    visual.simulate_keystrokes(chord);
    repaint(visual);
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
    repaint(visual);
}

fn saved(visual: &mut VisualTestContext, config: &Entity<ConfigState>) -> Persisted {
    visual.update(|_, cx| config.read(cx).config().keyword_highlight.clone())
}

fn saving(visual: &mut VisualTestContext, setting: &Entity<HighlightSetting>) -> bool {
    visual.update(|_, cx| {
        let page = setting.read(cx);
        !page.can_close()
    })
}

fn wait_for_idle(visual: &mut VisualTestContext, setting: &Entity<HighlightSetting>) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if !saving(visual, setting) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for the save");
        visual.run_until_parked();
        repaint(visual);
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn click_and_wait(
    visual: &mut VisualTestContext,
    setting: &Entity<HighlightSetting>,
    id: impl Into<gpui_kit::ElementId>,
) {
    click(visual, id);
    wait_for_idle(visual, setting);
}

/// Renders until the dialog layer is or is not in the frame, because the
/// focus trap mounts its content one frame after the dialog opens.
fn wait_for_dialog(visual: &mut VisualTestContext, open: bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        repaint(visual);
        let found =
            visual.update(|window, _| window.try_find(HIGHLIGHT_DIALOG_ACCEPT_ID).is_some());
        if found == open {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the dialog to {}",
            if open { "open" } else { "close" }
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn editing_rules(
    visual: &mut VisualTestContext,
    setting: &Entity<HighlightSetting>,
) -> Vec<HighlightRule> {
    visual.update(|_, cx| setting.read(cx).editing_set(cx).rules)
}

fn editing_rule(
    visual: &mut VisualTestContext,
    setting: &Entity<HighlightSetting>,
    rule_id: &str,
) -> HighlightRule {
    editing_rules(visual, setting)
        .into_iter()
        .find(|rule| rule.id == rule_id)
        .expect("the rule still exists")
}

#[gpui_kit::test]
fn the_page_renders_the_builtin_set_and_saves_the_switches(cx: &mut TestAppContext) {
    let writes: Writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, config, setting) =
        editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    visual.update(|window, cx| {
        window.render_frame(cx);
        window.find(HIGHLIGHT_TOP_SECTION_ID);
        window.find(HIGHLIGHT_SETS_SECTION_ID);
        window.find(HIGHLIGHT_RULES_ID);
        let page = setting.read(cx);
        let set = page.editing_set(cx);
        assert_eq!(set.id, BUILTIN_HIGHLIGHT_SET_ID);
        assert_eq!(set.rules, builtin_highlight_set().rules);
        for rule in &set.rules {
            window.find(rule_row_id(&rule.id));
            window.find(rule_toggle_id(&rule.id));
        }
        assert!(page.is_open());
        assert!(page.can_close());
    });

    click_and_wait(visual, &setting, HIGHLIGHT_ENABLED_SWITCH_ID);
    assert!(!saved(visual, &config).enabled);
    click_and_wait(visual, &setting, HIGHLIGHT_ALT_SCREEN_SWITCH_ID);
    assert!(saved(visual, &config).alternate_screen);
    assert_eq!(writes.lock().expect("highlight writes").len(), 2);

    visual.update(|_, cx| {
        setting.update(cx, |page, cx| page.set_theme(LIGHT, cx));
        let palette = TerminalPalette {
            red: Rgba::rgb(0x11, 0x22, 0x33),
            ..TerminalPalette::default()
        };
        setting.update(cx, |page, cx| page.set_terminal_palette(palette, cx));
    });
    visual.update(|window, cx| window.render_frame(cx));
}

#[gpui_kit::test]
fn a_new_rule_saves_only_a_valid_changed_pattern(cx: &mut TestAppContext) {
    let writes: Writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, config, setting) =
        editor(cx, english_config(), recording_writer(Arc::clone(&writes)));
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click_and_wait(visual, &setting, HIGHLIGHT_ADD_RULE_ID);
    let rule_id = visual.update(|_, cx| {
        setting
            .read(cx)
            .selected_rule_id
            .clone()
            .expect("the new rule is selected")
    });
    let rules = editing_rules(visual, &setting);
    assert_eq!(rules.len(), 7);
    assert_eq!(rules[6].id, rule_id);
    assert_eq!(rules[6].pattern, "");

    click_and_wait(visual, &setting, HIGHLIGHT_KIND_REGEX_ID);
    click(visual, HIGHLIGHT_PATTERN_INPUT_ID);
    replace_field(visual, "[unclosed");
    visual.update(|window, cx| window.render_frame(cx));
    assert_eq!(
        visual.update(|_, cx| setting.read(cx).pattern_error(cx)),
        Some("invalid")
    );
    visual.update(|window, _| window.find(HIGHLIGHT_PATTERN_ERROR_ID));
    let before = writes.lock().expect("highlight writes").len();
    press(visual, "enter");
    wait_for_idle(visual, &setting);
    assert_eq!(
        writes.lock().expect("highlight writes").len(),
        before,
        "an invalid pattern is not saved"
    );
    assert_eq!(editing_rule(visual, &setting, &rule_id).pattern, "");

    replace_field(visual, "denied");
    press(visual, "enter");
    wait_for_idle(visual, &setting);
    assert_eq!(
        saved(visual, &config).sets.expect("sets saved")[0].rules[6].pattern,
        "denied"
    );
    assert_eq!(editing_rule(visual, &setting, &rule_id).pattern, "denied");
}

#[gpui_kit::test]
fn rule_options_and_colors_are_saved(cx: &mut TestAppContext) {
    let (_runtime, config, setting) = editor(
        cx,
        english_config(),
        recording_writer(Arc::new(Mutex::new(Vec::new()))),
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click(visual, rule_select_id("builtin-errors"));
    visual.update(|window, cx| window.render_frame(cx));

    click_and_wait(visual, &setting, HIGHLIGHT_CASE_SENSITIVE_ID);
    let rule = editing_rule(visual, &setting, "builtin-errors");
    assert!(rule.case_sensitive);

    click_and_wait(visual, &setting, HIGHLIGHT_WHOLE_WORD_ID);
    let rule = editing_rule(visual, &setting, "builtin-errors");
    assert!(!rule.whole_word);

    click_and_wait(visual, &setting, HIGHLIGHT_KIND_KEYWORD_ID);
    let rule = editing_rule(visual, &setting, "builtin-errors");
    assert_eq!(rule.kind, "keyword");

    click_and_wait(
        visual,
        &setting,
        swatch_id(HighlightColorField::Foreground, "green"),
    );
    let rule = editing_rule(visual, &setting, "builtin-errors");
    assert_eq!(rule.foreground.as_deref(), Some("green"));

    click(visual, HIGHLIGHT_FG_CUSTOM_INPUT_ID);
    replace_field(visual, "#12AB34");
    press(visual, "enter");
    wait_for_idle(visual, &setting);
    let rule = editing_rule(visual, &setting, "builtin-errors");
    assert_eq!(rule.foreground.as_deref(), Some("#12ab34"));

    click_and_wait(
        visual,
        &setting,
        swatch_id(HighlightColorField::Background, "blue"),
    );
    let rule = editing_rule(visual, &setting, "builtin-errors");
    assert_eq!(rule.background.as_deref(), Some("blue"));
    click_and_wait(visual, &setting, HIGHLIGHT_BG_NONE_ID);
    let rule = editing_rule(visual, &setting, "builtin-errors");
    assert_eq!(rule.background, None);

    let stored = saved(visual, &config);
    let stored_rule = &stored.sets.expect("sets saved")[0].rules[0];
    assert!(stored_rule.case_sensitive);
    assert_eq!(stored_rule.foreground.as_deref(), Some("#12ab34"));
    assert_eq!(stored_rule.background, None);
}

#[gpui_kit::test]
fn rules_move_toggle_and_delete(cx: &mut TestAppContext) {
    let (_runtime, _config, setting) = editor(
        cx,
        english_config(),
        recording_writer(Arc::new(Mutex::new(Vec::new()))),
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click_and_wait(visual, &setting, rule_move_down_id("builtin-errors"));
    let rules = editing_rules(visual, &setting);
    assert_eq!(rules[0].id, "builtin-warnings");
    assert_eq!(rules[1].id, "builtin-errors");

    click_and_wait(visual, &setting, rule_move_up_id("builtin-errors"));
    let rules = editing_rules(visual, &setting);
    assert_eq!(rules[0].id, "builtin-errors");

    click_and_wait(visual, &setting, rule_toggle_id("builtin-errors"));
    assert!(!editing_rule(visual, &setting, "builtin-errors").enabled);

    click_and_wait(visual, &setting, rule_delete_id("builtin-errors"));
    let rules = editing_rules(visual, &setting);
    assert_eq!(rules.len(), 5);
    assert!(!rules.iter().any(|rule| rule.id == "builtin-errors"));
}

#[gpui_kit::test]
fn sets_are_created_copied_renamed_deleted_and_restored(cx: &mut TestAppContext) {
    let (_runtime, _config, setting) = editor(
        cx,
        english_config(),
        recording_writer(Arc::new(Mutex::new(Vec::new()))),
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    // Duplicate the built-in rules into a new set.
    click_and_wait(visual, &setting, HIGHLIGHT_DUPLICATE_SET_ID);
    wait_for_dialog(visual, true);
    click(visual, HIGHLIGHT_DIALOG_INPUT_ID);
    replace_field(visual, "Ops");
    click_and_wait(visual, &setting, HIGHLIGHT_DIALOG_ACCEPT_ID);
    let page =
        |visual: &mut VisualTestContext| visual.update(|_, cx| setting.read(cx).editing_set(cx));
    let set = page(visual);
    assert_eq!(set.name, "Ops");
    assert_ne!(set.id, BUILTIN_HIGHLIGHT_SET_ID);
    assert_eq!(set.rules.len(), 6);

    // Rename it.
    click_and_wait(visual, &setting, HIGHLIGHT_RENAME_SET_ID);
    click(visual, HIGHLIGHT_DIALOG_INPUT_ID);
    replace_field(visual, "Network");
    click_and_wait(visual, &setting, HIGHLIGHT_DIALOG_ACCEPT_ID);
    let set = page(visual);
    assert_eq!(set.name, "Network");

    // Add an empty set.
    click_and_wait(visual, &setting, HIGHLIGHT_NEW_SET_ID);
    click(visual, HIGHLIGHT_DIALOG_INPUT_ID);
    replace_field(visual, "Empty");
    click_and_wait(visual, &setting, HIGHLIGHT_DIALOG_ACCEPT_ID);
    let set = page(visual);
    assert_eq!(set.name, "Empty");
    assert!(set.rules.is_empty());
    visual.update(|window, _| window.find(HIGHLIGHT_NO_RULES_ID));

    // Delete the empty set with the confirmation dialog.
    click(visual, HIGHLIGHT_DELETE_SET_ID);
    wait_for_dialog(visual, true);
    click_and_wait(visual, &setting, HIGHLIGHT_DIALOG_ACCEPT_ID);
    assert_eq!(page(visual).id, BUILTIN_HIGHLIGHT_SET_ID);

    // Delete the built-in rules once, then restore them with the confirmation.
    visual.update(|_, cx| {
        setting.update(cx, |page, cx| {
            page.select_editing_set(BUILTIN_HIGHLIGHT_SET_ID.to_string(), cx);
        });
    });
    click_and_wait(visual, &setting, rule_delete_id("builtin-errors"));
    assert_eq!(editing_rules(visual, &setting).len(), 5);
    click(visual, HIGHLIGHT_RESTORE_BUILTIN_ID);
    wait_for_dialog(visual, true);
    click_and_wait(visual, &setting, HIGHLIGHT_DIALOG_ACCEPT_ID);
    assert_eq!(editing_rules(visual, &setting).len(), 6);
    assert!(
        editing_rules(visual, &setting)
            .iter()
            .any(|rule| rule.id == "builtin-errors")
    );
}

#[gpui_kit::test]
fn the_preview_follows_the_editing_set_and_the_sample(cx: &mut TestAppContext) {
    let (_runtime, _config, setting) = editor(
        cx,
        english_config(),
        recording_writer(Arc::new(Mutex::new(Vec::new()))),
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);
    visual.update(|window, cx| {
        window.render_frame(cx);
        window.find(HIGHLIGHT_PREVIEW_SECTION_ID);
        window.find(HIGHLIGHT_PREVIEW_ID);
    });

    let red = TerminalPalette::default().red.to_hex();
    let runs = visual.update(|_, cx| setting.read(cx).preview_runs(cx));
    assert!(runs.iter().flatten().any(|run| {
        run.text.eq_ignore_ascii_case("error") && run.foreground.as_deref() == Some(red.as_str())
    }));

    // A different palette changes what a palette-name rule resolves to.
    visual.update(|_, cx| {
        let palette = TerminalPalette {
            red: Rgba::rgb(0x11, 0x22, 0x33),
            ..TerminalPalette::default()
        };
        setting.update(cx, |page, cx| page.set_terminal_palette(palette, cx));
    });
    let runs = visual.update(|_, cx| setting.read(cx).preview_runs(cx));
    assert!(runs.iter().flatten().any(|run| {
        run.text.eq_ignore_ascii_case("error") && run.foreground.as_deref() == Some("#112233")
    }));

    // Replacing the sample recompiles it live.
    click(visual, HIGHLIGHT_PREVIEW_SAMPLE_ID);
    replace_field(visual, "warning: refused");
    let runs = visual.update(|_, cx| setting.read(cx).preview_runs(cx));
    let yellow = TerminalPalette::default().yellow.to_hex();
    assert!(runs.iter().flatten().any(|run| {
        run.text.eq_ignore_ascii_case("warning")
            && run.foreground.as_deref() == Some(yellow.as_str())
    }));
    assert!(runs.iter().flatten().any(|run| {
        run.text.eq_ignore_ascii_case("refused") && run.foreground.as_deref() == Some("#112233")
    }));
    assert_eq!(
        visual.update(|_, cx| setting.read(cx).editing_set(cx).rules.len()),
        6
    );
    assert_eq!(highlight_sets(&saved_config(visual, &setting)).len(), 1);
}

fn saved_config(
    visual: &mut VisualTestContext,
    setting: &Entity<HighlightSetting>,
) -> tterm_core::keyword_highlight::KeywordHighlightConfig {
    visual.update(|_, cx| setting.read(cx).highlight(cx))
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

fn blocking_writer(entered: mpsc::Sender<()>, latch: WriterLatch) -> KeywordHighlightWriter {
    Arc::new(move |config| {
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
        Ok(config.clone())
    })
}

#[gpui_kit::test]
fn rapid_edits_are_queued_behind_the_running_write(cx: &mut TestAppContext) {
    let (entered_tx, entered_rx) = mpsc::channel();
    let latch: WriterLatch = Arc::new((Mutex::new(false), Condvar::new()));
    let release_on_drop = ReleaseOnDrop(Arc::clone(&latch));
    let (_runtime, config, setting) = editor(
        cx,
        english_config(),
        blocking_writer(entered_tx, Arc::clone(&latch)),
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click(visual, rule_move_down_id("builtin-errors"));
    entered_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the writer entered its blocking section");
    assert!(!visual.update(|_, cx| setting.read(cx).can_close()));
    assert!(!visual.update(|_, cx| { setting.update(cx, |page, cx| page.close_page(cx)) }));

    // A second edit arrives while the first is still writing.
    click(visual, rule_toggle_id("builtin-warnings"));
    release(&latch);
    wait_for_idle(visual, &setting);

    let stored = saved(visual, &config);
    let rules = &stored.sets.expect("sets saved")[0].rules;
    assert_eq!(rules[0].id, "builtin-warnings");
    assert!(!rules[0].enabled);
    assert_eq!(
        visual.update(|_, cx| setting.read(cx).error.clone()),
        None,
        "a queued edit is not refused"
    );
    drop(release_on_drop);
}

#[gpui_kit::test]
fn escape_closes_the_dialog_before_the_page_and_search_finds_the_sections(cx: &mut TestAppContext) {
    let (_runtime, _config, setting) = editor(
        cx,
        english_config(),
        recording_writer(Arc::new(Mutex::new(Vec::new()))),
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click(visual, HIGHLIGHT_NEW_SET_ID);
    wait_for_dialog(visual, true);
    press(visual, "escape");
    wait_for_dialog(visual, false);
    assert!(visual.update(|_, cx| setting.read(cx).is_open()));

    click(visual, HIGHLIGHT_RESTORE_BUILTIN_ID);
    wait_for_dialog(visual, true);
    click(visual, HIGHLIGHT_DIALOG_CANCEL_ID);
    wait_for_dialog(visual, false);

    let (title, enabled) = visual.update(|_, cx| {
        let page = setting.read(cx);
        (
            page.text(cx, keys::highlight::TITLE),
            page.text(cx, keys::highlight::ENABLED),
        )
    });
    visual.update(|window, cx| {
        assert!(setting.update(cx, |page, cx| page.focus_search_result(&title, window, cx)));
        assert!(setting.update(cx, |page, cx| {
            page.focus_search_result(&enabled, window, cx)
        }));
        assert!(setting.read(cx).enabled_focus.is_focused(window));
        assert!(!setting.update(cx, |page, cx| page.focus_search_result(
            "nothing here",
            window,
            cx
        )));
    });

    visual.update(|window, cx| {
        setting.update(cx, |page, cx| {
            assert!(!page.dismiss_dialog(window, cx));
            assert!(page.can_close());
            assert!(page.close_page(cx));
            assert!(!page.is_open());
        });
    });
}

/// Selects the built-in errors rule and saves `#ff0000` as its custom text
/// color, so the picker opens on a known hue.
fn select_red_errors(
    visual: &mut VisualTestContext,
    setting: &Entity<HighlightSetting>,
) -> HighlightColorField {
    open(visual, setting);
    click(visual, rule_select_id("builtin-errors"));
    click(visual, HIGHLIGHT_FG_CUSTOM_INPUT_ID);
    replace_field(visual, "#ff0000");
    press(visual, "enter");
    wait_for_idle(visual, setting);
    assert_eq!(
        editing_rule(visual, setting, "builtin-errors")
            .foreground
            .as_deref(),
        Some("#ff0000")
    );
    HighlightColorField::Foreground
}

fn custom_text(visual: &mut VisualTestContext, setting: &Entity<HighlightSetting>) -> String {
    visual.update(|_, cx| {
        let page = setting.read(cx);
        page.custom_input(HighlightColorField::Foreground)
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or_default()
    })
}

#[gpui_kit::test]
fn the_custom_picker_previews_in_the_field_and_done_saves_once(cx: &mut TestAppContext) {
    let writes: Writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, config, setting) =
        editor(cx, english_config(), recording_writer(writes.clone()));
    let visual = show(cx, setting.clone());
    let field = select_red_errors(visual, &setting);

    click(visual, custom_toggle_id(field));
    assert!(visual.update(|_, cx| setting.read(cx).custom_picker_open(field)));
    let before = writes.lock().expect("highlight writes").len();
    click(visual, format!("{}-plane", custom_area_id(field)));
    let picked = hex_of_hsl([0, 50, 50]);
    assert_eq!(custom_text(visual, &setting), picked);
    assert_eq!(
        writes.lock().expect("highlight writes").len(),
        before,
        "a drag step is not saved"
    );

    click_and_wait(visual, &setting, custom_done_id(field));
    assert_eq!(writes.lock().expect("highlight writes").len(), before + 1);
    assert_eq!(
        editing_rule(visual, &setting, "builtin-errors")
            .foreground
            .as_deref(),
        Some(picked.as_str())
    );
    assert_eq!(
        saved(visual, &config).sets.expect("sets saved")[0].rules[0]
            .foreground
            .as_deref(),
        Some(picked.as_str())
    );
    assert!(visual.update(|_, cx| !setting.read(cx).custom_picker_open(field)));
}

#[gpui_kit::test]
fn cancel_restores_the_colour_even_after_the_field_saved_on_blur(cx: &mut TestAppContext) {
    let (_runtime, _config, setting) = editor(
        cx,
        english_config(),
        recording_writer(Arc::new(Mutex::new(Vec::new()))),
    );
    let visual = show(cx, setting.clone());
    let field = select_red_errors(visual, &setting);

    click(visual, custom_toggle_id(field));
    click(visual, format!("{}-plane", custom_area_id(field)));
    // Focusing the field and leaving it saves what the picker wrote there.
    click(visual, HIGHLIGHT_FG_CUSTOM_INPUT_ID);
    click_and_wait(visual, &setting, custom_cancel_id(field));

    assert_eq!(
        editing_rule(visual, &setting, "builtin-errors")
            .foreground
            .as_deref(),
        Some("#ff0000")
    );
    assert_eq!(custom_text(visual, &setting), "#ff0000");
    assert!(visual.update(|_, cx| !setting.read(cx).custom_picker_open(field)));
}

#[gpui_kit::test]
fn escape_and_a_palette_pick_close_the_custom_picker(cx: &mut TestAppContext) {
    let (_runtime, _config, setting) = editor(
        cx,
        english_config(),
        recording_writer(Arc::new(Mutex::new(Vec::new()))),
    );
    let visual = show(cx, setting.clone());
    let field = select_red_errors(visual, &setting);

    click(visual, custom_toggle_id(field));
    click(visual, format!("{}-plane", custom_area_id(field)));
    let consumed = visual
        .update(|window, cx| setting.update(cx, |page, cx| page.cancel_custom_picker(window, cx)));
    assert!(consumed, "Escape stops at the open panel");
    assert_eq!(custom_text(visual, &setting), "#ff0000");

    click(visual, custom_toggle_id(field));
    click_and_wait(visual, &setting, swatch_id(field, "green"));
    assert!(visual.update(|_, cx| !setting.read(cx).custom_picker_open(field)));
    assert_eq!(
        editing_rule(visual, &setting, "builtin-errors")
            .foreground
            .as_deref(),
        Some("green")
    );
}
