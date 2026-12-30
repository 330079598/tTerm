//! The host and group grant table.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Role, Stateful, div, px};
use tterm_core::config::mcp_file::{McpGrants, McpSettings};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_core::mcp::grants::{resolve_group_grant, resolve_host_grant};
use tterm_core::mcp::policy::effective_level;
use tterm_core::mcp::{ClientNarrowing, HostGrant, McpAccessLevel};
use tterm_core::profiles::groups::group_paths;
use tterm_core::profiles::launch::McpHostRecord;
use tterm_core::profiles::types::ProfileGroup;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::card::card;
use tterm_ui::components::settings_layout::{SettingsSectionSpec, settings_section};
use tterm_ui::components::switch::{SwitchState, switch};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::McpSetting;
use super::operations::GrantChange;
use super::state::ACCESS_LEVELS;
use super::view::{badge, level_key, option_chip};
use super::{
    GRANTS_SECTION_ID, GROUP_CLEAR_PREFIX, GROUP_LEVEL_PREFIX, GROUP_PROTECTED_PREFIX,
    GROUP_ROW_PREFIX, GROUPS_LIST_ID, HOST_CLEAR_PREFIX, HOST_LEVEL_PREFIX, HOST_PROTECTED_PREFIX,
    HOST_ROW_PREFIX, HOST_SUDO_PREFIX, HOSTS_LIST_ID,
};

enum GrantTarget {
    Group(String),
    Host(String),
}

impl GrantTarget {
    fn id(&self) -> &str {
        match self {
            Self::Group(id) | Self::Host(id) => id,
        }
    }

    fn set_level(&self, level: Option<McpAccessLevel>) -> GrantChange {
        match self {
            Self::Group(id) => GrantChange::SetGroup {
                id: id.clone(),
                level,
            },
            Self::Host(id) => GrantChange::SetHost {
                id: id.clone(),
                level,
            },
        }
    }

    fn protect(&self, protected: bool) -> GrantChange {
        match self {
            Self::Group(id) => GrantChange::ProtectGroup {
                id: id.clone(),
                protected,
            },
            Self::Host(id) => GrantChange::ProtectHost {
                id: id.clone(),
                protected,
            },
        }
    }
}

struct GrantRowData {
    target: GrantTarget,
    title: String,
    subtitle: Option<String>,
    effective_level: McpAccessLevel,
    protected: bool,
    override_level: Option<McpAccessLevel>,
    protected_own: bool,
    row_prefix: &'static str,
    level_prefix: &'static str,
    clear_prefix: &'static str,
    protected_prefix: &'static str,
    sudo: Option<SudoSwitchData>,
}

struct SudoSwitchData {
    host_id: String,
    host_name: String,
    checked: bool,
    protected: bool,
    note: Option<String>,
}

pub(super) fn render(
    page: &mut McpSetting,
    settings: &McpSettings,
    typography: UiTypography,
    cx: &mut Context<McpSetting>,
) -> Stateful<Div> {
    let theme = page.theme;
    let colors = theme.colors;
    let grants = page.state.grants.clone();
    let groups = page.state.groups.clone();
    let hosts = page.state.hosts.clone();
    let paths = group_paths(&groups);
    let mut sorted_groups = groups.clone();
    sorted_groups.sort_by_key(|group| {
        paths
            .get(&group.id)
            .cloned()
            .unwrap_or_else(|| group.name.clone())
    });
    let group_context = GroupListContext {
        groups: &sorted_groups,
        all_groups: &groups,
        paths: &paths,
        grants: &grants,
        default_access: settings.default_access,
        access_ceiling: settings.access_ceiling,
    };
    let mut content = card(theme).p(px(14.0)).flex().flex_col().gap(px(10.0));
    content = content.child(
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(section_label(theme, page.text(cx, keys::mcp::GROUPS_TITLE)))
            .child(groups_list(page, &group_context, cx)),
    );
    content = content.child(
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(section_label(theme, page.text(cx, keys::mcp::HOSTS_TITLE)))
            .child(hosts_list(
                page,
                &hosts,
                &groups,
                &grants,
                settings.default_access,
                settings.access_ceiling,
                cx,
            )),
    );
    let _ = colors;
    settings_section(
        SettingsSectionSpec {
            id: GRANTS_SECTION_ID,
            icon: Some(tterm_ui::components::icons::FOLDER_TREE),
            title: page.text(cx, keys::mcp::GRANTS_TITLE),
            description: Some(page.text(cx, keys::mcp::GRANTS_DESCRIPTION)),
            theme,
            typography,
        },
        vec![content.into_any_element()],
    )
}

