//! The path bar inside the header row: clickable breadcrumbs, or a field to
//! type a path into, from `SftpPathBar.tsx`.
//!
//! The bar reads only the active tab's drawer; every crumb is a direct
//! navigation, so going back to the root never replays the folders between.
//! The field opens by double-clicking the breadcrumbs or by the button beside
//! them, and Enter submits while Escape leaves the folder alone.

use gpui_kit::base::InteractiveElementExt as _;
use gpui_kit::component::Size;
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Focusable, KeyDownEvent, Role, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::icons::{CHECK, CHEVRON_RIGHT, FOLDER_INPUT, X, icon};
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::tokens::gpui::hsla;

use super::panel::{DrawerSnapshot, SftpDrawerView};

/// The button that turns the breadcrumbs into a text field.
pub const PATH_EDIT_ID: &str = "sftp-path-edit-trigger";
/// The field itself, while the bar is editing.
pub const PATH_INPUT_ID: &str = "sftp-path-input";
/// The button that opens the typed path.
pub const PATH_GO_ID: &str = "sftp-path-go";
/// The button that leaves the field without navigating.
pub const PATH_CANCEL_ID: &str = "sftp-path-cancel";

const CRUMB_HEIGHT: f32 = 22.0;
const FIELD_HEIGHT: f32 = 26.0;
/// The widest the field grows before the header's own controls win.
const FIELD_MAX_WIDTH: f32 = 420.0;
/// Room for the two buttons that sit over the field's right end.
const FIELD_PADDING_RIGHT: f32 = 52.0;

/// The selector of the crumb at `index`, from the root down.
pub fn breadcrumb_id(index: usize) -> String {
    format!("sftp-breadcrumb-{index}")
}

impl SftpDrawerView {
    /// Draws the breadcrumbs, or the path field while it is open.
    pub(super) fn path_bar(
        &self,
        snapshot: &DrawerSnapshot,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let row = div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .items_center()
            .gap(px(4.0));
        if snapshot.path_editing && self.path_input.is_some() {
            row.child(self.path_editor(window, cx))
        } else {
            row.child(self.breadcrumbs(snapshot, cx))
        }
    }

    /// The crumbs and the button that replaces them with a field.
    fn breadcrumbs(&self, snapshot: &DrawerSnapshot, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let busy = snapshot.loading;
        let editable = !busy && snapshot.has_listing;
        let mut crumbs = div()
            .flex()
            .flex_1()
            .min_w(px(0.0))
            .overflow_hidden()
            .items_center()
            .gap(px(1.0));
        for (index, crumb) in snapshot.breadcrumbs.iter().enumerate() {
            if index > 0 {
                // The separators keep their size while the crumbs around them
                // give way, as the WebView's own row does.
                crumbs = crumbs.child(div().flex_none().child(icon(
                    CHEVRON_RIGHT,
                    hsla(colors.muted_foreground, 1.0),
                    12.0,
                )));
            }
            let label = crumb.label.clone();
            let path = crumb.path.clone();
            let id = breadcrumb_id(index);
            let selector = id.clone();
            let crumb = div()
                .id(id)
                .debug_selector(move || selector.clone())
                .min_w(px(0.0))
                .h(px(CRUMB_HEIGHT))
                .max_w(px(140.0))
                .flex()
                .items_center()
                .px(px(5.0))
                .rounded(px(4.0))
                .truncate()
                .text_size(px(12.0))
                .text_color(hsla(colors.foreground, 1.0))
                .role(Role::Button)
                .aria_label(label.clone())
                .opacity(if busy { 0.4 } else { 1.0 })
                .when(!busy, |crumb| {
                    crumb
                        .cursor_pointer()
                        .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            // A crumb is a direct navigation, so its click must
                            // not also reach the double-click that opens the
                            // field, as the WebView's `closest("button")`
                            // check keeps it from doing.
                            cx.stop_propagation();
                            this.navigate_to(path.clone(), cx);
                        }))
                })
                .child(label);
            crumbs = crumbs.child(crumb);
        }
        let edit_label = self.text(cx, keys::sftp::PATH_PLACEHOLDER);
        let edit = div()
            .id(PATH_EDIT_ID)
            .debug_selector(|| PATH_EDIT_ID.to_string())
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(px(CRUMB_HEIGHT))
            .rounded(px(4.0))
            .role(Role::Button)
            .aria_label(edit_label)
            .opacity(if editable { 1.0 } else { 0.4 })
            .when(editable, |edit| {
                edit.cursor_pointer()
                    .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.begin_path_edit(window, cx);
                    }))
            })
            .action_icon_if(
                editable,
                FOLDER_INPUT,
                hsla(colors.muted_foreground, 1.0),
                13.0,
            );
        div()
            .id("sftp-path-display")
            .flex()
            .flex_1()
            .min_w(px(0.0))
            .items_center()
            .gap(px(4.0))
            .when(editable, |display| {
                // Double-clicking the empty stretch of the bar opens the field,
                // like the WebView's display does.
                display.on_double_click(cx.listener(|this, _, window, cx| {
                    this.begin_path_edit(window, cx);
                }))
            })
            .child(crumbs)
            .child(edit)
    }

    /// The field, the button that opens what it holds and the one that closes
    /// it without navigating.
    fn path_editor(&self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let Some(field) = self.path_input.clone() else {
            return div().id(PATH_INPUT_ID);
        };
        let focused = field.read(cx).focus_handle(cx).is_focused(window);
        let edit_label = self.text(cx, keys::sftp::PATH_PLACEHOLDER);
        let go_label = self.text(cx, keys::sftp::PATH_GO);
        let cancel_label = self.text(cx, keys::sftp::PATH_CANCEL);
        div()
            .id(PATH_INPUT_ID)
            .debug_selector(|| PATH_INPUT_ID.to_string())
            .flex_none()
            .flex()
            .flex_1()
            .min_w(px(0.0))
            .max_w(px(FIELD_MAX_WIDTH))
            .h(px(FIELD_HEIGHT))
            .items_center()
            .gap(px(4.0))
            .aria_label(edit_label)
            .capture_key_down(cx.listener(Self::path_edit_key))
            .child(icon(FOLDER_INPUT, hsla(colors.muted_foreground, 1.0), 13.0))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w(px(0.0))
                    .h(px(FIELD_HEIGHT))
                    .child(input(
                        &field,
                        InputOptions {
                            focused,
                            size: Size::Small,
                            theme: Some(self.theme),
                            height: FIELD_HEIGHT,
                            padding_right: FIELD_PADDING_RIGHT,
                            ..InputOptions::default()
                        },
                    ))
                    .child(
                        div()
                            .absolute()
                            .top(px(0.0))
                            .bottom(px(0.0))
                            .right(px(2.0))
                            .flex()
                            .items_center()
                            .gap(px(1.0))
                            .child(
                                self.icon_button(PATH_GO_ID, go_label, CHECK, true, false)
                                    .size(px(20.0))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.submit_path(window, cx);
                                    })),
                            )
                            .child(
                                self.icon_button(PATH_CANCEL_ID, cancel_label, X, true, false)
                                    .size(px(20.0))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.cancel_path_edit(window, cx);
                                    })),
                            ),
                    ),
            )
    }

    /// Escape closes the field without navigating; Enter is the field's own
    /// event and submits what it holds.
    fn path_edit_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key != "escape" {
            return;
        }
        self.cancel_path_edit(window, cx);
        window.prevent_default();
        cx.stop_propagation();
    }
}
