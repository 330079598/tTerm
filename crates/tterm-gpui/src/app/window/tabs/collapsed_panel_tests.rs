//! The collapsed tabs over a real workspace window.
//!
//! Each test drives the production window: the funnel among the title bar's
//! right tools, the menu row that puts a card away, the set the panel lists, and
//! the content a reopened card replays. The window in these tests cannot save
//! its workspace, so the panel keeps its sets in memory and never reads or
//! writes the user's database.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    App, Bounds, Context, Entity, Modifiers, MouseButton, Pixels, TestAppContext,
    VisualTestContext, Window,
};
use tterm_core::config::AppConfig;
use tterm_core::workspace::collapsed_tabs::{CollapsedGroup, CollapsedSet};
use tterm_core::workspace::pane_templates::LayoutShape;
use tterm_core::workspace::tab::{Tab, TabType};
use tterm_core::workspace::tab_groups::SplitOrientation;
use tterm_core::workspace::tabs_state::reopen::history::closed_tab_snapshot;
use tterm_terminal::terminal::Terminal;
use tterm_ui::components::toast::ToastVariant;

static NEXT_FALLBACK_CASE: AtomicU32 = AtomicU32::new(1);

use crate::app::command::TabLaunch;
use crate::app::runtime::{GpuiRuntime, test_runtime};
use crate::app::test_support::quiet_child;
use crate::app::window::Prototype;
use crate::app::window::connections::tunnel_page::OPEN_BUTTON_ID as TUNNEL_PAGE_OPEN_BUTTON_ID;
use crate::app::window::session::split_session_tests::make_workspace_with;
use crate::app::window::session::split_state::Edge;
use crate::app::window::settings::settings_page::SETTINGS_OPEN_BUTTON_ID;
use crate::app::window::tabs::tab_context_menu::{TabMenuState, TabMenuTarget, actions};
use crate::app::window::tools::command_tools::COMMAND_LIBRARY_BUTTON_ID;
use crate::collapsed_tabs::panel::{
    COLLAPSED_TABS_BACKDROP_ID, COLLAPSED_TABS_CLEAR_ALL_ID, COLLAPSED_TABS_CLEAR_CANCEL_ID,
    COLLAPSED_TABS_COLLAPSE_ALL_ID, COLLAPSED_TABS_EMPTY_SEARCH_ID,
    COLLAPSED_TABS_FILTER_PINNED_ID, COLLAPSED_TABS_PANEL_ID, COLLAPSED_TABS_SEARCH_CLEAR_ID,
    COLLAPSED_TABS_SEARCH_INPUT_ID, COLLAPSED_TABS_SEARCH_TOGGLE_ID,
};
use crate::collapsed_tabs::set_item::{
    COLLAPSED_GROUP_DELETE_PREFIX, COLLAPSED_GROUP_PIN_PREFIX, COLLAPSED_GROUP_RESTORE_PREFIX,
    COLLAPSED_SET_DELETE_PREFIX, COLLAPSED_SET_PIN_PREFIX, COLLAPSED_SET_RENAME_CONFIRM_ID,
    COLLAPSED_SET_RENAME_INPUT_ID, COLLAPSED_SET_RENAME_PREFIX, COLLAPSED_SET_RESTORE_PREFIX,
};
use crate::collapsed_tabs::trigger::COLLAPSED_TABS_TRIGGER_ID;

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

fn harness<'a>(cx: &'a mut TestAppContext) -> Harness<'a> {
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
    let (root, visual) = cx.add_window_view(|_, cx| {
        make_workspace_with(&runtime, events, quiet_child(), AppConfig::default(), cx)
    });
    Harness {
        _runtime: runtime,
        root,
        visual,
    }
}

fn local_saved_tab(id: &str, connection: serde_json::Value) -> Tab {
    serde_json::from_value(serde_json::json!({
        "id": id,
        "title": "Shell",
        "type": "terminal",
        "connection": connection,
    }))
    .expect("local saved tab")
}

fn closed_group(
    id: &str,
    tabs: Vec<Tab>,
    shape: LayoutShape,
    active_index: usize,
) -> CollapsedGroup {
    let tabs = tabs
        .iter()
        .map(|tab| closed_tab_snapshot(tab).expect("session tab snapshot"))
        .collect::<Vec<_>>();
    CollapsedGroup {
        id: id.to_string(),
        content_keys: vec![None; tabs.len()],
        tabs,
        shape,
        active_index,
        pinned: false,
    }
}

fn collapsed_set(id: &str, groups: Vec<CollapsedGroup>, pinned: bool) -> CollapsedSet {
    CollapsedSet {
        id: id.to_string(),
        collapsed_at: 1,
        groups,
        pinned,
        name: None,
        updated_at: None,
    }
}

fn fallback_case_dir() -> std::path::PathBuf {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/collapsed-panel-fallback-tests")
        .join(format!(
            "{}-{}",
            std::process::id(),
            NEXT_FALLBACK_CASE.fetch_add(1, Ordering::Relaxed)
        ));
    std::fs::create_dir_all(&dir).expect("create test directory");
    dir
}

fn untrusted_shell_script(marker: &std::path::Path) -> String {
    let script = marker.with_extension(if cfg!(windows) { "cmd" } else { "sh" });
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(
            &script,
            format!("#!/bin/sh\ntouch '{}'\n", marker.display()),
        )
        .expect("write test script");
        let mut permissions = std::fs::metadata(&script)
            .expect("script metadata")
            .permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&script, permissions).expect("make script executable");
    }
    #[cfg(windows)]
    {
        std::fs::write(
            &script,
            format!("@echo off\r\necho executed > \"{}\"\r\n", marker.display()),
        )
        .expect("write test script");
    }
    script.to_string_lossy().into_owned()
}

