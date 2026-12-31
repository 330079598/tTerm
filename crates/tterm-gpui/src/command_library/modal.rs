//! The library's modal chrome: the header, the list and detail split, and the
//! delete and confirm-before-run card above it.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Div, KeyDownEvent, Role, SharedString, Stateful, Window, div, px,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{COMMAND_CARDS, PLUS, TAGS, X, icon};
use tterm_ui::components::surface::{
    modal_border, modal_foreground, modal_panel_size, modal_recessed_surface, modal_shadow,
    modal_surface,
};
use tterm_ui::tokens::gpui::hsla;

use super::detail_pane;
use super::dialog;
use super::list_pane;
use super::{
    COMMAND_LIBRARY_CLOSE_ID, COMMAND_LIBRARY_CONFIRM_ACCEPT_ID, COMMAND_LIBRARY_CONFIRM_CANCEL_ID,
    COMMAND_LIBRARY_CONFIRM_ID, COMMAND_LIBRARY_ID, COMMAND_LIBRARY_NEW_ID,
    COMMAND_LIBRARY_TAGS_ID, COMMAND_LIBRARY_TRAP_ID, CommandLibraryView, LibraryConfirm,
};

impl CommandLibraryView {
    /// The library modal: the header, the list and the detail pane.
    pub(super) fn library_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let viewport = window.viewport_size();
        let (width, height) = modal_panel_size(viewport, 1160.0, 820.0, 24.0);
        let list_width = (f32::from(width) * 0.36)
            .clamp(220.0, 360.0)
            .min(f32::from(width) * 0.45);
        let title = self.text(cx, keys::command_library::TITLE);
        let description = self.text(cx, keys::command_library::DESCRIPTION);
        let body = div()
            .flex()
            .flex_1()
            .min_h(px(0.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w(px(list_width))
                    .flex_none()
                    .min_h(px(0.0))
                    .border_r(px(1.0))
                    .border_color(hsla(theme.colors.border, 0.8))
                    .child(list_pane::render(self, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .child(detail_pane::render(self, cx)),
            );
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .px(px(16.0))
            .py(px(10.0))
            .border_b(px(1.0))
            .border_color(hsla(theme.colors.border, 0.8))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .min_w(px(0.0))
                    .child(icon(
                        COMMAND_CARDS,
                        hsla(theme.colors.muted_foreground, 1.0),
                        16.0,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w(px(0.0))
                            .child(
                                div()
                                    .text_size(px(15.0))
                                    .line_height(px(20.0))
                                    .font_weight(gpui_kit::FontWeight(600.0))
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .line_height(px(16.0))
                                    .text_color(hsla(theme.colors.muted_foreground, 1.0))
                                    .child(description),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(self.header_button(
                        COMMAND_LIBRARY_TAGS_ID,
                        self.text(cx, keys::command_library::TAGS_MANAGE),
                        Some(TAGS),
                        Variant::Outline,
                        cx,
                        |this, window, cx| this.open_tag_manager(window, cx),
                    ))
                    .child(self.header_button(
                        COMMAND_LIBRARY_NEW_ID,
                        self.text(cx, keys::command_library::NEW_COMMAND),
                        Some(PLUS),
                        Variant::Default,
                        cx,
                        |this, window, cx| this.open_editor(None, window, cx),
                    ))
                    .child(self.header_icon_button(
                        COMMAND_LIBRARY_CLOSE_ID,
                        self.text(cx, keys::COMMON_CLOSE),
                        X,
                        Variant::Ghost,
                        cx,
                        |this, window, cx| {
                            this.close(window, cx);
                        },
                    )),
            );
        let card = div()
            .id(COMMAND_LIBRARY_ID)
            .debug_selector(|| COMMAND_LIBRARY_ID.to_string())
            .flex()
            .flex_col()
            .w(width)
            .h(height)
            .overflow_hidden()
            .rounded(px(10.0))
            .border(px(1.0))
            .border_color(modal_border(theme, false))
            .bg(modal_surface(theme))
            .text_color(modal_foreground(theme))
            .shadow(modal_shadow(theme))
            .child(header)
            .child(body);
        dialog::modal_with_card(
            theme,
            card,
            COMMAND_LIBRARY_TRAP_ID,
            &self.dialog_focus,
            cx,
            |this: &mut Self, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.dismiss_escape(window, cx);
                }
            },
        )
    }

    /// One header button, with an optional leading icon.
    fn header_button(
        &self,
        id: &'static str,
        label: String,
        leading: Option<&'static [u8]>,
        variant: Variant,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let theme = self.theme;
        let mut view = button(
            id,
            "",
            variant,
            ButtonSize::Sm,
            ButtonState::default(),
            theme,
        )
        .debug_selector(move || id.to_string())
        .role(Role::Button)
        .aria_label(SharedString::from(label.clone()))
        .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)));
        if let Some(leading) = leading {
            view = view.action_icon(leading, self.header_icon_color(variant), 14.0);
        }
        view.child(label)
    }

    /// One icon-only header button, whose label is only its accessible name.
    fn header_icon_button(
        &self,
        id: &'static str,
        label: String,
        leading: &'static [u8],
        variant: Variant,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        button(
            id,
            "",
            variant,
            ButtonSize::IconSm,
            ButtonState::default(),
            self.theme,
        )
        .debug_selector(move || id.to_string())
        .role(Role::Button)
        .aria_label(SharedString::from(label))
        .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)))
        .action_icon(leading, self.header_icon_color(variant), 14.0)
    }

    /// The colour a header button's icon draws in.
    fn header_icon_color(&self, variant: Variant) -> gpui_kit::Hsla {
        let colors = self.theme.colors;
        hsla(
            if variant == Variant::Default {
                colors.primary_foreground
            } else {
                colors.foreground
            },
            1.0,
        )
    }

    /// The delete or confirm-before-run dialog above the library.
    pub(super) fn confirm_modal(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = self.theme;
        let (title, description, accept_label, delete, command) = match self.confirm.as_ref()? {
            LibraryConfirm::Insert(command) => (
                self.text(cx, keys::command_library::CONFIRM_INSERT_TITLE),
                self.text_argument(
                    cx,
                    keys::command_library::CONFIRM_INSERT_DESCRIPTION,
                    "name",
                    ArgumentValue::Text(&command.name),
                ),
                self.text(cx, keys::command_library::INSERT),
                false,
                command.clone(),
            ),
            LibraryConfirm::Delete(command) => (
                self.text(cx, keys::command_library::DELETE_TITLE),
                self.text_argument(
                    cx,
                    keys::command_library::DELETE_DESCRIPTION,
                    "name",
                    ArgumentValue::Text(&command.name),
                ),
                self.text(cx, keys::command_library::DELETE_ACTION),
                true,
                command.clone(),
            ),
        };
        let body = div()
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(theme.colors.border, 0.8))
            .bg(modal_recessed_surface(theme))
            .p(px(8.0))
            .child(
                div()
                    .font_family("monospace")
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .child(command.command_text.clone()),
            )
            .into_any_element();
        let cancel = button(
            COMMAND_LIBRARY_CONFIRM_CANCEL_ID,
            self.text(cx, keys::COMMON_CANCEL),
            Variant::Outline,
            ButtonSize::Default,
            ButtonState::default(),
            theme,
        )
        .debug_selector(|| COMMAND_LIBRARY_CONFIRM_CANCEL_ID.to_string())
        .on_click(cx.listener(|this, _, window, cx| close_confirm(this, window, cx)));
        let accept = button(
            COMMAND_LIBRARY_CONFIRM_ACCEPT_ID,
            accept_label,
            if delete {
                Variant::Destructive
            } else {
                Variant::Default
            },
            ButtonSize::Default,
            ButtonState::default(),
            theme,
        )
        .debug_selector(|| COMMAND_LIBRARY_CONFIRM_ACCEPT_ID.to_string())
        .on_click(cx.listener(move |this, _, window, cx| {
            this.confirm = None;
            if delete {
                this.delete_command(&command, cx);
            } else {
                this.confirm_insert(&command, window, cx);
            }
        }));
        let footer = div()
            .flex()
            .justify_end()
            .gap(px(8.0))
            .child(cancel)
            .child(accept);
        let close_label = self.text(cx, keys::COMMON_CLOSE);
        let parts = dialog::ConfirmModal {
            id: COMMAND_LIBRARY_CONFIRM_ID,
            trap_id: "command-library-confirm-trap",
            title,
            description,
            body: Some(body),
            footer,
            focus: &self.dialog_focus,
            destructive: delete,
            close_label,
        };
        Some(dialog::confirm_modal(
            theme,
            parts,
            cx,
            |this: &mut Self, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    window.prevent_default();
                    cx.stop_propagation();
                    close_confirm(this, window, cx);
                }
            },
            close_confirm,
        ))
    }
}

/// Closes the confirmation and gives the keyboard back to the library search.
fn close_confirm(
    view: &mut CommandLibraryView,
    window: &mut Window,
    cx: &mut Context<CommandLibraryView>,
) {
    view.confirm = None;
    view.focus_search(window, cx);
    cx.notify();
}
