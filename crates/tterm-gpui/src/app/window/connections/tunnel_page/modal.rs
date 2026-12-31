//! The modal shell and small form pieces the tunnel dialogs share.
//!
//! Every dialog draws the same scrim and centred card, traps Tab inside it and
//! owns Escape and Enter through one key handler per dialog.

use gpui_kit::base::FocusTrapElement;
use gpui_kit::component::input::InputState;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Div, Entity, FocusHandle, FontWeight, KeyDownEvent, MouseButton, Role,
    Stateful, Window, div, px,
};
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::icons::{TRIANGLE_ALERT, X, icon};
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::surface::{
    modal_border, modal_close_hover, modal_destructive_badge_bg, modal_foreground, modal_scrim,
    modal_shadow, modal_surface, modal_viewport_frame,
};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::view::TunnelPageView;

/// The dialog width Tauri's `sm:max-w-lg` resolves to.
const CARD_WIDTH: f32 = 512.0;
/// The dialog width Tauri's `sm:max-w-md` resolves to.
const CONFIRM_WIDTH: f32 = 448.0;
/// Taller dialogs scroll their body instead of growing past the window.
const CARD_MAX_HEIGHT: f32 = 600.0;
const CARD_PADDING: f32 = 24.0;
const CARD_GAP: f32 = 16.0;

/// One dialog's header, body and footer.
pub(super) struct ModalParts<'a> {
    pub(super) id: &'static str,
    pub(super) trap_id: &'static str,
    pub(super) title: String,
    pub(super) description: String,
    pub(super) body: AnyElement,
    pub(super) footer: Div,
    pub(super) focus: &'a FocusHandle,
}

/// One confirmation dialog's title, optional body and footer.
pub(super) struct ConfirmModal<'a> {
    pub(super) id: &'static str,
    pub(super) trap_id: &'static str,
    pub(super) title: String,
    pub(super) description: String,
    pub(super) body: Option<AnyElement>,
    pub(super) footer: Div,
    pub(super) focus: &'a FocusHandle,
    pub(super) destructive: bool,
    pub(super) close_label: String,
    pub(super) busy: bool,
}

/// The complete card the modal shell lays out.
struct CardSpec {
    id: &'static str,
    title: String,
    description: String,
    destructive: bool,
    body: Option<AnyElement>,
    footer: Div,
    close_label: String,
    width: f32,
    max_height: f32,
}

/// Draws the scrim and a centred card, trapping focus and keyboard handling.
pub(super) fn modal(
    theme: Theme,
    parts: ModalParts<'_>,
    cx: &mut Context<TunnelPageView>,
    on_key: fn(&mut TunnelPageView, &KeyDownEvent, &mut Window, &mut Context<TunnelPageView>),
) -> AnyElement {
    let trap_id = parts.trap_id;
    let focus = parts.focus;
    let spec = CardSpec {
        id: parts.id,
        title: parts.title,
        description: parts.description,
        destructive: false,
        body: Some(parts.body),
        footer: parts.footer,
        close_label: "Close".to_owned(),
        width: CARD_WIDTH,
        max_height: CARD_MAX_HEIGHT,
    };
    let card = modal_card(theme, spec, cx, true, dismiss_modal);
    let trapped = card.focus_trap(trap_id, focus);
    modal_overlay(
        theme,
        trapped.into_any_element(),
        cx,
        on_key,
        true,
        dismiss_modal,
    )
}

