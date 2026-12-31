//! The group cards and the nested tree they form.

use std::collections::HashSet;

use gpui_kit::component::Size;
use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Entity, FontWeight, Role, Stateful, Window, div, px};
use tterm_core::connections::profile_groups::{GroupNode, GroupTree};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{
    CHECK, CHEVRON_DOWN, CHEVRON_RIGHT, FOLDER_PLUS, FOLDER_TREE, GRIP_VERTICAL, PENCIL, TRASH_2,
    X, icon,
};
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::drag::{DragPreview, ProfileGroupsDrag, ProfileGroupsDropTarget};
use super::row::profile_row;
use super::state::UNGROUPED_KEY;
use super::{
    ProfileGroupsSetting, group_add_subgroup_id, group_card_id, group_delete_id,
    group_drop_hint_id, group_rename_cancel_id, group_rename_id, group_rename_input_id,
    group_rename_save_id, group_subgroup_add_id, group_subgroup_input_id, group_toggle_id,
};

/// What every card in the tree reads besides the page itself.
pub(super) struct TreeView<'a> {
    pub(super) collapsed: &'a HashSet<String>,
    pub(super) dragging: Option<&'a ProfileGroupsDrag>,
    /// The groups under a dragged group, which take no drops.
    pub(super) blocked: &'a HashSet<String>,
    pub(super) theme: Theme,
}

/// Every group as a tree of cards, then the profiles in no group.
pub(super) fn tree(
    page: &ProfileGroupsSetting,
    tree: &GroupTree,
    view: &TreeView<'_>,
    cx: &mut Context<ProfileGroupsSetting>,
) -> Div {
    let mut cards = div().flex().flex_col().gap(px(12.0));
    for node in &tree.roots {
        cards = cards.child(group_card(page, node, view, cx));
    }
    cards.child(ungrouped_card(page, tree, view, cx))
}

fn group_card(
    page: &ProfileGroupsSetting,
    node: &GroupNode,
    view: &TreeView<'_>,
    cx: &mut Context<ProfileGroupsSetting>,
) -> Stateful<Div> {
    let key = node.group.id.clone();
    let collapsed = view.collapsed.contains(&key);
    let drop_disabled = view.blocked.contains(&key);
    let dragging = view.dragging.and_then(ProfileGroupsDrag::group_id) == Some(key.as_str());
    let selector = group_card_id(&key);
    let mut card = card_shell(view.theme)
        .id(selector.clone())
        .debug_selector(move || selector.clone())
        .when(dragging, |card| card.opacity(0.6))
        .child(group_header(
            page,
            node,
            &key,
            collapsed,
            drop_disabled,
            view,
            cx,
        ));
    if !collapsed {
        card = card.child(group_body(page, node, &key, view, drop_disabled, cx));
    }
    card
}

fn card_shell(theme: Theme) -> Div {
    let colors = theme.colors;
    let alpha = theme.card_alpha();
    div()
        .flex()
        .flex_col()
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.border, if alpha < 1.0 { 0.55 } else { 0.7 }))
        .bg(hsla(colors.card, alpha))
        .text_color(hsla(colors.card_foreground, 1.0))
}

#[allow(clippy::too_many_arguments)]
fn group_header(
    page: &ProfileGroupsSetting,
    node: &GroupNode,
    key: &str,
    collapsed: bool,
    drop_disabled: bool,
    view: &TreeView<'_>,
    cx: &mut Context<ProfileGroupsSetting>,
) -> Stateful<Div> {
    let theme = view.theme;
    let colors = theme.colors;
    let busy = page.state.group_busy;
    let renaming = page.state.rename_group.as_deref() == Some(key);
    let toggle_label = toggle_label(page, &node.group.name, collapsed, cx);
    let toggle = icon_button(
        group_toggle_id(key),
        toggle_label,
        if collapsed {
            CHEVRON_RIGHT
        } else {
            CHEVRON_DOWN
        },
        false,
        theme,
        cx,
        {
            let key = key.to_owned();
            move |this, _, cx| this.toggle_collapsed(&key, cx)
        },
    );
    let mut header = div()
        .id(format!("profile-group-header-{key}"))
        .flex()
        .items_center()
        .gap(px(8.0))
        .px(px(12.0))
        .py(px(10.0))
        .when(!collapsed, |header| {
            header
                .border_b(px(1.0))
                .border_color(hsla(colors.border, 0.7))
        })
        .child(toggle)
        .child(handle(page, node, key, view, cx))
        .child(if renaming {
            rename_actions(page, key, busy, cx).into_any_element()
        } else {
            group_actions(page, key, busy, cx).into_any_element()
        });
    if !drop_disabled {
        let target = ProfileGroupsDropTarget::Group(key.to_owned());
        header = header.on_drop(
            cx.listener(move |this, drag: &ProfileGroupsDrag, window, cx| {
                this.drop_on(drag, target.clone(), window, cx);
            }),
        );
    }
    header
}

