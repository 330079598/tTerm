//! Compact controls shared by the MCP grant tree and batch selection bar:
//! single-instance level popover menu, tri-state checkboxes, switches and pills.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, FontWeight, MouseButton, Role, Stateful, deferred, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_core::mcp::McpAccessLevel;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::icons::{CHECK, CHEVRON_DOWN, CHEVRON_RIGHT, icon};
use tterm_ui::components::surface::shadow_xs;
use tterm_ui::components::switch::{SwitchState, switch};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::super::HOST_SELECT_PREFIX;
use super::super::McpSetting;
use super::super::grants_state::{GrantLevelMenuTarget, GroupCheckState};
use super::super::view::level_key;

/// Callback run when the user picks an option from an access-level menu.
pub(super) type LevelPickHandler = Box<dyn Fn(&mut McpSetting, &mut Context<McpSetting>) + 'static>;

/// One clickable option inside an access-level popover menu.
pub(super) struct LevelMenuOption {
    pub(super) id: String,
    pub(super) label: String,
    pub(super) selected: bool,
    pub(super) on_pick: LevelPickHandler,
}

/// The trigger and menu items for one access-level dropdown.
pub(super) struct LevelDropdownSpec {
    pub(super) trigger_id: String,
    pub(super) label: String,
    pub(super) emphasized: bool,
    pub(super) disabled: bool,
    pub(super) target: GrantLevelMenuTarget,
    pub(super) options: Vec<LevelMenuOption>,
}

/// A compact 28px dropdown trigger and its single-instance deferred menu.
pub(super) fn level_dropdown(
    page: &McpSetting,
    spec: LevelDropdownSpec,
    cx: &mut Context<McpSetting>,
) -> Div {
    let theme = page.theme;
    let colors = theme.colors;
    let is_open = page.state.grants_ui.open_level_menu.as_ref() == Some(&spec.target);
    let trigger_id = spec.trigger_id;
    let selector = trigger_id.clone();
    let label = spec.label;
    let aria_label = label.clone();
    let target = spec.target;
    let disabled = spec.disabled;
    let mut trigger = div()
        .id(trigger_id)
        .debug_selector(move || selector.clone())
        .role(Role::Button)
        .aria_label(aria_label)
        .aria_expanded(is_open)
        .h(px(28.0))
        .px(px(8.0))
        .flex()
        .items_center()
        .gap(px(6.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(
            if spec.emphasized || is_open {
                colors.ring
            } else {
                colors.border
            },
            1.0,
        ))
        .when(spec.emphasized, |el| el.bg(hsla(colors.primary, 0.1)))
        .when(!spec.emphasized, |el| el.bg(hsla(colors.background, 1.0)))
        .when(disabled, |el| el.opacity(0.5))
        .when(!disabled, |el| {
            el.cursor_pointer()
                .hover(|style| style.bg(hsla(colors.muted, 0.45)))
        })
        .text_size(px(12.0))
        .line_height(px(16.0))
        .font_weight(FontWeight(if spec.emphasized { 500.0 } else { 400.0 }))
        .text_color(hsla(
            if spec.emphasized {
                colors.foreground
            } else {
                colors.muted_foreground
            },
            1.0,
        ))
        .child(div().whitespace_nowrap().child(label))
        .action_icon_if(
            !disabled,
            CHEVRON_DOWN,
            hsla(colors.muted_foreground, 1.0),
            12.0,
        );
    if !disabled {
        trigger = trigger.on_click(cx.listener(move |this, _, _, cx| {
            this.state.grants_ui.toggle_level_menu(target.clone());
            cx.notify();
        }));
    }
    let mut wrapper = div()
        .relative()
        .flex_none()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(trigger);
    if is_open {
        wrapper =
            wrapper.child(deferred(level_menu_panel(theme, spec.options, cx)).with_priority(1));
    }
    wrapper
}

fn level_menu_panel(
    theme: Theme,
    options: Vec<LevelMenuOption>,
    cx: &mut Context<McpSetting>,
) -> Div {
    let colors = theme.colors;
    let mut menu = div()
        .absolute()
        .right_0()
        .top(px(32.0))
        .w(px(200.0))
        .p(px(4.0))
        .flex()
        .flex_col()
        .gap(px(2.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.border, 1.0))
        .bg(hsla(colors.background, 1.0))
        .text_color(hsla(colors.foreground, 1.0))
        .shadow(vec![shadow_xs(1.0)])
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
    for option in options {
        let id = option.id;
        let selector = id.clone();
        let label = option.label;
        let aria = label.clone();
        let selected = option.selected;
        let on_pick = option.on_pick;
        let item = div()
            .id(id)
            .debug_selector(move || selector.clone())
            .role(Role::Button)
            .aria_label(aria)
            .aria_selected(selected)
            .px(px(8.0))
            .py(px(6.0))
            .rounded(px(4.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .text_size(px(12.0))
            .line_height(px(16.0))
            .cursor_pointer()
            .when(selected, |el| {
                el.bg(hsla(colors.primary, 0.12))
                    .font_weight(FontWeight(500.0))
            })
            .hover(|style| style.bg(hsla(colors.muted, 0.6)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.state.grants_ui.close_level_menu();
                on_pick(this, cx);
            }))
            .child(div().min_w_0().flex_1().truncate().child(label))
            .when(selected, |el| {
                el.child(icon(CHECK, hsla(colors.primary, 1.0), 12.0))
            });
        menu = menu.child(item);
    }
    menu
}

/// A 24px chevron toggle button for expanding or collapsing one group card.
pub(super) fn collapse_button(
    page: &McpSetting,
    id: String,
    name: &str,
    collapsed: bool,
    key: String,
    cx: &mut Context<McpSetting>,
) -> Stateful<Div> {
    let colors = page.theme.colors;
    let selector = id.clone();
    let label_key = if collapsed {
        keys::PROFILES_EXPAND_GROUP
    } else {
        keys::PROFILES_COLLAPSE_GROUP
    };
    let aria_label = page.translated(
        cx,
        TranslationRequest::new(label_key).arguments(&[("group", ArgumentValue::Text(name))]),
    );
    div()
        .id(id)
        .debug_selector(move || selector.clone())
        .role(Role::Button)
        .aria_label(aria_label)
        .aria_expanded(!collapsed)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(24.0))
        .rounded(px(4.0))
        .cursor_pointer()
        .hover(|style| style.bg(hsla(colors.muted, 0.5)))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.state.grants_ui.toggle_collapsed(&key);
            cx.notify();
        }))
        .action_icon(
            if collapsed {
                CHEVRON_RIGHT
            } else {
                CHEVRON_DOWN
            },
            hsla(colors.muted_foreground, 1.0),
            14.0,
        )
}

