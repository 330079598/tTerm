//! The rows the tab strip's menu offers for each target and language.
//!
//! The menu entity itself is covered by the window test in `template_ui`;
//! these tests read the localized list a right-click would show.

use tterm_core::i18n::language::Language;
use tterm_ui::components::context_menu::MenuIcon;

use super::{MenuAction, TabMenuShortcuts, TabMenuState, TabMenuTarget, actions};
use crate::locale::Locale;

fn english() -> Locale {
    Locale::new(Language::En)
}

fn chinese() -> Locale {
    Locale::new(Language::Zh)
}

/// The chords a test window's keymap binds, so the rows can show them.
fn shortcuts() -> TabMenuShortcuts {
    TabMenuShortcuts {
        rename: Some("mod-shift-r".into()),
        duplicate: Some("mod-shift-d".into()),
        reopen: Some("mod-shift-t".into()),
        move_to_new_tab: Some("mod-shift-m".into()),
        close: Some("mod-w".into()),
        split_right: Some("mod-d".into()),
        split_down: Some("mod-shift-d".into()),
        unsplit: Some("mod-shift-u".into()),
    }
}

/// A window with three cards where the middle one was clicked.
fn middle_card() -> TabMenuState {
    TabMenuState {
        is_split: false,
        live_default_shell: true,
        closable: true,
        cards: 3,
        index: 1,
        can_reopen: true,
        shortcuts: shortcuts(),
    }
}

/// The label and action of every row, skipping separators.
fn rows(actions: &[MenuAction]) -> Vec<(String, String)> {
    actions
        .iter()
        .filter(|action| !action.separator)
        .map(|action| (action.label.to_string(), action.action.to_string()))
        .collect()
}

fn row<'a>(actions: &'a [MenuAction], action: &str) -> &'a MenuAction {
    actions
        .iter()
        .find(|row| row.action == action)
        .unwrap_or_else(|| panic!("the menu has a {action} row"))
}

#[test]
fn a_session_with_room_on_both_sides_offers_every_close_row() {
    let actions = actions(&english(), TabMenuTarget::Session(2), middle_card());
    assert_eq!(
        rows(&actions),
        vec![
            ("New Tab".into(), "new".into()),
            ("Reopen Closed Tab".into(), "reopen-closed".into()),
            ("Duplicate Tab".into(), "duplicate".into()),
            ("Split Right".into(), "split-right".into()),
            ("Split Down".into(), "split-down".into()),
            ("Split Layout…".into(), "layout-templates".into()),
            ("Rename Tab".into(), "rename".into()),
            ("Close Tab".into(), "close".into()),
            ("Close Other Tabs".into(), "close-others".into()),
            ("Close Tabs to the Left".into(), "close-left".into()),
            ("Close Tabs to the Right".into(), "close-right".into()),
        ]
    );
    // The divider sits between the layout rows and the closing rows.
    assert_eq!(
        actions.iter().position(|action| action.separator),
        Some(7),
        "the separator only separates the closes"
    );
    assert_eq!(row(&actions, "new").icon, Some(MenuIcon::Plus));
    assert_eq!(row(&actions, "close").icon, Some(MenuIcon::Close));
    assert_eq!(row(&actions, "rename").icon, Some(MenuIcon::Edit));
    assert_eq!(row(&actions, "duplicate").icon, Some(MenuIcon::Duplicate));
    assert_eq!(row(&actions, "reopen-closed").icon, Some(MenuIcon::Reopen));
}

#[test]
fn every_shortcut_comes_from_the_keymap() {
    let actions = actions(&english(), TabMenuTarget::Session(2), middle_card());
    let shortcut = |action: &str| {
        row(&actions, action)
            .shortcut
            .as_ref()
            .map(ToString::to_string)
    };
    assert_eq!(shortcut("rename").as_deref(), Some("mod-shift-r"));
    assert_eq!(shortcut("duplicate").as_deref(), Some("mod-shift-d"));
    assert_eq!(shortcut("reopen-closed").as_deref(), Some("mod-shift-t"));
    assert_eq!(shortcut("close").as_deref(), Some("mod-w"));
    assert_eq!(shortcut("split-right").as_deref(), Some("mod-d"));
    assert_eq!(shortcut("split-down").as_deref(), Some("mod-shift-d"));
}