/// Draws a borderless confirmation dialog with no extra body chrome when it
/// has nothing to show between the header and footer.
pub(super) fn confirm_modal(
    theme: Theme,
    parts: ConfirmModal<'_>,
    cx: &mut Context<TunnelPageView>,
    on_key: fn(&mut TunnelPageView, &KeyDownEvent, &mut Window, &mut Context<TunnelPageView>),
    on_close: fn(&mut TunnelPageView, &mut Context<TunnelPageView>),
) -> AnyElement {
    let trap_id = parts.trap_id;
    let focus = parts.focus;
    let can_close = !parts.busy;
    let spec = CardSpec {
        id: parts.id,
        title: parts.title,
        description: parts.description,
        destructive: parts.destructive,
        body: parts.body,
        footer: parts.footer,
        close_label: parts.close_label,
        width: CONFIRM_WIDTH,
        max_height: CARD_MAX_HEIGHT,
    };
    let card = modal_card(
        theme,
        spec,
        cx,
        can_close,
        move |this: &mut TunnelPageView, _window: &mut Window, cx: &mut Context<TunnelPageView>| {
            on_close(this, cx);
        },
    );
    let trapped = card.focus_trap(trap_id, focus);
    modal_overlay(
        theme,
        trapped.into_any_element(),
        cx,
        on_key,
        can_close,
        move |this: &mut TunnelPageView, _window: &mut Window, cx: &mut Context<TunnelPageView>| {
            on_close(this, cx);
        },
    )
}

/// Dismisses the tunnel dialog on screen unless its request is still running.
fn dismiss_modal(view: &mut TunnelPageView, window: &mut Window, cx: &mut Context<TunnelPageView>) {
    if view.editor.as_ref().is_some_and(|editor| editor.saving)
        || view
            .credentials
            .as_ref()
            .is_some_and(|state| state.flow.busy)
    {
        return;
    }
    if view.editor.is_some() {
        view.close_editor(window, cx);
    } else if view.credentials.is_some() {
        view.cancel_credentials(window, cx);
    }
}

fn modal_card(
    theme: Theme,
    spec: CardSpec,
    cx: &mut Context<TunnelPageView>,
    can_close: bool,
    on_close: impl Fn(&mut TunnelPageView, &mut Window, &mut Context<TunnelPageView>) + 'static,
) -> Stateful<Div> {
    let id = spec.id;
    let body_id = format!("{id}-body");
    let close_id = format!("{id}-close");
    let mut card = div()
        .id(id)
        .debug_selector(move || id.to_string())
        .relative()
        .w(px(spec.width))
        .max_w_full()
        .min_w_0()
        .max_h(px(spec.max_height))
        .min_h_0()
        .p(px(CARD_PADDING))
        .flex()
        .flex_col()
        .gap(px(CARD_GAP))
        .rounded(px(8.0))
        .border(px(1.0))
        .border_color(modal_border(theme, spec.destructive))
        .bg(modal_surface(theme))
        .text_color(modal_foreground(theme))
        .shadow(modal_shadow(theme))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(dialog_header(
            theme,
            spec.title,
            spec.description,
            spec.destructive,
        ));
    if let Some(body) = spec.body {
        // Only the body scrolls, so a long form never pushes the footer out
        // of reach.
        let viewport = div()
            .id(body_id.clone())
            .min_h(px(0.0))
            .flex_1()
            .child(body);
        card = card.child(ScrollContainer::with_vertical_scrollbar(body_id, viewport));
    }
    card.child(div().flex().justify_end().gap(px(8.0)).child(spec.footer))
        .child(close_button(
            theme,
            close_id,
            spec.close_label,
            cx,
            can_close,
            on_close,
        ))
}

