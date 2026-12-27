//! Live-window tests for the customizable title-bar buttons.
//!
//! Each case builds the production window with the title-bar layout it wants,
//! renders the real title bar and drives clicks or keymap chords the way the
//! user does. Nothing here reaches the network or writes a config file.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    App, Bounds, Context, Entity, Modifiers, MouseButton, Pixels, TestAppContext,
    VisualTestContext, px, size,
};
use tterm_core::config::AppConfig;
use tterm_core::config::keymap::KeymapConfig;
use tterm_core::config::titlebar_buttons::{
    TitleBarButtonEntry, TitleBarButtonId, TitleBarButtonZone, default_titlebar_buttons,
    set_titlebar_button_zone, toggle_titlebar_button,
};
use tterm_core::keymap::actions::KeymapActionId;
use tterm_core::updater::state::UpdateStatus;

use super::titlebar_buttons::{
    COMMAND_COMPOSER_BUTTON_ID, LAYOUT_TEMPLATES_BUTTON_ID, LOG_LIBRARY_BUTTON_ID,
    REOPEN_CLOSED_TAB_BUTTON_ID, SPLIT_DOWN_BUTTON_ID, SPLIT_RIGHT_BUTTON_ID, TAB_PICKER_BUTTON_ID,
    TERMINAL_FIND_BUTTON_ID, UPDATES_BUTTON_ID,
};
use crate::app::runtime::{GpuiRuntime, test_runtime};
use crate::app::test_support::quiet_child;
use crate::app::window::Prototype;
use crate::app::window::connections::tunnel_page;
use crate::app::window::remote::log_library;
use crate::app::window::session::split_session_tests::make_workspace_with;
use crate::app::window::settings::settings_page::tabs::SettingsTab;
use crate::app::window::settings::settings_page::{SETTINGS_OPEN_BUTTON_ID, SETTINGS_TAB_ID};
use crate::app::window::tools::command_tools::COMMAND_LIBRARY_BUTTON_ID;
use crate::broadcast::trigger::BROADCAST_TRIGGER_ID;
use crate::collapsed_tabs::panel::COLLAPSED_TABS_PANEL_ID;
use crate::collapsed_tabs::trigger::COLLAPSED_TABS_TRIGGER_ID;
use crate::transfer_manager::trigger::TRANSFER_TRIGGER_ID;

/// How long a window test waits for a state that arrives asynchronously.
const WAIT: Duration = Duration::from_secs(20);

struct Harness<'a> {
    _runtime: GpuiRuntime,
    root: Entity<Prototype>,
    visual: &'a mut VisualTestContext,
}

impl Drop for Harness<'_> {
    fn drop(&mut self) {
        self.visual.update(|window, _| window.remove_window());
    }
}

fn english_config() -> AppConfig {
    AppConfig {
        language: "en".to_string(),
        ..AppConfig::default()
    }
}

fn harness<'a>(cx: &'a mut TestAppContext, config: AppConfig) -> Harness<'a> {
    let mut runtime = test_runtime();
    let events = std::mem::replace(
        &mut runtime.events,
        tokio::sync::mpsc::unbounded_channel().1,
    );
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        tterm_terminal_view::view::bind_keys(cx);
    });
    let (root, visual) = cx
        .add_window_view(|_, cx| make_workspace_with(&runtime, events, quiet_child(), config, cx));
    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.focus_active_pane(window, cx);
        });
    });
    Harness {
        _runtime: runtime,
        root,
        visual,
    }
}

