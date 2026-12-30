//! The nested collapsible group cards, ungrouped hosts card and compact host
//! rows for the MCP host grants tree.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, FontWeight, Role, Stateful, div, px};
use tterm_core::config::mcp_file::McpGrants;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_core::mcp::McpAccessLevel;
use tterm_core::mcp::grants::{resolve_group_grant, resolve_host_grant};
use tterm_core::profiles::launch::McpHostRecord;
use tterm_core::profiles::types::ProfileGroup;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::super::McpSetting;
use super::super::grants_state::{
    GrantLevelMenuTarget, GrantTree, GrantTreeNode, UNGROUPED_KEY, collect_node_host_ids,
    hosts_with_overrides_in_group,
};
use super::super::operations::GrantChange;
use super::super::state::ACCESS_LEVELS;
use super::super::view::level_key;
use super::super::{
    GROUP_CLEAR_PREFIX, GROUP_LEVEL_PREFIX, GROUP_LEVEL_TRIGGER_PREFIX, GROUP_PROTECTED_PREFIX,
    GROUP_RESET_HOSTS_PREFIX, GROUP_ROW_PREFIX, GROUP_SELECT_PREFIX, GROUP_TOGGLE_PREFIX,
    GROUPS_LIST_ID, HOST_CLEAR_PREFIX, HOST_LEVEL_PREFIX, HOST_LEVEL_TRIGGER_PREFIX,
    HOST_PROTECTED_PREFIX, HOST_ROW_PREFIX, HOST_SUDO_PREFIX, HOSTS_LIST_ID, UNGROUPED_CARD_ID,
    UNGROUPED_SELECT_ID, UNGROUPED_TOGGLE_ID,
};
use super::controls::{
    LevelDropdownSpec, LevelMenuOption, capped_pill, collapse_button, compact_switch,
    host_checkbox, inherit_option_label, level_dropdown, subtle_pill, tri_state_checkbox,
};
use super::displayed_effective_level;

/// Shared data for rendering the filtered MCP grant tree.
pub(super) struct TreeRenderContext<'a> {
    pub(super) tree: &'a GrantTree,
    pub(super) all_groups: &'a [ProfileGroup],
    pub(super) all_hosts: &'a [McpHostRecord],
    pub(super) grants: &'a McpGrants,
    pub(super) default_access: McpAccessLevel,
    pub(super) access_ceiling: McpAccessLevel,
    pub(super) sudo_global_enabled: bool,
}

