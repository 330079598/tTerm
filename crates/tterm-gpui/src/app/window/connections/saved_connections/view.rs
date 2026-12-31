//! The saved-profile dialog and its focus-trapping overlay.

use std::time::Duration;

use gpui_kit::base::FocusTrapElement;
use gpui_kit::base::animation::ease_out_cubic;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, Context, Div, MouseButton, Role, Stateful, Window,
    div, px,
};
use tterm_core::i18n::keys;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{PLUS, X};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::surface::{
    modal_border, modal_foreground, modal_scrim, modal_shadow, modal_surface,
};
use tterm_ui::tokens::color::Hsl;
use tterm_ui::tokens::gpui::hsla;

use super::{
    CANCEL_BUTTON_ID, CLOSE_BUTTON_ID, CONFIRM_BUTTON_ID, DESCRIPTION_ID, DIALOG_HEIGHT_RATIO,
    DIALOG_ID, DIALOG_MAX_HEIGHT, DIALOG_MAX_WIDTH, DIALOG_RADIUS, DIALOG_VIEWPORT_MARGIN,
    EDIT_BUTTON_ID, ERROR_ID, FOOTER_ID, HEADER_ID, LIST_ID, LOADING_ID, NEW_BUTTON_ID, NOTICE_ID,
    SavedConnectionsUi, TITLE_ID,
};

/// The dialog width Tauri's `sm:max-w-3xl` resolves to, still leaving a margin
/// on viewports narrower than that.
fn dialog_width(viewport_width: f32) -> f32 {
    (viewport_width - DIALOG_VIEWPORT_MARGIN).clamp(0.0, DIALOG_MAX_WIDTH)
}

/// Tauri's `h-[min(720px,85vh)]`, so the list grows with the window rather than
/// keeping a fixed row count.
fn dialog_height(viewport_height: f32) -> f32 {
    (viewport_height * DIALOG_HEIGHT_RATIO).min(DIALOG_MAX_HEIGHT)
}