#[test]
fn a_split_card_offers_unsplit_and_moving_a_pane_out() {
    let state = TabMenuState {
        is_split: true,
        ..middle_card()
    };
    let actions = actions(&english(), TabMenuTarget::Session(2), state);
    assert_eq!(
        rows(&actions),
        vec![
            ("New Tab".into(), "new".into()),
            ("Reopen Closed Tab".into(), "reopen-closed".into()),
            ("Duplicate Tab".into(), "duplicate".into()),
            ("Unsplit".into(), "unsplit".into()),
            ("Move to New Tab".into(), "move-to-new-tab".into()),
            ("Split Layout…".into(), "layout-templates".into()),
            ("Rename Tab".into(), "rename".into()),
            ("Close Tab".into(), "close".into()),
            ("Close Other Tabs".into(), "close-others".into()),
            ("Close Tabs to the Left".into(), "close-left".into()),
            ("Close Tabs to the Right".into(), "close-right".into()),
        ]
    );
    assert_eq!(
        row(&actions, "move-to-new-tab").icon,
        Some(MenuIcon::MoveOut)
    );
    assert_eq!(
        row(&actions, "move-to-new-tab")
            .shortcut
            .as_ref()
            .map(ToString::to_string)
            .as_deref(),
        Some("mod-shift-m")
    );
    assert_eq!(
        row(&actions, "unsplit")
            .shortcut
            .as_ref()
            .map(ToString::to_string)
            .as_deref(),
        Some("mod-shift-u")
    );
}

#[test]
fn a_program_pane_offers_no_split_rows() {
    let state = TabMenuState {
        live_default_shell: false,
        ..middle_card()
    };
    let actions = actions(&english(), TabMenuTarget::Session(2), state);
    let offered: Vec<String> = actions
        .iter()
        .filter(|action| !action.separator)
        .map(|action| action.action.to_string())
        .collect();
    assert_eq!(
        offered,
        vec![
            "new",
            "reopen-closed",
            "duplicate",
            "layout-templates",
            "rename",
            "close",
            "close-others",
            "close-left",
            "close-right",
        ]
    );
}

#[test]
fn an_empty_history_disables_the_reopen_row() {
    let state = TabMenuState {
        can_reopen: false,
        ..middle_card()
    };
    let actions = actions(&english(), TabMenuTarget::Session(2), state);
    assert!(row(&actions, "reopen-closed").disabled);
    assert!(!row(&actions, "rename").disabled);
}

#[test]
fn the_last_tab_in_the_window_cannot_be_closed() {
    let state = TabMenuState {
        closable: false,
        cards: 1,
        index: 0,
        ..middle_card()
    };
    let actions = actions(&english(), TabMenuTarget::Session(1), state);
    assert!(row(&actions, "close").disabled);
    assert_eq!(
        rows(&actions)
            .into_iter()
            .map(|(_, action)| action)
            .collect::<Vec<_>>(),
        vec![
            "new",
            "reopen-closed",
            "duplicate",
            "split-right",
            "split-down",
            "layout-templates",
            "rename",
            "close"
        ]
    );
}

