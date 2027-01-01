//! The rows the tab strip's menu offers for each target and language.
//!
//! The menu entity itself is covered by the window test in `template_ui`;
//! these tests read the localized list a right-click would show.

use tterm_core::i18n::language::Language;
use tterm_core::workspace::tab::{Tab, TabConnection, TabType};
use tterm_ui::components::context_menu::MenuIcon;

use super::{
    MenuAction, TabConnectionAction, TabMenuShortcuts, TabMenuState, TabMenuTarget, actions,
    connection_action,
};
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
        new_tab: Some("mod-shift-n".into()),
        rename: Some("mod-shift-r".into()),
        duplicate: Some("mod-shift-d".into()),
        reopen: Some("mod-shift-t".into()),
        move_to_new_tab: Some("mod-shift-m".into()),
        close: Some("mod-w".into()),
        split_right: Some("mod-d".into()),
        split_down: Some("mod-shift-d".into()),
        unsplit: Some("mod-shift-u".into()),
        layout_templates: Some("mod-shift-l".into()),
    }
}

/// A window with three cards where the middle one was clicked.
fn middle_card() -> TabMenuState {
    TabMenuState {
        is_split: false,
        duplicable: true,
        closable: true,
        ssh: false,
        log_recording: Some(false),
        connection: None,
        header_pinned: true,
        close_others: true,
        close_left: true,
        close_right: true,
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

/// The actions of every row, skipping separators.
fn offered(actions: &[MenuAction]) -> Vec<String> {
    actions
        .iter()
        .filter(|action| !action.separator)
        .map(|action| action.action.to_string())
        .collect()
}

fn row<'a>(actions: &'a [MenuAction], action: &str) -> &'a MenuAction {
    actions
        .iter()
        .find(|row| row.action == action)
        .unwrap_or_else(|| panic!("the menu has a {action} row"))
}

fn shortcut(actions: &[MenuAction], action: &str) -> Option<String> {
    row(actions, action)
        .shortcut
        .as_ref()
        .map(ToString::to_string)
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
            ("Edit Tab…".into(), "rename".into()),
            ("Start Logging".into(), "log-start".into()),
            ("View Logs".into(), "log-view".into()),
            ("Collapse Tab".into(), "collapse-tab".into()),
            ("Close Tab".into(), "close".into()),
            ("Close Other Tabs".into(), "close-others".into()),
            ("Close Tabs to the Left".into(), "close-left".into()),
            ("Close Tabs to the Right".into(), "close-right".into()),
        ]
    );
    // The divider sits between the layout rows and the closing rows.
    assert_eq!(
        actions.iter().position(|action| action.separator),
        Some(9),
        "the separator only separates the closes"
    );
    assert_eq!(row(&actions, "new").icon, Some(MenuIcon::Plus));
    assert_eq!(row(&actions, "close").icon, Some(MenuIcon::Close));
    assert_eq!(row(&actions, "rename").icon, Some(MenuIcon::Edit));
    assert_eq!(row(&actions, "duplicate").icon, Some(MenuIcon::Duplicate));
    assert_eq!(row(&actions, "reopen-closed").icon, Some(MenuIcon::Reopen));
    assert_eq!(
        row(&actions, "split-right").icon,
        Some(MenuIcon::Duplicate),
        "the split rows carry an icon too"
    );
    assert_eq!(row(&actions, "split-down").icon, Some(MenuIcon::Copy));
    assert_eq!(row(&actions, "layout-templates").icon, Some(MenuIcon::Star));
    assert_eq!(row(&actions, "close-others").icon, None);
    assert_eq!(
        row(&actions, "collapse-tab").icon,
        Some(MenuIcon::CollapseTab),
        "the collapse row carries the funnel the panel's trigger shows"
    );
    assert_eq!(
        shortcut(&actions, "collapse-tab"),
        None,
        "no chord puts a card away yet"
    );
}

