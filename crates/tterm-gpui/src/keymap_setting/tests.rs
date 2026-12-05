//! Headless tests for the Keyboard Shortcuts page's recorder and saves.
//!
//! Each test drives the real section, clicks a recorder and presses real keys,
//! then waits for the injected keymap writer to answer, because the page's only
//! write path is the shared [`ConfigState`] save.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    App, AppContext as _, ElementId, IntoElement, Render, TestAppContext, VisualTestContext, px,
    size,
};
use tterm_core::config::AppConfig;
use tterm_core::config::keymap::KeymapConfig;
use tterm_core::i18n::keys;
use tterm_core::i18n::language::Language;
use tterm_core::keymap::actions::{
    KEYMAP_ACTION_GROUPS, KeymapActionId as A, get_actions_by_group,
};
use tterm_core::keymap::chord::format_chord;
use tterm_ui::tokens::palette::{DARK, LIGHT};

use super::view::hint_id;
use super::*;
use crate::config_state::ConfigState;
use crate::config_state::keymap::KeymapWriter;

/// A view that renders only the Keyboard Shortcuts page, so a click finds its
/// selector.
struct Probe {
    setting: Entity<KeymapSetting>,
}

impl Render for Probe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.setting
            .update(cx, |setting, cx| setting.section(window, cx))
    }
}

type Writes = Arc<Mutex<Vec<KeymapConfig>>>;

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

fn keymap(entries: &[(&str, Option<&[&str]>)]) -> KeymapConfig {
    KeymapConfig {
        bindings: entries
            .iter()
            .map(|(action, chords)| {
                (
                    (*action).to_string(),
                    chords.map(|chords| chords.iter().map(|chord| (*chord).to_string()).collect()),
                )
            })
            .collect(),
    }
}

fn recording_writer(writes: Writes) -> KeymapWriter {
    Arc::new(move |keymap| {
        writes.lock().expect("keymap writes").push(keymap.clone());
        Ok(keymap.clone())
    })
}

fn editor(
    cx: &mut TestAppContext,
    config: AppConfig,
    writer: KeymapWriter,
    mac: bool,
) -> (tokio::runtime::Runtime, Entity<KeymapSetting>) {
    cx.update(gpui_kit::init);
    cx.executor().allow_parking();
    let runtime = runtime();
    let config = cx.new(|_| ConfigState::with_keymap_writer(config, runtime.handle(), writer));
    let locale = cx.new(|_| Locale::new(Language::En));
    let setting = cx.new(|cx| KeymapSetting::new(config, locale, DARK, cx).with_platform(mac));
    (runtime, setting)
}

/// Shows the page in a window tall enough that every action row is on screen
/// and can be clicked.
fn show(cx: &mut TestAppContext, setting: Entity<KeymapSetting>) -> &mut VisualTestContext {
    let (_, visual) = cx.add_window_view(|_, _| Probe { setting });
    visual.simulate_resize(size(px(900.0), px(4000.0)));
    visual.update(|window, cx| window.render_frame(cx));
    visual
}

fn open(visual: &mut VisualTestContext, setting: &Entity<KeymapSetting>) {
    visual.update(|_, cx| {
        setting.update(cx, |setting, cx| setting.open_page(cx));
    });
}

fn click(visual: &mut VisualTestContext, id: impl Into<ElementId>) {
    visual.update(|window, cx| window.click(id, cx));
}

fn press(visual: &mut VisualTestContext, chord: &str) {
    visual.update(|window, cx| window.render_frame(cx));
    visual.simulate_keystrokes(chord);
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
    setting: &Entity<KeymapSetting>,
    id: impl Into<ElementId>,
) {
    click(visual, id);
    wait_until(visual, |cx| !setting.read(cx).saving);
}

fn bindings(setting: &Entity<KeymapSetting>, cx: &App) -> BTreeMap<String, Option<Vec<String>>> {
    setting
        .read(cx)
        .config
        .read(cx)
        .config()
        .keymap
        .bindings
        .clone()
}

/// The modifier that becomes `mod` on the platform under test.
fn primary(mac: bool) -> &'static str {
    if mac { "cmd" } else { "ctrl" }
}