/// Renders the nested group cards followed by any ungrouped hosts card.
pub(super) fn render_tree(
    page: &mut McpSetting,
    ctx: &TreeRenderContext<'_>,
    cx: &mut Context<McpSetting>,
) -> Stateful<Div> {
    let mut root = div()
        .id(HOSTS_LIST_ID)
        .debug_selector(|| HOSTS_LIST_ID.to_string())
        .flex()
        .flex_col()
        .gap(px(12.0));
    if !ctx.tree.roots.is_empty() {
        let mut groups = div()
            .id(GROUPS_LIST_ID)
            .debug_selector(|| GROUPS_LIST_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(12.0));
        for node in &ctx.tree.roots {
            groups = groups.child(group_card(page, node, ctx, cx));
        }
        root = root.child(groups);
    }
    if !ctx.tree.ungrouped.is_empty() {
        root = root.child(ungrouped_card(page, ctx, cx));
    }
    root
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

fn group_card(
    page: &mut McpSetting,
    node: &GrantTreeNode,
    ctx: &TreeRenderContext<'_>,
    cx: &mut Context<McpSetting>,
) -> Stateful<Div> {
    let group_id = node.group.id.clone();
    let collapsed = page.state.grants_ui.is_collapsed(&group_id);
    let card_id = format!("{GROUP_ROW_PREFIX}{group_id}");
    let selector = card_id.clone();
    let mut card = card_shell(page.theme)
        .id(card_id)
        .debug_selector(move || selector.clone())
        .child(group_header(page, node, collapsed, ctx, cx));
    if !collapsed && (!node.children.is_empty() || !node.hosts.is_empty()) {
        let mut body = div().p(px(10.0)).flex().flex_col().gap(px(8.0));
        for child in &node.children {
            body = body.child(group_card(page, child, ctx, cx));
        }
        for host in &node.hosts {
            body = body.child(host_row(page, host, ctx, cx));
        }
        card = card.child(body);
    }
    card
}

fn group_header(
    page: &mut McpSetting,
    node: &GrantTreeNode,
    collapsed: bool,
    ctx: &TreeRenderContext<'_>,
    cx: &mut Context<McpSetting>,
) -> Div {
    let colors = page.theme.colors;
    let group_id = node.group.id.clone();
    let host_ids = collect_node_host_ids(node);
    let check_state = page.state.grants_ui.group_check_state(&host_ids);
    let has_body = !node.children.is_empty() || !node.hosts.is_empty();
    let toggle = collapse_button(
        page,
        format!("{GROUP_TOGGLE_PREFIX}{group_id}"),
        &node.group.name,
        collapsed,
        group_id.clone(),
        cx,
    );
    let select_label = page.translated(
        cx,
        TranslationRequest::new(keys::mcp::GRANTS_SELECT_GROUP)
            .arguments(&[("group", ArgumentValue::Text(node.group.name.as_str()))]),
    );
    let select_box = tri_state_checkbox(
        page,
        format!("{GROUP_SELECT_PREFIX}{group_id}"),
        select_label,
        check_state,
        host_ids,
        cx,
    );
    let count_text = page.translated(
        cx,
        TranslationRequest::new(keys::mcp::GRANTS_GROUP_HOST_COUNT).count(node.total_hosts as f64),
    );
    let mut left = div()
        .min_w(px(0.0))
        .flex_1()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(8.0))
        .child(toggle)
        .child(select_box)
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
                .child(count_text),
        );
    if node.overridden_hosts > 0 {
        let overridden_text = page.translated(
            cx,
            TranslationRequest::new(keys::mcp::GRANTS_GROUP_OVERRIDDEN_COUNT)
                .count(node.overridden_hosts as f64),
        );
        left = left.child(subtle_pill(page.theme, overridden_text, false));
    }
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .px(px(12.0))
        .py(px(10.0))
        .when(!collapsed && has_body, |header| {
            header
                .border_b(px(1.0))
                .border_color(hsla(colors.border, 0.7))
        })
        .child(left)
        .child(group_controls(page, node, ctx, cx))
}

fn group_controls(
    page: &McpSetting,
    node: &GrantTreeNode,
    ctx: &TreeRenderContext<'_>,
    cx: &mut Context<McpSetting>,
) -> Div {
    let group_id = node.group.id.clone();
    let grant = resolve_group_grant(&group_id, ctx.all_groups, ctx.grants, ctx.default_access);
    let inherited_level = node
        .group
        .parent_id
        .as_deref()
        .map(|parent_id| {
            resolve_group_grant(parent_id, ctx.all_groups, ctx.grants, ctx.default_access).access
        })
        .unwrap_or(ctx.default_access);
    let override_level = ctx.grants.groups.get(&group_id).copied();
    let selected_level = override_level.unwrap_or(inherited_level);
    let effective = displayed_effective_level(&grant, ctx.access_ceiling);
    let protected_own = ctx.grants.protected_groups.iter().any(|id| id == &group_id);
    let dropdown = group_level_dropdown(page, &group_id, inherited_level, override_level, cx);
    let protected_control = compact_switch(
        page,
        format!("{GROUP_PROTECTED_PREFIX}{group_id}"),
        page.text(cx, keys::mcp::PROTECTED),
        protected_own,
        page.state.saving,
        {
            let id = group_id.clone();
            move |this, next, cx| {
                this.apply_grant(
                    GrantChange::ProtectGroup {
                        id: id.clone(),
                        protected: next,
                    },
                    cx,
                );
            }
        },
        cx,
    );
    let mut controls = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .child(dropdown);
    if effective != selected_level {
        controls = controls.child(capped_pill(page, effective, cx));
    }
    controls = controls.child(protected_control);
    if !hosts_with_overrides_in_group(&group_id, ctx.all_groups, ctx.all_hosts, ctx.grants)
        .is_empty()
    {
        let reset_id = format!("{GROUP_RESET_HOSTS_PREFIX}{group_id}");
        let reset_selector = reset_id.clone();
        let reset_label = page.text(cx, keys::mcp::GRANTS_RESET_GROUP_OVERRIDES);
        let disabled = page.state.saving;
        let mut reset = button(
            reset_id,
            reset_label.clone(),
            Variant::Ghost,
            ButtonSize::Xs,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            page.theme,
        )
        .debug_selector(move || reset_selector.clone())
        .role(Role::Button)
        .aria_label(reset_label);
        if !disabled {
            let target_group = group_id;
            reset = reset.on_click(cx.listener(move |this, _, _, cx| {
                this.reset_group_host_overrides(&target_group, cx);
            }));
        }
        controls = controls.child(reset);
    }
    controls
}