impl Harness<'_> {
    fn update<R>(
        &mut self,
        run: impl FnOnce(&mut Prototype, &mut gpui_kit::Window, &mut Context<Prototype>) -> R,
    ) -> R {
        let root = self.root.clone();
        self.visual
            .update(|window, cx| root.update(cx, |prototype, cx| run(prototype, window, cx)))
    }

    fn read<R>(&mut self, run: impl FnOnce(&Prototype, &App) -> R) -> R {
        let root = self.root.clone();
        self.visual.update(|_, cx| run(root.read(cx), cx))
    }

    fn render(&mut self) {
        self.visual.update(|window, cx| window.render_frame(cx));
    }

    fn bounds(&mut self, id: &str) -> Option<Bounds<Pixels>> {
        let selector: &'static str = Box::leak(id.to_string().into_boxed_str());
        self.render();
        self.visual.debug_bounds(selector)
    }

    fn shown(&mut self, id: &str) -> bool {
        self.bounds(id).is_some()
    }

    fn click(&mut self, selector: &str) -> bool {
        let Some(center) = self.bounds(selector).map(|bounds| bounds.center()) else {
            return false;
        };
        self.visual
            .simulate_mouse_down(center, MouseButton::Left, Modifiers::default());
        self.visual
            .simulate_mouse_up(center, MouseButton::Left, Modifiers::default());
        self.render();
        true
    }

    fn press(&mut self, chord: &str) {
        self.render();
        self.visual.simulate_keystrokes(chord);
        self.render();
    }

    fn settings_search_focused(&mut self) -> bool {
        let root = self.root.clone();
        self.visual.update(|window, cx| {
            root.read(cx)
                .ui
                .settings_page
                .read(cx)
                .search_focus(cx)
                .is_some_and(|focus| focus.is_focused(window))
        })
    }

    /// Renders until `id` is laid out, since overflow is learned during prepaint.
    fn wait_shown(&mut self, id: &str) -> bool {
        for _ in 0..8 {
            self.visual.run_until_parked();
            if self.shown(id) {
                return true;
            }
        }
        false
    }

    fn wait_until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        let deadline = Instant::now() + WAIT;
        loop {
            if done(self) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            self.visual.run_until_parked();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Adds a session card without touching the active tab.
    fn add_tab(&mut self) -> usize {
        self.update(|workspace, _, cx| {
            let previous = workspace.tabs.active_id();
            workspace.tabs.push(|id| {
                workspace
                    .factory
                    .open(id, quiet_child(), &workspace.ui.locale, cx)
            });
            let id = workspace.tabs.active_id();
            workspace.splits.open(id);
            workspace.tabs.select(previous);
            id
        })
    }
}

fn set_visible(
    entries: &[TitleBarButtonEntry],
    id: TitleBarButtonId,
    visible: bool,
) -> Vec<TitleBarButtonEntry> {
    entries
        .iter()
        .cloned()
        .map(|mut entry| {
            if TitleBarButtonId::parse(&entry.id) == Some(id) {
                entry.visible = visible;
            }
            entry
        })
        .collect()
}

fn enable_buttons(ids: &[TitleBarButtonId]) -> AppConfig {
    let mut entries = default_titlebar_buttons();
    for &id in ids {
        entries = set_visible(&entries, id, true);
    }
    AppConfig {
        titlebar_buttons: entries,
        ..english_config()
    }
}

fn keymap_actions_config() -> AppConfig {
    let mut entries = default_titlebar_buttons();
    for id in [
        TitleBarButtonId::SavedConnections,
        TitleBarButtonId::Tunnels,
        TitleBarButtonId::LogLibrary,
        TitleBarButtonId::CollapsedTabs,
        TitleBarButtonId::TabPicker,
    ] {
        entries = set_visible(&entries, id, false);
    }
    let bindings = BTreeMap::from([
        (
            KeymapActionId::SavedConnectionsOpen.as_str().to_string(),
            Some(vec!["mod+alt+1".to_string()]),
        ),
        (
            KeymapActionId::TunnelsOpen.as_str().to_string(),
            Some(vec!["mod+alt+2".to_string()]),
        ),
        (
            KeymapActionId::LogLibraryOpen.as_str().to_string(),
            Some(vec!["mod+alt+3".to_string()]),
        ),
        (
            KeymapActionId::CollapsedTabsToggle.as_str().to_string(),
            Some(vec!["mod+alt+4".to_string()]),
        ),
        (
            KeymapActionId::TabPickerOpen.as_str().to_string(),
            Some(vec!["mod+alt+5".to_string()]),
        ),
    ]);
    AppConfig {
        titlebar_buttons: entries,
        keymap: KeymapConfig { bindings },
        ..english_config()
    }
}