#[gpui_kit::test]
fn renders_every_group_and_windows_chords_with_their_cli_hints(cx: &mut TestAppContext) {
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_writer(Arc::new(Mutex::new(Vec::new()))),
        false,
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    visual.update(|window, cx| {
        window.render_frame(cx);
        for group in KEYMAP_ACTION_GROUPS {
            assert!(
                window.try_find(group_id(*group)).is_some(),
                "group {group:?} must render"
            );
        }
        for action in A::ALL {
            assert!(
                window.try_find(record_id(*action)).is_some(),
                "{} must have a recorder",
                action.as_str()
            );
            assert!(window.try_find(clear_id(*action)).is_some());
            assert!(window.try_find(restore_id(*action)).is_some());
        }
        assert!(!get_actions_by_group(KeymapActionGroup::Editor).is_empty());

        // The persisted defaults render with Windows/Linux key names.
        let new_tab = format_chord("ctrl+shift+t", false);
        assert!(
            !window.find_all_by_label(&new_tab).is_empty(),
            "the new-tab default shows as {new_tab}"
        );
        let save = format_chord("mod+s", false);
        assert!(!window.find_all_by_label(&save).is_empty());

        // Ctrl+S is advisory, because a remote shell uses it for XOFF.
        let hint = keys::keymap::cli_hint_key("xoff").expect("the catalogue names xoff");
        let hint = setting.read(cx).text(cx, hint);
        assert!(
            !window.find_all_by_label(&hint).is_empty(),
            "the editor save row shows its CLI hint"
        );
        assert!(window.try_find(hint_id(A::EditorSave)).is_some());
    });
}

#[gpui_kit::test]
fn renders_mac_chords_and_hides_the_mod_chords_cli_hints(cx: &mut TestAppContext) {
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_writer(Arc::new(Mutex::new(Vec::new()))),
        true,
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    visual.update(|window, cx| {
        window.render_frame(cx);
        let new_tab = format_chord("mod+t", true);
        assert!(
            !window.find_all_by_label(&new_tab).is_empty(),
            "the new-tab default shows as {new_tab}"
        );
        // A Cmd chord never reaches the shell, so macOS shows no CLI hint.
        assert!(window.try_find(hint_id(A::EditorSave)).is_none());

        // A new palette repaints the page without touching the bindings.
        setting.update(cx, |setting, cx| setting.set_theme(LIGHT, cx));
        window.render_frame(cx);
        assert!(window.try_find(record_id(A::SftpBack)).is_some());

        // A search result for an action lands on the recorder area.
        let title = setting
            .read(cx)
            .text(cx, keys::keymap::action_key(A::SftpBack));
        assert!(setting.update(cx, |setting, cx| {
            setting.focus_search_result(&title, window, cx)
        }));
        assert!(!setting.update(cx, |setting, cx| {
            setting.focus_search_result("no such setting", window, cx)
        }));
    });
}

#[gpui_kit::test]
fn escaping_a_recording_cancels_without_saving(cx: &mut TestAppContext) {
    let writes: Writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_writer(Arc::clone(&writes)),
        false,
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click(visual, record_id(A::WorkspaceNewTab));
    visual.update(|_, cx| assert!(setting.read(cx).is_recording()));

    press(visual, "escape");

    visual.update(|window, cx| {
        assert!(!setting.read(cx).is_recording());
        assert!(setting.read(cx).conflict.is_none());
        assert!(setting.read(cx).recording_error.is_none());
        assert!(setting.read(cx).can_close());
        assert!(setting.update(cx, |setting, cx| setting.close_page(cx)));
        assert!(!setting.read(cx).is_open());
        window.render_frame(cx);
    });
    assert!(writes.lock().expect("keymap writes").is_empty());
    visual.update(|_, cx| {
        assert!(!bindings(&setting, cx).contains_key(A::WorkspaceNewTab.as_str()));
    });
}