#[test]
fn every_shortcut_comes_from_the_keymap() {
    let actions = actions(&english(), TabMenuTarget::Session(2), middle_card());
    assert_eq!(shortcut(&actions, "new").as_deref(), Some("mod-shift-n"));
    assert_eq!(shortcut(&actions, "rename").as_deref(), Some("mod-shift-r"));
    assert_eq!(
        shortcut(&actions, "duplicate").as_deref(),
        Some("mod-shift-d")
    );
    assert_eq!(
        shortcut(&actions, "reopen-closed").as_deref(),
        Some("mod-shift-t")
    );
    assert_eq!(shortcut(&actions, "close").as_deref(), Some("mod-w"));
    assert_eq!(shortcut(&actions, "split-right").as_deref(), Some("mod-d"));
    assert_eq!(
        shortcut(&actions, "split-down").as_deref(),
        Some("mod-shift-d")
    );
    assert_eq!(
        shortcut(&actions, "layout-templates").as_deref(),
        Some("mod-shift-l")
    );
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
            ("Split Right".into(), "split-right".into()),
            ("Split Down".into(), "split-down".into()),
            ("Unsplit".into(), "unsplit".into()),
            ("Move to New Tab".into(), "move-to-new-tab".into()),
            ("Split Layout…".into(), "layout-templates".into()),
            ("Edit Tab…".into(), "rename".into()),
            ("Start Logging".into(), "log-start".into()),
            ("View Logs".into(), "log-view".into()),
            ("Collapse Tab".into(), "collapse-tab".into()),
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
    assert_eq!(row(&actions, "unsplit").icon, Some(MenuIcon::MoveOut));
    assert_eq!(
        shortcut(&actions, "move-to-new-tab").as_deref(),
        Some("mod-shift-m")
    );
    assert_eq!(
        shortcut(&actions, "unsplit").as_deref(),
        Some("mod-shift-u")
    );
    // The chord closes the pointed pane rather than the split, so a split
    // card's Close Tab row shows no chord.
    assert_eq!(shortcut(&actions, "close"), None);
}

#[test]
fn an_ssh_tab_pins_and_unpins_its_connection_header() {
    let pinned = TabMenuState {
        ssh: true,
        header_pinned: true,
        ..middle_card()
    };
    let pinned_rows = actions(&english(), TabMenuTarget::Session(2), pinned.clone());
    assert_eq!(
        row(&pinned_rows, "unpin-header").label,
        "Unpin Connection Header"
    );
    assert_eq!(row(&pinned_rows, "unpin-header").icon, Some(MenuIcon::Link));
    assert_eq!(shortcut(&pinned_rows, "unpin-header"), None);
    assert_eq!(
        offered(&pinned_rows),
        vec![
            "new",
            "reopen-closed",
            "duplicate",
            "split-right",
            "split-down",
            "layout-templates",
            "rename",
            "unpin-header",
            "log-start",
            "log-view",
            "collapse-tab",
            "close",
            "close-others",
            "close-left",
            "close-right",
        ]
    );

    let unpinned = TabMenuState {
        header_pinned: false,
        ..pinned
    };
    let unpinned_rows = actions(&english(), TabMenuTarget::Session(2), unpinned);
    assert_eq!(
        row(&unpinned_rows, "pin-header").label,
        "Pin Connection Header"
    );
    assert_eq!(row(&unpinned_rows, "pin-header").icon, Some(MenuIcon::Link));

    let chinese_pin = actions(
        &chinese(),
        TabMenuTarget::Session(2),
        TabMenuState {
            ssh: true,
            header_pinned: false,
            ..middle_card()
        },
    );
    assert_eq!(row(&chinese_pin, "pin-header").label, "固定连接信息栏");
    let chinese_unpin = actions(
        &chinese(),
        TabMenuTarget::Session(2),
        TabMenuState {
            ssh: true,
            header_pinned: true,
            ..middle_card()
        },
    );
    assert_eq!(
        row(&chinese_unpin, "unpin-header").label,
        "取消固定连接信息栏"
    );
}

#[test]
fn a_quick_ssh_tab_offers_saving_its_connection_before_the_header_row() {
    let state = TabMenuState {
        ssh: true,
        connection: Some(TabConnectionAction::Save),
        ..middle_card()
    };
    let english_rows = actions(&english(), TabMenuTarget::Session(2), state.clone());
    assert_eq!(
        offered(&english_rows),
        vec![
            "new",
            "reopen-closed",
            "duplicate",
            "split-right",
            "split-down",
            "layout-templates",
            "rename",
            "edit-connection",
            "unpin-header",
            "log-start",
            "log-view",
            "collapse-tab",
            "close",
            "close-others",
            "close-left",
            "close-right",
        ]
    );
    let save = row(&english_rows, "edit-connection");
    assert_eq!(save.label, "Save as Connection Configuration");
    assert_eq!(save.icon, Some(MenuIcon::Edit));
    assert_eq!(shortcut(&english_rows, "edit-connection"), None);

    let chinese_rows = actions(&chinese(), TabMenuTarget::Session(2), state);
    assert_eq!(
        row(&chinese_rows, "edit-connection").label,
        "保存为连接配置"
    );
}

