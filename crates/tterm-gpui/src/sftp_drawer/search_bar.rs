//! The header's search box and the button that opens it, from
//! `SftpHeaderSearch.tsx`.
//!
//! One field does two jobs, as the WebView's does: typing filters the folder
//! on screen as it changes, and with the subfolder option on, Enter sends the
//! query to the server instead. The field's state lives in the controller, so
//! a repaint never loses what the user typed; this module only keeps a text
//! input in step with it while the box is open.

use gpui_kit::component::Size;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Div, Entity, Focusable, KeyDownEvent, Role, Stateful, Window, div, px,
};
use tterm_core::i18n::keys;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::icons::{FOLDER_TREE, REGEX, SEARCH, X, icon};
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::tokens::gpui::hsla;

use super::panel::{DrawerSnapshot, SftpDrawerView};

/// The button that opens and closes the search box.
pub const SEARCH_TOGGLE_ID: &str = "sftp-search-toggle";
/// The box that holds the query and its options.
pub const SEARCH_BOX_ID: &str = "sftp-search-box";
/// The query field itself.
pub const SEARCH_INPUT_ID: &str = "sftp-search-input";
/// Searches the folders below the one on screen when Enter is pressed.
pub const SEARCH_RECURSIVE_ID: &str = "sftp-search-recursive";
/// Reads the query as a regular expression.
pub const SEARCH_REGEX_ID: &str = "sftp-search-regex";
/// Empties the query without closing the box.
pub const SEARCH_CLEAR_ID: &str = "sftp-search-clear";

const BOX_WIDTH: f32 = 220.0;
const BOX_HEIGHT: f32 = 26.0;
/// Room for the two option buttons and the clear button over the field.
const BOX_PADDING_RIGHT: f32 = 66.0;
const OPTION_SIZE: f32 = 20.0;

impl SftpDrawerView {
    /// The search box, while it is open, and the button that toggles it.
    pub(super) fn search_bar(
        &self,
        snapshot: &DrawerSnapshot,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let row = div().flex_none().flex().items_center().gap(px(6.0));
        let row = if snapshot.search.open {
            row.child(self.search_box(snapshot, window, cx))
        } else {
            row
        };
        row.child(self.search_toggle(snapshot, cx))
    }