#[gpui_kit::test]
fn backspace_and_delete_unbind_the_action(cx: &mut TestAppContext) {
    let writes: Writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_writer(Arc::clone(&writes)),
        false,
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click(visual, record_id(A::WorkspaceNewTab));
    press(visual, "backspace");
    wait_until(visual, |cx| !setting.read(cx).saving);
    visual.update(|_, cx| {
        assert_eq!(
            bindings(&setting, cx)[A::WorkspaceNewTab.as_str()],
            None,
            "Backspace stores an explicit unbind"
        );
        assert!(!setting.read(cx).is_recording());
    });

    click(visual, record_id(A::WorkspaceSplitRight));
    press(visual, "delete");
    wait_until(visual, |cx| !setting.read(cx).saving);
    visual.update(|_, cx| {
        let saved = bindings(&setting, cx);
        assert_eq!(saved[A::WorkspaceSplitRight.as_str()], None);
        assert_eq!(saved[A::WorkspaceNewTab.as_str()], None);
    });

    let writes = writes.lock().expect("keymap writes");
    assert_eq!(
        *writes,
        [
            keymap(&[("workspace.newTab", None)]),
            keymap(&[("workspace.newTab", None), ("workspace.splitRight", None),]),
        ]
    );
}

#[gpui_kit::test]
fn recording_a_primary_chord_saves_it_and_exits_recording(cx: &mut TestAppContext) {
    let writes: Writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_writer(Arc::clone(&writes)),
        false,
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click(visual, record_id(A::WorkspaceSplitRight));
    // A bare modifier press is not a chord, so the recorder keeps listening.
    press(visual, "shift");
    visual.update(|_, cx| {
        assert!(setting.read(cx).is_recording());
        assert!(!setting.read(cx).saving);
    });
    assert!(writes.lock().expect("keymap writes").is_empty());

    press(visual, &format!("{}-j", primary(false)));
    wait_until(visual, |cx| !setting.read(cx).saving);

    visual.update(|window, cx| {
        assert_eq!(
            bindings(&setting, cx)[A::WorkspaceSplitRight.as_str()],
            Some(vec!["mod+j".to_string()])
        );
        assert!(!setting.read(cx).is_recording());
        assert!(setting.read(cx).conflict.is_none());
        assert!(setting.read(cx).error.is_none());
        window.render_frame(cx);
        let saved = format_chord("mod+j", false);
        assert!(!window.find_all_by_label(&saved).is_empty());
    });
    assert_eq!(
        *writes.lock().expect("keymap writes"),
        [keymap(&[("workspace.splitRight", Some(&["mod+j"]))])]
    );
}

#[gpui_kit::test]
fn a_conflicting_chord_is_refused_and_names_both_actions(cx: &mut TestAppContext) {
    let writes: Writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_writer(Arc::clone(&writes)),
        false,
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    // Mod+L is the default focus-path shortcut of the SFTP drawer.
    click(visual, record_id(A::WorkspaceSplitRight));
    press(visual, &format!("{}-l", primary(false)));
    visual.update(|window, cx| {
        window.render_frame(cx);
        let conflict = setting
            .read(cx)
            .conflict
            .clone()
            .expect("the clash is reported");
        assert_eq!(conflict.action_id, A::WorkspaceSplitRight);
        assert_eq!(
            conflict.owners,
            vec![A::WorkspaceSplitRight, A::SftpFocusPath]
        );
        let owners = conflict
            .owners
            .iter()
            .map(|owner| setting.read(cx).text(cx, keys::keymap::action_key(*owner)))
            .collect::<Vec<_>>()
            .join(", ");
        let message = setting.read(cx).text_argument(
            cx,
            keys::keymap::CONFLICT_DESCRIPTION,
            "actions",
            &owners,
        );
        assert!(
            !window.find_all_by_label(&message).is_empty(),
            "the row names the actions already using the chord: {message}"
        );
        assert!(
            window
                .try_find(conflict_id(A::WorkspaceSplitRight))
                .is_some()
        );
        assert!(
            setting.read(cx).is_recording(),
            "a refused chord keeps the recorder listening"
        );
    });
    assert!(writes.lock().expect("keymap writes").is_empty());
    visual.update(|_, cx| {
        assert!(!bindings(&setting, cx).contains_key(A::WorkspaceSplitRight.as_str()));
    });
}