#[test]
fn a_saved_ssh_tab_offers_editing_its_connection_before_the_header_row() {
    let state = TabMenuState {
        ssh: true,
        connection: Some(TabConnectionAction::Edit),
        ..middle_card()
    };
    let english_rows = actions(&english(), TabMenuTarget::Session(2), state.clone());
    assert_eq!(
        offered(&english_rows),
        vec![
            "new",
            "reopen-closed",
            "duplicate",
            "split-right",
            "split-down",
            "layout-templates",
            "rename",
            "edit-connection",
            "unpin-header",
            "log-start",
            "log-view",
            "collapse-tab",
            "close",
            "close-others",
            "close-left",
            "close-right",
        ]
    );
    let edit = row(&english_rows, "edit-connection");
    assert_eq!(edit.label, "Edit Connection Configuration");
    assert_eq!(edit.icon, Some(MenuIcon::Edit));
    assert_eq!(shortcut(&english_rows, "edit-connection"), None);

    let chinese_rows = actions(&chinese(), TabMenuTarget::Session(2), state);
    assert_eq!(row(&chinese_rows, "edit-connection").label, "修改连接配置");
}

#[test]
fn local_and_ssh_can_be_saved_and_linked_serial_tabs_can_be_edited() {
    fn ssh(profile_id: Option<&str>) -> Tab {
        let mut tab = Tab::new("tab", "example", TabType::Ssh);
        let mut connection = TabConnection::default();
        connection.set_profile_id(profile_id.map(str::to_owned));
        tab.set_connection(Some(connection));
        tab
    }

    assert_eq!(
        connection_action(&ssh(None)),
        Some(TabConnectionAction::Save)
    );
    assert_eq!(
        connection_action(&ssh(Some("saved"))),
        Some(TabConnectionAction::Edit)
    );
    assert_eq!(
        connection_action(&ssh(Some(""))),
        Some(TabConnectionAction::Save)
    );
    assert_eq!(
        connection_action(&Tab::new("tab", "shell", TabType::Terminal)),
        Some(TabConnectionAction::SaveLocal)
    );
    let mut serial = Tab::new("tab", "serial", TabType::Serial);
    serial.set_connection(ssh(Some("serial-id")).connection.clone());
    assert_eq!(connection_action(&serial), Some(TabConnectionAction::Edit));
    assert_eq!(
        connection_action(&Tab::new("tab", "serial", TabType::Serial)),
        None
    );
}