fn toggle_label(
    page: &ProfileGroupsSetting,
    name: &str,
    collapsed: bool,
    cx: &Context<ProfileGroupsSetting>,
) -> String {
    let key = if collapsed {
        keys::PROFILES_EXPAND_GROUP
    } else {
        keys::PROFILES_COLLAPSE_GROUP
    };
    let arguments = [("group", ArgumentValue::Text(name))];
    page.translated(cx, TranslationRequest::new(key).arguments(&arguments))
}

/// The grip and the name, which start a group drag, or the rename field.
fn handle(
    page: &ProfileGroupsSetting,
    node: &GroupNode,
    key: &str,
    view: &TreeView<'_>,
    cx: &mut Context<ProfileGroupsSetting>,
) -> Stateful<Div> {
    let colors = view.theme.colors;
    let renaming = page.state.rename_group.as_deref() == Some(key);
    let grip = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(28.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.border, 1.0))
        .child(icon(
            GRIP_VERTICAL,
            hsla(colors.muted_foreground, 1.0),
            14.0,
        ));
    let mut handle = div()
        .id(format!("profile-group-handle-{key}"))
        .flex()
        .min_w(px(0.0))
        .flex_1()
        .items_center()
        .gap(px(8.0))
        .child(grip);
    if renaming {
        return handle.child(rename_field(page, key, page.state.group_busy, cx));
    }
    let count = page.translated(
        cx,
        TranslationRequest::new(keys::profile_groups::PROFILE_COUNT).count(node.total as f64),
    );
    handle = handle.child(
        div()
            .min_w(px(0.0))
            .flex()
            .items_baseline()
            .gap(px(8.0))
            .child(
                div()
                    .min_w(px(0.0))
                    .truncate()
                    .text_size(px(14.0))
                    .line_height(px(18.0))
                    .font_weight(FontWeight(600.0))
                    .child(node.group.name.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(count),
            ),
    );
    let entity = cx.entity();
    let theme = view.theme;
    let payload = ProfileGroupsDrag::Group {
        id: key.to_owned(),
        name: node.group.name.clone(),
    };
    handle.on_drag(payload, move |drag, _, _, cx| {
        let label = drag.label().to_owned();
        entity.update(cx, |this, cx| {
            this.state.dragging = Some(drag.clone());
            cx.notify();
        });
        cx.new(|_| DragPreview { label, theme })
    })
}

fn rename_field(
    page: &ProfileGroupsSetting,
    key: &str,
    disabled: bool,
    cx: &mut Context<ProfileGroupsSetting>,
) -> Stateful<Div> {
    let Some(field) = &page.rename_input else {
        return div().id(format!("profile-group-rename-missing-{key}"));
    };
    let selector = group_rename_input_id(key);
    div()
        .id(selector.clone())
        .debug_selector(move || selector.clone())
        .min_w(px(0.0))
        .flex_1()
        .child(name_input(field, page.theme, disabled, "rename"))
        .capture_key_down(
            cx.listener(|this, event: &gpui_kit::KeyDownEvent, window, cx| {
                if event.prefer_character_input {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "enter" => {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.commit_rename(window, cx);
                    }
                    "escape" => {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.cancel_rename(cx);
                    }
                    _ => {}
                }
            }),
        )
}

fn rename_actions(
    page: &ProfileGroupsSetting,
    key: &str,
    busy: bool,
    cx: &mut Context<ProfileGroupsSetting>,
) -> Div {
    let save = page.text(cx, keys::COMMON_SAVE);
    let cancel = page.text(cx, keys::COMMON_CANCEL);
    let blank = page
        .rename_input
        .as_ref()
        .is_none_or(|field| field.read(cx).value().trim().is_empty());
    let save_id = group_rename_save_id(key);
    let cancel_id = group_rename_cancel_id(key);
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.0))
        .child(icon_button(
            save_id,
            save,
            CHECK,
            busy || blank,
            page.theme,
            cx,
            |this, window, cx| {
                this.commit_rename(window, cx);
            },
        ))
        .child(icon_button(
            cancel_id,
            cancel,
            X,
            busy,
            page.theme,
            cx,
            |this, _, cx| this.cancel_rename(cx),
        ))
}

