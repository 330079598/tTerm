//! The pane context menu, exercised through real right-clicks and its rows.
//!
//! The menu is the production `ContextMenu` entity, so these tests cover the
//! gesture that opens it, keyboard dismissal and focus restoration, and the
//! rows that act on the pane. Paste keeps its gate: nothing reaches the
//! session until the gate delivers approved text. The row cases build the
//! rows directly, because the order, the icons and the disabled rules are what
//! the WebView shows and a frame would only repeat them.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{
    AppContext as _, ClipboardItem, Context, Entity, InteractiveElement, IntoElement, Modifiers,
    MouseButton, ParentElement, Render, Styled, TestAppContext, VisualTestContext, Window, div,
    point, px,
};
use tterm_core::config::keymap::KeymapConfig as PersistedKeymapConfig;
use tterm_core::i18n::language::Language;
use tterm_core::keymap::actions::KeymapActionId;
use tterm_core::keymap::chord::format_chord;
use tterm_core::keymap::config::{default_keymap_config, resolve_effective_keymap};
use tterm_terminal::grid::{CellSize, GridSize};
use tterm_terminal::terminal::{Config, Terminal};
use tterm_terminal_view::view::context_menu::{ContextMenuHandler, ContextMenuRequest};
use tterm_terminal_view::view::paste::PasteRequest;
use tterm_terminal_view::view::{TerminalView, TerminalViewConfig};
use tterm_ui::components::context_menu::{MenuAction, MenuIcon};
use tterm_ui::tokens::palette::DARK;

use super::rows::{
    self, CLEAR_HISTORY, COPY, COPY_COMMAND_OUTPUT, COPY_LINK, FIND, MenuShortcuts, MenuState,
    OPEN_LINK, PASTE, RESET_TERMINAL, SAVE, SAVE_CONTENTS, TOGGLE_COMPOSER,
    TOGGLE_KEYWORD_HIGHLIGHT, ZMODEM_RECEIVE, ZMODEM_SEND,
};
use super::{LinkOpener, PaneContextMenu};
use crate::app::keymap::KeymapRouter;
use crate::locale::{Locale, LocaleGlobal};

type GateSlot = Rc<RefCell<Option<PasteRequest>>>;
type Opened = Rc<RefCell<Vec<String>>>;

/// One pane, its menu and the gate every paste request reaches.
struct MenuHarness {
    view: Entity<TerminalView>,
    menu: Entity<PaneContextMenu>,
    model: Arc<Terminal>,
    bytes: Rc<RefCell<Vec<u8>>>,
    gate: GateSlot,
    /// Every URI the Open Link row handed to the platform opener.
    opened: Opened,
}

/// The URI every link in these tests names.
const LINK_URI: &str = "https://example.com";

/// An opener that records its URI instead of launching a browser.
fn recording_opener(opened: &Opened) -> LinkOpener {
    let opened = Rc::clone(opened);
    Rc::new(move |uri, _, _| opened.borrow_mut().push(uri))
}

/// A model whose first cell belongs to `LINK_URI`.
fn link_model() -> Arc<Terminal> {
    let model = Arc::new(Terminal::new(
        Config::default(),
        GridSize::new(80, 24),
        CellSize::new(8, 16),
    ));
    model.write(
        format!(
            "{LINK_URI}
"
        )
        .as_bytes(),
    );
    model
}

impl MenuHarness {
    fn is_open(&self, cx: &gpui_kit::App) -> bool {
        self.menu.read(cx).is_open(cx)
    }

    fn view_focused(&self, window: &Window, cx: &gpui_kit::App) -> bool {
        self.view.read(cx).focus_handle().is_focused(window)
    }
}

impl Render for MenuHarness {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| "context-menu-harness".into())
            .relative()
            .size_full()
            .child(self.view.clone())
            .child(self.menu.clone())
    }
}

fn init(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        tterm_ui::init(cx);
        tterm_terminal_view::view::bind_keys(cx);
    });
}

fn model() -> Arc<Terminal> {
    let model = Arc::new(Terminal::new(
        Config::default(),
        GridSize::new(80, 24),
        CellSize::new(8, 16),
    ));
    model.write(b"hello world\r\n");
    model
}