fn group_level_dropdown(
    page: &McpSetting,
    group_id: &str,
    inherited_level: McpAccessLevel,
    override_level: Option<McpAccessLevel>,
    cx: &mut Context<McpSetting>,
) -> Div {
    let inherit_label = inherit_option_label(page, inherited_level, cx);
    let trigger_label = match override_level {
        Some(level) => page.text(cx, level_key(level)),
        None => inherit_label.clone(),
    };
    let mut options = Vec::with_capacity(ACCESS_LEVELS.len() + 1);
    let clear_id = group_id.to_string();
    options.push(LevelMenuOption {
        id: format!("{GROUP_CLEAR_PREFIX}{group_id}"),
        label: inherit_label,
        selected: override_level.is_none(),
        on_pick: Box::new(move |this, cx| {
            this.apply_grant(
                GrantChange::SetGroup {
                    id: clear_id.clone(),
                    level: None,
                },
                cx,
            );
        }),
    });
    for level in ACCESS_LEVELS {
        let target_id = group_id.to_string();
        options.push(LevelMenuOption {
            id: format!("{GROUP_LEVEL_PREFIX}{group_id}-{}", level.as_str()),
            label: page.text(cx, level_key(level)),
            selected: override_level == Some(level),
            on_pick: Box::new(move |this, cx| {
                this.apply_grant(
                    GrantChange::SetGroup {
                        id: target_id.clone(),
                        level: Some(level),
                    },
                    cx,
                );
            }),
        });
    }
    level_dropdown(
        page,
        LevelDropdownSpec {
            trigger_id: format!("{GROUP_LEVEL_TRIGGER_PREFIX}{group_id}"),
            label: trigger_label,
            emphasized: override_level.is_some(),
            disabled: page.state.saving,
            target: GrantLevelMenuTarget::Group(group_id.to_string()),
            options,
        },
        cx,
    )
}