impl SavedConnectionsUi {
    pub(super) fn dialog(&self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        if self.editor.is_some() {
            return self.editor_dialog(window, cx);
        }
        if self.import.is_some() {
            return self.import_dialog(cx);
        }
        let title = self.text(cx, keys::PROFILES_TITLE);
        let description = self.text(cx, keys::PROFILES_DESCRIPTION);
        let viewport = window.viewport_size();
        div()
            .id(DIALOG_ID)
            .debug_selector(|| DIALOG_ID.to_string())
            .role(Role::Dialog)
            .aria_label(title.clone())
            .aria_description(description.clone())
            .w(px(dialog_width(f32::from(viewport.width))))
            .h(px(dialog_height(f32::from(viewport.height))))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(DIALOG_RADIUS))
            .border(px(1.0))
            .border_color(modal_border(self.theme, false))
            .bg(modal_surface(self.theme))
            .text_color(modal_foreground(self.theme))
            .shadow(modal_shadow(self.theme))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(self.header(cx))
            .child(self.search_section(cx))
            .children(self.move_picker_panel(cx))
            .children(self.group_admin_panel(cx))
            .child(self.list_body(cx))
            .child(self.footer(cx))
    }

    /// The production ProfilesPanel header: title and description on the left,
    /// import, new and close on the right.
    fn header(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let title = self.text(cx, keys::PROFILES_TITLE);
        let description = self.text(cx, keys::PROFILES_DESCRIPTION);
        let close_label = self.text(cx, keys::COMMON_CLOSE);
        let close_tooltip = close_label.clone();
        let import_button = self.import_config_button(cx);
        let new_button = self.new_connection_button(NEW_BUTTON_ID, true, cx);
        let close_button = button(
            CLOSE_BUTTON_ID,
            "",
            Variant::Ghost,
            ButtonSize::IconSm,
            ButtonState {
                disabled: self.opening,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(|| CLOSE_BUTTON_ID.to_string())
        .role(Role::Button)
        .aria_label(close_label)
        .tooltip(move |window, cx| Tooltip::new(close_tooltip.clone()).build(window, cx))
        .action_icon_if(!self.opening, X, hsla(colors.foreground, 1.0), 16.0)
        .when(!self.opening, |close| {
            close.on_click(cx.listener(|this, _, window, cx| this.close(window, cx)))
        });
        div()
            .id(HEADER_ID)
            .debug_selector(|| HEADER_ID.to_string())
            .flex_none()
            .flex()
            .flex_wrap()
            .items_start()
            .justify_between()
            .gap(px(16.0))
            .px(px(20.0))
            .py(px(14.0))
            .border_b(px(1.0))
            .border_color(hsla(colors.border, 0.8))
            .child(
                div()
                    .min_w(px(180.0))
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .id(TITLE_ID)
                            .debug_selector(|| TITLE_ID.to_string())
                            .truncate()
                            .text_size(px(16.0))
                            .line_height(px(20.0))
                            .font_weight(gpui_kit::FontWeight(600.0))
                            .child(title),
                    )
                    .child(
                        div()
                            .id(DESCRIPTION_ID)
                            .debug_selector(|| DESCRIPTION_ID.to_string())
                            .truncate()
                            .text_size(px(14.0))
                            .line_height(px(20.0))
                            .text_color(hsla(colors.muted_foreground, 1.0))
                            .child(description),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .child(import_button)
                    .child(new_button)
                    .child(close_button),
            )
    }

    /// The search row keeps the production panel's horizontal inset separate
    /// from the scrolling list below it.
    fn search_section(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex_none()
            .px(px(20.0))
            .pt(px(16.0))
            .pb(px(12.0))
            .child(self.search_controls(cx))
    }

    fn list_body(&self, cx: &mut Context<Self>) -> ScrollContainer {
        let colors = self.theme.colors;
        let mut body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(8.0))
            .px(px(12.0))
            .pt(px(4.0))
            .pb(px(12.0))
            .id(LIST_ID)
            .debug_selector(|| LIST_ID.to_string());
        if self.loading {
            body = body.child(status_line(
                LOADING_ID,
                self.text(cx, keys::SAVED_CONNECTIONS_LOADING),
                colors.muted_foreground,
                Role::Status,
            ));
        } else {
            if let Some(notice) = &self.notice {
                body = body.child(status_line(
                    NOTICE_ID,
                    notice.clone(),
                    colors.success,
                    Role::Status,
                ));
            }
            if let Some(error) = &self.error {
                body = body.child(status_line(
                    ERROR_ID,
                    error.clone(),
                    colors.destructive,
                    Role::Status,
                ));
            }
            if self.error.is_none() || !self.profiles.is_empty() {
                // A single entrance keeps search results and sort changes from replaying it per row.
                body = body.child(
                    self.listing_content(cx).with_animation(
                        "saved-connections-list-entrance",
                        Animation::new(Duration::from_millis(200))
                            .with_easing(ease_out_cubic)
                            .with_max_fps(60.0),
                        |list, progress| list.opacity(0.35 + 0.65 * progress),
                    ),
                );
            }
        }
        ScrollContainer::with_tracked_vertical_scrollbar(LIST_ID, &self.scroll_handle, body)
    }

    fn footer(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = self.theme;
        let colors = theme.colors;
        let cancel = self.text(cx, keys::COMMON_CANCEL);
        let open_label = if self.opening {
            self.text(cx, keys::SAVED_CONNECTIONS_OPENING)
        } else {
            self.text(cx, keys::SAVED_CONNECTIONS_OPEN_ACTION)
        };
        let open_disabled = self.loading || self.opening || self.active_profile_id().is_none();
        let edit_button = self.edit_selected_button(cx);
        let move_button = self.move_selected_button(cx);
        let delete_button = self.delete_selected_button(cx);
        let groups_button = self.group_admin_button(cx);
        let cancel_button = button(
            CANCEL_BUTTON_ID,
            cancel.clone(),
            Variant::Outline,
            ButtonSize::Default,
            ButtonState {
                disabled: self.opening,
                ..ButtonState::default()
            },
            theme,
        )
        .debug_selector(|| CANCEL_BUTTON_ID.to_string())
        .role(Role::Button)
        .aria_label(cancel)
        .when(!self.opening, |cancel_button| {
            cancel_button.on_click(cx.listener(|this, _, window, cx| this.close(window, cx)))
        });
        let open_button = button(
            CONFIRM_BUTTON_ID,
            open_label.clone(),
            Variant::Default,
            ButtonSize::Default,
            ButtonState {
                disabled: open_disabled,
                ..ButtonState::default()
            },
            theme,
        )
        .debug_selector(|| CONFIRM_BUTTON_ID.to_string())
        .role(Role::Button)
        .aria_label(open_label)
        .when(!open_disabled, |open| {
            open.on_click(cx.listener(|this, _, window, cx| {
                this.confirm_selection(window, cx);
            }))
        });
        // The bulk and keyboard actions stay in a compact secondary row below
        // the list instead of competing with the production header.
        div()
            .id(FOOTER_ID)
            .debug_selector(|| FOOTER_ID.to_string())
            .flex_none()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .px(px(20.0))
            .py(px(4.0))
            .border_t(px(1.0))
            .border_color(hsla(colors.border, 0.8))
            .child(
                div()
                    .min_w(px(120.0))
                    .flex_1()
                    .truncate()
                    .text_size(px(11.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(self.text(cx, keys::SAVED_CONNECTIONS_HINT)),
            )
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .items_center()
                    .gap(px(8.0))
                    .child(delete_button)
                    .child(move_button)
                    .child(groups_button)
                    .child(cancel_button)
                    .child(edit_button)
                    .child(open_button),
            )
    }

    /// The always-available way into the blank form. The header shows it as a
    /// primary action, and the empty list repeats it as the only next step.
    pub(super) fn new_connection_button(
        &self,
        id: &'static str,
        prominent: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let label = self.text(cx, keys::CONNECTION_NEW);
        let colors = self.theme.colors;
        let icon_color = if prominent {
            colors.primary_foreground
        } else {
            colors.foreground
        };
        button(
            id,
            "",
            if prominent {
                Variant::Default
            } else {
                Variant::Outline
            },
            ButtonSize::Sm,
            ButtonState {
                disabled: self.opening,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(move || id.to_string())
        .role(Role::Button)
        .aria_label(label.clone())
        .action_icon_if(!self.opening, PLUS, hsla(icon_color, 1.0), 14.0)
        .child(label)
        .when(!self.opening, |new_button| {
            new_button.on_click(cx.listener(|this, _, window, cx| this.open_new_editor(window, cx)))
        })
    }

    /// The entry to the SSH config importer, beside the new-connection action.
    fn import_config_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let label = self.text(cx, keys::SSH_CONFIG_IMPORT_TITLE);
        let tooltip_label = label.clone();
        let disabled = self.loading || self.opening;
        button(
            super::import::IMPORT_BUTTON_ID,
            label.clone(),
            Variant::Outline,
            ButtonSize::Sm,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(|| super::import::IMPORT_BUTTON_ID.to_string())
        .role(Role::Button)
        .aria_label(label)
        .tooltip(move |window, cx| Tooltip::new(tooltip_label.clone()).build(window, cx))
        .when(!disabled, |import| {
            import.on_click(cx.listener(|this, _, window, cx| this.open_import(window, cx)))
        })
    }

    /// Edits the selected row from the footer, so the action is reachable
    /// without opening the row's own button.
    fn edit_selected_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let label = self.text(cx, keys::PROFILES_EDIT);
        let active_id = self.active_profile_id();
        let disabled = self.loading || self.opening || active_id.is_none();
        button(
            EDIT_BUTTON_ID,
            label.clone(),
            Variant::Outline,
            ButtonSize::Default,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(|| EDIT_BUTTON_ID.to_string())
        .role(Role::Button)
        .aria_label(label)
        .when(!disabled, |edit| {
            edit.on_click(cx.listener(move |this, _, window, cx| {
                if let Some(id) = active_id.clone() {
                    this.select_profile(&id, cx);
                    this.open_edit_editor(window, cx);
                }
            }))
        })
    }
}

pub(super) fn status_line(
    id: &'static str,
    message: String,
    color: Hsl,
    role: Role,
) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .role(role)
        .aria_label(message.clone())
        .py(px(8.0))
        .text_size(px(13.0))
        .text_color(hsla(color, 1.0))
        .child(message)
}

impl Render for SavedConnectionsUi {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div();
        }
        let modal_open = self.delete_confirm_is_open() || self.group_admin_delete_is_open();
        let dialog = self.dialog(window, cx);
        let trap_id = if self.import.is_some() {
            "saved-connections-import-focus-trap"
        } else if self.editor.is_some() {
            "saved-connections-editor-focus-trap"
        } else {
            "saved-connections-focus-trap"
        };
        let trapped: AnyElement = if modal_open {
            dialog.into_any_element()
        } else {
            dialog
                .focus_trap(trap_id, &self.focus_handle)
                .into_any_element()
        };
        let delete_modal = self.delete_confirm_modal(cx);
        let group_delete_modal = self.group_admin_delete_modal(cx);
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(modal_scrim(self.theme))
            .capture_key_down(
                cx.listener(|this, event: &gpui_kit::KeyDownEvent, window, cx| {
                    this.handle_key(event, window, cx);
                }),
            )
            .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                if this.editor.is_none()
                    && this.import.is_none()
                    && !this.delete_confirm_is_open()
                    && !this.group_admin_delete_is_open()
                {
                    this.close(window, cx);
                }
            }))
            .child(
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(trapped),
            )
            .children(delete_modal)
            .children(group_delete_modal)
    }
}
