//! The card, field, badge and button pieces every security card shares.
//!
//! Keeping them here means the nine cards and the four dialogs draw the same
//! borders, labels and disabled states, and a selector added once serves both
//! the view and the window tests.

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, Entity, FontWeight, Role, Stateful, Toggled, Window,
    div, px,
};
use tterm_core::i18n::keys;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::components::password_input::{PasswordOptions, password_input};
use tterm_ui::components::search_input::{SearchClearButton, SearchInputOptions, search_input};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::SecuritySetting;

/// The icon size inside a compact row button.
const ICON_SIZE: f32 = 14.0;

/// A section card with the shared border and padding.
pub(crate) fn card(theme: Theme) -> Div {
    let colors = theme.colors;
    let alpha = theme.card_alpha();
    div()
        .p(px(14.0))
        .rounded(px(8.0))
        .border(px(1.0))
        .border_color(hsla(colors.border, if alpha < 1.0 { 0.55 } else { 1.0 }))
        .bg(hsla(colors.card, alpha))
        .text_color(hsla(colors.card_foreground, 1.0))
}

/// A card's title above its one-line explanation.
pub(crate) fn card_heading(theme: Theme, title: String, description: String) -> Div {
    let colors = theme.colors;
    div()
        .flex()
        .flex_col()
        .min_w(px(0.0))
        .gap(px(3.0))
        .child(
            div()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .font_weight(FontWeight(600.0))
                .child(title),
        )
        .child(
            div()
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(description),
        )
}

/// A field label above its control.
pub(crate) fn label(theme: Theme, text: String) -> Div {
    let colors = theme.colors;
    div()
        .mb(px(5.0))
        .text_size(px(11.0))
        .line_height(px(16.0))
        .font_weight(FontWeight(500.0))
        .text_color(hsla(colors.muted_foreground, 1.0))
        .child(text)
}

/// A muted explanatory line under a control.
pub(crate) fn hint(theme: Theme, text: String) -> Div {
    let colors = theme.colors;
    div()
        .text_size(px(11.0))
        .line_height(px(16.0))
        .text_color(hsla(colors.muted_foreground, 1.0))
        .child(text)
}

/// One labelled field; the control inside carries its own selector.
pub(crate) fn field(theme: Theme, label_text: String, control: AnyElement) -> Div {
    div()
        .flex()
        .flex_col()
        .child(label(theme, label_text))
        .child(control)
}

/// A plain text field over `state`.
pub(crate) fn text_input(
    theme: Theme,
    id: &'static str,
    state: &Entity<InputState>,
    disabled: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .w_full()
        .child(input(
            state,
            InputOptions {
                theme: Some(theme),
                disabled,
                ..InputOptions::default()
            },
        ))
}

/// A compact search field matching the height of the action buttons beside it.
pub(crate) fn search_field(
    page: &SecuritySetting,
    id: &'static str,
    clear_id: &'static str,
    state: &Entity<InputState>,
    cx: &mut Context<SecuritySetting>,
) -> Stateful<Div> {
    let theme = page.theme;
    let clear = (!state.read(cx).value().is_empty()).then(|| {
        let field = state.clone();
        SearchClearButton {
            id: clear_id,
            aria_label: page.text(cx, keys::TAB_CLEAR),
            on_click: Box::new(cx.listener(move |this, _: &ClickEvent, window, cx| {
                field.update(cx, |state, cx| {
                    state.set_value("", window, cx);
                    state.focus(window, cx);
                });
                this.sync_search_queries(cx);
                cx.notify();
            })),
        }
    });
    let field_id = format!("{id}-field");
    div()
        .id(field_id.clone())
        .debug_selector(move || field_id.clone())
        .w_full()
        .child(search_input(
            state,
            SearchInputOptions {
                theme,
                height: 32.0,
                input_id: Some(id),
                ..SearchInputOptions::new(theme)
            },
            clear,
        ))
}

/// A masked password field with the reveal toggle, over `state`.
pub(crate) fn password_field(
    theme: Theme,
    id: &'static str,
    state: &Entity<InputState>,
    disabled: bool,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .w_full()
        .child(password_input(
            format!("{id}-reveal"),
            state,
            PasswordOptions {
                theme: Some(theme),
                disabled,
                ..PasswordOptions::default()
            },
            window,
            cx,
        ))
}

