//! The delete confirmation the groups page shows over its content.

use gpui_kit::base::FocusTrapElement;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, FontWeight, KeyDownEvent, MouseButton, Role,
    Stateful, Window, div, px,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{TRIANGLE_ALERT, X, icon};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::surface::{
    modal_border, modal_close_hover, modal_destructive_badge_bg, modal_foreground, modal_scrim,
    modal_shadow, modal_surface, modal_viewport_frame,
};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::state::{PendingDelete, PendingGroupDelete, PendingProfileDelete, summarize_names};
use super::{
    DELETE_CANCEL_ID, DELETE_CONFIRM_ID, DELETE_DIALOG_ID, DELETE_TRAP_ID, ProfileGroupsSetting,
};

const CARD_WIDTH: f32 = 448.0;

pub(super) fn render(
    page: &mut ProfileGroupsSetting,
    cx: &mut Context<ProfileGroupsSetting>,
) -> AnyElement {
    let theme = page.theme.with_card_alpha(1.0);
    let title = title(page, cx);
    let description = description(page, cx);
    let close_label = page.text(cx, keys::COMMON_CLOSE);
    let header = dialog_header(theme, title, description, true);
    let footer = footer(page, cx);
    let close_id = format!("{DELETE_DIALOG_ID}-close");
    let close = close_button(
        theme,
        close_id,
        close_label,
        cx.listener(|this, _, window, cx| {
            if !this.state.group_busy && !this.state.selection_busy {
                this.cancel_delete(window, cx);
            }
        }),
    );
    let card = div()
        .id(DELETE_DIALOG_ID)
        .debug_selector(|| DELETE_DIALOG_ID.to_string())
        .relative()
        .w(px(CARD_WIDTH))
        .max_w_full()
        .max_h(px(560.0))
        .min_w_0()
        .min_h_0()
        .flex()
        .flex_col()
        .rounded(px(8.0))
        .border(px(1.0))
        .border_color(modal_border(theme, true))
        .bg(modal_surface(theme))
        .text_color(modal_foreground(theme))
        .shadow(modal_shadow(theme))
        .p(px(24.0))
        .gap(px(16.0))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(header)
        .child(div().flex().justify_end().gap(px(8.0)).child(footer))
        .child(close);
    let card = ScrollContainer::with_vertical_scrollbar(
        "settings-profile-groups-delete-card-scroll",
        card,
    );
    let focus = page.focus.clone();
    let trapped = div()
        .w(px(CARD_WIDTH))
        .max_w_full()
        .max_h_full()
        .min_w_0()
        .min_h_0()
        .flex()
        .flex_col()
        .focus_trap(DELETE_TRAP_ID, &focus)
        .child(card);
    div()
        .absolute()
        .inset_0()
        .occlude()
        .bg(modal_scrim(theme))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                if !this.state.group_busy && !this.state.selection_busy {
                    this.cancel_delete(window, cx);
                }
            }),
        )
        .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            this.delete_key(event, window, cx);
        }))
        .child(modal_viewport_frame(trapped))
        .into_any_element()
}

fn dialog_header(theme: Theme, title: String, description: String, destructive: bool) -> Div {
    let colors = theme.colors;
    let mut title_row = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .text_size(px(18.0))
        .line_height(px(22.0))
        .font_weight(FontWeight(600.0));
    if destructive {
        title_row = title_row.child(
            div()
                .size(px(24.0))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded(px(6.0))
                .bg(modal_destructive_badge_bg(theme))
                .child(icon(TRIANGLE_ALERT, hsla(colors.destructive, 1.0), 14.0)),
        );
    }
    let mut header = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(title_row.child(title));
    if !description.is_empty() {
        header = header.child(description_block(theme, description));
    }
    header
}

fn description_block(theme: Theme, description: String) -> Div {
    let mut block = div()
        .flex()
        .flex_col()
        .w_full()
        .text_size(px(14.0))
        .line_height(px(20.0))
        .text_color(hsla(theme.colors.muted_foreground, 1.0));
    for line in description.split('\n') {
        block = block.child(
            div()
                .min_h(px(20.0))
                .whitespace_normal()
                .child(line.to_owned()),
        );
    }
    block
}

fn close_button(
    theme: Theme,
    id: String,
    label: String,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let colors = theme.colors;
    let selector = id.clone();
    div()
        .id(id)
        .debug_selector(move || selector.clone())
        .absolute()
        .top(px(16.0))
        .right(px(16.0))
        .p(px(4.0))
        .rounded(px(4.0))
        .opacity(0.7)
        .cursor_pointer()
        .role(Role::Button)
        .aria_label(label.clone())
        .hover(move |style| style.opacity(1.0).bg(modal_close_hover(theme)))
        .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
        .on_click(on_click)
        .action_icon(X, hsla(colors.foreground, 1.0), 16.0)
}

impl ProfileGroupsSetting {
    /// Escape keeps everything, Enter confirms the delete.
    fn delete_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                window.prevent_default();
                cx.stop_propagation();
                self.cancel_delete(window, cx);
            }
            "enter" => {
                window.prevent_default();
                cx.stop_propagation();
                self.confirm_delete(window, cx);
            }
            _ => {}
        }
    }
}

