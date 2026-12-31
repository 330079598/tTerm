//! The modal shell and the small pieces every drawer dialog shares.
//!
//! Every dialog draws the same scrim and centred card and owns Escape and
//! Enter through one key handler. The card's focus handle is registered by a
//! zero-sized anchor, so the dialog stays operable without a text field while
//! a field keeps the keyboard when it has one.

use gpui_kit::base::FocusTrapElement;
use gpui_kit::component::input::InputState;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Div, Entity, FocusHandle, FontWeight, KeyDownEvent, MouseButton, Role,
    Stateful, Window, div, px,
};
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{TRIANGLE_ALERT, X, icon};
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::surface::{
    modal_border, modal_close_hover, modal_destructive_badge_bg, modal_foreground, modal_scrim,
    modal_shadow, modal_surface, modal_viewport_frame,
};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::super::panel::SftpDrawerView;

/// The dialog width Tauri's `sm:max-w-lg` resolves to.
pub(super) const CARD_WIDTH: f32 = 512.0;
/// The dialog width Tauri's `sm:max-w-md` resolves to.
const CONFIRM_WIDTH: f32 = 448.0;
/// Taller dialogs scroll their body instead of growing past the window.
pub(super) const CARD_MAX_HEIGHT: f32 = 560.0;
/// Confirmation cards keep the shared dialog spacing.
const CONFIRM_PADDING: f32 = 24.0;
const CONFIRM_GAP: f32 = 16.0;
/// Form dialogs keep the tighter drawer spacing so a tall prompt stays
/// inside the capped card.
const FORM_PADDING: f32 = 20.0;
const FORM_GAP: f32 = 12.0;

/// One dialog's header, body and footer.
pub(super) struct ModalParts<'a> {
    /// The card's id, which the tests also find it by.
    pub(super) id: &'static str,
    /// The focus trap that bounds the dialog's tab cycle.
    pub(super) trap_id: &'static str,
    pub(super) title: String,
    pub(super) description: String,
    pub(super) body: AnyElement,
    pub(super) footer: Div,
    pub(super) focus: &'a FocusHandle,
    /// Whether the card bounds the tab cycle. A dialog with a text field
    /// leaves the trap off, because the trap's own focus handle would take
    /// the keyboard on every click inside the card, including the field.
    pub(super) trap: bool,
}

/// One confirmation dialog's title, optional body and footer.
pub(super) struct ConfirmParts<'a> {
    pub(super) id: &'static str,
    pub(super) trap: bool,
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

/// The complete card the dialog shell lays out.
struct ShellCard<'a> {
    id: &'static str,
    title: String,
    description: String,
    destructive: bool,
    body: Option<AnyElement>,
    footer: Div,
    close_label: String,
    width: f32,
    max_height: f32,
    padding: f32,
    gap: f32,
    compact_header: bool,
    focus: &'a FocusHandle,
}

/// Draws the scrim and a centred card, trapping focus and keyboard handling.
pub(super) fn modal(
    theme: Theme,
    parts: ModalParts<'_>,
    cx: &mut Context<SftpDrawerView>,
    on_key: fn(&mut SftpDrawerView, &KeyDownEvent, &mut Window, &mut Context<SftpDrawerView>),
) -> AnyElement {
    let trap = parts.trap;
    let trap_id = parts.trap_id;
    let focus = parts.focus;
    let card = ShellCard {
        id: parts.id,
        title: parts.title,
        description: parts.description,
        destructive: false,
        body: Some(parts.body),
        footer: parts.footer,
        close_label: "Close".to_owned(),
        width: CARD_WIDTH,
        max_height: CARD_MAX_HEIGHT,
        padding: FORM_PADDING,
        gap: FORM_GAP,
        compact_header: true,
        focus,
    };
    let card = shell_card(theme, card, cx, true, dismiss_dialog);
    let card = if trap {
        div()
            .max_w_full()
            .max_h_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .child(card)
            .focus_trap(trap_id, focus)
            .into_any_element()
    } else {
        card.into_any_element()
    };
    modal_overlay(theme, card, cx, on_key, true, dismiss_dialog)
}

/// Draws a destructive or neutral confirmation dialog with no extra body
/// chrome when it has nothing to show between the header and footer.
pub(super) fn confirm_modal(
    theme: Theme,
    parts: ConfirmParts<'_>,
    cx: &mut Context<SftpDrawerView>,
    on_key: fn(&mut SftpDrawerView, &KeyDownEvent, &mut Window, &mut Context<SftpDrawerView>),
    on_close: fn(&mut SftpDrawerView, &mut Window, &mut Context<SftpDrawerView>),
) -> AnyElement {
    let trap = parts.trap;
    let trap_id = parts.trap_id;
    let focus = parts.focus;
    let can_close = !parts.busy;
    let card = ShellCard {
        id: parts.id,
        title: parts.title,
        description: parts.description,
        destructive: parts.destructive,
        body: parts.body,
        footer: parts.footer,
        close_label: parts.close_label,
        width: CONFIRM_WIDTH,
        max_height: CARD_MAX_HEIGHT,
        padding: CONFIRM_PADDING,
        gap: CONFIRM_GAP,
        compact_header: false,
        focus,
    };
    let card = shell_card(theme, card, cx, can_close, on_close);
    let card = if trap {
        div()
            .max_w_full()
            .max_h_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .child(card)
            .focus_trap(trap_id, focus)
            .into_any_element()
    } else {
        card.into_any_element()
    };
    modal_overlay(theme, card, cx, on_key, can_close, on_close)
}