/// The GPUI keystroke spelling of the `mod+alt+N` test bindings.
fn action_chord(index: usize) -> String {
    let modifier = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    format!("{modifier}-alt-{index}")
}

#[gpui_kit::test]
fn default_layout_shows_the_default_buttons_and_hides_the_optional_ones(cx: &mut TestAppContext) {
    let mut harness = harness(cx, english_config());
    harness.visual.simulate_resize(size(px(1200.0), px(800.0)));
    harness.render();

    for selector in [
        "saved-connections-open",
        "command-library-open",
        "tunnel-page-open",
        BROADCAST_TRIGGER_ID,
        LOG_LIBRARY_BUTTON_ID,
        COLLAPSED_TABS_TRIGGER_ID,
        SETTINGS_OPEN_BUTTON_ID,
    ] {
        assert!(
            harness.shown(selector),
            "the default title bar shows {selector}"
        );
    }
    assert!(
        harness.shown("new-shell-menu"),
        "the New Tab + button stays pinned after the tabs"
    );
    assert!(
        !harness.shown(TRANSFER_TRIGGER_ID),
        "the dynamic transfer trigger stays hidden while no transfer runs"
    );

    let defaults = harness.read(|workspace, cx| {
        workspace
            .factory
            .config
            .read(cx)
            .config()
            .titlebar_buttons
            .clone()
    });
    let default_visible: Vec<_> = defaults
        .iter()
        .filter(|entry| entry.visible)
        .filter_map(|entry| TitleBarButtonId::parse(&entry.id))
        .collect();
    assert_eq!(
        default_visible,
        vec![
            TitleBarButtonId::SavedConnections,
            TitleBarButtonId::CommandLibrary,
            TitleBarButtonId::Tunnels,
            TitleBarButtonId::Transfers,
            TitleBarButtonId::Broadcast,
            TitleBarButtonId::LogLibrary,
            TitleBarButtonId::CollapsedTabs,
            TitleBarButtonId::Settings,
        ],
        "the saved default layout keeps eight buttons visible"
    );

    for selector in [
        LAYOUT_TEMPLATES_BUTTON_ID,
        COMMAND_COMPOSER_BUTTON_ID,
        TERMINAL_FIND_BUTTON_ID,
        SPLIT_RIGHT_BUTTON_ID,
        SPLIT_DOWN_BUTTON_ID,
        REOPEN_CLOSED_TAB_BUTTON_ID,
        TAB_PICKER_BUTTON_ID,
        UPDATES_BUTTON_ID,
    ] {
        assert!(
            !harness.shown(selector),
            "the optional title bar button {selector} starts hidden"
        );
    }
}

#[gpui_kit::test]
fn hiding_command_library_removes_it_from_the_live_title_bar(cx: &mut TestAppContext) {
    let entries = set_visible(
        &default_titlebar_buttons(),
        TitleBarButtonId::CommandLibrary,
        false,
    );
    let config = AppConfig {
        titlebar_buttons: entries,
        ..english_config()
    };
    let mut harness = harness(cx, config);
    harness.visual.simulate_resize(size(px(1200.0), px(800.0)));
    harness.render();

    assert!(
        !harness.shown(COMMAND_LIBRARY_BUTTON_ID),
        "a hidden Command library leaves the live title bar"
    );
    assert!(
        harness.shown("saved-connections-open"),
        "its neighbours stay in the title bar"
    );
}

