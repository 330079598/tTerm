//! The modal layer the library and its nested dialogs draw on.
//!
//! A dialog traps focus and captures the keyboard, so Escape closes it and the
//! buttons around it keep the keyboard inside. The scrim is painted with the
//! same opacity the WebView's dialog portal uses, and a press on it closes the
//! topmost dialog.

use gpui_kit::base::FocusTrapElement;
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Div, Entity, FocusHandle, KeyDownEvent, MouseButton, Role, Stateful,
    Window, div, px,
};
use tterm_ui::components::dialog::presentation::OVERLAY_OPACITY;
use tterm_ui::components::icons::{TRIANGLE_ALERT, X, icon};
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::surface::shadow_lg;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::CommandLibraryView;

/// The card width of a dialog that does not pass its own.
pub(super) const CARD_WIDTH: f32 = 512.0;
/// The card width of a simple confirmation dialog.
const CONFIRM_WIDTH: f32 = 448.0;
/// The tallest a form dialog may grow before it scrolls.
const CARD_MAX_HEIGHT: f32 = 640.0;
/// The tallest a confirmation dialog may grow.
const CONFIRM_MAX_HEIGHT: f32 = 480.0;
const CARD_PADDING: f32 = 24.0;
const CARD_GAP: f32 = 16.0;

/// What one dialog draws: its title, its body and the buttons along the
/// bottom.
pub(super) struct ModalParts<'a> {
    pub(super) id: &'static str,
    pub(super) trap_id: &'static str,
    pub(super) title: String,
    pub(super) description: Option<String>,
    pub(super) body: AnyElement,
    pub(super) footer: Div,
    pub(super) width: f32,
    pub(super) max_height: f32,
    pub(super) focus: &'a FocusHandle,
}

impl<'a> ModalParts<'a> {
    /// Builds one dialog with the default size.
    pub(super) fn new(
        id: &'static str,
        trap_id: &'static str,
        title: String,
        body: AnyElement,
        footer: Div,
        focus: &'a FocusHandle,
    ) -> Self {
        Self {
            id,
            trap_id,
            title,
            description: None,
            body,
            footer,
            width: CARD_WIDTH,
            max_height: CARD_MAX_HEIGHT,
            focus,
        }
    }
}

/// What one confirmation dialog draws: its title, optional body and footer.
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
}

/// The handler the dialog's capture layer calls for every key.
pub(super) type KeyHandler<F> = fn(&mut F, &KeyDownEvent, &mut Window, &mut Context<F>);

/// The complete card the dialog shell lays out.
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

/// Draws the scrim under a caller-built card, trapping focus and the keyboard.
pub(super) fn modal_with_card<F: 'static>(
    theme: Theme,
    card: Stateful<Div>,
    trap_id: &'static str,
    focus: &FocusHandle,
    cx: &mut Context<F>,
    on_key: KeyHandler<F>,
) -> AnyElement {
    let colors = theme.colors;
    let trapped = card.focus_trap(trap_id, focus);
    div()
        .absolute()
        .inset_0()
        .occlude()
        .bg(hsla(colors.background, 1.0).opacity(OVERLAY_OPACITY))
        .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            on_key(this, event, window, cx);
        }))
        .child(
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(trapped),
        )
        .into_any_element()
}

/// Draws the scrim and the centred card, trapping focus and the keyboard.
pub(super) fn modal(
    theme: Theme,
    parts: ModalParts<'_>,
    cx: &mut Context<CommandLibraryView>,
    on_key: KeyHandler<CommandLibraryView>,
) -> AnyElement {
    let trap_id = parts.trap_id;
    let focus = parts.focus;
    let spec = CardSpec {
        id: parts.id,
        title: parts.title,
        description: parts.description.unwrap_or_default(),
        destructive: false,
        body: Some(parts.body),
        footer: parts.footer,
        close_label: "Close".to_owned(),
        width: parts.width,
        max_height: parts.max_height,
    };
    let card = modal_card(theme, spec, cx, true, dismiss_topmost);
    let trapped = card.focus_trap(trap_id, focus);
    modal_overlay(
        theme,
        trapped.into_any_element(),
        cx,
        on_key,
        true,
        dismiss_topmost,
    )
}

/// Draws a borderless confirmation dialog with no extra body chrome when it
/// has nothing to show between the header and footer.
pub(super) fn confirm_modal(
    theme: Theme,
    parts: ConfirmModal<'_>,
    cx: &mut Context<CommandLibraryView>,
    on_key: KeyHandler<CommandLibraryView>,
    on_close: fn(&mut CommandLibraryView, &mut Window, &mut Context<CommandLibraryView>),
) -> AnyElement {
    let trap_id = parts.trap_id;
    let focus = parts.focus;
    let spec = CardSpec {
        id: parts.id,
        title: parts.title,
        description: parts.description,
        destructive: parts.destructive,
        body: parts.body,
        footer: parts.footer,
        close_label: parts.close_label,
        width: CONFIRM_WIDTH,
        max_height: CONFIRM_MAX_HEIGHT,
    };
    let card = modal_card(theme, spec, cx, true, on_close);
    let trapped = card.focus_trap(trap_id, focus);
    modal_overlay(
        theme,
        trapped.into_any_element(),
        cx,
        on_key,
        true,
        on_close,
    )
}

