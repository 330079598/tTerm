//! The bar above the groups tree: a new top-level group, the search and the
//! zone that moves a dragged group to the top.

use gpui_kit::component::Size;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, ClickEvent, Context, Div, Role, Stateful, div, px};
use tterm_core::i18n::keys;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{CHECK_CHECK, PLUS, icon};
use tterm_ui::components::input::{InputClearButton, InputOptions, input_with_clear};
use tterm_ui::components::search_input::{SearchClearButton, SearchInputOptions, search_input};
use tterm_ui::tokens::gpui::hsla;

use super::{
    ADD_GROUP_ID, NEW_GROUP_CLEAR_ID, NEW_GROUP_INPUT_ID, ProfileGroupsDrag,
    ProfileGroupsDropTarget, ProfileGroupsSetting, ROOT_DROP_ID, SEARCH_CLEAR_ID, SEARCH_FIELD_ID,
    SELECT_MATCHES_ID,
};

const CONTROL_HEIGHT: f32 = 32.0;

pub(super) fn toolbar(
    page: &ProfileGroupsSetting,
    dragging: Option<&ProfileGroupsDrag>,
    cx: &mut Context<ProfileGroupsSetting>,
) -> AnyElement {
    let theme = page.theme;
    let colors = theme.colors;
    let root_visible = dragging
        .and_then(ProfileGroupsDrag::group_id)
        .and_then(|id| page.state.tree().nodes.get(id).map(|node| node.depth))
        .is_some_and(|depth| depth > 0);
    let alpha = page.theme.card_alpha();
    let bar = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .p(px(16.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.border, if alpha < 1.0 { 0.55 } else { 1.0 }))
        .bg(hsla(colors.card, alpha))
        .text_color(hsla(colors.card_foreground, 1.0))
        .child(add_group_field(page, cx))
        .child(search_row(page, cx));
    div()
        .relative()
        .child(bar)
        .when(root_visible, |this| this.child(root_drop_zone(page, cx)))
        .into_any_element()
}

/// The new top-level group's name field and its Add button.
fn add_group_field(page: &ProfileGroupsSetting, cx: &mut Context<ProfileGroupsSetting>) -> Div {
    let theme = page.theme;
    let busy = page.state.group_busy;
    let empty = page
        .new_group_input
        .as_ref()
        .is_none_or(|field| field.read(cx).value().trim().is_empty());
    let add_label = page.text(cx, keys::profile_groups::ADD_BUTTON);
    let state = ButtonState {
        disabled: busy || empty,
        ..ButtonState::default()
    };
    let mut field = div().min_w(px(0.0)).flex_1();
    if let Some(input_state) = &page.new_group_input {
        let filled = !input_state.read(cx).value().is_empty();
        let clear = filled.then(|| InputClearButton {
            id: NEW_GROUP_CLEAR_ID,
            aria_label: page.text(cx, keys::TAB_CLEAR),
            on_click: Box::new(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.clear_new_group(window, cx);
            })),
        });
        field = field.child(input_with_clear(
            input_state,
            InputOptions {
                disabled: busy,
                size: Size::Small,
                theme: Some(theme),
                height: CONTROL_HEIGHT,
                ..InputOptions::default()
            },
            clear,
        ));
    }
    let field = field
        .id(NEW_GROUP_INPUT_ID)
        .debug_selector(|| NEW_GROUP_INPUT_ID.to_string())
        .capture_key_down(
            cx.listener(|this, event: &gpui_kit::KeyDownEvent, window, cx| {
                if event.keystroke.key == "enter" && !event.prefer_character_input {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.commit_new_group(window, cx);
                }
            }),
        );
    div()
        .flex()
        .flex_1()
        .min_w(px(240.0))
        .items_center()
        .gap(px(8.0))
        .child(field)
        .child(add_button(page, add_label, state, cx))
}