#[gpui_kit::test]
fn moving_collapsed_tabs_after_tabs_anchors_its_panel_at_the_moved_trigger(
    cx: &mut TestAppContext,
) {
    let entries = set_titlebar_button_zone(
        &default_titlebar_buttons(),
        TitleBarButtonId::CollapsedTabs,
        TitleBarButtonZone::AfterTabs,
    );
    let config = AppConfig {
        titlebar_buttons: entries,
        ..english_config()
    };
    let mut harness = harness(cx, config);
    harness.visual.simulate_resize(size(px(1200.0), px(800.0)));

    let trigger = harness
        .bounds(COLLAPSED_TABS_TRIGGER_ID)
        .expect("the moved collapsed-tabs trigger is laid out");
    let drag = harness
        .bounds("window-drag-region")
        .expect("the drag region is laid out");
    assert!(
        trigger.left() < drag.left(),
        "the moved trigger sits in the after-tabs zone left of the drag space"
    );

    assert!(harness.click(COLLAPSED_TABS_TRIGGER_ID));
    let panel = harness
        .bounds(COLLAPSED_TABS_PANEL_ID)
        .expect("clicking the moved trigger opens the panel");
    assert!(
        (panel.left() - trigger.left()).abs() <= px(1.0),
        "the panel anchors under the moved trigger: panel left {:?}, trigger left {:?}",
        panel.left(),
        trigger.left()
    );
    assert!(
        panel.left() < px(700.0),
        "the panel is not stuck at the far right: left {:?}",
        panel.left()
    );
    assert!(
        trigger.center().x > panel.left() && trigger.center().x < panel.right(),
        "the trigger sits over the panel it opens"
    );
}

#[gpui_kit::test]
fn enabling_tab_picker_hides_show_all_and_opens_the_picker_panel(cx: &mut TestAppContext) {
    let config = AppConfig {
        titlebar_buttons: toggle_titlebar_button(
            &default_titlebar_buttons(),
            TitleBarButtonId::TabPicker,
        ),
        ..english_config()
    };
    let mut harness = harness(cx, config);
    harness.visual.simulate_resize(size(px(800.0), px(640.0)));
    for _ in 0..8 {
        harness.add_tab();
    }
    assert!(
        harness.wait_shown(TAB_PICKER_BUTTON_ID),
        "the toolbar tab-picker button is laid out"
    );
    let mut overflowed = false;
    for _ in 0..8 {
        harness.render();
        if let Some(last) = harness.bounds("session-tab-9") {
            overflowed |= last.right() > px(800.0);
        }
        if overflowed {
            break;
        }
        harness.visual.run_until_parked();
    }
    assert!(overflowed, "nine tabs overflow the narrow title bar");
    for _ in 0..8 {
        harness.render();
        assert!(
            !harness.shown("tabs-show-all"),
            "the toolbar picker replaces the overflow Show all control"
        );
        harness.visual.run_until_parked();
    }

    assert!(harness.click(TAB_PICKER_BUTTON_ID));
    assert!(
        harness.shown("tab-picker-panel"),
        "clicking the toolbar button opens the picker panel"
    );
}