/// A 14px tri-state checkbox controlling all visible hosts in one group.
pub(super) fn tri_state_checkbox(
    page: &McpSetting,
    id: String,
    aria_label: String,
    state: GroupCheckState,
    host_ids: Vec<String>,
    cx: &mut Context<McpSetting>,
) -> Stateful<Div> {
    let colors = page.theme.colors;
    let selector = id.clone();
    let disabled = host_ids.is_empty();
    let filled = matches!(state, GroupCheckState::Checked | GroupCheckState::Partial);
    let mut box_el = div()
        .id(id)
        .debug_selector(move || selector.clone())
        .role(Role::CheckBox)
        .aria_label(aria_label)
        .aria_selected(state == GroupCheckState::Checked)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(14.0))
        .rounded(px(3.0))
        .border(px(1.0))
        .border_color(hsla(
            if filled { colors.primary } else { colors.input },
            1.0,
        ))
        .bg(hsla(colors.primary, if filled { 1.0 } else { 0.0 }))
        .when(disabled, |el| el.opacity(0.4))
        .when(!disabled, |el| el.cursor_pointer());
    if !disabled {
        box_el = box_el.on_click(cx.listener(move |this, _, _, cx| {
            this.state.grants_ui.toggle_group_selected(&host_ids);
            cx.notify();
        }));
    }
    match state {
        GroupCheckState::Checked => {
            box_el.child(icon(CHECK, hsla(colors.primary_foreground, 1.0), 10.0))
        }
        GroupCheckState::Partial => box_el.child(
            div()
                .w(px(8.0))
                .h(px(1.5))
                .rounded(px(1.0))
                .bg(hsla(colors.primary_foreground, 1.0)),
        ),
        GroupCheckState::Unchecked => box_el,
    }
}

