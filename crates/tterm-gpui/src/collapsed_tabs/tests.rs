//! Collapsed-tabs tests: the trigger, the panel, its empty state and its set
//! rows over a real GPUI window, then the timestamp helper.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use chrono::{Local, TimeZone};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Context, Entity, Focusable as _, KeyDownEvent, Keystroke, MouseButton,
    TestAppContext, VisualTestContext, Window, px,
};
use serde_json::{Value, json};

use super::panel::{
    COLLAPSED_TABS_BACKDROP_ID, COLLAPSED_TABS_CLEAR_ALL_ID, COLLAPSED_TABS_CLEAR_CANCEL_ID,
    COLLAPSED_TABS_CLOSE_ID, COLLAPSED_TABS_COLLAPSE_ALL_ID, COLLAPSED_TABS_EMPTY_ID,
    COLLAPSED_TABS_EMPTY_PINNED_ID, COLLAPSED_TABS_EMPTY_SEARCH_ID, COLLAPSED_TABS_FILTER_ALL_ID,
    COLLAPSED_TABS_FILTER_PINNED_ID, COLLAPSED_TABS_LIST_ID, COLLAPSED_TABS_PANEL_ID,
    COLLAPSED_TABS_SEARCH_CLEAR_ID, COLLAPSED_TABS_SEARCH_INPUT_ID,
    COLLAPSED_TABS_SEARCH_TOGGLE_ID,
};
use super::set_item::{
    COLLAPSED_GROUP_DELETE_PREFIX, COLLAPSED_GROUP_PANES_PREFIX, COLLAPSED_GROUP_PIN_PREFIX,
    COLLAPSED_GROUP_RESTORE_PREFIX, COLLAPSED_GROUP_ROW_PREFIX, COLLAPSED_SET_DELETE_PREFIX,
    COLLAPSED_SET_PIN_PREFIX, COLLAPSED_SET_RENAME_CANCEL_ID, COLLAPSED_SET_RENAME_CONFIRM_ID,
    COLLAPSED_SET_RENAME_INPUT_ID, COLLAPSED_SET_RENAME_PREFIX, COLLAPSED_SET_RESTORE_PREFIX,
};
use super::trigger::COLLAPSED_TABS_TRIGGER_ID;
use super::{CollapsedTabsFilter, CollapsedTabsHooks, CollapsedTabsView, format_collapsed_at};
use crate::locale::Locale;
use tterm_core::config::tab_icons::TabIconConfig;
use tterm_core::i18n::language::Language;
use tterm_core::workspace::collapsed_tabs::{CollapsedGroup, CollapsedSet};
use tterm_core::workspace::pane_templates::LayoutShape;
use tterm_core::workspace::tab_groups::SplitOrientation;
use tterm_core::workspace::tabs_state::reopen::history::ClosedTab;
use tterm_ui::tokens::palette::DARK;

/// A snapshot of one tab of the bar, as storage would have it written.
fn closed_tab(title: &str, kind: &str, connection: Value) -> ClosedTab {
    let fields = json!({
        "title": title,
        "type": kind,
        "connection": connection,
    });
    ClosedTab::from_map(fields.as_object().cloned().unwrap_or_default())
}

/// A local tab that reached `cwd`.
fn local_tab(title: &str, cwd: &str) -> ClosedTab {
    closed_tab(title, "terminal", json!({ "type": "terminal", "cwd": cwd }))
}

/// An SSH tab connected to `user@host:port`.
fn ssh_tab(title: &str, user: &str, host: &str, port: u16) -> ClosedTab {
    closed_tab(
        title,
        "ssh",
        json!({ "type": "ssh", "username": user, "host": host, "port": port }),
    )
}

fn pane_shape() -> LayoutShape {
    LayoutShape::Pane
}

fn split_shape() -> LayoutShape {
    LayoutShape::Split {
        orientation: SplitOrientation::Horizontal,
        children: vec![LayoutShape::Pane, LayoutShape::Pane],
        sizes: vec![0.5, 0.5],
    }
}

fn group(id: &str, tabs: Vec<ClosedTab>, shape: LayoutShape) -> CollapsedGroup {
    let content_keys = vec![None; tabs.len()];
    CollapsedGroup {
        id: id.to_owned(),
        tabs,
        content_keys,
        shape,
        active_index: 0,
        pinned: false,
    }
}

fn set(id: &str, collapsed_at: i64, groups: Vec<CollapsedGroup>) -> CollapsedSet {
    CollapsedSet {
        id: id.to_owned(),
        collapsed_at,
        groups,
        pinned: false,
        name: None,
        updated_at: None,
    }
}

fn pinned_set(mut value: CollapsedSet) -> CollapsedSet {
    value.pinned = true;
    value
}

/// One set holding a single local tab.
fn single_set() -> CollapsedSet {
    set(
        "set-1",
        1_700_000_000_000,
        vec![group(
            "group-1",
            vec![local_tab("work", "/home/me/work")],
            pane_shape(),
        )],
    )
}

type RenameCall = (String, Option<String>);

/// The hooks a window test records calls through.
struct HookLog {
    collapses: Rc<Cell<usize>>,
    restored_groups: Rc<RefCell<Vec<(String, String)>>>,
    restored_sets: Rc<RefCell<Vec<String>>>,
    deleted_groups: Rc<RefCell<Vec<(String, String)>>>,
    deleted_sets: Rc<RefCell<Vec<String>>>,
    cleared_all: Rc<Cell<usize>>,
    toggled_pins: Rc<RefCell<Vec<String>>>,
    toggled_group_pins: Rc<RefCell<Vec<(String, String)>>>,
    renamed_sets: Rc<RefCell<Vec<RenameCall>>>,
    closes: Rc<Cell<usize>>,
}