#[gpui_kit::test]
fn saved_connections_floats_over_pages_and_escape_returns_focus_to_the_page(
    cx: &mut TestAppContext,
) {
    let mut harness = harness(cx, english_config());
    harness.visual.simulate_resize(size(px(1200.0), px(800.0)));
    harness.update(|workspace, window, cx| workspace.open_settings(window, cx));
    assert!(harness.wait_shown("saved-connections-open"));
    assert!(harness.click("saved-connections-open"));
    harness.render();
    harness.read(|workspace, cx| {
        assert!(
            workspace.settings_is_open(),
            "Settings stays open beneath Saved Connections"
        );
        assert!(
            workspace.ui.saved_connections.read(cx).is_open(),
            "the title-bar button opens Saved Connections over Settings"
        );
    });
    assert!(harness.shown("saved-connections-dialog"));
    harness.press("escape");
    harness.read(|workspace, cx| {
        assert!(
            !workspace.ui.saved_connections.read(cx).is_open(),
            "Escape dismisses Saved Connections"
        );
        assert!(
            workspace.settings_is_open(),
            "Settings stays open after Saved Connections closes"
        );
    });
    assert!(
        harness.settings_search_focused(),
        "focus returns to the Settings page, not the hidden terminal"
    );

    assert!(harness.click("saved-connections-open"));
    harness.render();
    assert!(harness.click("saved-connections-close"));
    harness.render();
    harness.read(|workspace, cx| {
        assert!(!workspace.ui.saved_connections.read(cx).is_open());
        assert!(
            workspace.settings_is_open(),
            "closing Saved Connections with its X keeps Settings open"
        );
    });
    assert!(
        harness.settings_search_focused(),
        "closing Saved Connections gives the keyboard back to Settings"
    );

    harness.update(|workspace, window, cx| workspace.open_tunnel_page(window, cx));
    assert!(harness.click("saved-connections-open"));
    harness.render();
    harness.read(|workspace, cx| {
        assert!(
            workspace.tunnel_page_is_open(),
            "Port Forwarding stays open beneath Saved Connections"
        );
        assert!(
            workspace.ui.saved_connections.read(cx).is_open(),
            "the title-bar button opens Saved Connections over Port Forwarding"
        );
    });
    harness.press("escape");
    harness.read(|workspace, cx| {
        assert!(!workspace.ui.saved_connections.read(cx).is_open());
        assert!(
            workspace.tunnel_page_is_open(),
            "Port Forwarding stays open after Saved Connections closes"
        );
    });
}

#[gpui_kit::test]
fn tab_picker_in_after_tabs_aligns_to_the_button_and_closes_on_outside_click(
    cx: &mut TestAppContext,
) {
    let entries = set_titlebar_button_zone(
        &toggle_titlebar_button(&default_titlebar_buttons(), TitleBarButtonId::TabPicker),
        TitleBarButtonId::TabPicker,
        TitleBarButtonZone::AfterTabs,
    );
    let config = AppConfig {
        titlebar_buttons: entries,
        ..english_config()
    };
    let mut harness = harness(cx, config);
    harness.visual.simulate_resize(size(px(1200.0), px(800.0)));
    let trigger = harness
        .bounds(TAB_PICKER_BUTTON_ID)
        .expect("the after-tabs tab-picker button is laid out");
    let drag = harness
        .bounds("window-drag-region")
        .expect("the drag region is laid out");
    assert!(
        trigger.left() < drag.left(),
        "the moved trigger sits in the after-tabs zone left of the drag space"
    );
    assert!(harness.click(TAB_PICKER_BUTTON_ID));
    let panel = harness
        .bounds("tab-picker-panel")
        .expect("clicking the toolbar button opens the picker panel");
    assert!(
        (panel.left() - trigger.left()).abs() <= px(1.0),
        "the picker aligns its left edge with the button: panel left {:?}, trigger left {:?}",
        panel.left(),
        trigger.left()
    );
    let outside = if panel.left() > px(24.0) {
        gpui_kit::point(px(8.0), panel.center().y)
    } else {
        gpui_kit::point(panel.right() + px(12.0), panel.center().y)
    };
    harness
        .visual
        .simulate_mouse_down(outside, MouseButton::Left, Modifiers::default());
    harness
        .visual
        .simulate_mouse_up(outside, MouseButton::Left, Modifiers::default());
    harness.render();
    assert!(
        !harness.shown("tab-picker-panel"),
        "clicking outside the picker closes it"
    );
}