#[test]
fn an_unduplicable_pane_offers_no_split_rows() {
    let state = TabMenuState {
        duplicable: false,
        ..middle_card()
    };
    let actions = actions(&english(), TabMenuTarget::Session(2), state);
    assert_eq!(
        offered(&actions),
        vec![
            "new",
            "reopen-closed",
            "duplicate",
            "layout-templates",
            "rename",
            "log-start",
            "log-view",
            "collapse-tab",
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
        close_others: false,
        close_left: false,
        close_right: false,
        ..middle_card()
    };
    let actions = actions(&english(), TabMenuTarget::Session(1), state);
    assert!(row(&actions, "close").disabled);
    assert!(
        row(&actions, "close-others").disabled,
        "the only tab left cannot close itself as another"
    );
    assert!(row(&actions, "close-left").disabled);
    assert!(row(&actions, "close-right").disabled);
    assert_eq!(
        offered(&actions),
        vec![
            "new",
            "reopen-closed",
            "duplicate",
            "split-right",
            "split-down",
            "layout-templates",
            "rename",
            "log-start",
            "log-view",
            "collapse-tab",
            "close",
            "close-others",
            "close-left",
            "close-right",
        ]
    );
}

#[test]
fn the_first_and_last_cards_disable_the_closes_that_do_not_apply() {
    let first = actions(
        &english(),
        TabMenuTarget::Session(1),
        TabMenuState {
            close_others: true,
            close_left: false,
            close_right: true,
            ..middle_card()
        },
    );
    assert!(row(&first, "close-left").disabled);
    assert!(!row(&first, "close-right").disabled);
    assert!(
        !row(&first, "close-others").disabled,
        "the other two cards can still close"
    );
    assert_eq!(
        offered(&first),
        vec![
            "new",
            "reopen-closed",
            "duplicate",
            "split-right",
            "split-down",
            "layout-templates",
            "rename",
            "log-start",
            "log-view",
            "collapse-tab",
            "close",
            "close-others",
            "close-left",
            "close-right",
        ]
    );

    let last = actions(
        &english(),
        TabMenuTarget::Session(2),
        TabMenuState {
            close_others: false,
            close_left: true,
            close_right: false,
            ..middle_card()
        },
    );
    assert!(!row(&last, "close-left").disabled);
    assert!(row(&last, "close-right").disabled);
}

#[test]
fn a_session_card_offers_the_log_row_that_matches_its_state() {
    let idle = actions(&english(), TabMenuTarget::Session(2), middle_card());
    let start = row(&idle, "log-start");
    assert_eq!(start.label, "Start Logging");
    assert_eq!(start.icon, None);
    assert!(!start.disabled);
    assert!(idle.iter().all(|action| action.action != "log-stop"));
    assert_eq!(row(&idle, "log-view").label, "View Logs");
    assert!(!row(&idle, "log-view").disabled);

    let recording = actions(
        &english(),
        TabMenuTarget::Session(2),
        TabMenuState {
            log_recording: Some(true),
            ..middle_card()
        },
    );
    assert_eq!(row(&recording, "log-stop").label, "Stop Logging");
    assert_eq!(row(&recording, "log-view").label, "View Logs");
    assert!(
        recording.iter().all(|action| action.action != "log-start"),
        "a recording card offers the stop row instead of the start row"
    );

    // A page tab has no session, so it has no log row.
    let page = actions(&english(), TabMenuTarget::Settings, TabMenuState::default());
    assert!(page.iter().all(|action| !action.action.starts_with("log-")));

    // A card whose session never opened has nothing to log either.
    let failed = actions(
        &english(),
        TabMenuTarget::Session(2),
        TabMenuState {
            log_recording: None,
            ..middle_card()
        },
    );
    assert!(
        failed
            .iter()
            .all(|action| !action.action.starts_with("log-"))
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
            "Edit Tab…",
            "Start Logging",
            "View Logs",
            "Collapse Tab",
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
            "编辑标签页…",
            "开始记录日志",
            "查看日志",
            "收起标签页",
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
fn a_page_tab_offers_the_same_closes_as_a_session_card() {
    for target in [TabMenuTarget::Settings, TabMenuTarget::Tunnels] {
        let state = TabMenuState {
            closable: true,
            close_others: true,
            close_left: true,
            close_right: false,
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
                ("Close Other Tabs".into(), "close-others".into()),
                ("Close Tabs to the Left".into(), "close-left".into()),
                ("Close Tabs to the Right".into(), "close-right".into()),
            ]
        );
        assert_eq!(actions.len(), 7);
        assert!(actions[2].separator);
        assert_eq!(actions[0].icon, Some(MenuIcon::Plus));
        assert_eq!(actions[1].icon, Some(MenuIcon::Reopen));
        assert_eq!(actions[3].icon, Some(MenuIcon::Close));
        assert!(
            actions.iter().all(|action| action.action != "collapse-tab"),
            "a page tab holds no session the panel could keep"
        );
        assert!(!actions[1].disabled);
        assert!(!actions[3].disabled);
        assert!(!row(&actions, "close-others").disabled);
        assert!(!row(&actions, "close-left").disabled);
        assert!(row(&actions, "close-right").disabled);
    }

    let page = actions(&chinese(), TabMenuTarget::Settings, TabMenuState::default());
    assert_eq!(
        rows(&page)
            .into_iter()
            .map(|(label, _)| label)
            .collect::<Vec<_>>(),
        vec![
            "新建标签页",
            "重新打开关闭的标签页",
            "关闭标签页",
            "关闭其他标签页",
            "关闭左侧标签页",
            "关闭右侧标签页",
        ]
    );
    assert!(
        row(&page, "reopen-closed").disabled,
        "an empty history disables reopening on a page too"
    );
    assert!(
        row(&page, "close-others").disabled,
        "a default page state has no other tab to close"
    );
}