fn title(page: &ProfileGroupsSetting, cx: &App) -> String {
    match page.state.pending_delete.as_ref() {
        Some(PendingDelete::Group(_)) => page.text(cx, keys::profile_groups::DELETE),
        Some(PendingDelete::Profiles(pending)) if pending.single() => {
            page.text(cx, keys::profile_groups::DELETE_PROFILE)
        }
        Some(PendingDelete::Profiles(_)) => page.text(cx, keys::profile_groups::DELETE_SELECTED),
        None => String::new(),
    }
}

fn confirm_label(page: &ProfileGroupsSetting, cx: &App) -> String {
    match page.state.pending_delete.as_ref() {
        Some(PendingDelete::Group(_)) => page.text(cx, keys::profile_groups::DELETE),
        Some(PendingDelete::Profiles(pending)) if pending.single() => {
            page.text(cx, keys::profile_groups::DELETE_PROFILE)
        }
        Some(PendingDelete::Profiles(_)) => page.text(cx, keys::profile_groups::DELETE_SELECTED),
        None => page.text(cx, keys::COMMON_DELETE),
    }
}

pub(super) fn description(page: &ProfileGroupsSetting, cx: &App) -> String {
    match page.state.pending_delete.as_ref() {
        Some(PendingDelete::Group(pending)) => group_description(page, pending, cx),
        Some(PendingDelete::Profiles(pending)) => profile_description(page, pending, cx),
        None => String::new(),
    }
}

fn group_description(
    page: &ProfileGroupsSetting,
    pending: &PendingGroupDelete,
    cx: &App,
) -> String {
    if let Some(parent) = &pending.parent_path {
        let arguments = [
            ("name", ArgumentValue::Text(pending.name.as_str())),
            ("parent", ArgumentValue::Text(parent.as_str())),
        ];
        return page.translated(
            cx,
            TranslationRequest::new(keys::profile_groups::DELETE_CONFIRM_NESTED)
                .count(pending.count as f64)
                .arguments(&arguments),
        );
    }
    let arguments = [("name", ArgumentValue::Text(pending.name.as_str()))];
    page.translated(
        cx,
        TranslationRequest::new(keys::profile_groups::DELETE_CONFIRM)
            .count(pending.count as f64)
            .arguments(&arguments),
    )
}

fn profile_description(
    page: &ProfileGroupsSetting,
    pending: &PendingProfileDelete,
    cx: &App,
) -> String {
    let note = tunnel_note(page, pending, cx);
    if pending.single() {
        let confirm = page.text(cx, keys::profile_groups::DELETE_PROFILE_CONFIRM);
        let name = pending.names.first().cloned().unwrap_or_default();
        return format!("{confirm}\n\n{name}{note}");
    }
    let confirm = page.translated(
        cx,
        TranslationRequest::new(keys::profile_groups::DELETE_SELECTED_CONFIRM)
            .count(pending.ids.len() as f64),
    );
    format!("{confirm}{note}")
}

/// The paragraph that warns about the tunnels a delete would stop.
fn tunnel_note(page: &ProfileGroupsSetting, pending: &PendingProfileDelete, cx: &App) -> String {
    if pending.tunnel_count == 0 {
        return String::new();
    }
    let names = summarize_names(&pending.tunnel_names);
    let arguments = [("names", ArgumentValue::Text(names.as_str()))];
    let note = page.translated(
        cx,
        TranslationRequest::new(keys::profile_groups::TUNNEL_PROFILE_IN_USE)
            .count(pending.tunnel_count as f64)
            .arguments(&arguments),
    );
    format!("\n\n{note}")
}

fn footer(page: &mut ProfileGroupsSetting, cx: &mut Context<ProfileGroupsSetting>) -> Div {
    let theme = page.theme.with_card_alpha(1.0);
    let cancel = page.text(cx, keys::COMMON_CANCEL);
    let confirm = confirm_label(page, cx);
    let mut footer = div().flex().gap(px(8.0)).child(
        button(
            DELETE_CANCEL_ID,
            cancel.clone(),
            Variant::Outline,
            ButtonSize::Default,
            ButtonState::default(),
            theme,
        )
        .debug_selector(|| DELETE_CANCEL_ID.to_string())
        .aria_label(cancel)
        .on_click(cx.listener(|this, _, window, cx| this.cancel_delete(window, cx))),
    );
    if page.state.group_busy || page.state.selection_busy {
        return footer.child(
            button(
                DELETE_CONFIRM_ID,
                confirm.clone(),
                Variant::Destructive,
                ButtonSize::Default,
                ButtonState {
                    disabled: true,
                    ..ButtonState::default()
                },
                theme,
            )
            .debug_selector(|| DELETE_CONFIRM_ID.to_string())
            .aria_label(confirm),
        );
    }
    footer = footer.child(
        button(
            DELETE_CONFIRM_ID,
            confirm.clone(),
            Variant::Destructive,
            ButtonSize::Default,
            ButtonState::default(),
            theme,
        )
        .debug_selector(|| DELETE_CONFIRM_ID.to_string())
        .aria_label(confirm)
        .on_click(cx.listener(|this, _, window, cx| this.confirm_delete(window, cx))),
    );
    footer
}