#[gpui_kit::test]
fn enabling_log_library_shows_its_button_and_opens_the_overlay(cx: &mut TestAppContext) {
    let mut harness = harness(cx, enable_buttons(&[TitleBarButtonId::LogLibrary]));
    harness.visual.simulate_resize(size(px(1400.0), px(1000.0)));
    assert!(
        harness.wait_shown(LOG_LIBRARY_BUTTON_ID),
        "the enabled log-library button is laid out"
    );
    assert!(harness.click(LOG_LIBRARY_BUTTON_ID));
    assert!(
        harness.shown(log_library::OVERLAY_ID),
        "clicking log-library-open opens the log library overlay"
    );
}

#[gpui_kit::test]
fn pressing_escape_closes_the_log_library_overlay_without_panicking(cx: &mut TestAppContext) {
    let mut harness = harness(cx, enable_buttons(&[TitleBarButtonId::LogLibrary]));
    harness.visual.simulate_resize(size(px(1400.0), px(1000.0)));
    assert!(
        harness.wait_shown(LOG_LIBRARY_BUTTON_ID),
        "the enabled log-library button is laid out"
    );
    assert!(harness.click(LOG_LIBRARY_BUTTON_ID));
    assert!(
        harness.shown(log_library::OVERLAY_ID),
        "clicking log-library-open opens the log library overlay"
    );
    harness.render();
    harness.visual.simulate_keystrokes("escape");
    harness.render();
    harness.visual.run_until_parked();
    assert!(
        !harness.shown(log_library::OVERLAY_ID),
        "pressing escape closes the log library overlay"
    );
    assert!(harness.read(|workspace, _| workspace.log_library_overlay().is_none()));
}

#[gpui_kit::test]
fn enabling_updates_opens_settings_on_the_updates_tab_when_idle(cx: &mut TestAppContext) {
    let mut harness = harness(cx, enable_buttons(&[TitleBarButtonId::Updates]));
    harness.visual.simulate_resize(size(px(1400.0), px(1000.0)));
    assert!(
        harness.wait_shown(UPDATES_BUTTON_ID),
        "the enabled updates button is laid out"
    );
    let status = harness.read(|workspace, cx| workspace.ui.update_manager.read(cx).state().status);
    assert_eq!(status, UpdateStatus::Idle, "the updater starts idle");
    assert!(harness.click(UPDATES_BUTTON_ID));
    harness.render();
    harness.read(|workspace, cx| {
        assert!(
            workspace.settings_is_open(),
            "clicking updates opens Settings when idle"
        );
        assert_eq!(
            workspace.ui.settings_page.read(cx).active_tab(),
            SettingsTab::Updates,
            "Settings opens on the Updates tab"
        );
    });
    assert!(harness.shown(SETTINGS_TAB_ID));
}