/// The group's own actions, which the ungrouped card does not have.
fn group_actions(
    page: &ProfileGroupsSetting,
    key: &str,
    busy: bool,
    cx: &mut Context<ProfileGroupsSetting>,
) -> Div {
    let add = page.text(cx, keys::profile_groups::ADD_SUBGROUP);
    let rename = page.text(cx, keys::profile_groups::RENAME);
    let delete = page.text(cx, keys::profile_groups::DELETE);
    let add_id = group_add_subgroup_id(key);
    let rename_id = group_rename_id(key);
    let delete_id = group_delete_id(key);
    let add_key = key.to_owned();
    let rename_key = key.to_owned();
    let delete_key = key.to_owned();
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.0))
        .child(icon_button(
            add_id,
            add,
            FOLDER_PLUS,
            busy,
            page.theme,
            cx,
            move |this, window, cx| this.start_subgroup(&add_key, window, cx),
        ))
        .child(icon_button(
            rename_id,
            rename,
            PENCIL,
            busy,
            page.theme,
            cx,
            move |this, window, cx| this.start_rename(&rename_key, window, cx),
        ))
        .child(icon_button(
            delete_id,
            delete,
            TRASH_2,
            busy,
            page.theme,
            cx,
            move |this, _, cx| this.request_delete_group(&delete_key, cx),
        ))
}

fn group_body(
    page: &ProfileGroupsSetting,
    node: &GroupNode,
    key: &str,
    view: &TreeView<'_>,
    drop_disabled: bool,
    cx: &mut Context<ProfileGroupsSetting>,
) -> Div {
    let mut body = div().flex().flex_col().gap(px(8.0)).p(px(12.0));
    if page.state.subgroup_parent.as_deref() == Some(key) {
        body = body.child(subgroup_row(page, key, view.theme, cx));
    }
    if !node.children.is_empty() {
        let mut children = div()
            .ml(px(4.0))
            .pl(px(12.0))
            .border_l(px(1.0))
            .border_color(hsla(view.theme.colors.border, 0.7))
            .flex()
            .flex_col()
            .gap(px(8.0));
        for child in &node.children {
            children = children.child(group_card(page, child, view, cx));
        }
        body = body.child(children);
    }
    if node.profiles.is_empty() {
        if node.children.is_empty() {
            body = body.child(drop_hint(page, key, drop_disabled, cx));
        }
        return body;
    }
    let mut rows = div().flex().flex_col().gap(px(8.0));
    for profile in &node.profiles {
        rows = rows.child(profile_row(page, profile, view, cx));
    }
    body.child(rows)
}