fn section_label(theme: Theme, text: String) -> Div {
    div()
        .text_size(px(12.0))
        .line_height(px(18.0))
        .font_weight(gpui_kit::FontWeight(600.0))
        .text_color(hsla(theme.colors.foreground, 1.0))
        .child(text)
}

struct GroupListContext<'a> {
    groups: &'a [ProfileGroup],
    all_groups: &'a [ProfileGroup],
    paths: &'a std::collections::HashMap<String, String>,
    grants: &'a McpGrants,
    default_access: McpAccessLevel,
    access_ceiling: McpAccessLevel,
}

/// The level a grant row displays after the global ceiling and production cap.
pub(crate) fn displayed_effective_level(
    grant: &HostGrant,
    access_ceiling: McpAccessLevel,
) -> McpAccessLevel {
    effective_level(
        grant.access,
        access_ceiling,
        &ClientNarrowing::default(),
        grant.protected,
    )
}

fn groups_list(
    page: &mut McpSetting,
    context: &GroupListContext<'_>,
    cx: &mut Context<McpSetting>,
) -> Stateful<Div> {
    if context.groups.is_empty() {
        return div()
            .id(GROUPS_LIST_ID)
            .debug_selector(|| GROUPS_LIST_ID.to_string())
            .child(muted_line(page, page.text(cx, keys::mcp::NO_GROUPS), cx));
    }
    let mut list = div()
        .id(GROUPS_LIST_ID)
        .debug_selector(|| GROUPS_LIST_ID.to_string())
        .flex()
        .flex_col();
    let last = context.groups.len().saturating_sub(1);
    for (index, group) in context.groups.iter().enumerate() {
        let grant = resolve_group_grant(
            &group.id,
            context.all_groups,
            context.grants,
            context.default_access,
        );
        let title = context
            .paths
            .get(&group.id)
            .cloned()
            .unwrap_or_else(|| group.name.clone());
        let data = GrantRowData {
            target: GrantTarget::Group(group.id.clone()),
            title,
            subtitle: None,
            effective_level: displayed_effective_level(&grant, context.access_ceiling),
            protected: grant.protected,
            override_level: context.grants.groups.get(&group.id).copied(),
            protected_own: context
                .grants
                .protected_groups
                .iter()
                .any(|id| id == &group.id),
            row_prefix: GROUP_ROW_PREFIX,
            level_prefix: GROUP_LEVEL_PREFIX,
            clear_prefix: GROUP_CLEAR_PREFIX,
            protected_prefix: GROUP_PROTECTED_PREFIX,
            sudo: None,
        };
        list = list.child(grant_row(page, data, index < last, cx));
    }
    list
}