/// A 14px checkbox selecting or unselecting a single host row.
pub(super) fn host_checkbox(
    page: &McpSetting,
    host_id: &str,
    aria_label: String,
    selected: bool,
    cx: &mut Context<McpSetting>,
) -> Stateful<Div> {
    let colors = page.theme.colors;
    let id = format!("{HOST_SELECT_PREFIX}{host_id}");
    let selector = id.clone();
    let toggle_id = host_id.to_string();
    let mut box_el = div()
        .id(id)
        .debug_selector(move || selector.clone())
        .role(Role::CheckBox)
        .aria_label(aria_label)
        .aria_selected(selected)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(14.0))
        .rounded(px(3.0))
        .border(px(1.0))
        .border_color(hsla(
            if selected {
                colors.primary
            } else {
                colors.input
            },
            1.0,
        ))
        .bg(hsla(colors.primary, if selected { 1.0 } else { 0.0 }))
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, _, cx| {
            this.state.grants_ui.toggle_host_selected(&toggle_id);
            cx.notify();
        }));
    if selected {
        box_el = box_el.child(icon(CHECK, hsla(colors.primary_foreground, 1.0), 10.0));
    }
    box_el
}

/// A compact labeled switch used inline on group headers and host rows.
pub(super) fn compact_switch(
    page: &McpSetting,
    switch_id: String,
    label: String,
    checked: bool,
    disabled: bool,
    on_toggle: impl Fn(&mut McpSetting, bool, &mut Context<McpSetting>) + 'static,
    cx: &mut Context<McpSetting>,
) -> Div {
    let theme = page.theme;
    let colors = theme.colors;
    let entity = cx.entity().downgrade();
    let selector = switch_id.clone();
    let control = switch(
        switch_id,
        SwitchState {
            checked,
            disabled,
            ..SwitchState::default()
        },
        theme,
        move |next, _, _, app| {
            let _ = entity.update(app, |this, cx| on_toggle(this, next, cx));
        },
    )
    .debug_selector(move || selector.clone())
    .flex_shrink_0()
    .accessibility_label(label.clone());
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.0))
        .child(control)
        .child(
            div()
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(hsla(
                    if disabled {
                        colors.muted_foreground
                    } else {
                        colors.foreground
                    },
                    1.0,
                ))
                .child(label),
        )
}

/// Formats the "Inherit (<level>)" label for a level dropdown.
pub(super) fn inherit_option_label(
    page: &McpSetting,
    inherited_level: McpAccessLevel,
    cx: &Context<McpSetting>,
) -> String {
    let level_text = page.text(cx, level_key(inherited_level));
    page.translated(
        cx,
        TranslationRequest::new(keys::mcp::GRANTS_INHERIT_OPTION)
            .arguments(&[("level", ArgumentValue::Text(level_text.as_str()))]),
    )
}

/// A compact pill explaining when a ceiling or guard caps the effective level.
pub(super) fn capped_pill(
    page: &McpSetting,
    effective: McpAccessLevel,
    cx: &Context<McpSetting>,
) -> Div {
    let level_text = page.text(cx, level_key(effective));
    let text = page.translated(
        cx,
        TranslationRequest::new(keys::mcp::GRANTS_CAPPED_BADGE)
            .arguments(&[("level", ArgumentValue::Text(level_text.as_str()))]),
    );
    subtle_pill(page.theme, text, true)
}

/// A compact rounded status pill used on group headers and host rows.
pub(super) fn subtle_pill(theme: Theme, text: String, emphasised: bool) -> Div {
    let colors = theme.colors;
    div()
        .flex_none()
        .px(px(6.0))
        .py(px(1.0))
        .rounded_full()
        .border(px(1.0))
        .border_color(hsla(
            if emphasised {
                colors.ring
            } else {
                colors.border
            },
            0.9,
        ))
        .when(emphasised, |el| el.bg(hsla(colors.primary, 0.08)))
        .text_size(px(11.0))
        .line_height(px(15.0))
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