impl HookLog {
    fn new() -> (Self, CollapsedTabsHooks) {
        let collapses = Rc::new(Cell::new(0));
        let restored_groups = Rc::new(RefCell::new(Vec::new()));
        let restored_sets = Rc::new(RefCell::new(Vec::new()));
        let deleted_groups = Rc::new(RefCell::new(Vec::new()));
        let deleted_sets = Rc::new(RefCell::new(Vec::new()));
        let cleared_all = Rc::new(Cell::new(0));
        let toggled_pins = Rc::new(RefCell::new(Vec::new()));
        let toggled_group_pins = Rc::new(RefCell::new(Vec::new()));
        let renamed_sets = Rc::new(RefCell::new(Vec::new()));
        let closes = Rc::new(Cell::new(0));
        let hooks = CollapsedTabsHooks {
            on_collapse_all: {
                let collapses = Rc::clone(&collapses);
                Rc::new(move |_window, _cx| collapses.set(collapses.get() + 1))
            },
            on_restore_group: {
                let restored_groups = Rc::clone(&restored_groups);
                Rc::new(move |set_id: String, group: CollapsedGroup, _window, _cx| {
                    restored_groups.borrow_mut().push((set_id, group.id));
                })
            },
            on_restore_set: {
                let restored_sets = Rc::clone(&restored_sets);
                Rc::new(move |set: CollapsedSet, _window, _cx| {
                    restored_sets.borrow_mut().push(set.id);
                })
            },
            on_delete_group: {
                let deleted_groups = Rc::clone(&deleted_groups);
                Rc::new(move |set_id: String, group_id: String, _window, _cx| {
                    deleted_groups.borrow_mut().push((set_id, group_id));
                })
            },
            on_delete_set: {
                let deleted_sets = Rc::clone(&deleted_sets);
                Rc::new(move |set_id: String, _window, _cx| {
                    deleted_sets.borrow_mut().push(set_id);
                })
            },
            on_clear_all: {
                let cleared_all = Rc::clone(&cleared_all);
                Rc::new(move |_window, _cx| cleared_all.set(cleared_all.get() + 1))
            },
            on_toggle_pin_set: {
                let toggled_pins = Rc::clone(&toggled_pins);
                Rc::new(move |set_id: String, _window, _cx| {
                    toggled_pins.borrow_mut().push(set_id);
                })
            },
            on_toggle_pin_group: {
                let toggled_group_pins = Rc::clone(&toggled_group_pins);
                Rc::new(move |set_id: String, group_id: String, _window, _cx| {
                    toggled_group_pins.borrow_mut().push((set_id, group_id));
                })
            },
            on_rename_set: {
                let renamed_sets = Rc::clone(&renamed_sets);
                Rc::new(move |set_id: String, name: Option<String>, _window, _cx| {
                    renamed_sets.borrow_mut().push((set_id, name));
                })
            },
            on_close: {
                let closes = Rc::clone(&closes);
                Some(Rc::new(move |_window, _cx| {
                    closes.set(closes.get() + 1);
                }))
            },
        };
        (
            Self {
                collapses,
                restored_groups,
                restored_sets,
                deleted_groups,
                deleted_sets,
                cleared_all,
                toggled_pins,
                toggled_group_pins,
                renamed_sets,
                closes,
            },
            hooks,
        )
    }
}

/// The window: the view under the root, and the hooks it recorded.
struct Harness<'a> {
    _root: Entity<gpui_kit::base::Root>,
    view: Entity<CollapsedTabsView>,
    visual: &'a mut VisualTestContext,
    log: HookLog,
}

impl<'a> Harness<'a> {
    fn new(cx: &'a mut TestAppContext) -> Self {
        let (log, hooks) = HookLog::new();
        cx.update(gpui_kit::init);
        let mut built = None;
        let (root, visual) = cx.add_window_view(|window, cx| {
            let locale = cx.new(|_| Locale::new(Language::En));
            let view = cx.new(|cx| {
                CollapsedTabsView::new(locale, DARK, TabIconConfig::default(), hooks, cx)
            });
            built = Some(view.clone());
            gpui_kit::base::Root::new(view, window, cx)
        });
        Self {
            _root: root,
            view: built.expect("the collapsed-tabs view is built with the window"),
            visual,
            log,
        }
    }

    fn render(&mut self) {
        self.visual.update(|window, cx| window.render_frame(cx));
    }

