//! The Open With list, from `src/components/SftpDrawer/SftpOpenWithDialog.tsx`.
//!
//! The system lists the applications that could open the file; picking one
//! closes the list and opens the file there, and "Other Program…" asks the
//! native picker for a program file instead.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, Role, Stateful, Toggled, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::Variant;
use tterm_ui::components::icons::APP_WINDOW;
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::tokens::gpui::hsla;

use super::super::dialog_state::SftpDialogState;
use super::super::external_state::OpenWithDialogState;
use super::super::panel::{DrawerSnapshot, SftpDrawerView};
use super::OPEN_WITH_DIALOG_ID;
use super::shell::{ModalParts, footer_button, modal};

/// The height the application list scrolls within, matching `max-h-80`.
const LIST_MAX_HEIGHT: f32 = 300.0;
const BOX_SIZE: f32 = 16.0;
const ROW_HEIGHT: f32 = 34.0;

/// The applications that could open one file.
pub(super) fn render(
    view: &mut SftpDrawerView,
    snapshot: &DrawerSnapshot,
    cx: &mut Context<SftpDrawerView>,
) -> AnyElement {
    let SftpDialogState::OpenWith(dialog) = &snapshot.dialog else {
        return div().into_any_element();
    };
    let theme = view.theme;
    let use_as_editor = dialog.use_as_editor;
    let title = view.text_with(
        cx,
        keys::sftp::OPEN_WITH_TITLE,
        None,
        &[("name", ArgumentValue::Text(&dialog.entry.name))],
    );
    let description = view.text(cx, keys::sftp::OPEN_WITH_DESCRIPTION);
    let body = div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(apps(view, dialog, cx))
        .child(use_as_editor_row(view, use_as_editor, cx))
        .into_any_element();
    let footer = footer(view, cx);
    modal(
        theme,
        ModalParts {
            id: OPEN_WITH_DIALOG_ID,
            trap: true,
            trap_id: "sftp-open-with-trap",
            title,
            description,
            body,
            footer,
            focus: &view.dialog_focus,
        },
        cx,
        SftpDrawerView::dialog_key,
    )
}

/// The scrolling list of applications, or why it is still empty.
fn apps(
    view: &SftpDrawerView,
    dialog: &OpenWithDialogState,
    cx: &mut Context<SftpDrawerView>,
) -> impl IntoElement {
    let theme = view.theme;
    let colors = theme.colors;
    let mut list = div()
        .id("sftp-open-with-apps")
        .max_h(px(LIST_MAX_HEIGHT))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.border, 1.0));
    if dialog.loading {
        return ScrollContainer::with_vertical_scrollbar(
            "sftp-open-with-apps-scroll",
            list.child(
                div()
                    .px(px(12.0))
                    .py(px(10.0))
                    .text_size(px(12.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(view.text(cx, keys::sftp::LOADING)),
            ),
        );
    }
    if let Some(error) = dialog.error.clone() {
        return ScrollContainer::with_vertical_scrollbar(
            "sftp-open-with-apps-scroll",
            list.child(
                div()
                    .px(px(12.0))
                    .py(px(10.0))
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(hsla(colors.destructive, 1.0))
                    .child(error),
            ),
        );
    }
    let default_label = view.text(cx, keys::sftp::OPEN_WITH_DEFAULT_BADGE);
    for app in &dialog.apps {
        list = list.child(app_row(
            view,
            &app.name,
            &app.path,
            app.is_default.then_some(default_label.as_str()),
            cx,
        ));
    }
    ScrollContainer::with_vertical_scrollbar("sftp-open-with-apps-scroll", list)
}

/// One application the list offers.
fn app_row(
    view: &SftpDrawerView,
    name: &str,
    path: &str,
    badge: Option<&str>,
    cx: &mut Context<SftpDrawerView>,
) -> Stateful<Div> {
    let theme = view.theme;
    let colors = theme.colors;
    let id = format!("sftp-open-with-app-{name}");
    let debug_id = id.clone();
    let aria = name.to_owned();
    let program = path.to_owned();
    let hover = colors.muted;
    div()
        .id(id)
        .debug_selector(move || debug_id.clone())
        .h(px(ROW_HEIGHT))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(10.0))
        .px(px(10.0))
        .rounded(px(4.0))
        .role(Role::Button)
        .aria_label(aria)
        .cursor_pointer()
        .hover(move |row| row.bg(hsla(hover, 1.0)))
        .on_click(cx.listener(move |this, _, window, cx| {
            this.pick_open_with_app(program.clone(), window, cx);
        }))
        .action_icon(APP_WINDOW, hsla(colors.muted_foreground, 1.0), 16.0)
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .truncate()
                .text_size(px(13.0))
                .text_color(hsla(colors.foreground, 1.0))
                .child(name.to_owned()),
        )
        .children(badge.map(|badge| {
            div()
                .flex_none()
                .text_size(px(11.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(badge.to_owned())
        }))
}

/// The checkbox that remembers the chosen program as the external editor.
fn use_as_editor_row(
    view: &SftpDrawerView,
    checked: bool,
    cx: &mut Context<SftpDrawerView>,
) -> Stateful<Div> {
    let theme = view.theme;
    let colors = theme.colors;
    let label = view.text(cx, keys::sftp::OPEN_WITH_USE_AS_EDITOR);
    div()
        .id("sftp-open-with-as-editor")
        .debug_selector(|| "sftp-open-with-as-editor".to_owned())
        .flex()
        .items_center()
        .gap(px(8.0))
        .role(Role::CheckBox)
        .aria_label(label.clone())
        .aria_toggled(if checked {
            Toggled::True
        } else {
            Toggled::False
        })
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, _, cx| {
            this.toggle_open_with_as_editor(!checked, cx);
        }))
        .child(
            div()
                .size(px(BOX_SIZE))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(3.0))
                .border(px(1.0))
                .border_color(hsla(colors.border, 1.0))
                .when(checked, |checkbox| {
                    checkbox
                        .bg(hsla(colors.primary, 1.0))
                        .text_color(hsla(colors.primary_foreground, 1.0))
                        .child("✓")
                }),
        )
        .child(
            div()
                .text_size(px(12.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.foreground, 1.0))
                .child(label),
        )
}

/// The "Other Program…" and Cancel buttons.
fn footer(view: &SftpDrawerView, cx: &mut Context<SftpDrawerView>) -> Div {
    let theme = view.theme;
    let other_label = view.text(cx, keys::sftp::OPEN_WITH_OTHER);
    let cancel_label = view.text(cx, keys::COMMON_CANCEL);
    let other = footer_button(
        "sftp-open-with-other",
        &other_label,
        Variant::Outline,
        false,
        theme,
    )
    .on_click(cx.listener(|this, _, window, cx| this.pick_other_open_with_app(window, cx)));
    let cancel = footer_button(
        "sftp-open-with-cancel",
        &cancel_label,
        Variant::Ghost,
        false,
        theme,
    )
    .on_click(cx.listener(|this, _, window, cx| this.cancel_dialog(window, cx)));
    div().flex().gap(px(8.0)).child(other).child(cancel)
}