#[gpui_kit::test]
fn tabs_switch_to_nth_requires_a_digit_and_writes_all_nine_chords(cx: &mut TestAppContext) {
    let writes: Writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_writer(Arc::clone(&writes)),
        false,
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    click(visual, record_id(A::TabsSwitchToNth));
    press(visual, &format!("{}-j", primary(false)));
    visual.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(setting.read(cx).recording_error, Some(A::TabsSwitchToNth));
        let message = setting.read(cx).text(cx, keys::keymap::NUMBER_REQUIRED);
        assert!(
            !window.find_all_by_label(&message).is_empty(),
            "a non-digit chord shows the number requirement"
        );
        assert!(window.try_find(error_id(A::TabsSwitchToNth)).is_some());
        assert!(setting.read(cx).is_recording());
    });
    assert!(writes.lock().expect("keymap writes").is_empty());

    press(visual, "ctrl-alt-3");
    wait_until(visual, |cx| !setting.read(cx).saving);

    let expected: Vec<String> = (1..=9).map(|digit| format!("mod+alt+{digit}")).collect();
    visual.update(|_, cx| {
        assert_eq!(
            bindings(&setting, cx)[A::TabsSwitchToNth.as_str()],
            Some(expected.clone())
        );
        assert!(setting.read(cx).recording_error.is_none());
        assert!(!setting.read(cx).is_recording());
    });
    assert_eq!(
        *writes.lock().expect("keymap writes"),
        [keymap(&[(
            "tabs.switchToNth",
            Some(&[
                "mod+alt+1",
                "mod+alt+2",
                "mod+alt+3",
                "mod+alt+4",
                "mod+alt+5",
                "mod+alt+6",
                "mod+alt+7",
                "mod+alt+8",
                "mod+alt+9"
            ])
        )])]
    );
}

#[gpui_kit::test]
fn clear_restore_and_reset_persist_the_expected_overrides(cx: &mut TestAppContext) {
    let writes: Writes = Arc::new(Mutex::new(Vec::new()));
    let (_runtime, setting) = editor(
        cx,
        english_config(),
        recording_writer(Arc::clone(&writes)),
        false,
    );
    let visual = show(cx, setting.clone());
    open(visual, &setting);

    // A default binding has no override, so restoring it is refused.
    visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(!setting.read(cx).can_restore_default(A::WorkspaceNewTab, cx));
    });
    click(visual, restore_id(A::WorkspaceNewTab));
    assert!(
        writes.lock().expect("keymap writes").is_empty(),
        "a disabled restore writes nothing"
    );

    click_and_wait(visual, &setting, clear_id(A::WorkspaceNewTab));
    visual.update(|window, cx| {
        assert_eq!(
            bindings(&setting, cx)[A::WorkspaceNewTab.as_str()],
            None,
            "Clear stores an explicit unbind"
        );
        assert!(setting.read(cx).can_restore_default(A::WorkspaceNewTab, cx));
        window.render_frame(cx);
    });

    click_and_wait(visual, &setting, restore_id(A::WorkspaceNewTab));
    visual.update(|_, cx| {
        assert!(
            bindings(&setting, cx).is_empty(),
            "Restore removes the override so the default applies again"
        );
    });

    click_and_wait(visual, &setting, clear_id(A::WorkspaceSplitRight));
    click_and_wait(visual, &setting, clear_id(A::WorkspaceSplitBelow));
    click_and_wait(visual, &setting, KEYMAP_RESET_ALL_ID);
    visual.update(|_, cx| {
        assert!(
            bindings(&setting, cx).is_empty(),
            "Reset customizations removes every override"
        );
        assert!(setting.read(cx).can_close());
    });

    let writes = writes.lock().expect("keymap writes");
    assert_eq!(
        *writes,
        [
            keymap(&[("workspace.newTab", None)]),
            keymap(&[]),
            keymap(&[("workspace.splitRight", None)]),
            keymap(&[
                ("workspace.splitBelow", None),
                ("workspace.splitRight", None)
            ]),
            keymap(&[]),
        ]
    );
}