fn view_config(
    bytes: Rc<RefCell<Vec<u8>>>,
    gate: GateSlot,
    right_click_paste: bool,
    context_menu: ContextMenuHandler,
) -> TerminalViewConfig {
    TerminalViewConfig {
        input: Some(Rc::new(move |input| {
            bytes.borrow_mut().extend_from_slice(input)
        })),
        right_click_paste,
        context_menu: Some(context_menu),
        paste_gate: Some(Rc::new(move |request: PasteRequest, _, _| {
            *gate.borrow_mut() = Some(request);
            true
        })),
        ..TerminalViewConfig::default()
    }
}

fn harness(
    cx: &mut TestAppContext,
    right_click_paste: bool,
) -> (Entity<MenuHarness>, VisualTestContext) {
    harness_with_model(cx, right_click_paste, model())
}

/// A harness whose pane shows `model`, so a link test can start the grid with
/// a URI.
fn harness_with_model(
    cx: &mut TestAppContext,
    right_click_paste: bool,
    model: Arc<Terminal>,
) -> (Entity<MenuHarness>, VisualTestContext) {
    init(cx);
    let bytes: Rc<RefCell<Vec<u8>>> = Rc::new(RefCell::new(Vec::new()));
    let gate: GateSlot = Rc::new(RefCell::new(None));
    let model_for_view = Arc::clone(&model);
    let bytes_for_view = Rc::clone(&bytes);
    let gate_for_view = Rc::clone(&gate);
    let opened: Opened = Rc::new(RefCell::new(Vec::new()));
    let opener = recording_opener(&opened);
    let opened_window = Rc::new(RefCell::new(None));
    let slot = Rc::clone(&opened_window);
    cx.update(|cx| {
        let task = gpui_kit::open_window(Default::default(), cx, move |window, cx| {
            let locale = cx.new(|_| Locale::new(Language::En));
            LocaleGlobal::set(cx, locale);
            let menu = cx.new(|_| PaneContextMenu::new(DARK, opener));
            let config = view_config(
                bytes_for_view,
                gate_for_view,
                right_click_paste,
                super::view_handler(menu.clone()),
            );
            let view = cx.new(|cx| TerminalView::new(cx, model_for_view, config));
            window.focus(&view.read(cx).focus_handle(), cx);
            cx.new(|_| MenuHarness {
                view,
                menu,
                model,
                bytes,
                gate,
                opened,
            })
        });
        cx.spawn(async move |_| {
            *slot.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let (window, root) = opened_window
        .borrow_mut()
        .take()
        .expect("context-menu window open task resolved")
        .expect("open the context-menu test window");
    (root, VisualTestContext::from_window(window, cx))
}

fn redraw(visual: &mut VisualTestContext) {
    visual.update(|window, cx| window.draw(cx).clear(cx));
}

fn pane_center(visual: &mut VisualTestContext) -> gpui_kit::Point<gpui_kit::Pixels> {
    visual
        .debug_bounds("context-menu-harness")
        .expect("the harness is laid out")
        .center()
}

/// The middle of the pane's first cell, where a link model starts its URI.
fn first_cell(visual: &mut VisualTestContext) -> gpui_kit::Point<gpui_kit::Pixels> {
    let bounds = visual
        .debug_bounds("context-menu-harness")
        .expect("the harness is laid out");
    gpui_kit::point(bounds.origin.x + px(4.0), bounds.origin.y + px(8.0))
}

fn shift() -> Modifiers {
    Modifiers {
        shift: true,
        ..Default::default()
    }
}

fn open_menu_at(
    visual: &mut VisualTestContext,
    position: gpui_kit::Point<gpui_kit::Pixels>,
    modifiers: Modifiers,
) {
    visual.simulate_mouse_down(position, MouseButton::Right, modifiers);
    redraw(visual);
}

fn is_open(root: &Entity<MenuHarness>, visual: &mut VisualTestContext) -> bool {
    visual.read(|cx| root.read(cx).is_open(cx))
}

fn clip(visual: &mut VisualTestContext) -> Option<String> {
    visual.read(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
}

fn english(cx: &mut TestAppContext) {
    init(cx);
    cx.update(|cx| {
        let locale = cx.new(|_| Locale::new(Language::En));
        LocaleGlobal::set(cx, locale);
    });
}

/// The row with `action`, which every menu carries unless it is conditional.
fn find<'a>(rows: &'a [MenuAction], action: &str) -> &'a MenuAction {
    rows.iter()
        .find(|row| row.action == action)
        .expect("the menu carries the row")
}

/// Every row's action and whether it is a separator.
fn shape(rows: &[MenuAction]) -> Vec<(String, bool)> {
    rows.iter()
        .map(|row| (row.action.to_string(), row.separator))
        .collect()
}

#[gpui_kit::test]
fn shift_right_click_opens_the_real_menu_and_escape_restores_the_pane_focus(
    cx: &mut TestAppContext,
) {
    let (root, mut visual) = harness(cx, false);
    redraw(&mut visual);
    assert!(!is_open(&root, &mut visual));
    let position = pane_center(&mut visual);
    open_menu_at(&mut visual, position, shift());
    assert!(is_open(&root, &mut visual), "Shift opens the menu");
    visual.update(|window, cx| {
        assert!(root.read(cx).menu.read(cx).is_open(cx));
        assert!(
            !root.read(cx).view_focused(window, cx),
            "the menu takes focus while it is open"
        );
    });

    visual.simulate_keystrokes("escape");
    redraw(&mut visual);
    assert!(!is_open(&root, &mut visual), "Escape dismisses the menu");
    visual.update(|window, cx| {
        assert!(
            root.read(cx).view_focused(window, cx),
            "focus returns to the pane the menu came from"
        );
    });
}

#[gpui_kit::test]
fn a_click_outside_dismisses_the_menu_without_losing_the_pane(cx: &mut TestAppContext) {
    let (root, mut visual) = harness(cx, false);
    redraw(&mut visual);
    let position = pane_center(&mut visual);
    open_menu_at(&mut visual, position, shift());
    assert!(is_open(&root, &mut visual));
    visual.simulate_click(point(px(6.0), px(6.0)), Modifiers::default());
    redraw(&mut visual);
    assert!(!is_open(&root, &mut visual), "the outside click closes it");
    visual.update(|window, cx| {
        assert!(
            root.read(cx).view_focused(window, cx),
            "the click leaves the pane able to take input"
        );
    });
}

#[gpui_kit::test]
fn keyboard_copy_activation_copies_the_selected_text(cx: &mut TestAppContext) {
    let (root, mut visual) = harness(cx, false);
    redraw(&mut visual);
    // Drag across the first word so Copy is enabled.
    visual.simulate_mouse_down(
        point(px(10.0), px(8.0)),
        MouseButton::Left,
        Modifiers::default(),
    );
    visual.simulate_mouse_move(
        point(px(62.0), px(8.0)),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    visual.simulate_mouse_up(
        point(px(62.0), px(8.0)),
        MouseButton::Left,
        Modifiers::default(),
    );
    redraw(&mut visual);
    let selected = visual.read(|cx| root.read(cx).model.selection_text());
    assert!(selected.as_ref().is_some_and(|text| !text.is_empty()));

    let position = pane_center(&mut visual);
    open_menu_at(&mut visual, position, Modifiers::default());
    assert!(is_open(&root, &mut visual));
    visual.simulate_keystrokes("enter");
    redraw(&mut visual);
    assert!(!is_open(&root, &mut visual), "activation closes the menu");
    assert_eq!(clip(&mut visual), selected);
    assert!(
        visual.read(|cx| root.read(cx).bytes.borrow().is_empty()),
        "Copy never writes to the session"
    );
}

#[gpui_kit::test]
fn keyboard_paste_activation_still_waits_for_the_gate(cx: &mut TestAppContext) {
    let (root, mut visual) = harness(cx, false);
    redraw(&mut visual);
    visual.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("lane\r\nnext".into())));
    let position = pane_center(&mut visual);
    open_menu_at(&mut visual, position, shift());
    assert!(is_open(&root, &mut visual));
    // With no selection and no finished command, Paste is the first enabled
    // row after the disabled ones.
    visual.simulate_keystrokes("enter");
    redraw(&mut visual);
    let held = visual.read(|cx| root.read(cx).gate.borrow_mut().take());
    let request = held.expect("the gate received the request");
    assert_eq!(request.text, "lane\r\nnext");
    assert!(
        visual.read(|cx| root.read(cx).bytes.borrow().is_empty()),
        "no byte may bypass the gate"
    );

    visual.update(|_, cx| (request.delivery)(cx, "approved\r"));
    assert_eq!(
        visual.read(|cx| root.read(cx).bytes.borrow().clone()),
        b"approved\r",
        "only the gate's delivery reaches the session"
    );
}

#[gpui_kit::test]
fn the_menu_targets_the_clicked_pane(cx: &mut TestAppContext) {
    init(cx);
    let opened_window = Rc::new(RefCell::new(None));
    let slot = Rc::clone(&opened_window);
    cx.update(|cx| {
        let task = gpui_kit::open_window(Default::default(), cx, |window, cx| {
            let locale = cx.new(|_| Locale::new(Language::En));
            LocaleGlobal::set(cx, locale);
            let left = pair_pane(cx, "left");
            let right = pair_pane(cx, "right");
            window.focus(&left.view.read(cx).focus_handle(), cx);
            cx.new(|_| PairHarness { left, right })
        });
        cx.spawn(async move |_| {
            *slot.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let (window, pair) = opened_window
        .borrow_mut()
        .take()
        .expect("two-pane window open task resolved")
        .expect("open the two-pane window");
    let mut visual = VisualTestContext::from_window(window, cx);
    redraw(&mut visual);
    let position = visual
        .debug_bounds("context-menu-pane-right")
        .expect("the right pane is laid out")
        .center();
    visual.simulate_mouse_down(position, MouseButton::Right, shift());
    redraw(&mut visual);

    visual.update(|_, cx| {
        let pair = pair.read(cx);
        assert!(!pair.left.menu.read(cx).is_open(cx));
        assert!(
            pair.right.menu.read(cx).is_open(cx),
            "the clicked pane owns it"
        );
    });
    visual.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("right".into())));
    visual.simulate_keystrokes("enter");
    redraw(&mut visual);
    visual.update(|_, cx| {
        let pair = pair.read(cx);
        assert!(
            pair.left.gate.borrow().is_none(),
            "the left pane never pasted"
        );
        assert_eq!(
            pair.right
                .gate
                .borrow()
                .as_ref()
                .map(|request| request.text.as_str()),
            Some("right")
        );
    });
}

#[gpui_kit::test]
fn a_stale_pane_target_does_not_open_a_menu(cx: &mut TestAppContext) {
    let (root, mut visual) = harness(cx, false);
    redraw(&mut visual);
    let menu = visual.read(|cx| root.read(cx).menu.clone());
    let stale = visual.update(|_, cx| {
        let model = Arc::new(Terminal::new(
            Config::default(),
            GridSize::new(80, 24),
            CellSize::new(8, 16),
        ));
        let view = cx.new(|cx| TerminalView::new(cx, model, TerminalViewConfig::default()));
        view.downgrade()
    });
    visual.update(|window, cx| {
        menu.update(cx, |menu, cx| {
            menu.open(
                ContextMenuRequest {
                    position: point(px(20.0), px(20.0)),
                    has_selection: false,
                    link_uri: None,
                },
                stale,
                window,
                cx,
            )
        });
    });
    assert!(
        !visual.read(|cx| menu.read(cx).is_open(cx)),
        "a closed pane has no menu to act on"
    );
}

#[gpui_kit::test]
fn labels_follow_the_shared_language_and_copy_disables_without_a_selection(
    cx: &mut TestAppContext,
) {
    english(cx);
    let english_text = cx.update(|cx| {
        let selected = MenuState {
            selection: Some("cargo run".to_owned()),
            ..MenuState::default()
        };
        let rows = rows::rows(None, &selected, cx);
        (
            find(&rows, COPY).label.to_string(),
            find(&rows, PASTE).label.to_string(),
            find(&rows, COPY).disabled,
            find(&rows, PASTE).disabled,
        )
    });
    assert_eq!(
        english_text,
        ("Copy".to_owned(), "Paste".to_owned(), false, false)
    );

    cx.update(|cx| {
        let locale = cx.new(|_| Locale::new(Language::Zh));
        LocaleGlobal::set(cx, locale);
    });
    let chinese_text = cx.update(|cx| {
        let rows = rows::rows(None, &MenuState::default(), cx);
        (
            find(&rows, COPY).label.to_string(),
            find(&rows, PASTE).label.to_string(),
            find(&rows, COPY).disabled,
            find(&rows, PASTE).disabled,
        )
    });
    assert_eq!(
        chinese_text,
        ("复制".to_owned(), "粘贴".to_owned(), true, false)
    );
}

#[gpui_kit::test]
fn a_plain_pane_lists_every_row_in_the_webviews_order(cx: &mut TestAppContext) {
    english(cx);
    let listed = cx.update(|cx| {
        let state = MenuState {
            selection: Some("cargo run".to_owned()),
            has_command_output: true,
            ..MenuState::default()
        };
        let rows = rows::rows(None, &state, cx);
        let icons = [
            COPY,
            COPY_COMMAND_OUTPUT,
            SAVE,
            PASTE,
            FIND,
            TOGGLE_COMPOSER,
            ZMODEM_SEND,
            ZMODEM_RECEIVE,
            SAVE_CONTENTS,
        ]
        .iter()
        .map(|action| find(&rows, action).icon)
        .collect::<Vec<_>>();
        (
            shape(&rows),
            icons,
            find(&rows, RESET_TERMINAL).icon,
            find(&rows, CLEAR_HISTORY).icon,
        )
    });
    let (listed, icons, reset, clear) = listed;
    assert_eq!(
        listed,
        vec![
            (COPY.to_owned(), false),
            (COPY_COMMAND_OUTPUT.to_owned(), false),
            (SAVE.to_owned(), false),
            (String::new(), true),
            (PASTE.to_owned(), false),
            (FIND.to_owned(), false),
            (TOGGLE_COMPOSER.to_owned(), false),
            (String::new(), true),
            (ZMODEM_SEND.to_owned(), false),
            (ZMODEM_RECEIVE.to_owned(), false),
            (String::new(), true),
            (SAVE_CONTENTS.to_owned(), false),
            (RESET_TERMINAL.to_owned(), false),
            (CLEAR_HISTORY.to_owned(), false),
        ],
        "a local pane without highlights lists the shared rows in order"
    );
    assert_eq!(
        icons,
        vec![
            Some(MenuIcon::Copy),
            Some(MenuIcon::Copy),
            Some(MenuIcon::Star),
            Some(MenuIcon::Paste),
            Some(MenuIcon::Search),
            Some(MenuIcon::Edit),
            Some(MenuIcon::Upload),
            Some(MenuIcon::Download),
            Some(MenuIcon::FileDown),
        ],
        "every row keeps the icon the WebView draws"
    );
    assert_eq!(reset, Some(MenuIcon::Reopen));
    assert_eq!(clear, Some(MenuIcon::Close));
}

#[gpui_kit::test]
fn a_link_adds_open_and_copy_rows_ahead_of_the_clipboard_ones(cx: &mut TestAppContext) {
    english(cx);
    cx.update(|cx| {
        let plain = rows::rows(None, &MenuState::default(), cx);
        assert_eq!(
            plain
                .iter()
                .filter(|row| !row.separator)
                .map(|row| row.action.to_string())
                .collect::<Vec<_>>(),
            [
                COPY.to_owned(),
                COPY_COMMAND_OUTPUT.to_owned(),
                SAVE.to_owned(),
                PASTE.to_owned(),
                FIND.to_owned(),
                TOGGLE_COMPOSER.to_owned(),
                ZMODEM_SEND.to_owned(),
                ZMODEM_RECEIVE.to_owned(),
                SAVE_CONTENTS.to_owned(),
                RESET_TERMINAL.to_owned(),
                CLEAR_HISTORY.to_owned(),
            ],
            "plain text only offers the shared rows"
        );

        let linked = rows::rows(Some(LINK_URI), &MenuState::default(), cx);
        assert_eq!(
            linked
                .iter()
                .take(2)
                .map(|row| (row.label.to_string(), row.action.to_string(), row.icon))
                .collect::<Vec<_>>(),
            [
                (
                    "Open Link".to_owned(),
                    OPEN_LINK.to_owned(),
                    Some(MenuIcon::MoveOut)
                ),
                (
                    "Copy Link".to_owned(),
                    COPY_LINK.to_owned(),
                    Some(MenuIcon::Link)
                ),
            ],
            "a link puts its two rows and their icons first"
        );
        assert_eq!(
            linked
                .iter()
                .map(|row| row.separator)
                .take(4)
                .collect::<Vec<_>>(),
            [false, false, true, false],
            "one divider splits the link rows from the clipboard rows"
        );
        assert!(
            find(&linked, COPY).disabled,
            "Copy keeps its selection gate over a link"
        );
    });
}

#[gpui_kit::test]
fn the_open_link_row_hands_the_uri_to_the_platform_opener(cx: &mut TestAppContext) {
    let (root, mut visual) = harness_with_model(cx, false, link_model());
    redraw(&mut visual);
    let position = first_cell(&mut visual);
    open_menu_at(&mut visual, position, Modifiers::default());
    assert!(is_open(&root, &mut visual));

    // Open Link is the first enabled row, so Enter activates it.
    visual.simulate_keystrokes("enter");
    redraw(&mut visual);
    assert!(!is_open(&root, &mut visual), "activation closes the menu");
    assert_eq!(
        visual.read(|cx| root.read(cx).opened.borrow().clone()),
        vec![LINK_URI.to_string()],
        "the row opens exactly the link the click resolved"
    );
}

#[gpui_kit::test]
fn the_copy_link_row_writes_the_uri_to_the_clipboard(cx: &mut TestAppContext) {
    let (root, mut visual) = harness_with_model(cx, false, link_model());
    redraw(&mut visual);
    let position = first_cell(&mut visual);
    open_menu_at(&mut visual, position, Modifiers::default());
    assert!(is_open(&root, &mut visual));

    // Copy Link sits one row below Open Link.
    visual.simulate_keystrokes("down enter");
    redraw(&mut visual);
    assert!(!is_open(&root, &mut visual), "activation closes the menu");
    assert_eq!(clip(&mut visual), Some(LINK_URI.to_string()));
    assert!(
        visual.read(|cx| root.read(cx).opened.borrow().is_empty()),
        "Copy Link never launches the link"
    );
}

#[gpui_kit::test]
fn a_command_with_output_and_a_selection_enable_their_rows(cx: &mut TestAppContext) {
    english(cx);
    cx.update(|cx| {
        let quiet = rows::rows(None, &MenuState::default(), cx);
        assert!(find(&quiet, COPY).disabled, "Copy needs a selection");
        assert!(
            find(&quiet, COPY_COMMAND_OUTPUT).disabled,
            "Copy Command Output needs a finished command"
        );
        assert!(find(&quiet, SAVE).disabled, "Save needs a selection");

        let ready = MenuState {
            selection: Some("cargo test".to_owned()),
            has_command_output: true,
            ..MenuState::default()
        };
        let rows = rows::rows(None, &ready, cx);
        assert!(!find(&rows, COPY).disabled);
        assert!(!find(&rows, COPY_COMMAND_OUTPUT).disabled);
        assert!(!find(&rows, SAVE).disabled);

        let empty = MenuState {
            selection: Some(String::new()),
            ..MenuState::default()
        };
        assert!(
            find(&rows::rows(None, &empty, cx), COPY).disabled,
            "an empty selection offers nothing to copy"
        );
    });
}

#[gpui_kit::test]
fn an_ssh_pane_offers_the_agent_integration_row_and_a_local_one_does_not(cx: &mut TestAppContext) {
    english(cx);
    cx.update(|cx| {
        let ssh = rows::rows(
            None,
            &MenuState {
                is_ssh: true,
                ..MenuState::default()
            },
            cx,
        );
        assert_eq!(
            shape(&ssh),
            vec![
                (COPY.to_owned(), false),
                (COPY_COMMAND_OUTPUT.to_owned(), false),
                (SAVE.to_owned(), false),
                (String::new(), true),
                (PASTE.to_owned(), false),
                (FIND.to_owned(), false),
                (TOGGLE_COMPOSER.to_owned(), false),
                (String::new(), true),
                (ZMODEM_SEND.to_owned(), false),
                (ZMODEM_RECEIVE.to_owned(), false),
                (String::new(), true),
                (SAVE_CONTENTS.to_owned(), false),
                (super::rows::AGENT_INTEGRATION.to_owned(), false),
                (RESET_TERMINAL.to_owned(), false),
                (CLEAR_HISTORY.to_owned(), false),
            ],
            "an SSH pane adds the row after the contents row"
        );
        assert_eq!(
            find(&ssh, super::rows::AGENT_INTEGRATION).label.to_string(),
            "AI agent integration on this server…"
        );
        assert_eq!(
            find(&ssh, super::rows::AGENT_INTEGRATION).icon,
            Some(MenuIcon::Bot)
        );

        let local = rows::rows(None, &MenuState::default(), cx);
        assert!(
            !local
                .iter()
                .any(|row| row.action == super::rows::AGENT_INTEGRATION),
            "a local pane has no host to install hooks on"
        );
    });
}

#[gpui_kit::test]
fn the_highlight_and_compose_rows_follow_the_state_they_act_on(cx: &mut TestAppContext) {
    english(cx);
    cx.update(|cx| {
        let paused = rows::rows(
            None,
            &MenuState {
                highlight_available: true,
                highlight_paused: true,
                composer_open: true,
                ..MenuState::default()
            },
            cx,
        );
        assert_eq!(
            find(&paused, TOGGLE_KEYWORD_HIGHLIGHT).label.to_string(),
            "Resume Keyword Highlighting"
        );
        assert_eq!(
            find(&paused, TOGGLE_KEYWORD_HIGHLIGHT).icon,
            Some(MenuIcon::Highlighter)
        );
        assert_eq!(
            find(&paused, TOGGLE_COMPOSER).label.to_string(),
            "Hide Compose Bar"
        );
        assert_eq!(find(&paused, TOGGLE_COMPOSER).icon, Some(MenuIcon::Edit));

        let resumed = rows::rows(
            None,
            &MenuState {
                highlight_available: true,
                ..MenuState::default()
            },
            cx,
        );
        assert_eq!(
            find(&resumed, TOGGLE_KEYWORD_HIGHLIGHT).label.to_string(),
            "Pause Keyword Highlighting"
        );
        assert_eq!(
            find(&resumed, TOGGLE_COMPOSER).label.to_string(),
            "Show Compose Bar"
        );

        let plain = rows::rows(None, &MenuState::default(), cx);
        assert!(
            !plain
                .iter()
                .any(|row| row.action == TOGGLE_KEYWORD_HIGHLIGHT),
            "a pane without keyword rules has nothing to pause"
        );

        let serial = rows::rows(
            None,
            &MenuState {
                is_serial: true,
                ..MenuState::default()
            },
            cx,
        );
        assert!(
            !serial.iter().any(|row| row.action == TOGGLE_COMPOSER),
            "a serial tab has a send bar of its own"
        );
    });
}

#[gpui_kit::test]
fn the_zmodem_rows_sit_between_the_compose_bar_and_the_contents_row(cx: &mut TestAppContext) {
    english(cx);
    let mac = cfg!(target_os = "macos");
    let mut config = PersistedKeymapConfig::default();
    config.bindings.insert(
        "zmodem.sendFiles".to_owned(),
        Some(vec!["mod+shift+u".to_owned()]),
    );
    config.bindings.insert(
        "zmodem.receiveFiles".to_owned(),
        Some(vec!["mod+shift+z".to_owned()]),
    );
    let shortcuts = MenuShortcuts::read(&KeymapRouter::new(&config, mac));
    let rows = cx.update(|cx| {
        rows::rows(
            None,
            &MenuState {
                shortcuts,
                ..MenuState::default()
            },
            cx,
        )
    });

    let send = find(&rows, ZMODEM_SEND);
    assert_eq!(send.label.to_string(), "Send files with ZMODEM (rz)");
    assert_eq!(send.icon, Some(MenuIcon::Upload));
    assert!(!send.disabled, "a ZMODEM row works on any live session");
    assert_eq!(
        send.shortcut.as_ref().map(ToString::to_string),
        Some(format_chord("mod+shift+u", mac)),
        "the row shows the chord the keymap binds"
    );
    let receive = find(&rows, ZMODEM_RECEIVE);
    assert_eq!(receive.label.to_string(), "Receive files with ZMODEM (sz)");
    assert_eq!(receive.icon, Some(MenuIcon::Download));
    assert!(!receive.disabled);
    assert_eq!(
        receive.shortcut.as_ref().map(ToString::to_string),
        Some(format_chord("mod+shift+z", mac))
    );

    let position = rows
        .iter()
        .position(|row| row.action == ZMODEM_SEND)
        .expect("the send row is listed");
    assert_eq!(
        rows[position - 1].action.to_string(),
        "",
        "a divider splits the compose row from the ZMODEM rows"
    );
    assert_eq!(rows[position - 2].action.to_string(), TOGGLE_COMPOSER);
    assert_eq!(
        rows[position + 2].action.to_string(),
        "",
        "a divider follows"
    );
    assert_eq!(rows[position + 3].action.to_string(), SAVE_CONTENTS);

    // The defaults leave both actions unbound, so their rows carry no chord.
    let unbound = cx.update(|cx| rows::rows(None, &MenuState::default(), cx));
    assert!(find(&unbound, ZMODEM_SEND).shortcut.is_none());
    assert!(find(&unbound, ZMODEM_RECEIVE).shortcut.is_none());
}

#[gpui_kit::test]
fn every_shortcut_comes_from_the_keymap(cx: &mut TestAppContext) {
    english(cx);
    let mac = cfg!(target_os = "macos");
    let shortcuts = MenuShortcuts::read(&KeymapRouter::new(&PersistedKeymapConfig::default(), mac));
    let bindings = resolve_effective_keymap(&default_keymap_config(), mac);
    let expected = |action: KeymapActionId| {
        bindings[&action]
            .as_ref()
            .map(|chords| format_chord(&chords[0], mac))
    };
    assert_eq!(shortcuts.copy, expected(KeymapActionId::TerminalCopy));
    assert_eq!(shortcuts.paste, expected(KeymapActionId::TerminalPaste));
    assert_eq!(
        shortcuts.copy_command_output,
        expected(KeymapActionId::TerminalCopyLastCommandOutput)
    );
    assert_eq!(shortcuts.reset, expected(KeymapActionId::TerminalReset));
    assert_eq!(
        shortcuts.toggle_composer,
        expected(KeymapActionId::TerminalToggleComposer)
    );
    // The stable defaults name the row the chord belongs to.
    assert_eq!(
        shortcuts.save.as_deref(),
        Some(format_chord("mod+shift+s", mac).as_str())
    );
    assert_eq!(
        shortcuts.clear.as_deref(),
        Some(format_chord("mod+shift+k", mac).as_str())
    );
    assert_eq!(shortcuts.reset, None, "Reset ships unbound");
    assert_eq!(shortcuts.zmodem_send, None, "ZMODEM send ships unbound");
    assert_eq!(
        shortcuts.zmodem_receive, None,
        "ZMODEM receive ships unbound"
    );

    let row = cx.update(|cx| {
        let state = MenuState {
            shortcuts: shortcuts.clone(),
            ..MenuState::default()
        };
        find(&rows::rows(None, &state, cx), CLEAR_HISTORY)
            .shortcut
            .clone()
    });
    assert_eq!(
        row.as_ref().map(ToString::to_string),
        Some(format_chord("mod+shift+k", mac)),
        "the row shows the formatted chord, not the serialized one"
    );
}

/// One side of the two-pane target test.
struct PairPane {
    view: Entity<TerminalView>,
    menu: Entity<PaneContextMenu>,
    gate: GateSlot,
}

fn pair_pane(cx: &mut gpui_kit::App, side: &str) -> PairPane {
    let bytes: Rc<RefCell<Vec<u8>>> = Rc::new(RefCell::new(Vec::new()));
    let gate: GateSlot = Rc::new(RefCell::new(None));
    let menu = cx.new(|_| PaneContextMenu::new(DARK, recording_opener(&Opened::default())));
    let handler = super::view_handler(menu.clone());
    let gate_for_view = Rc::clone(&gate);
    let model = Arc::new(Terminal::new(
        Config::default(),
        GridSize::new(80, 24),
        CellSize::new(8, 16),
    ));
    model.write(format!("{side}\r\n").as_bytes());
    let bytes_for_view = Rc::clone(&bytes);
    let view = cx.new(|cx| {
        TerminalView::new(
            cx,
            model,
            TerminalViewConfig {
                input: Some(Rc::new(move |input| {
                    bytes_for_view.borrow_mut().extend_from_slice(input)
                })),
                context_menu: Some(handler),
                paste_gate: Some(Rc::new(move |request: PasteRequest, _, _| {
                    *gate_for_view.borrow_mut() = Some(request);
                    true
                })),
                ..TerminalViewConfig::default()
            },
        )
    });
    PairPane { view, menu, gate }
}

struct PairHarness {
    left: PairPane,
    right: PairPane,
}

impl Render for PairHarness {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .relative()
            .flex()
            .child(pair_cell("context-menu-pane-left", &self.left))
            .child(pair_cell("context-menu-pane-right", &self.right))
    }
}

fn pair_cell(selector: &'static str, pane: &PairPane) -> impl IntoElement {
    div()
        .debug_selector(move || selector.into())
        .relative()
        .flex_basis(px(0.0))
        .flex_grow(1.0)
        .h_full()
        .child(pane.view.clone())
        .child(pane.menu.clone())
}