fn modal_overlay(
    theme: Theme,
    card: AnyElement,
    cx: &mut Context<TunnelPageView>,
    on_key: fn(&mut TunnelPageView, &KeyDownEvent, &mut Window, &mut Context<TunnelPageView>),
    can_close: bool,
    on_close: impl Fn(&mut TunnelPageView, &mut Window, &mut Context<TunnelPageView>) + 'static,
) -> AnyElement {
    div()
        .absolute()
        .inset_0()
        .occlude()
        .bg(modal_scrim(theme))
        .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            on_key(this, event, window, cx);
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, window, cx| {
                if can_close {
                    on_close(this, window, cx);
                }
            }),
        )
        .child(modal_viewport_frame(card))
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
    cx: &mut Context<TunnelPageView>,
    can_close: bool,
    on_close: impl Fn(&mut TunnelPageView, &mut Window, &mut Context<TunnelPageView>) + 'static,
) -> Stateful<Div> {
    let colors = theme.colors;
    let hover = modal_close_hover(theme);
    let icon_color = hsla(colors.foreground, 1.0);
    let selector = id.clone();
    let aria = label.clone();
    let tooltip = label;
    div()
        .id(id)
        .debug_selector(move || selector.clone())
        .absolute()
        .top(px(16.0))
        .right(px(16.0))
        .size(px(24.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .opacity(0.7)
        .cursor_pointer()
        .hover(move |style| style.opacity(1.0).bg(hover))
        .role(Role::Button)
        .aria_label(aria)
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
        .on_click(cx.listener(move |this, _, window, cx| {
            if can_close {
                on_close(this, window, cx);
            }
        }))
        .action_icon(X, icon_color, 16.0)
}

/// One text field over a gpui-component input state.
pub(super) fn text_input(theme: Theme, state: &Entity<InputState>) -> Div {
    input(
        state,
        InputOptions {
            theme: Some(theme),
            ..InputOptions::default()
        },
    )
}

/// A field label above its control.
pub(super) fn field_label(theme: Theme, text: String) -> Div {
    let colors = theme.colors;
    div()
        .mb(px(5.0))
        .text_size(px(12.0))
        .line_height(px(16.0))
        .font_weight(FontWeight(500.0))
        .text_color(hsla(colors.foreground, 1.0))
        .child(text)
}

/// A muted explanatory line under a control.
pub(super) fn hint(theme: Theme, text: String) -> Div {
    let colors = theme.colors;
    div()
        .mt(px(4.0))
        .text_size(px(11.0))
        .line_height(px(16.0))
        .text_color(hsla(colors.muted_foreground, 1.0))
        .child(text)
}

/// One labelled field with an optional inline validation message.
pub(super) fn field(
    theme: Theme,
    id: &'static str,
    label_text: String,
    control: Div,
    error: Option<Stateful<Div>>,
) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .flex()
        .flex_col()
        .child(field_label(theme, label_text))
        .child(control)
        .children(error)
}

/// An inline validation message under one field.
pub(super) fn field_error(theme: Theme, id: &'static str, text: String) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .mt(px(4.0))
        .text_size(px(11.0))
        .line_height(px(16.0))
        .text_color(hsla(theme.colors.destructive, 1.0))
        .child(text)
}

/// A bordered destructive message for a save or connect failure.
pub(super) fn alert(theme: Theme, id: impl Into<String>, text: &str) -> Stateful<Div> {
    let colors = theme.colors;
    let id = id.into();
    div()
        .id(id.clone())
        .debug_selector(move || id.clone())
        .role(Role::Alert)
        .p(px(10.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.destructive, 0.5))
        .bg(hsla(colors.destructive, 0.1))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(hsla(colors.destructive, 1.0))
        .child(text.to_string())
}

/// A bordered warning message for a choice worth a second look.
pub(super) fn warning(theme: Theme, id: &'static str, text: String) -> Stateful<Div> {
    let colors = theme.colors;
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .p(px(10.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.warning, 0.4))
        .bg(hsla(colors.warning, 0.1))
        .text_size(px(11.0))
        .line_height(px(16.0))
        .text_color(hsla(colors.warning, 1.0))
        .child(text)
}

/// One single-choice option, drawn as a bordered chip.
pub(super) fn option_chip(
    theme: Theme,
    id: String,
    label: String,
    selected: bool,
    disabled: bool,
    cx: &mut Context<TunnelPageView>,
    on_click: impl Fn(&mut TunnelPageView, &mut Window, &mut Context<TunnelPageView>) + 'static,
) -> Stateful<Div> {
    let colors = theme.colors;
    div()
        .id(id.clone())
        .debug_selector(move || id.clone())
        .h(px(28.0))
        .px(px(9.0))
        .flex()
        .items_center()
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(
            if selected { colors.ring } else { colors.border },
            1.0,
        ))
        .when(selected, |chip| chip.bg(hsla(colors.primary, 0.1)))
        .when(disabled, |chip| chip.opacity(0.5))
        .cursor_pointer()
        .role(Role::Button)
        .aria_selected(selected)
        .aria_label(label.clone())
        .on_click(cx.listener(move |this, _, window, cx| {
            if !disabled {
                on_click(this, window, cx);
            }
        }))
        .child(label)
}