    /// The field, its two options and the clear button over them.
    fn search_box(
        &self,
        snapshot: &DrawerSnapshot,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = self.theme.colors;
        let Some(field) = self.search_input.clone() else {
            // The field is created on the next render; the box keeps its
            // place so the header does not jump while it is being made.
            return div().w(px(BOX_WIDTH));
        };
        let focused = field.read(cx).focus_handle(cx).is_focused(window);
        let invalid = snapshot.search.error.is_some();
        let disabled = snapshot.loading;
        let recursive = snapshot.search.options.recursive;
        let regex = snapshot.search.options.regex;
        let query = snapshot.search.query.clone();
        let box_id = SEARCH_BOX_ID;
        let box_row = div()
            .id(box_id)
            .debug_selector(|| box_id.to_string())
            .relative()
            .w(px(BOX_WIDTH))
            .h(px(BOX_HEIGHT))
            .flex()
            .items_center()
            .gap(px(6.0))
            .capture_key_down(cx.listener(Self::search_key))
            // The icon is an inline sibling of the field rather than an
            // overlay, so it never sits on top of the placeholder or the
            // text the user types.
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(SEARCH, hsla(colors.muted_foreground, 1.0), 12.0)),
            )
            .child(
                div()
                    .id(SEARCH_INPUT_ID)
                    .debug_selector(|| SEARCH_INPUT_ID.to_string())
                    .flex_1()
                    .min_w(px(0.0))
                    .child(input(
                        &field,
                        InputOptions {
                            focused,
                            disabled,
                            size: Size::Small,
                            theme: Some(self.theme),
                            height: BOX_HEIGHT,
                            padding_right: BOX_PADDING_RIGHT,
                        },
                    )),
            )
            .child(
                div()
                    .absolute()
                    .top(px(0.0))
                    .bottom(px(0.0))
                    .right(px(2.0))
                    .flex()
                    .items_center()
                    .gap(px(1.0))
                    .child(self.search_option(SEARCH_RECURSIVE_ID, FOLDER_TREE, recursive, cx))
                    .child(self.search_option(SEARCH_REGEX_ID, REGEX, regex, cx))
                    .when(!query.is_empty(), |controls| {
                        controls.child(self.search_clear_button(cx))
                    }),
            );
        let error_label = self.text(cx, keys::sftp::SEARCH_INVALID_REGEX);
        let mut row = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(box_row);
        if invalid {
            row = row.child(
                div()
                    .flex_none()
                    .max_w(px(140.0))
                    .truncate()
                    .text_size(px(10.0))
                    .text_color(hsla(colors.destructive, 1.0))
                    .child(error_label),
            );
        }
        row
    }

    /// One of the two option toggles that sit over the field.
    fn search_option(
        &self,
        id: &'static str,
        data: &'static [u8],
        active: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let label = match id {
            SEARCH_RECURSIVE_ID => self.text(cx, keys::sftp::SEARCH_RECURSIVE),
            _ => self.text(cx, keys::sftp::SEARCH_REGEX),
        };
        let foreground = if active {
            hsla(colors.foreground, 1.0)
        } else {
            hsla(colors.muted_foreground, 1.0)
        };
        let button = div()
            .id(id)
            .debug_selector(move || id.to_string())
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(px(OPTION_SIZE))
            .rounded(px(4.0))
            .role(Role::Button)
            .aria_label(label)
            .aria_selected(active)
            .cursor_pointer()
            .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
            .when(active, |button| button.bg(hsla(colors.secondary, 1.0)))
            .action_icon(data, foreground, 12.0);
        match id {
            SEARCH_RECURSIVE_ID => button.on_click(cx.listener(|this, _, window, cx| {
                this.toggle_search_recursive(window, cx);
            })),
            _ => button.on_click(cx.listener(|this, _, window, cx| {
                this.toggle_search_regex(window, cx);
            })),
        }
    }

    /// The button that empties the query but keeps the box open.
    fn search_clear_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let label = self.text(cx, keys::sftp::SEARCH_CLEAR);
        self.icon_button(SEARCH_CLEAR_ID, label, X, true, false)
            .size(px(OPTION_SIZE))
            .on_click(cx.listener(|this, _, window, cx| {
                this.clear_search_query(window, cx);
            }))
    }

    /// The search button, highlighted while the box is open or holds a query.
    fn search_toggle(&self, snapshot: &DrawerSnapshot, cx: &mut Context<Self>) -> Stateful<Div> {
        let label = if snapshot.search.options.recursive {
            self.text(cx, keys::sftp::SEARCH_RECURSIVE_LABEL)
        } else {
            self.text(cx, keys::sftp::SEARCH_LABEL)
        };
        let active = snapshot.search.open || !snapshot.search.query.is_empty();
        let enabled = snapshot.has_listing;
        let button = self.icon_button(SEARCH_TOGGLE_ID, label, SEARCH, enabled, active);
        if !enabled {
            return button;
        }
        button.on_click(cx.listener(|this, _, window, cx| {
            this.toggle_search(window, cx);
        }))
    }

    /// Opens the search box, or closes it and empties it.
    pub(super) fn toggle_search(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return false;
        };
        self.controller.toggle_search_open(&tab_id);
        let open = self
            .controller
            .with_state(&tab_id, |state| state.search.open)
            .unwrap_or(false);
        if !open {
            self.drop_search_input(window, cx);
        }
        cx.notify();
        open
    }

    /// Closes the box and forgets its query, as Escape inside it does.
    pub(crate) fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        self.controller.close_search(&tab_id);
        self.drop_search_input(window, cx);
        cx.notify();
    }

    /// Empties the query and keeps the box open, as the WebView's results
    /// close button does.
    pub(super) fn clear_search_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        self.controller.set_search_query(&tab_id, String::new());
        self.set_search_field_value(String::new(), window, cx);
        cx.notify();
    }

    /// Reads the query as a regular expression, or as plain text again.
    pub(super) fn toggle_search_regex(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        self.controller.toggle_search_regex(&tab_id);
        self.refocus_search(window, cx);
        cx.notify();
    }

    /// Makes Enter search the folders below the current one.
    pub(super) fn toggle_search_recursive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        self.controller.toggle_search_recursive(&tab_id);
        let recursive = self
            .controller
            .with_state(&tab_id, |state| state.search.options.recursive)
            .unwrap_or(false);
        let placeholder = if recursive {
            self.text(cx, keys::sftp::SEARCH_RECURSIVE_PLACEHOLDER)
        } else {
            self.text(cx, keys::sftp::SEARCH_PLACEHOLDER)
        };
        if let Some(field) = self.search_input.clone() {
            field.update(cx, |field, cx| {
                field.set_placeholder(placeholder, window, cx)
            });
        }
        self.refocus_search(window, cx);
        cx.notify();
    }

    /// Sends the query to the server, which walks the folders below the one on
    /// screen.
    pub(super) fn start_recursive_search(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((tab_id, connection)) = self.active_target() else {
            return false;
        };
        let started = self.controller.start_recursive_search(&tab_id, connection);
        cx.notify();
        started
    }

    /// Asks the service to stop the search of subfolders.
    pub(super) fn stop_recursive_search(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return false;
        };
        let stopped = self.controller.stop_recursive_search(&tab_id);
        if stopped {
            cx.notify();
        }
        stopped
    }

    /// Keeps a text field in step with the controller's search box.
    ///
    /// The field is made when the box opens and focused, so typing lands in
    /// it without another click; closing the box drops it again.
    pub(super) fn sync_search_input(
        &mut self,
        snapshot: &DrawerSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !snapshot.search.open {
            self.drop_search_input(window, cx);
            return;
        }
        if self.search_input.is_some() {
            return;
        }
        let field = cx.new(|cx| InputState::new(window, cx));
        let value = snapshot.search.query.clone();
        let placeholder = if snapshot.search.options.recursive {
            self.text(cx, keys::sftp::SEARCH_RECURSIVE_PLACEHOLDER)
        } else {
            self.text(cx, keys::sftp::SEARCH_PLACEHOLDER)
        };
        field.update(cx, |field, cx| {
            field.set_value(value, window, cx);
            field.set_placeholder(placeholder, window, cx);
        });
        let subscription = cx.subscribe_in(&field, window, |this, field, event, window, cx| {
            this.search_input_event(field, event, window, cx);
        });
        field.update(cx, |field, cx| field.focus(window, cx));
        self.search_input = Some(field);
        self.search_subscription = Some(subscription);
    }

    /// Applies one event of the search field to the controller's search.
    fn search_input_event(
        &mut self,
        field: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        match event {
            InputEvent::Change => {
                let query = field.read(cx).value().to_string();
                self.controller.set_search_query(&tab_id, query);
                cx.notify();
            }
            InputEvent::PressEnter { .. } => {
                let recursive = self
                    .controller
                    .with_state(&tab_id, |state| state.search.options.recursive)
                    .unwrap_or(false);
                if recursive {
                    self.start_recursive_search(cx);
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }
            InputEvent::Focus | InputEvent::Blur => {}
        }
    }

    /// Escape closes the box without leaving the drawer; every other key
    /// belongs to the field.
    fn search_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key != "escape" {
            return;
        }
        self.close_search(window, cx);
        window.prevent_default();
        cx.stop_propagation();
    }

    /// Whether the search field holds the keyboard.
    pub fn is_editing_search(&self, window: &Window, cx: &App) -> bool {
        self.search_input
            .as_ref()
            .is_some_and(|field| field.read(cx).focus_handle(cx).is_focused(window))
    }

    /// Drops the search field and returns the keyboard to the drawer when the
    /// field held it.
    pub(super) fn drop_search_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_subscription = None;
        let Some(field) = self.search_input.take() else {
            return;
        };
        if field.read(cx).focus_handle(cx).is_focused(window) {
            self.focus.focus(window, cx);
        }
    }

    /// Puts the keyboard back in the search field after an option changed, so
    /// typing continues without another click.
    fn refocus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(field) = self.search_input.clone() {
            field.update(cx, |field, cx| field.focus(window, cx));
        }
    }

    /// Shows `value` in the search field without adding a query to it.
    fn set_search_field_value(
        &mut self,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(field) = self.search_input.clone() {
            field.update(cx, |field, cx| {
                field.set_value(value, window, cx);
                field.focus(window, cx);
            });
        }
    }
}