fn add_button(
    page: &ProfileGroupsSetting,
    label: String,
    state: ButtonState,
    cx: &mut Context<ProfileGroupsSetting>,
) -> Stateful<Div> {
    let disabled = state.disabled;
    let aria = label.clone();
    let mut view = button(
        ADD_GROUP_ID,
        "",
        Variant::Default,
        ButtonSize::Sm,
        state,
        page.theme,
    )
    .debug_selector(|| ADD_GROUP_ID.to_string())
    .role(Role::Button)
    .aria_label(aria)
    .child(
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(icon(
                PLUS,
                hsla(page.theme.colors.primary_foreground, 1.0),
                14.0,
            ))
            .child(label),
    );
    if !disabled {
        view = view.on_click(cx.listener(|this, _, window, cx| {
            this.commit_new_group(window, cx);
        }));
    }
    view
}

/// The search field and the button that ticks every match it found.
fn search_row(page: &ProfileGroupsSetting, cx: &mut Context<ProfileGroupsSetting>) -> Div {
    let theme = page.theme;
    let label = page.text(cx, keys::profile_groups::SEARCH);
    let mut field = div().min_w(px(0.0)).flex_1();
    if let Some(input_state) = &page.search_input {
        let clear = (!input_state.read(cx).value().is_empty()).then(|| SearchClearButton {
            id: SEARCH_CLEAR_ID,
            aria_label: page.text(cx, keys::TAB_CLEAR),
            on_click: Box::new(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.clear_search(window, cx);
            })),
        });
        field = field.child(search_input(
            input_state,
            SearchInputOptions {
                height: CONTROL_HEIGHT,
                ..SearchInputOptions::new(theme)
            },
            clear,
        ));
    }
    let field = field
        .id(SEARCH_FIELD_ID)
        .debug_selector(|| SEARCH_FIELD_ID.to_string())
        .role(Role::ComboBox)
        .aria_label(label);
    let mut row = div()
        .flex()
        .flex_1()
        .min_w(px(240.0))
        .items_center()
        .gap(px(8.0))
        .child(field);
    if page.state.is_filtering() {
        row = row.child(select_matches_button(page, cx));
    }
    row
}

fn select_matches_button(
    page: &ProfileGroupsSetting,
    cx: &mut Context<ProfileGroupsSetting>,
) -> Stateful<Div> {
    let label = page.text(cx, keys::profile_groups::SELECT_MATCHES);
    let disabled = page.state.unselected_match_ids().is_empty();
    let state = ButtonState {
        disabled,
        ..ButtonState::default()
    };
    let aria = label.clone();
    let mut view = button(
        SELECT_MATCHES_ID,
        "",
        Variant::Outline,
        ButtonSize::Sm,
        state,
        page.theme,
    )
    .debug_selector(|| SELECT_MATCHES_ID.to_string())
    .role(Role::Button)
    .aria_label(aria)
    .child(
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(icon(
                CHECK_CHECK,
                hsla(page.theme.colors.foreground, 1.0),
                14.0,
            ))
            .child(label),
    );
    if !disabled {
        view = view.on_click(cx.listener(|this, _, _, cx| {
            let ids = this.state.unselected_match_ids();
            this.select_profiles(&ids, cx);
        }));
    }
    view
}

/// The overlay that moves a dragged nested group to the top.
fn root_drop_zone(
    page: &ProfileGroupsSetting,
    cx: &mut Context<ProfileGroupsSetting>,
) -> Stateful<Div> {
    let theme = page.theme;
    let label = page.text(cx, keys::profile_groups::DROP_TO_TOP);
    div()
        .id(ROOT_DROP_ID)
        .debug_selector(|| ROOT_DROP_ID.to_string())
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(theme.colors.ring, 0.7))
        .bg(hsla(theme.colors.card, theme.card_alpha()))
        .text_size(px(12.0))
        .line_height(px(16.0))
        .text_color(hsla(theme.colors.muted_foreground, 1.0))
        .child(label)
        .on_drop(cx.listener(|this, drag: &ProfileGroupsDrag, window, cx| {
            this.drop_on(drag, ProfileGroupsDropTarget::Root, window, cx);
        }))
}
