//! The path bar: clickable breadcrumbs, or a field to type a path into.
//!
//! The bar reads only the active tab's drawer; every crumb is a direct
//! navigation, so going back to the root never replays the folders between.

use gpui_kit::component::Size;
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Focusable, KeyDownEvent, Role, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_ui::components::icons::{CHEVRON_RIGHT, FOLDER_INPUT, icon};
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::tokens::gpui::hsla;

use super::panel::{DrawerSnapshot, PATH_BAR_HEIGHT, SftpDrawerView};

/// The button that turns the breadcrumbs into a text field.
pub const PATH_EDIT_ID: &str = "sftp-path-edit-trigger";
/// The field itself, while the bar is editing.
pub const PATH_INPUT_ID: &str = "sftp-path-input";

const CRUMB_HEIGHT: f32 = 22.0;
const FIELD_HEIGHT: f32 = 24.0;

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
        let colors = self.theme.colors;
        let row = div()
            .h(px(PATH_BAR_HEIGHT))
            .flex_none()
            .flex()
            .items_center()
            .px(px(8.0))
            .border_b(px(1.0))
            .border_color(hsla(colors.border, 1.0));
        if snapshot.path_editing && self.path_input.is_some() {
            row.child(self.path_editor(window, cx))
        } else {
            row.child(self.breadcrumbs(snapshot, cx))
        }
    }

    fn breadcrumbs(&self, snapshot: &DrawerSnapshot, cx: &mut Context<Self>) -> Div {
        let colors = self.theme.colors;
        let busy = snapshot.loading;
        let mut row = div().flex().flex_1().min_w_0().items_center().gap(px(1.0));
        for (index, crumb) in snapshot.breadcrumbs.iter().enumerate() {
            if index > 0 {
                row = row.child(icon(
                    CHEVRON_RIGHT,
                    hsla(colors.muted_foreground, 1.0),
                    12.0,
                ));
            }
            let label = crumb.label.clone();
            let path = crumb.path.clone();
            let id = breadcrumb_id(index);
            let selector = id.clone();
            let crumb = div()
                .id(id)
                .debug_selector(move || selector.clone())
                .h(px(CRUMB_HEIGHT))
                .max_w(px(140.0))
                .flex()
                .items_center()
                .px(px(5.0))
                .rounded(px(4.0))
                .truncate()
                .text_size(px(12.0))
                .role(Role::Button)
                .aria_label(label.clone())
                .opacity(if busy { 0.4 } else { 1.0 })
                .when(!busy, |crumb| {
                    crumb
                        .cursor_pointer()
                        .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.navigate_to(path.clone(), cx);
                        }))
                })
                .child(label);
            row = row.child(crumb);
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
            .opacity(if busy { 0.4 } else { 1.0 })
            .when(!busy, |edit| {
                edit.cursor_pointer()
                    .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.begin_path_edit(window, cx);
                    }))
            })
            .child(icon(FOLDER_INPUT, hsla(colors.muted_foreground, 1.0), 13.0));
        row.child(edit)
    }

    fn path_editor(&self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let Some(field) = self.path_input.clone() else {
            return div().id(PATH_INPUT_ID);
        };
        let focused = field.read(cx).focus_handle(cx).is_focused(window);
        div()
            .id(PATH_INPUT_ID)
            .debug_selector(|| PATH_INPUT_ID.to_string())
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(6.0))
            .capture_key_down(cx.listener(Self::path_edit_key))
            .child(icon(FOLDER_INPUT, hsla(colors.muted_foreground, 1.0), 13.0))
            .child(div().relative().flex_1().min_w_0().child(input(
                &field,
                InputOptions {
                    focused,
                    size: Size::Small,
                    theme: Some(self.theme),
                    height: FIELD_HEIGHT,
                    ..InputOptions::default()
                },
            )))
    }

    /// Escape closes the field without navigating; every other key belongs
    /// to the text input.
    fn path_edit_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key != "escape" {
            return;
        }
        self.cancel_path_edit(window, cx);
        window.prevent_default();
        cx.stop_propagation();
    }
}