fn ungrouped_card(
    page: &mut McpSetting,
    ctx: &TreeRenderContext<'_>,
    cx: &mut Context<McpSetting>,
) -> Stateful<Div> {
    let colors = page.theme.colors;
    let collapsed = page.state.grants_ui.is_collapsed(UNGROUPED_KEY);
    let title = page.text(cx, keys::mcp::GRANTS_UNGROUPED);
    let host_ids: Vec<String> = ctx
        .tree
        .ungrouped
        .iter()
        .map(|host| host.summary.id.clone())
        .collect();
    let check_state = page.state.grants_ui.group_check_state(&host_ids);
    let toggle = collapse_button(
        page,
        UNGROUPED_TOGGLE_ID.to_string(),
        &title,
        collapsed,
        UNGROUPED_KEY.to_string(),
        cx,
    );
    let select_label = page.translated(
        cx,
        TranslationRequest::new(keys::mcp::GRANTS_SELECT_GROUP)
            .arguments(&[("group", ArgumentValue::Text(title.as_str()))]),
    );
    let select_box = tri_state_checkbox(
        page,
        UNGROUPED_SELECT_ID.to_string(),
        select_label,
        check_state,
        host_ids,
        cx,
    );
    let count_text = page.translated(
        cx,
        TranslationRequest::new(keys::mcp::GRANTS_GROUP_HOST_COUNT)
            .count(ctx.tree.ungrouped.len() as f64),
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
        .child(select_box)
        .child(
            div()
                .min_w(px(0.0))
                .truncate()
                .text_size(px(14.0))
                .line_height(px(18.0))
                .font_weight(FontWeight(600.0))
                .child(title),
        )
        .child(
            div()
                .flex_none()
                .text_size(px(12.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(count_text),
        );
    let mut card = card_shell(page.theme)
        .id(UNGROUPED_CARD_ID)
        .debug_selector(|| UNGROUPED_CARD_ID.to_string())
        .child(header);
    if !collapsed {
        let mut body = div().p(px(10.0)).flex().flex_col().gap(px(6.0));
        for host in &ctx.tree.ungrouped {
            body = body.child(host_row(page, host, ctx, cx));
        }
        card = card.child(body);
    }
    card
}

fn host_row(
    page: &McpSetting,
    host: &McpHostRecord,
    ctx: &TreeRenderContext<'_>,
    cx: &mut Context<McpSetting>,
) -> Stateful<Div> {
    let colors = page.theme.colors;
    let host_id = host.summary.id.clone();
    let selected = page.state.grants_ui.selected_host_ids.contains(&host_id);
    let grant = resolve_host_grant(
        &host_id,
        host.group_id.as_deref(),
        ctx.all_groups,
        ctx.grants,
        ctx.default_access,
    );
    let inherited_level = host
        .group_id
        .as_deref()
        .map(|group_id| {
            resolve_group_grant(group_id, ctx.all_groups, ctx.grants, ctx.default_access).access
        })
        .unwrap_or(ctx.default_access);
    let override_level = ctx.grants.hosts.get(&host_id).copied();
    let selected_level = override_level.unwrap_or(inherited_level);
    let effective = displayed_effective_level(&grant, ctx.access_ceiling);
    let protected_own = ctx.grants.protected_hosts.iter().any(|id| id == &host_id);
    let sudo_checked = !grant.protected && ctx.grants.sudo_hosts.iter().any(|id| id == &host_id);
    let select_label = page.translated(
        cx,
        TranslationRequest::new(keys::mcp::GRANTS_SELECT_HOST)
            .arguments(&[("host", ArgumentValue::Text(host.summary.name.as_str()))]),
    );
    let checkbox = host_checkbox(page, &host_id, select_label, selected, cx);
    let mut info = div()
        .min_w(px(0.0))
        .flex_1()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(8.0))
        .child(
            div()
                .min_w(px(0.0))
                .truncate()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .font_weight(FontWeight(500.0))
                .child(host.summary.name.clone()),
        )
        .child(
            div()
                .min_w(px(0.0))
                .truncate()
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(host.summary.endpoint()),
        );
    if effective != selected_level {
        info = info.child(capped_pill(page, effective, cx));
    }
    if sudo_checked && !ctx.sudo_global_enabled {
        info = info.child(subtle_pill(
            page.theme,
            page.text(cx, keys::mcp::HOST_SUDO_GLOBAL_OFF_NOTE),
            false,
        ));
    }
    let controls = host_row_controls(
        page,
        host,
        HostRowControlState {
            inherited_level,
            override_level,
            protected_own,
            effective_protected: grant.protected,
            sudo_checked,
        },
        cx,
    );
    let row_id = format!("{HOST_ROW_PREFIX}{host_id}");
    let row_selector = row_id.clone();
    div()
        .id(row_id)
        .debug_selector(move || row_selector.clone())
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(
            if selected { colors.ring } else { colors.border },
            0.7,
        ))
        .when(selected, |row| row.bg(hsla(colors.primary, 0.05)))
        .px(px(12.0))
        .py(px(8.0))
        .child(
            div()
                .min_w(px(0.0))
                .flex_1()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(checkbox)
                .child(info),
        )
        .child(controls)
}

struct HostRowControlState {
    inherited_level: McpAccessLevel,
    override_level: Option<McpAccessLevel>,
    protected_own: bool,
    effective_protected: bool,
    sudo_checked: bool,
}

fn host_row_controls(
    page: &McpSetting,
    host: &McpHostRecord,
    state: HostRowControlState,
    cx: &mut Context<McpSetting>,
) -> Div {
    let host_id = host.summary.id.clone();
    let dropdown = host_level_dropdown(
        page,
        &host_id,
        state.inherited_level,
        state.override_level,
        cx,
    );
    let protected_control = compact_switch(
        page,
        format!("{HOST_PROTECTED_PREFIX}{host_id}"),
        page.text(cx, keys::mcp::PROTECTED),
        state.protected_own,
        page.state.saving,
        {
            let id = host_id.clone();
            move |this, next, cx| {
                this.apply_grant(
                    GrantChange::ProtectHost {
                        id: id.clone(),
                        protected: next,
                    },
                    cx,
                );
            }
        },
        cx,
    );
    let sudo_control = compact_switch(
        page,
        format!("{HOST_SUDO_PREFIX}{host_id}"),
        page.text(cx, keys::mcp::HOST_SUDO_LABEL),
        state.sudo_checked,
        page.state.saving || state.effective_protected,
        {
            let id = host_id;
            let name = host.summary.name.clone();
            move |this, next, cx| {
                this.request_host_sudo(id.clone(), name.clone(), next, cx);
            }
        },
        cx,
    );
    div()
        .flex_none()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .child(dropdown)
        .child(protected_control)
        .child(sudo_control)
}

fn host_level_dropdown(
    page: &McpSetting,
    host_id: &str,
    inherited_level: McpAccessLevel,
    override_level: Option<McpAccessLevel>,
    cx: &mut Context<McpSetting>,
) -> Div {
    let inherit_label = inherit_option_label(page, inherited_level, cx);
    let trigger_label = match override_level {
        Some(level) => page.text(cx, level_key(level)),
        None => inherit_label.clone(),
    };
    let mut options = Vec::with_capacity(ACCESS_LEVELS.len() + 1);
    let clear_id = host_id.to_string();
    options.push(LevelMenuOption {
        id: format!("{HOST_CLEAR_PREFIX}{host_id}"),
        label: inherit_label,
        selected: override_level.is_none(),
        on_pick: Box::new(move |this, cx| {
            this.apply_grant(
                GrantChange::SetHost {
                    id: clear_id.clone(),
                    level: None,
                },
                cx,
            );
        }),
    });
    for level in ACCESS_LEVELS {
        let target_id = host_id.to_string();
        options.push(LevelMenuOption {
            id: format!("{HOST_LEVEL_PREFIX}{host_id}-{}", level.as_str()),
            label: page.text(cx, level_key(level)),
            selected: override_level == Some(level),
            on_pick: Box::new(move |this, cx| {
                this.apply_grant(
                    GrantChange::SetHost {
                        id: target_id.clone(),
                        level: Some(level),
                    },
                    cx,
                );
            }),
        });
    }
    level_dropdown(
        page,
        LevelDropdownSpec {
            trigger_id: format!("{HOST_LEVEL_TRIGGER_PREFIX}{host_id}"),
            label: trigger_label,
            emphasized: override_level.is_some(),
            disabled: page.state.saving,
            target: GrantLevelMenuTarget::Host(host_id.to_string()),
            options,
        },
        cx,
    )
}