impl Harness<'_> {
    fn update<R>(
        &mut self,
        run: impl FnOnce(&mut Prototype, &mut Window, &mut Context<Prototype>) -> R,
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

    fn click(&mut self, id: &str) -> bool {
        let Some(bounds) = self.bounds(id) else {
            return false;
        };
        self.click_at(bounds.center());
        true
    }

    fn click_backdrop(&mut self) -> bool {
        let Some(bounds) = self.bounds(COLLAPSED_TABS_BACKDROP_ID) else {
            return false;
        };
        let target = gpui_kit::point(
            bounds.origin.x + gpui_kit::px(8.0),
            bounds.origin.y + bounds.size.height - gpui_kit::px(8.0),
        );
        self.click_at(target);
        true
    }

    fn click_at(&mut self, point: gpui_kit::Point<Pixels>) {
        self.visual
            .simulate_mouse_down(point, MouseButton::Left, Modifiers::default());
        self.visual
            .simulate_mouse_up(point, MouseButton::Left, Modifiers::default());
        self.visual.run_until_parked();
        self.render();
    }

    /// Adds a session card and leaves the tab that had the keyboard in front.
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

    /// Opens the configured default shell, which a collapse can restore.
    fn restorable_tab(&mut self) -> usize {
        self.update(|workspace, window, cx| {
            workspace.new_tab(window, cx);
            workspace.tabs.active_id()
        })
    }

    /// Adds a card that runs no process, for a menu opened on a second tab.
    fn placeholder_tab(&mut self, title: &str) -> usize {
        let title = title.to_string();
        self.update(|workspace, _, cx| {
            let previous = workspace.tabs.active_id();
            let saved_id = workspace.next_saved_id();
            let saved = Tab::new(saved_id, title, TabType::Terminal);
            let launch = TabLaunch::unsupported(saved, "A test card with no session.".to_string());
            workspace.tabs.push(|id| {
                workspace
                    .factory
                    .open_launch(id, launch, &workspace.ui.locale, cx)
            });
            let id = workspace.tabs.active_id();
            workspace.splits.open(id);
            workspace.tabs.select(previous);
            id
        })
    }

    fn card_ids(&mut self) -> Vec<usize> {
        self.update(|workspace, _, _| workspace.splits.card_active_ids())
    }

    fn restore_set(&mut self, set: &CollapsedSet) {
        let set = set.clone();
        self.update(|workspace, window, cx| {
            let view = workspace.ui.collapsed_tabs.view.clone();
            view.update(cx, |view, cx| view.set_sets(vec![set.clone()], cx));
            workspace.restore_collapsed_set(set, window, cx);
        });
    }

    fn toasts(&mut self) -> Vec<(ToastVariant, String, Option<String>)> {
        self.read(|workspace, cx| {
            workspace
                .ui
                .toast_center
                .read(cx)
                .entries()
                .iter()
                .map(|entry| {
                    (
                        entry.item.variant,
                        entry.item.title.clone(),
                        entry.item.description.clone(),
                    )
                })
                .collect()
        })
    }

    fn has_dim_banner(&mut self, tab: usize) -> bool {
        let model = self.model(tab);
        let snapshot = model.snapshot();
        snapshot
            .rows()
            .iter()
            .flat_map(|row| row.cells())
            .any(|cell| cell.ch == '─' && cell.attributes.dim)
    }

    fn tab_ids(&mut self) -> Vec<usize> {
        self.read(|workspace, _| workspace.tabs.ordered().map(|(id, _)| id).collect())
    }

    fn active_id(&mut self) -> usize {
        self.read(|workspace, _| workspace.tabs.active_id())
    }

    fn tab_count(&mut self) -> usize {
        self.read(|workspace, _| workspace.tabs.len())
    }

    fn has_closed_tabs(&mut self) -> bool {
        self.read(|workspace, _| workspace.has_closed_tabs())
    }

    fn sets(&mut self) -> Vec<CollapsedSet> {
        self.read(|workspace, cx| workspace.ui.collapsed_tabs.view.read(cx).sets().to_vec())
    }

    fn stored_content_keys(&mut self) -> Vec<String> {
        self.read(|workspace, _| workspace.collapsed_stored_content_keys())
    }

    fn stored_sets(&mut self) -> Vec<CollapsedSet> {
        self.read(|workspace, _| workspace.collapsed_stored_sets())
    }

    /// Right-clicks the card of `tab` and clicks the menu row `action` names.
    fn click_menu_row(&mut self, tab: usize, action: &str) {
        let card: &'static str = Box::leak(format!("session-tab-{tab}").into_boxed_str());
        self.render();
        let bounds = self
            .visual
            .debug_bounds(card)
            .unwrap_or_else(|| panic!("{card} should be laid out"));
        self.visual
            .simulate_mouse_down(bounds.center(), MouseButton::Right, Modifiers::default());
        self.visual
            .simulate_mouse_up(bounds.center(), MouseButton::Right, Modifiers::default());
        self.visual.update(|window, cx| window.render_frame(cx));
        let index = self.menu_row_index(tab, action);
        let row: &'static str = Box::leak(format!("tab-context-menu-row-{index}").into_boxed_str());
        let row_bounds = self
            .visual
            .debug_bounds(row)
            .unwrap_or_else(|| panic!("{row} should be laid out"));
        self.visual.simulate_mouse_down(
            row_bounds.center(),
            MouseButton::Left,
            Modifiers::default(),
        );
        self.visual
            .simulate_mouse_up(row_bounds.center(), MouseButton::Left, Modifiers::default());
        self.visual.run_until_parked();
        self.render();
    }

    fn menu_row_index(&mut self, tab: usize, action: &str) -> usize {
        self.read(|workspace, cx| {
            let state = TabMenuState::new(workspace, tab);
            actions(
                workspace.ui.locale.read(cx),
                TabMenuTarget::Session(tab),
                state,
            )
            .iter()
            .position(|row| row.action == action)
            .unwrap_or_else(|| panic!("the tab menu offers {action}"))
        })
    }

    /// A live terminal model, for writing the output a test expects.
    fn model(&mut self, tab: usize) -> Arc<Terminal> {
        self.read(|workspace, _| {
            workspace
                .tabs
                .get(tab)
                .and_then(|entry| entry.binding.as_ref())
                .and_then(|binding| binding.session())
                .map(|session| session.model())
        })
        .expect("the tab has a live session")
    }

    /// Writes output the way a program on the terminal would.
    fn write(&mut self, tab: usize, text: &str) {
        let model = self.model(tab);
        model.write(text.as_bytes());
        self.visual.run_until_parked();
    }

    fn model_text(&mut self, tab: usize) -> String {
        self.model(tab).buffer_text()
    }

    /// Pumps until `done` holds, or the deadline passes.
    ///
    /// The panel answers a button with a deferred window update, so a click
    /// lands one pump later than the mouse up that caused it.
    fn wait_until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if done(self) {
                return true;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            self.visual.run_until_parked();
            self.render();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn pane_focused(&mut self) -> bool {
        self.update(|workspace, window, cx| {
            workspace
                .tabs
                .active()
                .view
                .read(cx)
                .focus_handle()
                .is_focused(window)
        })
    }
}

#[gpui_kit::test]
fn reloading_collapsed_tabs_replaces_the_panel_with_stored_sets(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let active = harness.active_id();
    harness.update(|workspace, window, cx| workspace.collapse_tab(active, window, cx));
    let stored = harness.stored_sets();
    assert_eq!(stored.len(), 1);
    assert_eq!(harness.sets().len(), 1);

    harness.update(|workspace, _, cx| {
        workspace
            .ui
            .collapsed_tabs
            .view
            .update(cx, |view, cx| view.set_sets(Vec::new(), cx));
    });
    assert!(harness.sets().is_empty());

    harness.update(|workspace, _, cx| workspace.reload_collapsed_tabs(cx));
    harness.wait_until("the reloaded set", |harness| harness.sets().len() == 1);
    assert_eq!(harness.sets(), stored);
}

#[gpui_kit::test]
fn the_funnel_trigger_stays_among_the_title_bar_tools_after_collapsing(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    harness.render();
    assert!(
        harness.shown(COLLAPSED_TABS_TRIGGER_ID),
        "the trigger is in the title bar"
    );
    // Port Forwarding moved out of the title bar's right tools into the strip,
    // and the funnel took its old slot, so the row reads saved connections,
    // command library, Port Forwarding, the funnel, Settings.
    let saved = harness
        .bounds("saved-connections-open")
        .expect("the saved-connections entry is laid out");
    let library = harness
        .bounds(COMMAND_LIBRARY_BUTTON_ID)
        .expect("the command library entry is laid out");
    let tunnels = harness
        .bounds(TUNNEL_PAGE_OPEN_BUTTON_ID)
        .expect("the Port Forwarding entry is laid out");
    let trigger = harness
        .bounds(COLLAPSED_TABS_TRIGGER_ID)
        .expect("the trigger is laid out");
    let settings = harness
        .bounds(SETTINGS_OPEN_BUTTON_ID)
        .expect("the Settings entry is laid out");
    assert!(
        tunnels.left() > saved.left(),
        "Port Forwarding follows saved connections"
    );
    assert!(
        tunnels.left() > library.left(),
        "Port Forwarding follows the command library"
    );
    assert!(
        trigger.left() > tunnels.right(),
        "the funnel sits to the right of Port Forwarding"
    );
    assert!(
        settings.left() > trigger.right(),
        "Settings follows the funnel"
    );

    let last_card = *harness.card_ids().last().expect("the window has a card");
    let card = harness
        .bounds(&format!("session-tab-{last_card}"))
        .expect("the card is laid out");
    assert!(
        trigger.origin.x >= card.origin.x + card.size.width,
        "the trigger sits to the right of the tabs"
    );

    assert!(
        harness.click(COLLAPSED_TABS_TRIGGER_ID),
        "the trigger is hittable"
    );
    let panel = harness
        .bounds(COLLAPSED_TABS_PANEL_ID)
        .expect("the panel opens");
    assert!(
        panel.top() >= trigger.bottom(),
        "the right-anchored panel drops below the row that holds the funnel"
    );
    assert!(
        trigger.center().x > panel.left() && trigger.center().x < panel.right(),
        "the funnel sits over the panel it opens"
    );
    assert!(
        harness.click(COLLAPSED_TABS_TRIGGER_ID),
        "the trigger closes it"
    );
    assert!(
        !harness.shown(COLLAPSED_TABS_PANEL_ID),
        "a second click puts the panel away"
    );

    let active = harness.active_id();
    harness.update(|workspace, window, cx| workspace.collapse_tab(active, window, cx));
    assert_eq!(harness.bounds(COLLAPSED_TABS_TRIGGER_ID), Some(trigger));
    assert!(!harness.shown(COLLAPSED_TABS_PANEL_ID));
    assert_eq!(harness.sets().len(), 1);
    assert_eq!(
        harness.tab_count(),
        1,
        "collapsing the last card leaves a fresh tab open"
    );
}

#[gpui_kit::test]
fn collapsing_from_the_menu_skips_the_undo_history_and_reopens_at_the_end(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let kept = harness.placeholder_tab("notes");
    let collapsed = harness.active_id();
    assert_ne!(collapsed, kept);
    let before = harness.tab_ids();

    harness.click_menu_row(collapsed, "collapse-tab");
    assert_eq!(harness.tab_count(), 1, "only the kept card is left");
    assert!(
        harness.read(|workspace, _| workspace.tabs.get(collapsed).is_none()),
        "the collapsed card left the strip"
    );
    assert!(
        !harness.has_closed_tabs(),
        "a collapsed card is not a closing to undo"
    );

    let sets = harness.sets();
    assert_eq!(sets.len(), 1);
    assert_eq!(sets[0].groups.len(), 1, "one card makes one group");
    let group = sets[0].groups[0].id.clone();

    assert!(harness.click(COLLAPSED_TABS_TRIGGER_ID));
    assert!(harness.shown(COLLAPSED_TABS_PANEL_ID), "the panel opens");
    assert!(
        harness.click(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}{group}")),
        "the group's restore row opens it"
    );
    assert!(harness.wait_until("the reopened card", |harness| harness.tab_count() == 2));
    assert!(harness.sets().is_empty(), "the emptied set goes with it");
    assert_eq!(harness.tab_count(), 2, "the card is back");

    let reopened = harness
        .tab_ids()
        .into_iter()
        .find(|id| !before.contains(id))
        .expect("the reopened card");
    assert_eq!(
        harness.card_ids().last().copied(),
        Some(reopened),
        "the reopened card sits at the end of the bar"
    );
    assert_eq!(
        harness.active_id(),
        reopened,
        "the reopened card takes the focus"
    );
}

#[gpui_kit::test]
fn collapsing_a_split_keeps_its_layout_and_asks_no_split_question(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let second = harness.add_tab();
    let extra = harness.placeholder_tab("notes");
    let first = harness
        .card_ids()
        .into_iter()
        .find(|id| *id != extra && *id != second)
        .expect("the first card");
    harness.update(|workspace, window, cx| {
        workspace.split_tab(second, first, Edge::Right, window, cx);
    });
    assert_eq!(
        harness.read(|workspace, _| workspace.splits.card_panes(first).len()),
        2,
        "the two sessions share one card"
    );
    let focused = harness.active_id();
    let active_index = harness.read(|workspace, _| {
        workspace
            .splits
            .card_panes(first)
            .iter()
            .position(|id| *id == focused)
            .unwrap_or(0)
    });

    harness.update(|workspace, window, cx| workspace.collapse_tab(first, window, cx));
    assert!(
        harness.read(|workspace, _| workspace.ui.lifecycle.close.is_none()),
        "a collapse never asks about the split it keeps"
    );
    assert_eq!(harness.tab_count(), 1, "the other card is left");
    let sets = harness.sets();
    assert_eq!(sets.len(), 1);
    let group = sets[0].groups[0].clone();
    assert_eq!(group.tabs.len(), 2, "the split is kept whole");
    assert!(
        matches!(group.shape, LayoutShape::Split { .. }),
        "the set keeps the split shape"
    );
    assert_eq!(group.active_index, active_index);

    assert!(harness.click(COLLAPSED_TABS_TRIGGER_ID));
    assert!(harness.click(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}{}", group.id)));
    assert!(
        harness.wait_until("both panes to open again", |harness| harness.tab_count()
            == 3)
    );
    let reopened = harness
        .card_ids()
        .into_iter()
        .find(|id| *id != extra)
        .expect("the reopened card");
    assert_eq!(
        harness.read(|workspace, _| workspace.splits.card_panes(reopened).len()),
        2,
        "the reopened card is still a split"
    );
}

#[gpui_kit::test]
fn collapse_all_puts_every_card_away_and_restore_all_opens_them_again(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let second = harness.add_tab();
    assert_eq!(harness.card_ids().len(), 2);

    assert!(harness.click(COLLAPSED_TABS_TRIGGER_ID));
    assert!(harness.shown(COLLAPSED_TABS_COLLAPSE_ALL_ID));
    assert!(
        harness.click(COLLAPSED_TABS_COLLAPSE_ALL_ID),
        "Collapse All is enabled with cards to put away"
    );
    assert!(
        !harness.shown(COLLAPSED_TABS_PANEL_ID),
        "Collapse All closes the panel"
    );
    assert!(
        harness.wait_until("every card to be put away", |harness| harness.tab_count()
            == 1)
    );
    assert_eq!(harness.tab_count(), 1, "a fresh shell tab is left open");
    let sets = harness.sets();
    assert_eq!(sets.len(), 1, "every card goes into one set");
    assert_eq!(sets[0].groups.len(), 2, "each card is its own group");
    let set = sets[0].clone();
    let fresh = harness.active_id();

    assert!(harness.click(COLLAPSED_TABS_TRIGGER_ID));
    assert!(harness.click(&format!("{COLLAPSED_SET_RESTORE_PREFIX}{}", set.id)));
    assert!(
        harness.wait_until("both cards to open again", |harness| harness.tab_count()
            == 3)
    );
    assert!(harness.sets().is_empty());
    assert_eq!(harness.tab_count(), 3, "both cards are back");
    let cards = harness.card_ids();
    assert_eq!(cards.len(), 3);
    assert_eq!(cards[0], fresh, "the fresh shell keeps its place");
    assert!(
        cards[1] > second && cards[2] > second,
        "the reopened cards are new ones"
    );
    assert_eq!(
        harness.active_id(),
        cards[1],
        "the first reopened card takes the focus"
    );
}

#[gpui_kit::test]
fn deleting_a_group_or_a_set_drops_the_content_it_kept(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let active = harness.active_id();
    harness.write(active, "first-marker\r\n");
    harness.update(|workspace, window, cx| workspace.collapse_tab(active, window, cx));
    assert_eq!(
        harness.stored_content_keys().len(),
        1,
        "the terminal's content was kept"
    );

    let set = harness.sets()[0].clone();
    let group = set.groups[0].id.clone();
    assert!(harness.click(COLLAPSED_TABS_TRIGGER_ID));
    assert!(harness.click(&format!("{COLLAPSED_GROUP_DELETE_PREFIX}{group}")));
    assert!(harness.wait_until("the group to go", |harness| harness.sets().is_empty()));
    assert!(harness.sets().is_empty(), "the emptied set goes too");
    assert!(
        harness.stored_content_keys().is_empty(),
        "removing the group pruned its content"
    );

    assert!(!harness.shown(&format!("{COLLAPSED_SET_DELETE_PREFIX}{}", set.id)));
    let fresh = harness.active_id();
    harness.write(fresh, "second-marker\r\n");
    harness.update(|workspace, window, cx| workspace.collapse_tab(fresh, window, cx));
    let set = harness.sets()[0].clone();
    assert_eq!(harness.stored_content_keys().len(), 1);
    assert!(harness.click(&format!("{COLLAPSED_SET_DELETE_PREFIX}{}", set.id)));
    assert!(harness.wait_until("the set to go", |harness| harness.sets().is_empty()));
    assert!(harness.sets().is_empty());
    assert!(
        harness.stored_content_keys().is_empty(),
        "removing the set pruned its content"
    );
}

#[gpui_kit::test]
fn collapsed_content_replays_as_restored_history(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    // A tab started from the configured shell reopens from its saved fields;
    // one started from an explicit program is the inert case.
    let active = harness.restorable_tab();
    harness.write(active, "collapsed-marker\r\n");
    assert!(harness.model_text(active).contains("collapsed-marker"));

    harness.update(|workspace, window, cx| workspace.collapse_tab(active, window, cx));
    let after_collapse = harness.tab_ids();
    assert!(
        !after_collapse.contains(&active),
        "the captured terminal is gone from the strip"
    );
    let group = harness.sets()[0].groups[0].clone();
    assert_eq!(
        group.content_keys.len(),
        1,
        "the group names the content it kept"
    );
    assert_eq!(
        group.content_keys[0].as_deref(),
        harness.stored_content_keys().first().map(String::as_str),
        "the set and the storage name the same key"
    );

    assert!(harness.click(COLLAPSED_TABS_TRIGGER_ID));
    assert!(harness.click(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}{}", group.id)));
    assert!(harness.wait_until("the reopened card", |harness| harness.tab_count() == 2));
    let reopened = harness
        .tab_ids()
        .into_iter()
        .find(|id| !after_collapse.contains(id))
        .expect("the reopened card");
    let replayed = harness.model_text(reopened);
    assert!(
        replayed.contains("collapsed-marker"),
        "the reopened terminal replays what the old one showed: {replayed}"
    );
    assert!(
        harness.stored_content_keys().is_empty(),
        "the content is dropped once it is replayed"
    );
}

#[gpui_kit::test]
fn escape_closes_the_panel_without_reaching_the_terminal(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    harness.update(|workspace, window, cx| workspace.focus_active_pane(window, cx));
    assert!(harness.pane_focused(), "the terminal holds the keyboard");
    assert!(harness.click(COLLAPSED_TABS_TRIGGER_ID));
    assert!(harness.shown(COLLAPSED_TABS_PANEL_ID));

    harness.visual.simulate_keystrokes("escape");
    harness.visual.run_until_parked();
    harness.render();
    assert!(
        !harness.shown(COLLAPSED_TABS_PANEL_ID),
        "Escape closes the panel"
    );
    assert!(
        harness.wait_until("the pane to take the keyboard back", |harness| harness
            .pane_focused()),
        "the active terminal has the keyboard again"
    );
}

#[gpui_kit::test]
fn clicking_the_drag_region_keeps_the_panel_open_and_the_backdrop_closes_it(
    cx: &mut TestAppContext,
) {
    let mut harness = harness(cx);
    assert!(harness.click(COLLAPSED_TABS_TRIGGER_ID));
    assert!(harness.shown(COLLAPSED_TABS_PANEL_ID));

    let platform = crate::app_window::Platform::current();
    let app_handles_drag = harness.visual.update(|window, _| {
        let server_decorations = matches!(platform, crate::app_window::Platform::Linux)
            && matches!(window.window_decorations(), gpui_kit::Decorations::Server);
        crate::app_window::chrome::titlebar::layout(
            platform,
            server_decorations,
            window.is_fullscreen(),
        )
        .drag
    });
    let _ = crate::app_window::chrome::titlebar::take_window_move_hits();

    assert!(
        harness.click("window-drag-region"),
        "the title-bar drag region is laid out"
    );
    let move_hits = crate::app_window::chrome::titlebar::take_window_move_hits();
    if app_handles_drag {
        assert!(
            harness.shown(COLLAPSED_TABS_PANEL_ID),
            "clicking the drag region keeps the panel open"
        );
    } else {
        assert!(
            !harness.shown(COLLAPSED_TABS_PANEL_ID),
            "without an app drag region the backdrop receives the click"
        );
        assert!(harness.click(COLLAPSED_TABS_TRIGGER_ID));
        assert!(harness.shown(COLLAPSED_TABS_PANEL_ID));
    }
    let drags_through_mouse_handler = app_handles_drag
        && matches!(
            platform,
            crate::app_window::Platform::MacOs | crate::app_window::Platform::Linux
        );
    assert_eq!(
        move_hits,
        usize::from(drags_through_mouse_handler),
        "the drag region uses the platform's real drag path"
    );

    assert!(harness.click_backdrop(), "the backdrop is laid out");
    assert!(
        !harness.shown(COLLAPSED_TABS_PANEL_ID),
        "clicking another part of the backdrop closes the panel"
    );
}

#[gpui_kit::test]
fn restoring_a_pinned_set_keeps_it_and_replays_scrollback_again(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let active = harness.restorable_tab();
    harness.write(active, "pinned-marker\r\n");
    harness.update(|workspace, window, cx| workspace.collapse_tab(active, window, cx));
    let set = harness.sets()[0].clone();
    let keys = harness.stored_content_keys();
    assert_eq!(keys.len(), 1);

    assert!(harness.click(COLLAPSED_TABS_TRIGGER_ID));
    assert!(harness.click(&format!("{COLLAPSED_SET_PIN_PREFIX}{}", set.id)));
    assert!(harness.wait_until("the set to be pinned", |harness| {
        harness.sets().first().is_some_and(|set| set.pinned)
    }));

    let before = harness.tab_ids();
    assert!(harness.click(&format!("{COLLAPSED_SET_RESTORE_PREFIX}{}", set.id)));
    assert!(harness.wait_until("the first pinned restore", |harness| {
        harness.tab_count() == before.len() + 1
    }));
    assert_eq!(harness.sets().len(), 1, "the pinned set stays listed");
    assert_eq!(harness.sets()[0].id, set.id);
    assert_eq!(
        harness.stored_content_keys(),
        keys,
        "the pinned set keeps its scrollback after one restore"
    );
    let reopened = harness
        .tab_ids()
        .into_iter()
        .find(|id| !before.contains(id))
        .expect("the reopened card");
    assert!(
        harness.model_text(reopened).contains("pinned-marker"),
        "the first restore replays the saved scrollback"
    );

    assert!(harness.click(&format!("{COLLAPSED_SET_RESTORE_PREFIX}{}", set.id)));
    assert!(harness.wait_until("the second pinned restore", |harness| {
        harness.tab_count() == before.len() + 2
    }));
    assert_eq!(harness.sets().len(), 1, "the pinned set stays listed again");
    assert_eq!(
        harness.stored_content_keys(),
        keys,
        "the pinned set still keeps its scrollback for later restores"
    );
    let second = harness
        .tab_ids()
        .into_iter()
        .find(|id| !before.contains(id) && *id != reopened)
        .expect("the second reopened card");
    assert!(
        harness.model_text(second).contains("pinned-marker"),
        "the second restore replays the same saved scrollback"
    );
}

#[gpui_kit::test]
fn restoring_a_group_in_a_pinned_set_keeps_the_group_and_its_scrollback(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let active = harness.restorable_tab();
    harness.write(active, "group-marker\r\n");
    harness.update(|workspace, window, cx| workspace.collapse_tab(active, window, cx));
    let set = harness.sets()[0].clone();
    let group = set.groups[0].id.clone();
    let keys = harness.stored_content_keys();

    assert!(harness.click(COLLAPSED_TABS_TRIGGER_ID));
    assert!(harness.click(&format!("{COLLAPSED_SET_PIN_PREFIX}{}", set.id)));
    assert!(harness.wait_until("the set to be pinned", |harness| {
        harness.sets().first().is_some_and(|set| set.pinned)
    }));
    let before = harness.tab_ids();
    assert!(harness.click(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}{group}")));
    assert!(harness.wait_until("the first group restore", |harness| {
        harness.tab_count() == before.len() + 1
    }));
    assert_eq!(harness.sets().len(), 1);
    assert_eq!(harness.sets()[0].groups.len(), 1);
    assert_eq!(harness.stored_content_keys(), keys);
    let reopened = harness
        .tab_ids()
        .into_iter()
        .find(|id| !before.contains(id))
        .expect("the reopened card");
    assert!(harness.model_text(reopened).contains("group-marker"));

    assert!(harness.click(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}{group}")));
    assert!(harness.wait_until("the second group restore", |harness| {
        harness.tab_count() == before.len() + 2
    }));
    assert_eq!(harness.sets()[0].groups.len(), 1);
    assert_eq!(harness.stored_content_keys(), keys);
    let second = harness
        .tab_ids()
        .into_iter()
        .find(|id| !before.contains(id) && *id != reopened)
        .expect("the second reopened card");
    assert!(harness.model_text(second).contains("group-marker"));
}

#[gpui_kit::test]
fn clear_all_prunes_unpinned_sets_and_keeps_pinned_ones_with_their_scrollback(
    cx: &mut TestAppContext,
) {
    let mut harness = harness(cx);
    let first = harness.restorable_tab();
    harness.write(first, "keep-marker\r\n");
    harness.update(|workspace, window, cx| workspace.collapse_tab(first, window, cx));
    let pinned_set = harness.sets()[0].clone();

    let second = harness.restorable_tab();
    harness.write(second, "drop-marker\r\n");
    harness.update(|workspace, window, cx| workspace.collapse_tab(second, window, cx));
    assert_eq!(harness.sets().len(), 2);
    let unpinned_set = harness.sets()[0].clone();
    assert_eq!(harness.stored_content_keys().len(), 2);
    let pinned_key = pinned_set.groups[0].content_keys[0]
        .clone()
        .expect("the pinned set names its content");
    let unpinned_key = unpinned_set.groups[0].content_keys[0]
        .clone()
        .expect("the unpinned set names its content");
    assert_ne!(pinned_key, unpinned_key);

    assert!(harness.click(COLLAPSED_TABS_TRIGGER_ID));
    assert!(harness.click(&format!("{COLLAPSED_SET_PIN_PREFIX}{}", pinned_set.id)));
    assert!(
        harness.wait_until("the older set to pin to the top", |harness| {
            let sets = harness.sets();
            sets.len() == 2 && sets[0].id == pinned_set.id && sets[0].pinned
        })
    );

    assert!(harness.click(COLLAPSED_TABS_CLEAR_ALL_ID));
    assert_eq!(harness.sets().len(), 2, "the first click only confirms");
    assert!(harness.shown(COLLAPSED_TABS_CLEAR_CANCEL_ID));
    assert!(harness.click(COLLAPSED_TABS_CLEAR_CANCEL_ID));
    assert_eq!(harness.sets().len(), 2, "Cancel keeps every set");
    assert!(!harness.shown(COLLAPSED_TABS_CLEAR_CANCEL_ID));

    assert!(harness.click(COLLAPSED_TABS_CLEAR_ALL_ID));
    assert!(harness.click(COLLAPSED_TABS_CLEAR_ALL_ID));
    assert!(
        harness.wait_until("Clear All to drop the unpinned set", |harness| {
            let sets = harness.sets();
            sets.len() == 1 && sets[0].id == pinned_set.id
        })
    );
    assert_eq!(harness.stored_sets().len(), 1);
    assert_eq!(harness.stored_content_keys(), vec![pinned_key]);
    assert!(!harness.stored_content_keys().contains(&unpinned_key));
}

#[gpui_kit::test]
fn renaming_a_set_updates_its_title_persists_and_clears_back_to_the_timestamp(
    cx: &mut TestAppContext,
) {
    let mut harness = harness(cx);
    let active = harness.restorable_tab();
    harness.write(active, "rename-marker\r\n");
    harness.update(|workspace, window, cx| workspace.collapse_tab(active, window, cx));
    let set = harness.sets()[0].clone();

    assert!(harness.click(COLLAPSED_TABS_TRIGGER_ID));
    assert!(harness.click(&format!("{COLLAPSED_SET_RENAME_PREFIX}{}", set.id)));
    assert!(harness.shown(COLLAPSED_SET_RENAME_INPUT_ID));
    harness.visual.simulate_keystrokes("o p s enter");
    harness.visual.run_until_parked();
    assert!(harness.wait_until("the rename to persist", |harness| {
        harness.sets()[0].name.as_deref() == Some("ops")
    }));
    assert_eq!(harness.stored_sets()[0].name.as_deref(), Some("ops"));

    assert!(harness.click(&format!("{COLLAPSED_SET_RENAME_PREFIX}{}", set.id)));
    harness.update(|workspace, window, cx| {
        let view = workspace.ui.collapsed_tabs.view.clone();
        view.update(cx, |view, cx| {
            let input = view
                .renaming
                .as_ref()
                .expect("the rename field is open")
                .input
                .clone();
            input.update(cx, |state, cx| state.set_value("   ", window, cx));
        });
    });
    assert!(harness.click(COLLAPSED_SET_RENAME_CONFIRM_ID));
    assert!(
        harness.wait_until("the cleared name to persist", |harness| {
            harness.sets()[0].name.is_none()
        })
    );
    assert_eq!(harness.stored_sets()[0].name, None);
}

#[gpui_kit::test]
fn escape_cancels_a_rename_before_it_closes_the_panel(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let active = harness.restorable_tab();
    harness.update(|workspace, window, cx| workspace.collapse_tab(active, window, cx));
    let set = harness.sets()[0].clone();

    assert!(harness.click(COLLAPSED_TABS_TRIGGER_ID));
    assert!(harness.click(&format!("{COLLAPSED_SET_RENAME_PREFIX}{}", set.id)));
    assert!(harness.shown(COLLAPSED_SET_RENAME_INPUT_ID));

    harness.visual.simulate_keystrokes("escape");
    harness.visual.run_until_parked();
    harness.render();
    assert!(
        harness.shown(COLLAPSED_TABS_PANEL_ID),
        "the first Escape cancels the rename without closing the panel"
    );
    assert!(!harness.shown(COLLAPSED_SET_RENAME_INPUT_ID));
    assert!(harness.sets()[0].name.is_none());

    harness.visual.simulate_keystrokes("escape");
    harness.visual.run_until_parked();
    harness.render();
    assert!(
        !harness.shown(COLLAPSED_TABS_PANEL_ID),
        "the second Escape closes the panel"
    );
}

#[gpui_kit::test]
fn restoring_a_missing_directory_uses_home_with_a_notice_and_keeps_the_pinned_set(
    cx: &mut TestAppContext,
) {
    let mut harness = harness(cx);
    let missing = format!("/{}-missing-collapsed-cwd", "tterm");
    let tab = local_saved_tab(
        "tab-pinned",
        serde_json::json!({
            "type": "terminal",
            "terminalShell": "auto",
            "cwd": missing,
        }),
    );
    let set = collapsed_set(
        "set-pinned",
        vec![closed_group(
            "group-pinned",
            vec![tab],
            LayoutShape::Pane,
            0,
        )],
        true,
    );
    let before = harness.tab_ids();
    harness.restore_set(&set);

    let reopened = harness
        .tab_ids()
        .into_iter()
        .find(|id| !before.contains(id))
        .expect("the reopened tab");
    assert!(
        harness.read(|workspace, _| {
            workspace
                .tabs
                .get(reopened)
                .and_then(|tab| tab.binding.as_ref())
                .and_then(|binding| binding.session())
                .is_some()
        }),
        "the degraded pane still opens a live shell"
    );
    let text = harness.model_text(reopened);
    assert!(
        text.contains("was not found on this device"),
        "the notice banner is in the model: {text}"
    );
    assert!(harness.has_dim_banner(reopened));

    let toasts = harness.toasts();
    assert_eq!(
        toasts.len(),
        1,
        "one summary toast for the degraded restore"
    );
    assert_eq!(toasts[0].0, ToastVariant::Default);
    assert_eq!(toasts[0].1, "Restored with default settings");
    assert_eq!(
        toasts[0].2.as_deref(),
        Some("Restored 1 tab; 1 used the default shell or home directory.")
    );

    let launched_cwd = harness.read(|workspace, _| {
        workspace
            .tabs
            .get(reopened)
            .and_then(|tab| tab.saved.connection.as_ref())
            .and_then(|connection| connection.saved_field("cwd"))
            .cloned()
    });
    assert_eq!(launched_cwd, None, "the launched tab starts from home");
    assert_eq!(harness.sets(), vec![set.clone()]);
    let saved_cwd = set.groups[0].tabs[0]
        .field("connection")
        .and_then(|connection| connection.get("cwd"))
        .and_then(serde_json::Value::as_str);
    assert_eq!(
        saved_cwd,
        Some(missing.as_str()),
        "a pinned set keeps the original machine's directory"
    );
}

#[gpui_kit::test]
fn restoring_an_unknown_custom_shell_never_runs_it_and_keeps_the_split(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let marker = fallback_case_dir().join("untrusted-shell-marker");
    let script = untrusted_shell_script(&marker);
    let unsupported = local_saved_tab(
        "tab-custom",
        serde_json::json!({
            "type": "terminal",
            "terminalShell": "custom",
            "terminalShellId": "not-on-this-device",
            "terminalShellCustomPath": script,
            "terminalShellCustomArgs": "",
        }),
    );
    let healthy = local_saved_tab(
        "tab-healthy",
        serde_json::json!({
            "type": "terminal",
            "terminalShell": "auto",
        }),
    );
    let shape = LayoutShape::Split {
        orientation: SplitOrientation::Horizontal,
        children: vec![LayoutShape::Pane, LayoutShape::Pane],
        sizes: vec![0.5, 0.5],
    };
    let set = collapsed_set(
        "set-split",
        vec![closed_group(
            "group-split",
            vec![unsupported, healthy],
            shape,
            0,
        )],
        false,
    );
    let before_tabs = harness.tab_ids();
    let before_cards = harness.card_ids();
    harness.restore_set(&set);

    let new_cards = harness
        .card_ids()
        .into_iter()
        .filter(|id| !before_cards.contains(id))
        .collect::<Vec<_>>();
    assert_eq!(new_cards.len(), 1, "the split reopens as one card");
    assert_eq!(
        harness.read(|workspace, _| workspace.splits.card_panes(new_cards[0]).len()),
        2,
        "both panes of the split stay open"
    );
    let new_tabs = harness
        .tab_ids()
        .into_iter()
        .filter(|id| !before_tabs.contains(id))
        .collect::<Vec<_>>();
    assert_eq!(new_tabs.len(), 2);
    for id in &new_tabs {
        assert!(
            harness.read(|workspace, _| {
                workspace
                    .tabs
                    .get(*id)
                    .and_then(|tab| tab.binding.as_ref())
                    .and_then(|binding| binding.session())
                    .is_some()
            }),
            "pane {id} opened a live shell"
        );
    }
    let degraded = new_tabs
        .iter()
        .copied()
        .find(|id| {
            harness
                .model_text(*id)
                .contains("Shell custom is unavailable on this device")
        })
        .expect("the degraded pane shows its notice");
    assert!(harness.has_dim_banner(degraded));
    assert!(
        !marker.exists(),
        "the untrusted synced custom shell path was never executed"
    );
    let custom_path = harness.read(|workspace, _| {
        workspace
            .tabs
            .get(degraded)
            .and_then(|tab| tab.saved.connection.as_ref())
            .and_then(|connection| connection.saved_field("terminalShellCustomPath"))
            .cloned()
    });
    assert_eq!(custom_path, None, "the launch drops the untrusted path");
    let toasts = harness.toasts();
    assert_eq!(toasts.len(), 1);
    assert_eq!(
        toasts[0].2.as_deref(),
        Some("Restored 2 tabs; 1 used the default shell or home directory.")
    );
}

#[gpui_kit::test]
fn restoring_many_degraded_tabs_pushes_only_one_aggregated_toast(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let groups = (0..3)
        .map(|index| {
            let connection = if index == 0 {
                serde_json::json!({
                    "type": "terminal",
                    "terminalShell": "auto",
                    "cwd": format!("/{}-missing-many-{index}", "tterm"),
                })
            } else if index == 1 {
                serde_json::json!({
                    "type": "terminal",
                    "terminalShell": "made-up",
                })
            } else {
                serde_json::json!({
                    "type": "terminal",
                    "terminalShell": "custom",
                    "terminalShellId": "gone",
                    "terminalShellCustomPath": "/untrusted/program",
                })
            };
            let tab = local_saved_tab(&format!("tab-{index}"), connection);
            closed_group(&format!("group-{index}"), vec![tab], LayoutShape::Pane, 0)
        })
        .collect::<Vec<_>>();
    let set = collapsed_set("set-many", groups, false);
    let before = harness.tab_ids();
    harness.restore_set(&set);

    let reopened = harness
        .tab_ids()
        .into_iter()
        .filter(|id| !before.contains(id))
        .count();
    assert_eq!(reopened, 3);
    let toasts = harness.toasts();
    assert_eq!(toasts.len(), 1, "three degraded panes still push one toast");
    assert_eq!(toasts[0].0, ToastVariant::Default);
    assert_eq!(toasts[0].1, "Restored with default settings");
    assert_eq!(
        toasts[0].2.as_deref(),
        Some("Restored 3 tabs; 3 used the default shell or home directory.")
    );
}

#[gpui_kit::test]
fn restoring_a_normal_local_tab_shows_no_fallback_notice_or_toast(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let dir = fallback_case_dir();
    let dir_text = dir.to_string_lossy().into_owned();
    let tab = local_saved_tab(
        "tab-normal",
        serde_json::json!({
            "type": "terminal",
            "terminalShell": "auto",
            "cwd": dir_text,
        }),
    );
    let set = collapsed_set(
        "set-normal",
        vec![closed_group(
            "group-normal",
            vec![tab],
            LayoutShape::Pane,
            0,
        )],
        false,
    );
    let before = harness.tab_ids();
    harness.restore_set(&set);

    let reopened = harness
        .tab_ids()
        .into_iter()
        .find(|id| !before.contains(id))
        .expect("the reopened tab");
    let text = harness.model_text(reopened);
    assert!(!text.contains("was not found on this device"), "{text}");
    assert!(!text.contains("is unavailable on this device"), "{text}");
    assert!(!harness.has_dim_banner(reopened));
    assert!(harness.toasts().is_empty());
    let launched_cwd = harness.read(|workspace, _| {
        workspace
            .tabs
            .get(reopened)
            .and_then(|tab| tab.saved.connection.as_ref())
            .and_then(|connection| connection.saved_field("cwd"))
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    });
    assert_eq!(launched_cwd.as_deref(), Some(dir_text.as_str()));
}

fn reopened_tab_id(harness: &mut Harness<'_>, before: &[usize]) -> usize {
    harness
        .tab_ids()
        .into_iter()
        .find(|id| !before.contains(id))
        .expect("a reopened tab")
}

#[gpui_kit::test]
fn pinning_one_tab_of_a_set_filters_restores_and_survives_clear_all(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let first = harness.active_id();
    harness.write(first, "pin-marker\r\n");
    let second = harness.restorable_tab();
    harness.write(second, "sibling-marker\r\n");
    assert_eq!(harness.card_ids().len(), 2);

    assert!(harness.click(COLLAPSED_TABS_TRIGGER_ID));
    assert!(harness.click(COLLAPSED_TABS_COLLAPSE_ALL_ID));
    assert!(harness.wait_until("the collapsed set", |harness| {
        harness
            .sets()
            .first()
            .is_some_and(|set| set.groups.len() == 2)
    }));
    let set = harness.sets()[0].clone();
    let pinned_group = set.groups[0].id.clone();
    let sibling_group = set.groups[1].id.clone();
    let pinned_key = set.groups[0].content_keys[0].clone().expect("pinned key");
    let sibling_key = set.groups[1].content_keys[0].clone().expect("sibling key");
    assert_eq!(harness.stored_content_keys().len(), 2);

    assert!(harness.click(COLLAPSED_TABS_TRIGGER_ID));
    assert!(harness.click(&format!("{COLLAPSED_GROUP_PIN_PREFIX}{pinned_group}")));
    assert!(
        harness.wait_until("the single tab to be pinned", |harness| {
            harness.sets().first().is_some_and(|set| {
                !set.pinned
                    && set
                        .groups
                        .iter()
                        .any(|group| group.id == pinned_group && group.pinned)
                    && set
                        .groups
                        .iter()
                        .any(|group| group.id == sibling_group && !group.pinned)
            })
        })
    );

    assert!(harness.shown(COLLAPSED_TABS_FILTER_PINNED_ID));
    assert!(harness.click(COLLAPSED_TABS_FILTER_PINNED_ID));
    assert!(harness.shown(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}{pinned_group}")));
    assert!(!harness.shown(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}{sibling_group}")));
    assert!(
        !harness.shown(&format!("{COLLAPSED_SET_DELETE_PREFIX}{}", set.id)),
        "the Pinned tab hides deleting a partially pinned set"
    );

    let before = harness.tab_ids();
    assert!(harness.click(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}{pinned_group}")));
    assert!(harness.wait_until("the first pinned restore", |harness| {
        harness.tab_count() == before.len() + 1
    }));
    let reopened = reopened_tab_id(&mut harness, &before);
    assert!(harness.model_text(reopened).contains("pin-marker"));
    assert_eq!(harness.sets()[0].groups.len(), 2, "the set stays listed");
    assert_eq!(
        harness.stored_content_keys().len(),
        2,
        "peeking keeps both scrollbacks"
    );

    let before_second = harness.tab_ids();
    assert!(harness.click(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}{pinned_group}")));
    assert!(harness.wait_until("the second pinned restore", |harness| {
        harness.tab_count() == before_second.len() + 1
    }));
    let second_reopened = reopened_tab_id(&mut harness, &before_second);
    assert!(harness.model_text(second_reopened).contains("pin-marker"));
    assert_eq!(harness.stored_content_keys().len(), 2);

    assert!(harness.click(COLLAPSED_TABS_CLEAR_ALL_ID));
    assert!(harness.click(COLLAPSED_TABS_CLEAR_ALL_ID));
    assert!(
        harness.wait_until("Clear All to prune the unpinned sibling", |harness| {
            harness
                .sets()
                .first()
                .is_some_and(|set| set.groups.len() == 1)
                && harness.stored_content_keys().len() == 1
        })
    );
    let kept = harness.sets();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].id, set.id);
    assert!(!kept[0].pinned);
    assert_eq!(kept[0].groups.len(), 1);
    assert_eq!(kept[0].groups[0].id, pinned_group);
    assert!(kept[0].groups[0].pinned);
    assert_eq!(harness.stored_sets(), kept);
    assert_eq!(harness.stored_content_keys(), vec![pinned_key]);
    assert!(!harness.stored_content_keys().contains(&sibling_key));

    let before_final = harness.tab_ids();
    assert!(harness.click(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}{pinned_group}")));
    assert!(
        harness.wait_until("the kept pinned group to restore again", |harness| {
            harness.tab_count() == before_final.len() + 1
        })
    );
    let final_reopened = reopened_tab_id(&mut harness, &before_final);
    assert!(
        harness.model_text(final_reopened).contains("pin-marker"),
        "the individually pinned scrollback survives Clear All"
    );
}

#[gpui_kit::test]
fn restoring_all_of_a_mixed_set_drops_and_prunes_unpinned_tabs(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let first = harness.active_id();
    harness.write(first, "pin-marker\r\n");
    let second = harness.restorable_tab();
    harness.write(second, "sibling-marker\r\n");

    assert!(harness.click(COLLAPSED_TABS_TRIGGER_ID));
    assert!(harness.click(COLLAPSED_TABS_COLLAPSE_ALL_ID));
    assert!(harness.wait_until("the collapsed set", |harness| {
        harness
            .sets()
            .first()
            .is_some_and(|set| set.groups.len() == 2)
    }));
    let set = harness.sets()[0].clone();
    let pinned_group = set.groups[0].id.clone();
    let pinned_key = set.groups[0].content_keys[0].clone().expect("pinned key");
    assert_eq!(harness.stored_content_keys().len(), 2);

    assert!(harness.click(COLLAPSED_TABS_TRIGGER_ID));
    assert!(harness.click(&format!("{COLLAPSED_GROUP_PIN_PREFIX}{pinned_group}")));
    assert!(
        harness.wait_until("the single tab to be pinned", |harness| {
            harness
                .sets()
                .first()
                .is_some_and(|set| set.groups[0].pinned)
        })
    );
    let before = harness.tab_ids();
    assert!(harness.click(&format!("{COLLAPSED_SET_RESTORE_PREFIX}{}", set.id)));
    assert!(
        harness.wait_until("both tabs of the mixed set to reopen", |harness| {
            harness.tab_count() == before.len() + 2
                && harness
                    .sets()
                    .first()
                    .is_some_and(|set| set.groups.len() == 1)
        })
    );
    let reopened = harness
        .tab_ids()
        .into_iter()
        .filter(|id| !before.contains(id))
        .collect::<Vec<_>>();
    assert_eq!(reopened.len(), 2);
    let texts = reopened
        .iter()
        .map(|id| harness.model_text(*id))
        .collect::<Vec<_>>();
    assert!(texts.iter().any(|text| text.contains("pin-marker")));
    assert!(texts.iter().any(|text| text.contains("sibling-marker")));

    let kept = harness.sets();
    assert_eq!(kept.len(), 1);
    assert!(!kept[0].pinned);
    assert_eq!(kept[0].groups.len(), 1);
    assert_eq!(kept[0].groups[0].id, pinned_group);
    assert!(kept[0].groups[0].pinned);
    assert_eq!(harness.stored_sets(), kept);
    assert_eq!(
        harness.stored_content_keys(),
        vec![pinned_key],
        "the unpinned tab's scrollback is pruned while the pinned tab keeps its own"
    );
}

#[gpui_kit::test]
fn unpinning_one_tab_of_a_pinned_set_leaves_the_other_tabs_pinned(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let first = harness.active_id();
    harness.write(first, "pin-marker\r\n");
    let second = harness.restorable_tab();
    harness.write(second, "sibling-marker\r\n");

    assert!(harness.click(COLLAPSED_TABS_TRIGGER_ID));
    assert!(harness.click(COLLAPSED_TABS_COLLAPSE_ALL_ID));
    assert!(harness.wait_until("the collapsed set", |harness| {
        harness
            .sets()
            .first()
            .is_some_and(|set| set.groups.len() == 2)
    }));
    let set = harness.sets()[0].clone();
    let unpinned_group = set.groups[0].id.clone();
    let kept_group = set.groups[1].id.clone();

    assert!(harness.click(COLLAPSED_TABS_TRIGGER_ID));
    assert!(harness.click(&format!("{COLLAPSED_SET_PIN_PREFIX}{}", set.id)));
    assert!(harness.wait_until("the whole set to be pinned", |harness| {
        harness.sets().first().is_some_and(|set| set.pinned)
    }));
    assert!(harness.click(&format!("{COLLAPSED_GROUP_PIN_PREFIX}{unpinned_group}")));
    assert!(harness.wait_until("one tab to be unpinned", |harness| {
        harness.sets().first().is_some_and(|set| {
            !set.pinned
                && set
                    .groups
                    .iter()
                    .any(|group| group.id == unpinned_group && !group.pinned)
                && set
                    .groups
                    .iter()
                    .any(|group| group.id == kept_group && group.pinned)
        })
    }));
    let sets = harness.sets();
    assert_eq!(sets[0].groups.len(), 2);
    assert_eq!(harness.stored_sets(), sets);
}

#[gpui_kit::test]
fn collapsed_tabs_search_filters_rows_blocks_shortcuts_and_escape_closes_it_first(
    cx: &mut TestAppContext,
) {
    let mut harness = harness(cx);
    let active = harness.restorable_tab();
    harness.write(active, "search-marker\r\n");
    harness.update(|workspace, window, cx| workspace.collapse_tab(active, window, cx));
    let set = harness.sets()[0].clone();
    let group = set.groups[0].id.clone();
    let row = format!("{COLLAPSED_GROUP_RESTORE_PREFIX}{group}");
    let tabs_before = harness.tab_count();

    assert!(harness.click(COLLAPSED_TABS_TRIGGER_ID));
    assert!(harness.shown(COLLAPSED_TABS_PANEL_ID));
    assert!(harness.shown(&row));
    assert!(harness.click(COLLAPSED_TABS_SEARCH_TOGGLE_ID));
    assert!(harness.shown(COLLAPSED_TABS_SEARCH_INPUT_ID));
    assert!(harness.shown(&row));

    // A workspace shortcut must not fire while the search field owns keys.
    let new_tab = if cfg!(target_os = "macos") {
        "cmd-t"
    } else {
        "ctrl-shift-t"
    };
    harness.visual.simulate_keystrokes(new_tab);
    harness.visual.run_until_parked();
    harness.render();
    assert_eq!(
        harness.tab_count(),
        tabs_before,
        "the new-tab chord must not fire behind the search field"
    );

    // Typing a query that matches nothing hides the rows and shows the empty
    // search state.
    harness.visual.simulate_keystrokes("z z z");
    harness.visual.run_until_parked();
    harness.render();
    assert!(harness.shown(COLLAPSED_TABS_EMPTY_SEARCH_ID));
    assert!(!harness.shown(&row));
    assert_eq!(
        harness.read(|workspace, cx| workspace
            .ui
            .collapsed_tabs
            .view
            .read(cx)
            .search_query()
            .to_owned()),
        "zzz"
    );

    // Clearing restores every row while keeping the search bar open.
    assert!(harness.click(COLLAPSED_TABS_SEARCH_CLEAR_ID));
    assert!(harness.shown(COLLAPSED_TABS_SEARCH_INPUT_ID));
    assert!(harness.shown(&row));
    assert!(!harness.shown(COLLAPSED_TABS_EMPTY_SEARCH_ID));
    assert_eq!(
        harness.read(|workspace, cx| workspace
            .ui
            .collapsed_tabs
            .view
            .read(cx)
            .search_query()
            .to_owned()),
        ""
    );

    // Escape closes the search bar first and the panel on the next press.
    harness.visual.simulate_keystrokes("escape");
    harness.visual.run_until_parked();
    harness.render();
    assert!(harness.shown(COLLAPSED_TABS_PANEL_ID));
    assert!(!harness.shown(COLLAPSED_TABS_SEARCH_INPUT_ID));

    harness.visual.simulate_keystrokes("escape");
    harness.visual.run_until_parked();
    harness.render();
    assert!(
        !harness.shown(COLLAPSED_TABS_PANEL_ID),
        "the second Escape closes the panel"
    );
}