/// Closes the topmost nested dialog and returns focus to the search field.
fn dismiss_topmost(
    view: &mut CommandLibraryView,
    window: &mut Window,
    cx: &mut Context<CommandLibraryView>,
) {
    if view.editor.as_ref().is_some_and(|editor| editor.saving) {
        return;
    }
    let closed = view.confirm.take().is_some()
        || view.variables.take().is_some()
        || view.editor.take().is_some()
        || view.tag_manager.take().is_some();
    if closed {
        view.focus_search(window, cx);
        cx.notify();
    }
}

fn modal_card(
    theme: Theme,
    spec: CardSpec,
    cx: &mut Context<CommandLibraryView>,
    can_close: bool,
    on_close: impl Fn(&mut CommandLibraryView, &mut Window, &mut Context<CommandLibraryView>) + 'static,
) -> Stateful<Div> {
    let colors = theme.colors;
    let id = spec.id;
    let body_id = format!("{id}-body");
    let close_id = format!("{id}-close");
    let mut card = div()
        .id(id)
        .debug_selector(move || id.to_string())
        .relative()
        .w(px(spec.width))
        .max_h(px(spec.max_height))
        .p(px(CARD_PADDING))
        .flex()
        .flex_col()
        .gap(px(CARD_GAP))
        .rounded(px(8.0))
        .border(px(1.0))
        .border_color(hsla(colors.border, 1.0))
        .bg(hsla(colors.background, 1.0))
        .text_color(hsla(colors.foreground, 1.0))
        .shadow(shadow_lg())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(dialog_header(
            theme,
            spec.title,
            spec.description,
            spec.destructive,
        ));
    if let Some(body) = spec.body {
        let viewport = div()
            .id(body_id)
            .min_h(px(0.0))
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(body);
        card = card.child(ScrollContainer::with_vertical_scrollbar(
            format!("{id}-body-scroll"),
            viewport,
        ));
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
    cx: &mut Context<CommandLibraryView>,
    on_key: KeyHandler<CommandLibraryView>,
    can_close: bool,
    on_close: impl Fn(&mut CommandLibraryView, &mut Window, &mut Context<CommandLibraryView>) + 'static,
) -> AnyElement {
    let colors = theme.colors;
    div()
        .absolute()
        .inset_0()
        .occlude()
        .bg(hsla(colors.background, 1.0).opacity(OVERLAY_OPACITY))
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
        .child(
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(card),
        )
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
        .font_weight(gpui_kit::FontWeight(600.0));
    if destructive {
        title_row = title_row.child(icon(TRIANGLE_ALERT, hsla(colors.destructive, 1.0), 16.0));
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
    cx: &mut Context<CommandLibraryView>,
    can_close: bool,
    on_close: impl Fn(&mut CommandLibraryView, &mut Window, &mut Context<CommandLibraryView>) + 'static,
) -> Stateful<Div> {
    let colors = theme.colors;
    let hover = hsla(colors.accent, 0.7);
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
        .child(icon(X, icon_color, 16.0))
}

/// A form field's caption above its control.
pub(super) fn caption(theme: Theme, text: String) -> Div {
    div()
        .text_size(px(12.0))
        .line_height(px(18.0))
        .font_weight(gpui_kit::FontWeight(500.0))
        .text_color(hsla(theme.colors.foreground, 1.0))
        .child(text)
}

/// A validation message under the field it belongs to.
pub(super) fn field_error(theme: Theme, text: String) -> Div {
    div()
        .text_size(px(11.0))
        .line_height(px(16.0))
        .text_color(hsla(theme.colors.destructive, 1.0))
        .child(text)
}

/// A muted hint under a field.
pub(super) fn hint(theme: Theme, text: String) -> Div {
    div()
        .text_size(px(11.0))
        .line_height(px(16.0))
        .text_color(hsla(theme.colors.muted_foreground, 1.0))
        .child(text)
}

/// A single-line field over a caller-created input state.
pub(super) fn text_field(
    state: &Entity<gpui_kit::component::input::InputState>,
    theme: Theme,
    height: f32,
) -> Div {
    div().w_full().child(input(
        state,
        InputOptions {
            theme: Some(theme),
            height,
            ..InputOptions::default()
        },
    ))
}

/// A multi-line field over a caller-created textarea state.
pub(super) fn textarea_field(state: &Entity<TextareaState>, theme: Theme, height: f32) -> Div {
    let colors = theme.colors;
    div()
        .h(px(height))
        .w_full()
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.input, 1.0))
        .bg(hsla(
            colors.input,
            if theme.uses_dark_variant() { 0.3 } else { 0.0 },
        ))
        .child(
            Textarea::new(state)
                .appearance(false)
                .bordered(false)
                .size_full()
                .p(px(8.0))
                .text_size(px(12.0))
                .text_color(hsla(colors.foreground, 1.0)),
        )
}