fn subgroup_row(
    page: &ProfileGroupsSetting,
    key: &str,
    theme: Theme,
    cx: &mut Context<ProfileGroupsSetting>,
) -> Div {
    let Some(field) = &page.subgroup_input else {
        return div();
    };
    let selector = group_subgroup_input_id(key);
    let add_label = page.text(cx, keys::profile_groups::ADD_BUTTON);
    let busy = page.state.group_busy;
    let blank = field.read(cx).value().trim().is_empty();
    let add_id = group_subgroup_add_id(key);
    let mut add = button(
        add_id.clone(),
        add_label.clone(),
        Variant::Default,
        ButtonSize::Sm,
        ButtonState {
            disabled: busy || blank,
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(move || add_id.clone())
    .role(Role::Button)
    .aria_label(add_label);
    if !busy && !blank {
        add = add.on_click(cx.listener(|this, _, window, cx| {
            this.commit_subgroup(window, cx);
        }));
    }
    div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .id(selector.clone())
                .debug_selector(move || selector.clone())
                .min_w(px(0.0))
                .flex_1()
                .child(name_input(field, theme, busy, "subgroup"))
                .capture_key_down(cx.listener(
                    |this, event: &gpui_kit::KeyDownEvent, window, cx| {
                        if event.prefer_character_input {
                            return;
                        }
                        match event.keystroke.key.as_str() {
                            "enter" => {
                                window.prevent_default();
                                cx.stop_propagation();
                                this.commit_subgroup(window, cx);
                            }
                            "escape" => {
                                window.prevent_default();
                                cx.stop_propagation();
                                this.cancel_subgroup(cx);
                            }
                            _ => {}
                        }
                    },
                )),
        )
        .child(add)
}

fn name_input(
    field: &Entity<InputState>,
    theme: Theme,
    disabled: bool,
    selector: &'static str,
) -> Stateful<Div> {
    div().id(selector).child(input(
        field,
        InputOptions {
            disabled,
            size: Size::Small,
            theme: Some(theme),
            height: 32.0,
            ..InputOptions::default()
        },
    ))
}

/// Where a dragged connection or group lands in a group that holds nothing.
fn drop_hint(
    page: &ProfileGroupsSetting,
    key: &str,
    disabled: bool,
    cx: &mut Context<ProfileGroupsSetting>,
) -> Stateful<Div> {
    let theme = page.theme;
    let label = page.text(cx, keys::profile_groups::DROP_EMPTY);
    let selector = group_drop_hint_id(key);
    let mut hint = div()
        .id(selector.clone())
        .debug_selector(move || selector.clone())
        .min_h(px(64.0))
        .flex()
        .items_center()
        .justify_center()
        .px(px(16.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(theme.colors.border, 1.0))
        .text_size(px(12.0))
        .line_height(px(16.0))
        .text_color(hsla(theme.colors.muted_foreground, 1.0))
        .child(label);
    if !disabled {
        let target = ProfileGroupsDropTarget::Group(key.to_owned());
        hint = hint.on_drop(
            cx.listener(move |this, drag: &ProfileGroupsDrag, window, cx| {
                this.drop_on(drag, target.clone(), window, cx);
            }),
        );
    }
    hint
}

fn ungrouped_card(
    page: &ProfileGroupsSetting,
    tree: &GroupTree,
    view: &TreeView<'_>,
    cx: &mut Context<ProfileGroupsSetting>,
) -> Stateful<Div> {
    let theme = view.theme;
    let colors = theme.colors;
    let collapsed = view.collapsed.contains(UNGROUPED_KEY);
    let name = page.text(cx, keys::PROFILES_UNGROUPED);
    let count = page.translated(
        cx,
        TranslationRequest::new(keys::profile_groups::PROFILE_COUNT)
            .count(tree.ungrouped.len() as f64),
    );
    let toggle_label = toggle_label(page, &name, collapsed, cx);
    let toggle = icon_button(
        group_toggle_id(UNGROUPED_KEY),
        toggle_label,
        if collapsed {
            CHEVRON_RIGHT
        } else {
            CHEVRON_DOWN
        },
        false,
        theme,
        cx,
        |this, _, cx| this.toggle_collapsed(UNGROUPED_KEY, cx),
    );
    let header = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .px(px(12.0))
        .py(px(10.0))
        .when(!collapsed, |header| {
            header
                .border_b(px(1.0))
                .border_color(hsla(colors.border, 0.7))
        })
        .child(toggle)
        .child(
            div()
                .flex()
                .min_w(px(0.0))
                .flex_1()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(28.0))
                        .rounded(px(6.0))
                        .border(px(1.0))
                        .border_color(hsla(colors.border, 1.0))
                        .bg(hsla(colors.muted, 1.0))
                        .child(icon(FOLDER_TREE, hsla(colors.muted_foreground, 1.0), 14.0)),
                )
                .child(
                    div()
                        .min_w(px(0.0))
                        .truncate()
                        .text_size(px(14.0))
                        .line_height(px(18.0))
                        .font_weight(FontWeight(600.0))
                        .child(name),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(12.0))
                        .line_height(px(16.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(count),
                ),
        )
        .on_drop(cx.listener(|this, drag: &ProfileGroupsDrag, window, cx| {
            this.drop_on(
                drag,
                ProfileGroupsDropTarget::Group(UNGROUPED_KEY.to_owned()),
                window,
                cx,
            );
        }));
    let selector = group_card_id(UNGROUPED_KEY);
    let mut card = card_shell(theme)
        .id(selector.clone())
        .debug_selector(move || selector.clone())
        .child(header);
    if collapsed {
        return card;
    }
    let mut body = div().flex().flex_col().gap(px(8.0)).p(px(12.0));
    if tree.ungrouped.is_empty() {
        body = body.child(drop_hint(page, UNGROUPED_KEY, false, cx));
    } else {
        let mut rows = div().flex().flex_col().gap(px(8.0));
        for profile in &tree.ungrouped {
            rows = rows.child(profile_row(page, profile, view, cx));
        }
        body = body.child(rows);
    }
    card = card.child(body);
    card
}

/// One icon-only action button with its debug selector and accessible label.
pub(super) fn icon_button(
    id: String,
    label: String,
    data: &'static [u8],
    disabled: bool,
    theme: Theme,
    cx: &mut Context<ProfileGroupsSetting>,
    on_click: impl Fn(&mut ProfileGroupsSetting, &mut Window, &mut Context<ProfileGroupsSetting>)
    + 'static,
) -> Stateful<Div> {
    let selector = id.clone();
    let mut view = button(
        id,
        "",
        Variant::Ghost,
        ButtonSize::IconXs,
        ButtonState {
            disabled,
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(move || selector.clone())
    .role(Role::Button)
    .aria_label(label)
    .action_icon_if(!disabled, data, hsla(theme.colors.foreground, 1.0), 14.0);
    if !disabled {
        view = view.on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)));
    }
    view
}