#[gpui_kit::test]
fn optional_buttons_keep_their_disabled_states_and_reopen_closed_tabs(cx: &mut TestAppContext) {
    let mut harness = harness(
        cx,
        enable_buttons(&[
            TitleBarButtonId::ReopenClosedTab,
            TitleBarButtonId::TerminalFind,
            TitleBarButtonId::CommandComposer,
            TitleBarButtonId::SplitRight,
            TitleBarButtonId::SplitDown,
        ]),
    );
    harness.visual.simulate_resize(size(px(1400.0), px(1000.0)));
    harness.render();
    for selector in [
        REOPEN_CLOSED_TAB_BUTTON_ID,
        TERMINAL_FIND_BUTTON_ID,
        COMMAND_COMPOSER_BUTTON_ID,
        SPLIT_RIGHT_BUTTON_ID,
        SPLIT_DOWN_BUTTON_ID,
    ] {
        assert!(
            harness.shown(selector),
            "{selector} is enabled in the layout"
        );
    }

    assert_eq!(harness.read(|workspace, _| workspace.tabs.len()), 1);
    assert!(
        harness.click(REOPEN_CLOSED_TAB_BUTTON_ID),
        "the disabled reopen button is still laid out"
    );
    assert_eq!(
        harness.read(|workspace, _| workspace.tabs.len()),
        1,
        "reopening with no closed tabs does nothing"
    );

    let second = harness.add_tab();
    harness.update(|workspace, window, cx| {
        assert!(
            workspace.finalize_close_panes(&[second], window, cx),
            "closing a tab records it for reopening"
        );
    });
    assert!(harness.read(|workspace, _| workspace.has_closed_tabs()));
    assert_eq!(harness.read(|workspace, _| workspace.tabs.len()), 1);
    assert!(harness.click(REOPEN_CLOSED_TAB_BUTTON_ID));
    harness.wait_until("the reopened tab", |harness| {
        harness.read(|workspace, _| workspace.tabs.len() == 2)
    });
    assert!(!harness.read(|workspace, _| workspace.has_closed_tabs()));

    assert!(harness.click(SETTINGS_OPEN_BUTTON_ID));
    harness.render();
    let (tabs_before, panes_before, active_tab) = harness.read(|workspace, _| {
        assert!(workspace.settings_is_open());
        (
            workspace.tabs.len(),
            workspace
                .splits
                .card_panes(workspace.tabs.active_id())
                .len(),
            workspace.tabs.active_id(),
        )
    });
    assert!(
        harness.click(TERMINAL_FIND_BUTTON_ID),
        "the find button stays laid out over Settings"
    );
    assert!(
        harness.click(COMMAND_COMPOSER_BUTTON_ID),
        "the composer button stays laid out over Settings"
    );
    assert!(harness.click(SPLIT_RIGHT_BUTTON_ID));
    assert!(harness.click(SPLIT_DOWN_BUTTON_ID));
    harness.render();
    harness.read(|workspace, cx| {
        assert!(
            !workspace.active_search_is_open(cx),
            "Find in terminal is disabled while Settings is open"
        );
        assert!(
            !workspace.ui.command_tools.composer.read(cx).is_open(),
            "the command composer is disabled while Settings is open"
        );
        assert!(
            !workspace.splits.is_split(active_tab),
            "the split actions are disabled while Settings is open"
        );
        assert_eq!(workspace.tabs.len(), tabs_before);
        assert_eq!(workspace.splits.card_panes(active_tab).len(), panes_before);
    });
}

#[gpui_kit::test]
fn the_five_new_keymap_actions_work_even_with_their_toolbar_buttons_hidden(
    cx: &mut TestAppContext,
) {
    {
        let mut harness = harness(cx, keymap_actions_config());
        assert!(!harness.shown("saved-connections-open"));
        harness.press(&action_chord(1));
        assert!(
            harness.read(|workspace, cx| workspace.ui.saved_connections.read(cx).is_open()),
            "SavedConnectionsOpen opens the saved connections dialog"
        );
    }
    {
        let mut harness = harness(cx, keymap_actions_config());
        assert!(!harness.shown(tunnel_page::OPEN_BUTTON_ID));
        harness.press(&action_chord(2));
        assert!(
            harness.read(|workspace, _| workspace.tunnel_page_is_open()),
            "TunnelsOpen opens Port Forwarding"
        );
    }
    {
        let mut harness = harness(cx, keymap_actions_config());
        assert!(!harness.shown(LOG_LIBRARY_BUTTON_ID));
        harness.press(&action_chord(3));
        assert!(
            harness.shown(log_library::OVERLAY_ID),
            "LogLibraryOpen opens the log library"
        );
    }
    {
        let mut harness = harness(cx, keymap_actions_config());
        assert!(!harness.shown(COLLAPSED_TABS_TRIGGER_ID));
        harness.press(&action_chord(4));
        assert!(
            harness.shown(COLLAPSED_TABS_PANEL_ID),
            "CollapsedTabsToggle opens the collapsed-tabs panel"
        );
    }
    {
        let mut harness = harness(cx, keymap_actions_config());
        assert!(!harness.shown(TAB_PICKER_BUTTON_ID));
        harness.press(&action_chord(5));
        assert!(
            harness.shown("tab-picker-panel"),
            "TabPickerOpen opens the tab picker"
        );
    }
}