fn hosts_list(
    page: &mut McpSetting,
    hosts: &[McpHostRecord],
    groups: &[ProfileGroup],
    grants: &McpGrants,
    default_access: McpAccessLevel,
    access_ceiling: McpAccessLevel,
    cx: &mut Context<McpSetting>,
) -> Stateful<Div> {
    if hosts.is_empty() {
        return div()
            .id(HOSTS_LIST_ID)
            .debug_selector(|| HOSTS_LIST_ID.to_string())
            .child(muted_line(page, page.text(cx, keys::mcp::NO_HOSTS), cx));
    }
    let mut list = div()
        .id(HOSTS_LIST_ID)
        .debug_selector(|| HOSTS_LIST_ID.to_string())
        .flex()
        .flex_col();
    let sudo_global_enabled = page
        .state
        .settings
        .as_ref()
        .is_some_and(|settings| settings.capabilities.sudo);
    let last = hosts.len().saturating_sub(1);
    for (index, host) in hosts.iter().enumerate() {
        let grant = resolve_host_grant(
            &host.summary.id,
            host.group_id.as_deref(),
            groups,
            grants,
            default_access,
        );
        let protected = grant.protected;
        let checked = !protected && grants.sudo_hosts.iter().any(|id| id == &host.summary.id);
        let note = if protected {
            Some(page.text(cx, keys::mcp::HOST_SUDO_PROTECTED_NOTE))
        } else if checked && !sudo_global_enabled {
            Some(page.text(cx, keys::mcp::HOST_SUDO_GLOBAL_OFF_NOTE))
        } else {
            None
        };
        let data = GrantRowData {
            target: GrantTarget::Host(host.summary.id.clone()),
            title: host.summary.name.clone(),
            subtitle: host.summary.group_path.clone(),
            effective_level: displayed_effective_level(&grant, access_ceiling),
            protected,
            override_level: grants.hosts.get(&host.summary.id).copied(),
            protected_own: grants
                .protected_hosts
                .iter()
                .any(|id| id == &host.summary.id),
            row_prefix: HOST_ROW_PREFIX,
            level_prefix: HOST_LEVEL_PREFIX,
            clear_prefix: HOST_CLEAR_PREFIX,
            protected_prefix: HOST_PROTECTED_PREFIX,
            sudo: Some(SudoSwitchData {
                host_id: host.summary.id.clone(),
                host_name: host.summary.name.clone(),
                checked,
                protected,
                note,
            }),
        };
        list = list.child(grant_row(page, data, index < last, cx));
    }
    list
}

fn grant_row(
    page: &mut McpSetting,
    data: GrantRowData,
    divided: bool,
    cx: &mut Context<McpSetting>,
) -> Stateful<Div> {
    let theme = page.theme;
    let colors = theme.colors;
    let disabled = page.state.saving;
    let target_id = data.target.id().to_string();
    let row_id = format!("{}{}", data.row_prefix, target_id);
    let effective_label = page.text(cx, level_key(data.effective_level));
    let effective_text = page.translated(
        cx,
        TranslationRequest::new(keys::mcp::EFFECTIVE_LEVEL)
            .arguments(&[("level", ArgumentValue::Text(effective_label.as_str()))]),
    );
    let mut badges = div().flex().items_center().flex_wrap().gap(px(6.0));
    badges = badges.child(badge(
        theme,
        format!("{row_id}-effective"),
        effective_text,
        !data.effective_level.is_hidden(),
    ));
    let override_text = page.text(
        cx,
        if data.override_level.is_some() {
            keys::mcp::OVERRIDDEN
        } else {
            keys::mcp::INHERITED
        },
    );
    badges = badges.child(badge(
        theme,
        format!("{row_id}-override"),
        override_text,
        data.override_level.is_some(),
    ));
    if data.protected {
        badges = badges.child(badge(
            theme,
            format!("{row_id}-protected"),
            page.text(cx, keys::mcp::PROTECTED),
            true,
        ));
    }
    let mut chips = div().flex().flex_wrap().gap(px(6.0));
    for level in ACCESS_LEVELS {
        let chip_id = format!("{}{}-{}", data.level_prefix, target_id, level.as_str());
        let label = page.text(cx, level_key(level));
        let change = data.target.set_level(Some(level));
        chips = chips.child(option_chip(
            theme,
            chip_id,
            label,
            data.override_level == Some(level),
            disabled,
            cx,
            move |this, _, cx| this.apply_grant(change.clone(), cx),
        ));
    }
    let clear_id = format!("{}{}", data.clear_prefix, target_id);
    let clear_label = page.text(cx, keys::mcp::CLEAR_OVERRIDE);
    let clear_change = data.target.set_level(None);
    let clear_button = button(
        clear_id.clone(),
        clear_label.clone(),
        Variant::Ghost,
        ButtonSize::Xs,
        ButtonState {
            disabled: disabled || data.override_level.is_none(),
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(move || clear_id.clone())
    .role(Role::Button)
    .aria_label(clear_label)
    .on_click(cx.listener(move |this, _, _, cx| {
        this.apply_grant(clear_change.clone(), cx);
    }));
    let protected_switch = protected_toggle(page, &data, cx);
    let mut top = div()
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
                .font_weight(gpui_kit::FontWeight(500.0))
                .child(data.title.clone()),
        )
        .child(badges);
    if let Some(subtitle) = data.subtitle.clone() {
        top = top.child(
            div()
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(subtitle),
        );
    }
    let mut row = div()
        .id(row_id.clone())
        .debug_selector(move || row_id.clone())
        .flex()
        .flex_col()
        .gap(px(8.0))
        .py(px(10.0))
        .when(divided, |row| {
            row.border_b(px(1.0)).border_color(hsla(colors.border, 0.6))
        })
        .child(top)
        .child(chips);
    if let Some(sudo) = data.sudo.as_ref() {
        row = row.child(sudo_toggle(page, sudo, cx));
    }
    row.child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(protected_switch)
            .child(clear_button),
    )
}