/// Dismisses the drawer dialog unless its request is still in flight.
fn dismiss_dialog(
    view: &mut SftpDrawerView,
    window: &mut Window,
    cx: &mut Context<SftpDrawerView>,
) {
    let busy = super::current_dialog(view).is_some_and(|dialog| dialog.is_busy());
    if !busy {
        view.cancel_dialog(window, cx);
    }
}

fn shell_card(
    theme: Theme,
    parts: ShellCard<'_>,
    cx: &mut Context<SftpDrawerView>,
    can_close: bool,
    on_close: fn(&mut SftpDrawerView, &mut Window, &mut Context<SftpDrawerView>),
) -> Stateful<Div> {
    let id = parts.id;
    let body_id = format!("{id}-body");
    let close_id = format!("{id}-close");
    let mut card = div()
        .id(id)
        .debug_selector(move || id.to_string())
        .relative()
        .w(px(parts.width))
        .max_w_full()
        .min_w_0()
        .max_h(px(parts.max_height))
        .min_h_0()
        .p(px(parts.padding))
        .flex()
        .flex_col()
        .gap(px(parts.gap))
        .rounded(px(8.0))
        .border(px(1.0))
        .border_color(modal_border(theme, parts.destructive))
        .bg(modal_surface(theme))
        .text_color(modal_foreground(theme))
        .shadow(modal_shadow(theme))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(dialog_header(
            theme,
            parts.title,
            parts.description,
            parts.destructive,
            parts.compact_header,
        ));
    if let Some(body) = parts.body {
        // Only the body scrolls, so a long form never pushes the footer out
        // of reach.
        let viewport = div().id(body_id).min_h(px(0.0)).flex_1().child(body);
        card = card.child(ScrollContainer::with_vertical_scrollbar(
            format!("{id}-body-scroll"),
            viewport,
        ));
    }
    card.child(div().flex().justify_end().gap(px(8.0)).child(parts.footer))
        .child(close_button(
            theme,
            close_id,
            parts.close_label,
            cx,
            can_close,
            on_close,
        ))
        .child(
            // The zero-sized anchor registers the dialog's focus handle in
            // the frame, so Escape and Enter dispatch through this overlay
            // even when the dialog has no text field to hold the keyboard.
            div()
                .id(format!("{id}-focus-anchor"))
                .size(px(0.0))
                .flex_none()
                .track_focus(parts.focus),
        )
}

fn modal_overlay(
    theme: Theme,
    card: AnyElement,
    cx: &mut Context<SftpDrawerView>,
    on_key: fn(&mut SftpDrawerView, &KeyDownEvent, &mut Window, &mut Context<SftpDrawerView>),
    can_close: bool,
    on_close: fn(&mut SftpDrawerView, &mut Window, &mut Context<SftpDrawerView>),
) -> AnyElement {
    div()
        .absolute()
        .inset_0()
        .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            on_key(this, event, window, cx);
        }))
        .child(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .bg(modal_scrim(theme))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        if can_close {
                            on_close(this, window, cx);
                        }
                    }),
                ),
        )
        .child(modal_viewport_frame(card))
        .into_any_element()
}

fn dialog_header(
    theme: Theme,
    title: String,
    description: String,
    destructive: bool,
    compact: bool,
) -> Div {
    let colors = theme.colors;
    let (title_size, title_line, header_gap, description_size, description_line) = if compact {
        (16.0, 20.0, 4.0, 12.0, 18.0)
    } else {
        (18.0, 22.0, 8.0, 14.0, 20.0)
    };
    let mut title_row = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .text_size(px(title_size))
        .line_height(px(title_line))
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
        .gap(px(header_gap))
        .child(title_row.child(title));
    if !description.is_empty() {
        header = header.child(description_block(
            theme,
            description,
            description_size,
            description_line,
        ));
    }
    header
}

fn description_block(theme: Theme, description: String, text_size: f32, line_height: f32) -> Div {
    let mut block = div()
        .flex()
        .flex_col()
        .w_full()
        .text_size(px(text_size))
        .line_height(px(line_height))
        .text_color(hsla(theme.colors.muted_foreground, 1.0));
    for line in description.split('\n') {
        block = block.child(
            div()
                .min_h(px(line_height))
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
    cx: &mut Context<SftpDrawerView>,
    can_close: bool,
    on_close: fn(&mut SftpDrawerView, &mut Window, &mut Context<SftpDrawerView>),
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

/// One translated field label above its control.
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

/// A bordered destructive message for a failed request.
pub(super) fn alert(theme: Theme, id: String, text: &str) -> Stateful<Div> {
    let colors = theme.colors;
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
        .child(text.to_owned())
}

/// A field wrapper that gives one text field a stable test id.
pub(super) fn field(id: &'static str, control: Div) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .child(control)
}

/// One text field over a gpui-component input state.
pub(super) fn text_input(theme: Theme, state: &Entity<InputState>, disabled: bool) -> Div {
    input(
        state,
        InputOptions {
            theme: Some(theme),
            disabled,
            ..InputOptions::default()
        },
    )
}

/// One footer button. The caller attaches its click handler; a disabled
/// button gets none.
pub(super) fn footer_button(
    id: &'static str,
    label: &str,
    variant: Variant,
    disabled: bool,
    theme: Theme,
) -> Stateful<Div> {
    button(
        id,
        label.to_owned(),
        variant,
        ButtonSize::Default,
        ButtonState {
            disabled,
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(move || id.to_string())
    .role(Role::Button)
    .aria_label(label.to_owned())
    .opacity(if disabled { 0.5 } else { 1.0 })
    .when(!disabled, |button| button.cursor_pointer())
}