#[test]
fn the_first_and_last_cards_offer_only_the_closes_that_apply() {
    let first = actions(
        &english(),
        TabMenuTarget::Session(1),
        TabMenuState {
            cards: 2,
            index: 0,
            ..middle_card()
        },
    );
    let offered = rows(&first)
        .into_iter()
        .map(|(_, action)| action)
        .collect::<Vec<_>>();
    assert_eq!(
        offered,
        vec![
            "new",
            "reopen-closed",
            "duplicate",
            "split-right",
            "split-down",
            "layout-templates",
            "rename",
            "close",
            "close-others",
            "close-right",
        ]
    );

    let last = actions(
        &english(),
        TabMenuTarget::Session(2),
        TabMenuState {
            cards: 2,
            index: 1,
            ..middle_card()
        },
    );
    let offered = rows(&last)
        .into_iter()
        .map(|(_, action)| action)
        .collect::<Vec<_>>();
    assert_eq!(
        offered,
        vec![
            "new",
            "reopen-closed",
            "duplicate",
            "split-right",
            "split-down",
            "layout-templates",
            "rename",
            "close",
            "close-others",
            "close-left",
        ]
    );
}

#[test]
fn every_label_comes_from_the_catalogue_in_both_languages() {
    let state = middle_card();
    let english_rows = rows(&actions(
        &english(),
        TabMenuTarget::Session(2),
        state.clone(),
    ));
    assert_eq!(
        english_rows
            .iter()
            .map(|(label, _)| label.as_str())
            .collect::<Vec<_>>(),
        vec![
            "New Tab",
            "Reopen Closed Tab",
            "Duplicate Tab",
            "Split Right",
            "Split Down",
            "Split Layout…",
            "Rename Tab",
            "Close Tab",
            "Close Other Tabs",
            "Close Tabs to the Left",
            "Close Tabs to the Right",
        ]
    );

    let chinese_rows = rows(&actions(
        &chinese(),
        TabMenuTarget::Session(2),
        state.clone(),
    ));
    assert_eq!(
        chinese_rows
            .iter()
            .map(|(label, _)| label.as_str())
            .collect::<Vec<_>>(),
        vec![
            "新建标签页",
            "重新打开关闭的标签页",
            "复制标签页",
            "向右分屏",
            "向下分屏",
            "分屏布局…",
            "重命名标签页",
            "关闭标签页",
            "关闭其他标签页",
            "关闭左侧标签页",
            "关闭右侧标签页",
        ]
    );

    let split = TabMenuState {
        is_split: true,
        ..state
    };
    assert_eq!(
        row(
            &actions(&english(), TabMenuTarget::Session(2), split.clone()),
            "unsplit"
        )
        .label,
        "Unsplit"
    );
    assert_eq!(
        row(
            &actions(&chinese(), TabMenuTarget::Session(2), split),
            "unsplit"
        )
        .label,
        "取消分屏"
    );
}

#[test]
fn a_page_tab_offers_a_new_tab_a_reopen_and_its_own_close() {
    for target in [TabMenuTarget::Settings, TabMenuTarget::Tunnels] {
        let state = TabMenuState {
            can_reopen: true,
            ..TabMenuState::default()
        };
        let actions = actions(&english(), target, state);
        assert_eq!(
            rows(&actions),
            vec![
                ("New Tab".into(), "new".into()),
                ("Reopen Closed Tab".into(), "reopen-closed".into()),
                ("Close Tab".into(), "close".into()),
            ]
        );
        assert_eq!(actions.len(), 4);
        assert!(actions[2].separator);
        assert_eq!(actions[0].icon, Some(MenuIcon::Plus));
        assert_eq!(actions[1].icon, Some(MenuIcon::Reopen));
        assert_eq!(actions[3].icon, Some(MenuIcon::Close));
        assert!(!actions[1].disabled);
        assert!(!actions[3].disabled);
    }

    let page = actions(&chinese(), TabMenuTarget::Settings, TabMenuState::default());
    assert_eq!(
        rows(&page)
            .into_iter()
            .map(|(label, _)| label)
            .collect::<Vec<_>>(),
        vec!["新建标签页", "重新打开关闭的标签页", "关闭标签页"]
    );
    assert!(
        row(&page, "reopen-closed").disabled,
        "an empty history disables reopening on a page too"
    );
}