fn sudo_toggle(page: &mut McpSetting, data: &SudoSwitchData, cx: &mut Context<McpSetting>) -> Div {
    let theme = page.theme;
    let colors = theme.colors;
    let switch_id = format!("{HOST_SUDO_PREFIX}{}", data.host_id);
    let label = page.text(cx, keys::mcp::HOST_SUDO_LABEL);
    let disabled = page.state.saving || data.protected;
    let entity = cx.entity().downgrade();
    let host_id = data.host_id.clone();
    let host_name = data.host_name.clone();
    let selector = switch_id.clone();
    let control = switch(
        switch_id,
        SwitchState {
            checked: data.checked,
            disabled,
            ..SwitchState::default()
        },
        theme,
        move |next, _, _, app| {
            let _ = entity.update(app, |this, cx| {
                this.request_host_sudo(host_id.clone(), host_name.clone(), next, cx);
            });
        },
    )
    .debug_selector(move || selector.clone())
    .flex_shrink_0()
    .accessibility_label(label.clone());
    let mut column = div().flex().flex_col().gap(px(2.0)).child(
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(control)
            .child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(hsla(colors.foreground, 1.0))
                    .child(label),
            ),
    );
    if let Some(note) = data.note.clone() {
        column = column.child(
            div()
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(note),
        );
    }
    column
}

fn protected_toggle(
    page: &mut McpSetting,
    data: &GrantRowData,
    cx: &mut Context<McpSetting>,
) -> Div {
    let theme = page.theme;
    let colors = theme.colors;
    let target = &data.target;
    let switch_id = format!("{}{}", data.protected_prefix, target.id());
    let label = page.text(cx, keys::mcp::PROTECTED);
    let description = page.text(cx, keys::mcp::PROTECTED_DESCRIPTION);
    let entity = cx.entity().downgrade();
    let target = match target {
        GrantTarget::Group(id) => GrantTarget::Group(id.clone()),
        GrantTarget::Host(id) => GrantTarget::Host(id.clone()),
    };
    let switch_id_for_selector = switch_id.clone();
    let control = switch(
        switch_id,
        SwitchState {
            checked: data.protected_own,
            disabled: page.state.saving,
            ..SwitchState::default()
        },
        theme,
        move |next, _, _, app| {
            let _ = entity.update(app, |this, cx| {
                this.apply_grant(target.protect(next), cx);
            });
        },
    )
    .debug_selector(move || switch_id_for_selector.clone())
    .flex_shrink_0()
    .accessibility_label(label.clone());
    div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(control)
        .child(
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(16.0))
                        .text_color(hsla(colors.foreground, 1.0))
                        .child(label),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .line_height(px(16.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(description),
                ),
        )
}

fn muted_line(page: &McpSetting, text: String, _cx: &mut Context<McpSetting>) -> Div {
    div()
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(hsla(page.theme.colors.muted_foreground, 1.0))
        .child(text)
}
