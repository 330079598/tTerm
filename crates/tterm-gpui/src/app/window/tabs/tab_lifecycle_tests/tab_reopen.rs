//! Reopening a closing: the history, its order and its limits.

use super::*;
use crate::app::window::session::split_state::Edge;
use crate::app::window::tabs::tab_close_guard::CloseStage;
use tterm_core::workspace::tabs_state::reopen::history::CLOSED_TABS_LIMIT;

// --- Reopen closed tab ---------------------------------------------------

#[gpui_kit::test]
fn a_closed_tab_goes_back_to_its_place_when_it_is_reopened(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let second = harness.add_placeholder_tab("Second");
    let title = harness.tab_title(second);
    assert!(request_close(
        &mut harness,
        CloseKind::SinglePane,
        vec![second]
    ));
    harness.update(|workspace, _, _| {
        assert_eq!(workspace.tabs.len(), 1);
        assert!(workspace.has_closed_tabs());
        assert_eq!(workspace.ui.lifecycle.closed.len(), 1);
    });
    harness.update(|workspace, window, cx| {
        assert!(workspace.reopen_closed_tab(window, cx));
        assert_eq!(workspace.tabs.len(), 2);
        assert!(!workspace.has_closed_tabs());
    });
    let reopened = harness.update(|workspace, _, _| workspace.tabs.active_id());
    assert_ne!(reopened, second, "the reopened pane is a fresh session");
    assert_eq!(harness.tab_title(reopened), title);
}

#[gpui_kit::test]
fn an_empty_history_does_not_swallow_the_shortcut(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    harness.update(|workspace, window, cx| {
        assert!(!workspace.has_closed_tabs());
        assert!(!workspace.reopen_closed_tab(window, cx));
    });
}

#[gpui_kit::test]
fn a_pane_closed_out_of_a_split_returns_beside_its_anchor(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let second = harness.add_placeholder_tab("Second");
    harness.update(|workspace, window, cx| {
        workspace.split_tab(second, 1, Edge::Right, window, cx);
        assert!(workspace.splits.is_split(1));
    });
    assert!(request_close(
        &mut harness,
        CloseKind::SinglePane,
        vec![second]
    ));
    harness.update(|workspace, _, _| {
        assert_eq!(workspace.splits.card_panes(1), vec![1]);
        assert!(workspace.has_closed_tabs());
    });
    harness.update(|workspace, window, cx| {
        assert!(workspace.reopen_closed_tab(window, cx));
        let panes = workspace.splits.card_panes(1);
        assert_eq!(panes.len(), 2, "the pane returns into its old card");
        assert!(panes.contains(&1));
        assert!(!panes.contains(&second));
        assert!(workspace.splits.is_split(1));
    });
}

#[gpui_kit::test]
fn a_whole_split_card_returns_with_its_shape(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let second = harness.add_placeholder_tab("Second");
    let third = harness.add_placeholder_tab("Third");
    harness.update(|workspace, window, cx| {
        workspace.split_tab(second, 1, Edge::Right, window, cx);
    });
    // The card is opened for closing with the panel, whose split question is
    // answered first.
    assert!(request_close(
        &mut harness,
        CloseKind::Card,
        vec![1, second]
    ));
    harness.update(|workspace, window, cx| {
        assert_eq!(workspace.close_guard_stage(), Some(CloseStage::Split));
        workspace.confirm_close_guard(window, cx);
        assert_eq!(workspace.tabs.len(), 1);
        assert_eq!(workspace.ui.lifecycle.closed.len(), 1);
    });
    harness.update(|workspace, window, cx| {
        assert!(workspace.reopen_closed_tab(window, cx));
        assert_eq!(workspace.tabs.len(), 3);
        let cards = workspace.splits.card_active_ids();
        assert_eq!(cards.len(), 2, "the card comes back as one card");
        assert_eq!(cards[1], third);
        assert!(workspace.splits.is_split(cards[0]));
        assert_eq!(workspace.splits.card_panes(cards[0]).len(), 2);
    });
}

#[gpui_kit::test]
fn close_others_reopens_in_the_order_they_closed(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let second = harness.add_placeholder_tab("Second");
    let third = harness.add_placeholder_tab("Third");
    let second_title = harness.tab_title(second);
    let third_title = harness.tab_title(third);
    assert!(request_close(
        &mut harness,
        CloseKind::Batch,
        vec![second, third]
    ));
    harness.update(|workspace, _, _| {
        assert_eq!(workspace.tabs.len(), 1);
        assert_eq!(workspace.ui.lifecycle.closed.len(), 2);
    });
    // The newest closing comes back first, which is the tab on the right.
    harness.update(|workspace, window, cx| {
        assert!(workspace.reopen_closed_tab(window, cx));
        assert_eq!(workspace.tabs.len(), 2);
        assert!(workspace.has_closed_tabs());
    });
    let reopened_third = harness.update(|workspace, _, _| workspace.tabs.active_id());
    assert_eq!(harness.tab_title(reopened_third), third_title);
    harness.update(|workspace, window, cx| {
        assert!(workspace.reopen_closed_tab(window, cx));
        assert_eq!(workspace.tabs.len(), 3);
        assert!(!workspace.has_closed_tabs());
    });
    let reopened_second = harness.update(|workspace, _, _| workspace.tabs.active_id());
    assert_eq!(harness.tab_title(reopened_second), second_title);
}

#[gpui_kit::test]
fn the_history_keeps_at_most_the_recorded_limit(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    for index in 0..CLOSED_TABS_LIMIT + 2 {
        let tab = harness.add_placeholder_tab(&format!("Card {index}"));
        assert!(request_close(
            &mut harness,
            CloseKind::SinglePane,
            vec![tab]
        ));
    }
    harness.update(|workspace, _, _| {
        assert_eq!(workspace.ui.lifecycle.closed.len(), CLOSED_TABS_LIMIT);
    });
}

#[gpui_kit::test]
fn a_closing_never_keeps_the_password_it_typed(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let second = harness.add_placeholder_tab("Second");
    harness.update(|workspace, _, _| {
        let mut connection = TabConnection::default();
        connection.set_connection_type(Some(ConnectionType::Terminal));
        connection.set_password(Some("secret".to_string()));
        let tab = workspace.tabs.get_mut(second).expect("the tab exists");
        tab.saved.set_connection(Some(connection));
    });
    assert!(request_close(
        &mut harness,
        CloseKind::SinglePane,
        vec![second]
    ));
    harness.update(|workspace, _, _| {
        let entry = workspace
            .ui
            .lifecycle
            .closed
            .last()
            .expect("the closing is recorded");
        let connection = entry.tabs[0]
            .field("connection")
            .expect("a session keeps its connection");
        assert!(
            connection.get("password").is_none(),
            "a closed tab drops the password typed for it"
        );
    });
}