    fn bounds(&mut self, id: &str) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
        let selector: &'static str = Box::leak(id.to_string().into_boxed_str());
        self.render();
        self.visual.debug_bounds(selector)
    }

    fn shown(&mut self, id: &str) -> bool {
        self.bounds(id).is_some()
    }

    /// The accessibility label of one debug-selected element.
    fn label(&mut self, id: &str) -> Option<String> {
        self.render();
        let id = id.to_owned();
        self.visual.update(|window, _| {
            window
                .try_find(id)
                .and_then(|found| found.label().map(str::to_owned))
        })
    }

    fn click(&mut self, id: &str) -> bool {
        let Some(bounds) = self.bounds(id) else {
            return false;
        };
        let center = bounds.center();
        self.visual
            .simulate_mouse_down(center, MouseButton::Left, Default::default());
        self.visual
            .simulate_mouse_up(center, MouseButton::Left, Default::default());
        self.visual.run_until_parked();
        self.render();
        true
    }

    fn click_backdrop(&mut self) -> bool {
        let Some(bounds) = self.bounds(COLLAPSED_TABS_BACKDROP_ID) else {
            return false;
        };
        let target = gpui_kit::point(
            bounds.origin.x + px(8.0),
            bounds.origin.y + bounds.size.height - px(8.0),
        );
        self.visual
            .simulate_mouse_down(target, MouseButton::Left, Default::default());
        self.visual
            .simulate_mouse_up(target, MouseButton::Left, Default::default());
        self.visual.run_until_parked();
        self.render();
        true
    }

    fn update<R>(
        &mut self,
        f: impl FnOnce(&mut CollapsedTabsView, &mut Window, &mut Context<CollapsedTabsView>) -> R,
    ) -> R {
        let view = self.view.clone();
        self.visual
            .update(|window, cx| view.update(cx, |view, cx| f(view, window, cx)))
    }

    fn sets(&mut self, sets: Vec<CollapsedSet>) {
        self.update(|view, _, cx| view.set_sets(sets, cx));
        self.render();
    }

    fn can_collapse(&mut self, can_collapse: bool) {
        self.update(|view, _, cx| view.set_can_collapse(can_collapse, cx));
        self.render();
    }

    fn is_open(&mut self) -> bool {
        self.visual.update(|_, cx| self.view.read(cx).is_open())
    }

    fn open(&mut self) {
        assert!(
            self.click(COLLAPSED_TABS_TRIGGER_ID),
            "the trigger is shown"
        );
        assert!(self.is_open(), "the panel opens");
    }

    fn sets_len(&mut self) -> usize {
        self.visual.update(|_, cx| self.view.read(cx).sets().len())
    }

    fn filter(&mut self) -> CollapsedTabsFilter {
        self.visual.update(|_, cx| self.view.read(cx).filter())
    }

    fn escape(&mut self) -> bool {
        self.key("escape")
    }

    fn enter(&mut self) -> bool {
        self.key("enter")
    }

    fn key(&mut self, key: &'static str) -> bool {
        let event = KeyDownEvent {
            keystroke: Keystroke::parse(key).expect("the key parses"),
            is_held: false,
            prefer_character_input: false,
        };
        self.update(|view, window, cx| view.handle_key_down(&event, window, cx))
    }

    fn is_searching(&mut self) -> bool {
        self.visual
            .update(|_, cx| self.view.read(cx).is_searching())
    }

    fn search_query(&mut self) -> String {
        self.visual
            .update(|_, cx| self.view.read(cx).search_query().to_owned())
    }

    fn search_focused(&mut self) -> bool {
        let view = self.view.clone();
        self.visual.update(|window, cx| {
            let view = view.read(cx);
            let search = view.search.as_ref().expect("a search field is open");
            search.input.read(cx).focus_handle(cx).is_focused(window)
        })
    }

    fn set_search_value(&mut self, value: &str) {
        let value = value.to_owned();
        self.update(|view, window, cx| {
            let input = view
                .search
                .as_ref()
                .map(|search| search.input.clone())
                .expect("a search field is open");
            input.update(cx, |state, cx| state.replace_all(value, window, cx));
        });
        self.render();
    }

    fn set_rename_value(&mut self, value: &str) {
        let value = value.to_owned();
        self.update(|view, window, cx| {
            let input = view
                .renaming
                .as_ref()
                .map(|renaming| renaming.input.clone())
                .expect("a rename field is open");
            input.update(cx, |state, cx| state.set_value(value, window, cx));
        });
    }
}

#[gpui_kit::test]
fn the_trigger_keeps_saved_tabs_in_the_panel(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    let trigger = harness.bounds(COLLAPSED_TABS_TRIGGER_ID).expect("trigger");
    harness.sets(vec![single_set()]);
    assert_eq!(harness.bounds(COLLAPSED_TABS_TRIGGER_ID), Some(trigger));
    assert!(!harness.shown("collapsed-tabs-trigger-badge"));
    assert!(!harness.shown(COLLAPSED_TABS_LIST_ID));
    harness.open();
    assert!(harness.shown(COLLAPSED_TABS_LIST_ID));
}

#[gpui_kit::test]
fn the_empty_message_fits_a_narrow_panel_in_both_languages(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness
        .visual
        .simulate_resize(gpui_kit::size(px(300.0), px(400.0)));
    harness.open();
    for language in [Language::En, Language::Zh] {
        harness.update(|view, _, cx| {
            view.locale
                .update(cx, |locale, cx| locale.set_language(language, cx));
            cx.notify();
        });
        let panel = harness.bounds(COLLAPSED_TABS_PANEL_ID).expect("open panel");
        let message = harness
            .bounds(COLLAPSED_TABS_EMPTY_ID)
            .expect("empty message");
        assert!(message.left() >= panel.left() && message.right() <= panel.right());
        assert!(message.bottom() <= panel.bottom());
        assert!(
            message.size.height >= px(48.0 + 4.0 + 3.0 * 18.0),
            "room for a heading and a wrapped message in {language:?}: {message:?}"
        );
    }
}

#[gpui_kit::test]
fn the_trigger_opens_the_empty_panel_and_close_backdrop_escape_hide_it(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.open();
    assert!(harness.shown(COLLAPSED_TABS_PANEL_ID));
    assert!(harness.shown(COLLAPSED_TABS_EMPTY_ID));
    assert!(
        !harness.shown(COLLAPSED_TABS_LIST_ID),
        "an empty set list draws no scrolling list"
    );

    assert!(harness.click(COLLAPSED_TABS_CLOSE_ID));
    assert!(!harness.is_open());
    assert!(!harness.shown(COLLAPSED_TABS_PANEL_ID));
    assert_eq!(harness.log.closes.get(), 1);

    harness.open();
    assert!(harness.click_backdrop());
    assert!(!harness.is_open());
    assert_eq!(harness.log.closes.get(), 2);

    harness.open();
    assert!(harness.escape());
    assert!(!harness.is_open());
    assert_eq!(harness.log.closes.get(), 3);
    assert!(
        !harness.escape(),
        "escape is left to the window while the panel is closed"
    );
    assert_eq!(harness.log.closes.get(), 3);
}