/// A bordered destructive message for an operation that failed.
pub(crate) fn alert(theme: Theme, id: &'static str, text: &str) -> Stateful<Div> {
    let colors = theme.colors;
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .p(px(10.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.destructive, 0.4))
        .bg(hsla(colors.destructive, 0.1))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(hsla(colors.destructive, 1.0))
        .child(text.to_string())
}

/// A compact badge beside a name or at a card's top right.
pub(crate) fn badge(theme: Theme, id: String, text: String, emphasised: bool) -> Stateful<Div> {
    let colors = theme.colors;
    let selector = id.clone();
    div()
        .id(id)
        .debug_selector(move || selector.clone())
        .px(px(6.0))
        .py(px(1.0))
        .rounded(px(4.0))
        .border(px(1.0))
        .border_color(hsla(
            if emphasised {
                colors.ring
            } else {
                colors.border
            },
            1.0,
        ))
        .when(emphasised, |badge| badge.bg(hsla(colors.primary, 0.1)))
        .text_size(px(10.0))
        .line_height(px(14.0))
        .text_color(hsla(
            if emphasised {
                colors.foreground
            } else {
                colors.muted_foreground
            },
            1.0,
        ))
        .child(text)
}

/// The state a row checkbox draws and exposes to the accessibility tree.
pub(crate) struct CheckboxProps {
    pub(crate) id: String,
    pub(crate) checked: bool,
    pub(crate) disabled: bool,
    pub(crate) label: String,
}

/// A square checkbox that ignores clicks while its row cannot change.
pub(crate) fn checkbox(
    theme: Theme,
    props: CheckboxProps,
    cx: &mut Context<SecuritySetting>,
    on_click: impl Fn(&mut SecuritySetting, &mut gpui_kit::Window, &mut Context<SecuritySetting>)
    + 'static,
) -> impl IntoElement {
    let colors = theme.colors;
    let CheckboxProps {
        id,
        checked,
        disabled,
        label,
    } = props;
    let selector = id.clone();
    let element = div()
        .id(id)
        .debug_selector(move || selector.clone())
        .flex_shrink_0()
        .mt(px(2.0))
        .size(px(14.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(3.0))
        .border(px(1.0))
        .border_color(hsla(
            if checked {
                colors.primary
            } else {
                colors.input
            },
            1.0,
        ))
        .when(checked, |box_view| {
            box_view.bg(hsla(colors.primary, 1.0)).child(
                div()
                    .text_size(px(10.0))
                    .text_color(hsla(colors.primary_foreground, 1.0))
                    .child("✓"),
            )
        })
        .role(Role::CheckBox)
        .aria_toggled(if checked {
            Toggled::True
        } else {
            Toggled::False
        })
        .aria_label(label);
    if disabled {
        return element.opacity(0.5).test_support();
    }
    element
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)))
        .test_support()
}

/// A small button that only registers its click while it is enabled.
pub(crate) fn action_button(
    theme: Theme,
    id: String,
    label_text: String,
    variant: Variant,
    disabled: bool,
    cx: &mut Context<SecuritySetting>,
    on_click: impl Fn(&mut SecuritySetting, &mut Window, &mut Context<SecuritySetting>) + 'static,
) -> impl IntoElement {
    let selector = id.clone();
    let button = button(
        id,
        label_text.clone(),
        variant,
        ButtonSize::Sm,
        ButtonState {
            disabled,
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(move || selector.clone())
    .role(Role::Button)
    .aria_label(label_text);
    if disabled {
        return button.test_support();
    }
    button
        .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)))
        .test_support()
}

/// A compact icon button that only registers its click while it is enabled.
pub(crate) fn icon_button(
    theme: Theme,
    id: String,
    icon_bytes: &'static [u8],
    label_text: String,
    disabled: bool,
    cx: &mut Context<SecuritySetting>,
    on_click: impl Fn(&mut SecuritySetting, &mut Window, &mut Context<SecuritySetting>) + 'static,
) -> Stateful<Div> {
    let selector = id.clone();
    let button = button(
        id,
        "",
        Variant::Ghost,
        ButtonSize::IconSm,
        ButtonState {
            disabled,
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(move || selector.clone())
    .role(Role::Button)
    .aria_label(label_text)
    .action_icon_if(
        !disabled,
        icon_bytes,
        hsla(theme.colors.foreground, 1.0),
        ICON_SIZE,
    );
    if disabled {
        return button;
    }
    button.on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)))
}
