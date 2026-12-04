//! The rows the tab strip's menu offers for each target and language.
//!
//! The menu entity itself is covered by the window test in `template_ui`;
//! these tests read the localized list a right-click would show.

use tterm_core::i18n::language::Language;
use tterm_ui::components::context_menu::MenuIcon;

use super::{MenuAction, TabMenuState, TabMenuTarget, actions};
use crate::locale::Locale;

fn english() -> Locale {
    Locale::new(Language::En)
}

fn chinese() -> Locale {
    Locale::new(Language::Zh)
}

/// A window with three cards where the middle one was clicked.
fn middle_card() -> TabMenuState {
    TabMenuState {
        is_split: false,
        live_default_shell: true,
        closable: true,
        cards: 3,
        index: 1,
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
            ("Split Right".into(), "split-right".into()),
            ("Split Down".into(), "split-down".into()),
            ("Split Layout…".into(), "layout-templates".into()),
            ("Close Tab".into(), "close".into()),
            ("Close Other Tabs".into(), "close-others".into()),
            ("Close Tabs to the Left".into(), "close-left".into()),
            ("Close Tabs to the Right".into(), "close-right".into()),
        ]
    );
    // The divider sits between the layout rows and the closing rows.
    assert_eq!(
        actions.iter().position(|action| action.separator),
        Some(4),
        "the separator only separates the closes"
    );
    assert_eq!(row(&actions, "new").icon, Some(MenuIcon::Plus));
    assert_eq!(row(&actions, "close").icon, Some(MenuIcon::Close));
}

#[test]
fn a_split_card_offers_unsplit_and_no_split_rows() {
    let state = TabMenuState {
        is_split: true,
        ..middle_card()
    };
    let actions = actions(&english(), TabMenuTarget::Session(2), state);
    assert_eq!(
        rows(&actions),
        vec![
            ("New Tab".into(), "new".into()),
            ("Unsplit".into(), "unsplit".into()),
            ("Split Layout…".into(), "layout-templates".into()),
            ("Close Tab".into(), "close".into()),
            ("Close Other Tabs".into(), "close-others".into()),
            ("Close Tabs to the Left".into(), "close-left".into()),
            ("Close Tabs to the Right".into(), "close-right".into()),
        ]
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
            "layout-templates",
            "close",
            "close-others",
            "close-left",
            "close-right",
        ]
    );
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
            "split-right",
            "split-down",
            "layout-templates",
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
            "split-right",
            "split-down",
            "layout-templates",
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
            "split-right",
            "split-down",
            "layout-templates",
            "close",
            "close-others",
            "close-left",
        ]
    );
}

#[test]
fn every_label_comes_from_the_catalogue_in_both_languages() {
    let state = middle_card();
    let english_rows = rows(&actions(&english(), TabMenuTarget::Session(2), state));
    assert_eq!(
        english_rows
            .iter()
            .map(|(label, _)| label.as_str())
            .collect::<Vec<_>>(),
        vec![
            "New Tab",
            "Split Right",
            "Split Down",
            "Split Layout…",
            "Close Tab",
            "Close Other Tabs",
            "Close Tabs to the Left",
            "Close Tabs to the Right",
        ]
    );

    let chinese_rows = rows(&actions(&chinese(), TabMenuTarget::Session(2), state));
    assert_eq!(
        chinese_rows
            .iter()
            .map(|(label, _)| label.as_str())
            .collect::<Vec<_>>(),
        vec![
            "新建标签页",
            "向右分屏",
            "向下分屏",
            "分屏布局…",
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
            &actions(&english(), TabMenuTarget::Session(2), split),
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
fn a_page_tab_offers_a_new_tab_and_its_own_close_only() {
    for target in [TabMenuTarget::Settings, TabMenuTarget::Tunnels] {
        let actions = actions(&english(), target, TabMenuState::default());
        assert_eq!(
            rows(&actions),
            vec![
                ("New Tab".into(), "new".into()),
                ("Close Tab".into(), "close".into()),
            ]
        );
        assert_eq!(actions.len(), 3);
        assert!(actions[1].separator);
        assert_eq!(actions[0].icon, Some(MenuIcon::Plus));
        assert_eq!(actions[2].icon, Some(MenuIcon::Close));
        assert!(!actions[2].disabled);
    }

    let page = actions(&chinese(), TabMenuTarget::Settings, TabMenuState::default());
    assert_eq!(
        rows(&page)
            .into_iter()
            .map(|(label, _)| label)
            .collect::<Vec<_>>(),
        vec!["新建标签页", "关闭标签页"]
    );
}