#[gpui_kit::test]
fn collapse_all_is_disabled_without_a_tab_to_put_away(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.open();
    assert!(harness.shown(COLLAPSED_TABS_COLLAPSE_ALL_ID));
    assert!(harness.click(COLLAPSED_TABS_COLLAPSE_ALL_ID));
    assert_eq!(
        harness.log.collapses.get(),
        0,
        "a disabled button does nothing"
    );
    assert!(harness.is_open(), "a disabled button leaves the panel open");

    harness.can_collapse(true);
    assert!(harness.click(COLLAPSED_TABS_COLLAPSE_ALL_ID));
    assert_eq!(harness.log.collapses.get(), 1);
    assert!(!harness.is_open(), "Collapse All closes the panel");
    assert_eq!(harness.log.closes.get(), 1);
}

#[gpui_kit::test]
fn a_populated_panel_lists_its_sets_and_forwards_every_button(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    let split = set(
        "set-2",
        1_700_000_000_000,
        vec![
            group(
                "group-split",
                vec![local_tab("a", "/work/a"), local_tab("b", "/work/b")],
                split_shape(),
            ),
            group(
                "group-ssh",
                vec![ssh_tab("server", "user", "host", 2222)],
                pane_shape(),
            ),
        ],
    );
    harness.sets(vec![split]);
    harness.can_collapse(true);
    harness.open();
    assert!(harness.shown(COLLAPSED_TABS_LIST_ID));
    assert!(!harness.shown(COLLAPSED_TABS_EMPTY_ID));

    assert!(
        harness.shown(&format!("{COLLAPSED_SET_RESTORE_PREFIX}set-2")),
        "the set's Restore All is shown"
    );
    assert!(
        harness.shown(&format!("{COLLAPSED_SET_DELETE_PREFIX}set-2")),
        "the set's Delete is shown"
    );
    assert_eq!(
        harness.label(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}group-split")),
        Some("a | b /work/a".to_owned()),
        "a split group joins its titles and names its focused pane"
    );
    assert_eq!(
        harness.label(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}group-ssh")),
        Some("server user@host:2222".to_owned()),
        "an SSH group names its destination"
    );
    assert_eq!(
        harness.label(&format!("{COLLAPSED_GROUP_PANES_PREFIX}group-split")),
        Some("2 panes".to_owned())
    );
    assert!(
        !harness.shown(&format!("{COLLAPSED_GROUP_PANES_PREFIX}group-ssh")),
        "a single-pane group shows no pane count"
    );

    assert!(harness.click(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}group-split")));
    assert_eq!(
        harness.log.restored_groups.borrow().as_slice(),
        [("set-2".to_owned(), "group-split".to_owned())]
    );

    assert!(harness.click(&format!("{COLLAPSED_GROUP_DELETE_PREFIX}group-ssh")));
    assert_eq!(
        harness.log.deleted_groups.borrow().as_slice(),
        [("set-2".to_owned(), "group-ssh".to_owned())]
    );

    assert!(harness.click(&format!("{COLLAPSED_SET_RESTORE_PREFIX}set-2")));
    assert_eq!(
        harness.log.restored_sets.borrow().as_slice(),
        ["set-2".to_owned()]
    );

    assert!(harness.click(&format!("{COLLAPSED_SET_DELETE_PREFIX}set-2")));
    assert_eq!(
        harness.log.deleted_sets.borrow().as_slice(),
        ["set-2".to_owned()]
    );
}

#[gpui_kit::test]
fn set_theme_and_tab_icons_repaint_the_open_panel(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.sets(vec![single_set()]);
    harness.open();
    assert!(harness.shown(COLLAPSED_TABS_PANEL_ID));

    harness.update(|view, _, cx| {
        view.set_theme(tterm_ui::tokens::palette::LIGHT, cx);
        view.set_tab_icons(
            TabIconConfig {
                enabled: false,
                ..TabIconConfig::default()
            },
            cx,
        );
    });
    harness.render();
    assert!(harness.shown(COLLAPSED_TABS_PANEL_ID));
    assert!(harness.shown(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}group-1")));
    assert_eq!(harness.sets_len(), 1);
}

#[gpui_kit::test]
fn hovering_across_group_rows_notifies_the_view_immediately(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    let two_rows = set(
        "set-hover",
        1_700_000_000_000,
        vec![
            group(
                "group-a",
                vec![local_tab("alpha", "/work/alpha")],
                pane_shape(),
            ),
            group(
                "group-b",
                vec![local_tab("beta", "/work/beta")],
                pane_shape(),
            ),
        ],
    );
    harness.sets(vec![two_rows]);
    harness.open();

    let row_a = harness
        .bounds(&format!("{COLLAPSED_GROUP_ROW_PREFIX}group-a"))
        .expect("first row is laid out");
    let restore_a = harness
        .bounds(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}group-a"))
        .expect("first row's restore button is laid out");
    let restore_b = harness
        .bounds(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}group-b"))
        .expect("second row's restore button is laid out");
    let backdrop = harness
        .bounds(COLLAPSED_TABS_BACKDROP_ID)
        .expect("backdrop is laid out");
    assert!(row_a.contains(&restore_a.center()));

    let notifications = Rc::new(Cell::new(0usize));
    let _subscription = {
        let view = harness.view.clone();
        let notifications = Rc::clone(&notifications);
        harness.visual.update(|_, cx| {
            cx.observe(&view, move |_, _| {
                notifications.set(notifications.get() + 1);
            })
        })
    };

    harness
        .visual
        .simulate_mouse_move(restore_a.center(), None, Default::default());
    assert!(
        notifications.get() > 0,
        "entering the first row notifies the view immediately for hover repaint"
    );

    harness.render();
    notifications.set(0);
    harness
        .visual
        .simulate_mouse_move(restore_b.center(), None, Default::default());
    assert!(
        notifications.get() > 0,
        "moving to the second row notifies the view immediately for hover repaint"
    );

    harness.render();
    notifications.set(0);
    let outside = gpui_kit::point(
        backdrop.origin.x + px(8.0),
        backdrop.origin.y + backdrop.size.height - px(8.0),
    );
    harness
        .visual
        .simulate_mouse_move(outside, None, Default::default());
    assert!(
        notifications.get() > 0,
        "leaving the second row notifies the view immediately to clear hover"
    );
}

#[test]
fn collapsed_times_carry_the_year_only_outside_the_current_year() {
    let now = Local
        .with_ymd_and_hms(2025, 8, 14, 9, 30, 0)
        .single()
        .expect("a fixed local time");
    let now = now.timestamp_millis();
    let same_year = Local
        .with_ymd_and_hms(2025, 3, 2, 7, 5, 0)
        .single()
        .expect("a fixed local time")
        .timestamp_millis();
    assert_eq!(format_collapsed_at(same_year, now), "03-02 07:05");

    let earlier_year = Local
        .with_ymd_and_hms(2024, 12, 31, 23, 59, 0)
        .single()
        .expect("a fixed local time")
        .timestamp_millis();
    assert_eq!(format_collapsed_at(earlier_year, now), "2024-12-31 23:59");
}

#[gpui_kit::test]
fn clear_all_asks_for_a_second_click_and_escape_disarms_it(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.sets(vec![single_set()]);
    harness.open();
    assert!(harness.shown(COLLAPSED_TABS_CLEAR_ALL_ID));
    assert!(!harness.shown(COLLAPSED_TABS_CLEAR_CANCEL_ID));
    assert_eq!(
        harness.label(COLLAPSED_TABS_CLEAR_ALL_ID).as_deref(),
        Some("Clear All")
    );

    assert!(harness.click(COLLAPSED_TABS_CLEAR_ALL_ID));
    assert_eq!(harness.log.cleared_all.get(), 0, "first click only arms");
    assert!(harness.is_open());
    assert!(harness.shown(COLLAPSED_TABS_CLEAR_CANCEL_ID));
    assert_eq!(
        harness.label(COLLAPSED_TABS_CLEAR_ALL_ID).as_deref(),
        Some("Confirm Clear?")
    );
    assert_eq!(
        harness.label(COLLAPSED_TABS_CLEAR_CANCEL_ID).as_deref(),
        Some("Cancel")
    );

    assert!(
        harness.click(COLLAPSED_TABS_CLEAR_CANCEL_ID),
        "Cancel button disarms the confirmation"
    );
    assert!(harness.is_open(), "Cancel keeps the panel open");
    assert!(!harness.shown(COLLAPSED_TABS_CLEAR_CANCEL_ID));
    assert_eq!(harness.log.cleared_all.get(), 0);
    assert_eq!(
        harness.label(COLLAPSED_TABS_CLEAR_ALL_ID).as_deref(),
        Some("Clear All")
    );

    assert!(harness.click(COLLAPSED_TABS_CLEAR_ALL_ID));
    assert!(harness.shown(COLLAPSED_TABS_CLEAR_CANCEL_ID));
    assert!(harness.escape(), "Escape disarms the confirmation");
    assert!(harness.is_open(), "Escape disarms before it closes");
    assert!(!harness.shown(COLLAPSED_TABS_CLEAR_CANCEL_ID));
    assert_eq!(harness.log.cleared_all.get(), 0);
    assert_eq!(
        harness.label(COLLAPSED_TABS_CLEAR_ALL_ID).as_deref(),
        Some("Clear All")
    );

    assert!(harness.click(COLLAPSED_TABS_CLEAR_ALL_ID));
    assert!(harness.click(COLLAPSED_TABS_CLEAR_ALL_ID));
    assert_eq!(harness.log.cleared_all.get(), 1);
    assert_eq!(
        harness.label(COLLAPSED_TABS_CLEAR_ALL_ID).as_deref(),
        Some("Clear All")
    );
}

#[gpui_kit::test]
fn clear_all_labels_unpinned_work_and_hides_when_every_set_is_pinned(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.sets(vec![pinned_set(single_set())]);
    harness.open();
    assert!(
        !harness.shown(COLLAPSED_TABS_CLEAR_ALL_ID),
        "nothing unpinned is left to clear"
    );

    harness.sets(vec![
        pinned_set(single_set()),
        set(
            "set-2",
            2,
            vec![group(
                "group-2",
                vec![local_tab("other", "/work/other")],
                pane_shape(),
            )],
        ),
    ]);
    harness.render();
    assert!(harness.shown(COLLAPSED_TABS_CLEAR_ALL_ID));
    assert_eq!(
        harness.label(COLLAPSED_TABS_CLEAR_ALL_ID).as_deref(),
        Some("Clear Unpinned")
    );
}

#[gpui_kit::test]
fn pin_rename_and_delete_buttons_forward_their_set(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.sets(vec![single_set()]);
    harness.open();
    assert!(harness.click(&format!("{COLLAPSED_SET_PIN_PREFIX}set-1")));
    assert_eq!(
        harness.log.toggled_pins.borrow().as_slice(),
        ["set-1".to_owned()]
    );
    assert!(harness.click(&format!("{COLLAPSED_SET_RENAME_PREFIX}set-1")));
    assert!(harness.shown(COLLAPSED_SET_RENAME_INPUT_ID));
    assert!(harness.shown(COLLAPSED_SET_RENAME_CONFIRM_ID));
    assert!(harness.shown(COLLAPSED_SET_RENAME_CANCEL_ID));
}

#[gpui_kit::test]
fn inline_rename_confirms_trims_and_cancels_with_escape_or_button(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.sets(vec![single_set()]);
    harness.open();

    assert!(harness.click(&format!("{COLLAPSED_SET_RENAME_PREFIX}set-1")));
    harness.set_rename_value("  ops  ");
    assert!(harness.click(COLLAPSED_SET_RENAME_CONFIRM_ID));
    assert!(!harness.shown(COLLAPSED_SET_RENAME_INPUT_ID));
    assert_eq!(
        harness.log.renamed_sets.borrow().as_slice(),
        [("set-1".to_owned(), Some("ops".to_owned()))]
    );

    assert!(harness.click(&format!("{COLLAPSED_SET_RENAME_PREFIX}set-1")));
    harness.set_rename_value("   ");
    assert!(harness.enter());
    assert_eq!(
        harness.log.renamed_sets.borrow().last().cloned(),
        Some(("set-1".to_owned(), None))
    );

    assert!(harness.click(&format!("{COLLAPSED_SET_RENAME_PREFIX}set-1")));
    harness.set_rename_value("ignored");
    assert!(harness.escape(), "Escape cancels the rename");
    assert!(harness.is_open(), "cancelling does not close the panel");
    assert!(!harness.shown(COLLAPSED_SET_RENAME_INPUT_ID));
    assert_eq!(harness.log.renamed_sets.borrow().len(), 2);
    assert_eq!(harness.log.closes.get(), 0);

    assert!(harness.click(&format!("{COLLAPSED_SET_RENAME_PREFIX}set-1")));
    assert!(harness.click(COLLAPSED_SET_RENAME_CANCEL_ID));
    assert!(!harness.shown(COLLAPSED_SET_RENAME_INPUT_ID));
    assert!(harness.is_open());
    assert_eq!(harness.log.renamed_sets.borrow().len(), 2);
}

#[gpui_kit::test]
fn a_named_set_shows_its_name_in_the_title(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    let mut named = single_set();
    named.name = Some("ops".to_owned());
    harness.sets(vec![named]);
    harness.open();
    let bounds = harness
        .bounds(&format!("{COLLAPSED_SET_RESTORE_PREFIX}set-1"))
        .expect("the set heading is rendered");
    assert!(bounds.size.width > px(0.0));
}

#[gpui_kit::test]
fn group_pin_button_forwards_its_set_and_group(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.sets(vec![single_set()]);
    harness.open();
    let selector = format!("{COLLAPSED_GROUP_PIN_PREFIX}group-1");
    assert_eq!(harness.label(&selector).as_deref(), Some("Pin tab"));
    assert!(harness.click(&selector));
    assert_eq!(
        harness.log.toggled_group_pins.borrow().as_slice(),
        [("set-1".to_owned(), "group-1".to_owned())]
    );

    let mut starred = single_set();
    starred.groups[0].pinned = true;
    harness.sets(vec![starred]);
    harness.render();
    assert_eq!(harness.label(&selector).as_deref(), Some("Unpin tab"));
}

#[gpui_kit::test]
fn filter_tabs_show_counts_and_switch_between_all_and_pinned(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    let pinned_whole = pinned_set(set(
        "set-pinned",
        3,
        vec![group(
            "g-whole",
            vec![local_tab("whole", "/work/whole")],
            pane_shape(),
        )],
    ));
    let mut mixed = set(
        "set-mixed",
        2,
        vec![
            group(
                "group-keep",
                vec![local_tab("keep", "/work/keep")],
                pane_shape(),
            ),
            group(
                "group-drop",
                vec![local_tab("drop", "/work/drop")],
                pane_shape(),
            ),
        ],
    );
    mixed.groups[0].pinned = true;
    let plain = set(
        "set-plain",
        1,
        vec![group(
            "g-plain",
            vec![local_tab("plain", "/work/plain")],
            pane_shape(),
        )],
    );
    harness.sets(vec![pinned_whole, mixed, plain]);
    harness.open();

    assert_eq!(harness.filter(), CollapsedTabsFilter::All);
    assert_eq!(
        harness.label(COLLAPSED_TABS_FILTER_ALL_ID).as_deref(),
        Some("All (4)")
    );
    assert_eq!(
        harness.label(COLLAPSED_TABS_FILTER_PINNED_ID).as_deref(),
        Some("Pinned (2)")
    );
    assert!(harness.shown(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}g-whole")));
    assert!(harness.shown(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}group-keep")));
    assert!(harness.shown(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}group-drop")));
    assert!(harness.shown(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}g-plain")));
    assert!(harness.shown(&format!("{COLLAPSED_SET_DELETE_PREFIX}set-mixed")));

    assert!(harness.click(COLLAPSED_TABS_FILTER_PINNED_ID));
    assert_eq!(harness.filter(), CollapsedTabsFilter::Pinned);
    assert!(harness.shown(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}g-whole")));
    assert!(harness.shown(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}group-keep")));
    assert!(!harness.shown(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}group-drop")));
    assert!(!harness.shown(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}g-plain")));
    assert!(!harness.shown(&format!("{COLLAPSED_SET_RESTORE_PREFIX}set-plain")));
    assert!(harness.shown(&format!("{COLLAPSED_SET_DELETE_PREFIX}set-pinned")));
    assert!(
        !harness.shown(&format!("{COLLAPSED_SET_DELETE_PREFIX}set-mixed")),
        "a partially pinned set cannot be deleted from the Pinned tab"
    );
    assert!(harness.shown(&format!("{COLLAPSED_SET_RESTORE_PREFIX}set-mixed")));

    assert!(harness.click(COLLAPSED_TABS_FILTER_ALL_ID));
    assert_eq!(harness.filter(), CollapsedTabsFilter::All);
    assert!(harness.shown(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}group-drop")));
    assert!(harness.shown(&format!("{COLLAPSED_SET_DELETE_PREFIX}set-mixed")));
}

#[gpui_kit::test]
fn pinned_filter_shows_its_empty_state_when_nothing_is_pinned(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.sets(vec![single_set()]);
    harness.open();
    assert!(!harness.shown(COLLAPSED_TABS_EMPTY_PINNED_ID));
    assert!(harness.click(COLLAPSED_TABS_FILTER_PINNED_ID));
    assert!(harness.shown(COLLAPSED_TABS_EMPTY_PINNED_ID));
    assert!(!harness.shown(COLLAPSED_TABS_LIST_ID));
    assert!(!harness.shown(COLLAPSED_TABS_EMPTY_ID));
    assert_eq!(
        harness.label(COLLAPSED_TABS_FILTER_PINNED_ID).as_deref(),
        Some("Pinned")
    );
    assert_eq!(
        harness.label(COLLAPSED_TABS_FILTER_ALL_ID).as_deref(),
        Some("All (1)")
    );
}

#[gpui_kit::test]
fn the_search_toggle_opens_and_focuses_the_field_and_closes_it_again(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.sets(vec![single_set()]);
    harness.open();
    assert!(harness.shown(COLLAPSED_TABS_SEARCH_TOGGLE_ID));
    assert!(!harness.shown(COLLAPSED_TABS_SEARCH_INPUT_ID));
    assert!(!harness.is_searching());

    assert!(harness.click(COLLAPSED_TABS_SEARCH_TOGGLE_ID));
    assert!(harness.is_searching());
    assert!(harness.shown(COLLAPSED_TABS_SEARCH_INPUT_ID));
    assert!(harness.search_focused(), "opening search focuses its field");
    assert_eq!(harness.search_query(), "");

    harness.set_search_value("work");
    assert_eq!(harness.search_query(), "work");
    assert!(harness.click(COLLAPSED_TABS_SEARCH_TOGGLE_ID));
    assert!(!harness.is_searching());
    assert!(!harness.shown(COLLAPSED_TABS_SEARCH_INPUT_ID));
    assert_eq!(harness.search_query(), "");

    assert!(harness.click(COLLAPSED_TABS_SEARCH_TOGGLE_ID));
    assert_eq!(
        harness.search_query(),
        "",
        "reopening starts with an empty query"
    );
    assert!(harness.shown(COLLAPSED_TABS_SEARCH_INPUT_ID));
}

#[gpui_kit::test]
fn a_query_filters_sets_by_title_host_cwd_and_name_case_insensitively(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    let local = set(
        "set-local",
        3,
        vec![group(
            "group-local",
            vec![local_tab("Alpha Editor", "/work/project")],
            pane_shape(),
        )],
    );
    let ssh = set(
        "set-ssh",
        2,
        vec![group(
            "group-ssh",
            vec![ssh_tab("server", "deploy", "prod.example.com", 2222)],
            pane_shape(),
        )],
    );
    let mut named = set(
        "set-named",
        1,
        vec![group(
            "group-named",
            vec![local_tab("misc", "/tmp")],
            pane_shape(),
        )],
    );
    named.name = Some("Ops Cluster".to_owned());
    harness.sets(vec![local, ssh, named]);
    harness.open();
    assert!(harness.click(COLLAPSED_TABS_SEARCH_TOGGLE_ID));

    let local_row = format!("{COLLAPSED_GROUP_RESTORE_PREFIX}group-local");
    let ssh_row = format!("{COLLAPSED_GROUP_RESTORE_PREFIX}group-ssh");
    let named_row = format!("{COLLAPSED_GROUP_RESTORE_PREFIX}group-named");

    harness.set_search_value("ALPHA");
    assert!(harness.shown(&local_row));
    assert!(!harness.shown(&ssh_row));
    assert!(!harness.shown(&named_row));

    harness.set_search_value("DePlOy");
    assert!(!harness.shown(&local_row));
    assert!(harness.shown(&ssh_row));
    assert!(!harness.shown(&named_row));

    harness.set_search_value("PROD.EXAMPLE.COM");
    assert!(!harness.shown(&local_row));
    assert!(harness.shown(&ssh_row));

    harness.set_search_value("/WORK/PROJECT");
    assert!(harness.shown(&local_row));
    assert!(!harness.shown(&ssh_row));
    assert!(!harness.shown(&named_row));

    harness.set_search_value("ops cluster");
    assert!(!harness.shown(&local_row));
    assert!(!harness.shown(&ssh_row));
    assert!(harness.shown(&named_row));
}

#[gpui_kit::test]
fn clear_search_restores_every_set_and_keeps_search_open(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.sets(vec![
        single_set(),
        set(
            "set-2",
            2,
            vec![group(
                "group-2",
                vec![local_tab("other", "/tmp")],
                pane_shape(),
            )],
        ),
    ]);
    harness.open();
    assert!(harness.click(COLLAPSED_TABS_SEARCH_TOGGLE_ID));
    harness.set_search_value("work");
    assert!(harness.shown(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}group-1")));
    assert!(!harness.shown(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}group-2")));
    assert!(harness.shown(COLLAPSED_TABS_SEARCH_CLEAR_ID));

    assert!(harness.click(COLLAPSED_TABS_SEARCH_CLEAR_ID));
    assert!(harness.is_searching(), "clearing keeps the search bar open");
    assert!(harness.shown(COLLAPSED_TABS_SEARCH_INPUT_ID));
    assert_eq!(harness.search_query(), "");
    assert!(!harness.shown(COLLAPSED_TABS_SEARCH_CLEAR_ID));
    assert!(harness.shown(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}group-1")));
    assert!(harness.shown(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}group-2")));
}

#[gpui_kit::test]
fn searching_within_the_pinned_filter_only_shows_matching_pinned_sets(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.sets(vec![
        pinned_set(set(
            "set-pinned",
            2,
            vec![group(
                "group-pinned",
                vec![local_tab("alpha", "/work/alpha")],
                pane_shape(),
            )],
        )),
        set(
            "set-plain",
            1,
            vec![group(
                "group-plain",
                vec![local_tab("alpha", "/work/plain")],
                pane_shape(),
            )],
        ),
    ]);
    harness.open();
    assert!(harness.click(COLLAPSED_TABS_FILTER_PINNED_ID));
    assert!(harness.click(COLLAPSED_TABS_SEARCH_TOGGLE_ID));
    harness.set_search_value("alpha");
    assert!(harness.shown(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}group-pinned")));
    assert!(
        !harness.shown(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}group-plain")),
        "the pinned filter still excludes unpinned sets"
    );

    harness.set_search_value("plain");
    assert!(
        harness.shown(COLLAPSED_TABS_EMPTY_SEARCH_ID),
        "an unpinned-only match is empty under the pinned filter"
    );
    assert!(!harness.shown(COLLAPSED_TABS_LIST_ID));
}

#[gpui_kit::test]
fn an_unmatched_query_shows_the_empty_search_state(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.sets(vec![single_set()]);
    harness.open();
    assert!(harness.click(COLLAPSED_TABS_SEARCH_TOGGLE_ID));
    harness.set_search_value("no-such-tab");
    assert!(harness.shown(COLLAPSED_TABS_EMPTY_SEARCH_ID));
    assert!(!harness.shown(COLLAPSED_TABS_LIST_ID));
    assert!(!harness.shown(COLLAPSED_TABS_EMPTY_ID));

    harness.set_search_value("");
    assert!(!harness.shown(COLLAPSED_TABS_EMPTY_SEARCH_ID));
    assert!(harness.shown(COLLAPSED_TABS_LIST_ID));
}

#[gpui_kit::test]
fn partial_search_matches_hide_set_deletion_while_full_matches_keep_it(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    let partial = set(
        "set-partial",
        3,
        vec![
            group(
                "group-alpha",
                vec![local_tab("Alpha", "/work/alpha")],
                pane_shape(),
            ),
            group(
                "group-beta",
                vec![local_tab("Beta", "/work/beta")],
                pane_shape(),
            ),
        ],
    );
    let mut named = set(
        "set-named",
        2,
        vec![
            group(
                "group-one",
                vec![local_tab("one", "/work/one")],
                pane_shape(),
            ),
            group(
                "group-two",
                vec![local_tab("two", "/work/two")],
                pane_shape(),
            ),
        ],
    );
    named.name = Some("Whole Set".to_owned());
    harness.sets(vec![partial, named]);
    harness.open();
    assert!(harness.click(COLLAPSED_TABS_SEARCH_TOGGLE_ID));
    assert!(harness.shown(&format!("{COLLAPSED_SET_DELETE_PREFIX}set-partial")));
    assert!(harness.shown(&format!("{COLLAPSED_SET_DELETE_PREFIX}set-named")));

    harness.set_search_value("alpha");
    assert!(harness.shown(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}group-alpha")));
    assert!(
        !harness.shown(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}group-beta")),
        "only the matching group is listed"
    );
    assert!(
        !harness.shown(&format!("{COLLAPSED_SET_DELETE_PREFIX}set-partial")),
        "a partially matching set cannot be deleted from the filtered list"
    );
    assert!(!harness.shown(&format!("{COLLAPSED_SET_DELETE_PREFIX}set-named")));

    harness.set_search_value("whole");
    assert!(harness.shown(&format!("{COLLAPSED_SET_DELETE_PREFIX}set-named")));
    assert!(harness.shown(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}group-one")));
    assert!(harness.shown(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}group-two")));
    assert!(!harness.shown(&format!("{COLLAPSED_SET_DELETE_PREFIX}set-partial")));
}

#[gpui_kit::test]
fn escape_closes_search_first_and_then_closes_the_panel(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.sets(vec![single_set()]);
    harness.open();
    assert!(harness.click(COLLAPSED_TABS_SEARCH_TOGGLE_ID));
    harness.set_search_value("work");
    assert!(harness.shown(COLLAPSED_TABS_SEARCH_INPUT_ID));

    assert!(harness.escape());
    assert!(harness.is_open(), "the panel stays open");
    assert!(
        !harness.is_searching(),
        "Escape closes the search bar first"
    );
    assert!(!harness.shown(COLLAPSED_TABS_SEARCH_INPUT_ID));
    assert_eq!(harness.search_query(), "");
    assert_eq!(harness.log.closes.get(), 0);

    assert!(harness.escape());
    assert!(!harness.is_open(), "the second Escape closes the panel");
    assert_eq!(harness.log.closes.get(), 1);
}

#[gpui_kit::test]
fn closing_the_panel_clears_and_closes_search_for_the_next_open(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.sets(vec![single_set()]);
    harness.open();
    assert!(harness.click(COLLAPSED_TABS_SEARCH_TOGGLE_ID));
    harness.set_search_value("work");
    assert!(harness.is_searching());

    assert!(harness.click(COLLAPSED_TABS_CLOSE_ID));
    assert!(!harness.is_open());
    assert!(!harness.is_searching());
    assert_eq!(harness.search_query(), "");

    harness.open();
    assert!(!harness.is_searching());
    assert_eq!(harness.search_query(), "");
    assert!(!harness.shown(COLLAPSED_TABS_SEARCH_INPUT_ID));
    assert!(harness.shown(&format!("{COLLAPSED_GROUP_RESTORE_PREFIX}group-1")));
}
