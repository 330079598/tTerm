//! The host and group grant tree page: policy baseline, toolbar, batch
//! actions and the tree of groups and hosts.

#[path = "grants_controls.rs"]
mod controls;
#[path = "grants_tree.rs"]
mod tree;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, ClickEvent, Context, Div, FontWeight, MouseButton, Role, Stateful, Window, div, px,
};
use tterm_core::config::mcp_file::{McpGrants, McpSettings};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::mcp::policy::effective_level;
use tterm_core::mcp::{ClientNarrowing, HostGrant, McpAccessLevel};
use tterm_core::profiles::launch::McpHostRecord;
use tterm_core::profiles::types::ProfileGroup;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::card::card;
use tterm_ui::components::icons::FOLDER_TREE;
use tterm_ui::components::search_input::{SearchClearButton, SearchInputOptions, search_input};
use tterm_ui::components::settings_layout::{SettingsSectionSpec, settings_section};
use tterm_ui::components::tabs::segmented::{Segment, SegmentedControl};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::McpSetting;
use super::grants_state::{
    GrantLevelMenuTarget, GrantTree, GrantTreeQuery, GrantsFilter, build_grant_tree,
    collect_tree_host_ids,
};
use super::state::{ACCESS_LEVELS, McpSubTab};
use super::view::level_key;
use super::{
    GRANTS_BASELINE_EDIT_POLICY_ID, GRANTS_BASELINE_ID, GRANTS_BATCH_INHERIT_ID,
    GRANTS_BATCH_LEVEL_PREFIX, GRANTS_BATCH_LEVEL_TRIGGER_ID, GRANTS_BATCH_PROTECT_ID,
    GRANTS_BATCH_SUDO_OFF_ID, GRANTS_BATCH_SUDO_ON_ID, GRANTS_BATCH_UNPROTECT_ID,
    GRANTS_CLEAR_SELECTION_ID, GRANTS_COLLAPSE_ALL_ID, GRANTS_EXPAND_ALL_ID, GRANTS_FILTER_PREFIX,
    GRANTS_MATCH_COUNT_ID, GRANTS_SEARCH_CLEAR_ID, GRANTS_SEARCH_EMPTY_ID, GRANTS_SEARCH_INPUT_ID,
    GRANTS_SECTION_ID, GRANTS_SELECT_ALL_ID, GRANTS_SELECTION_BAR_ID, HOSTS_LIST_ID,
};

/// The height shared by the toolbar controls.
const CONTROL_HEIGHT: f32 = 32.0;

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

pub(super) fn render(
    page: &mut McpSetting,
    window: &mut Window,
    settings: &McpSettings,
    typography: UiTypography,
    cx: &mut Context<McpSetting>,
) -> Stateful<Div> {
    page.ensure_grants_search_input(window, cx);
    let theme = page.theme;
    let grants = page.state.grants.clone();
    let groups = page.state.groups.clone();
    let hosts = page.state.hosts.clone();
    let tree = build_grant_tree(&GrantTreeQuery {
        groups: &groups,
        hosts: &hosts,
        grants: &grants,
        default_access: settings.default_access,
        access_ceiling: settings.access_ceiling,
        query: &page.state.grants_ui.query,
        filter: page.state.grants_ui.filter,
    });
    let mut content = div().flex().flex_col().gap(px(12.0)).on_mouse_down(
        MouseButton::Left,
        cx.listener(|this, _, _, cx| {
            if this.state.grants_ui.close_level_menu() {
                cx.notify();
            }
        }),
    );
    content = content.child(baseline_strip(page, settings, cx));
    content = content.child(toolbar(page, &tree, &groups, cx));
    if !page.state.grants_ui.selected_host_ids.is_empty() {
        content = content.child(selection_bar(page, cx));
    }
    content = content.child(body(page, &hosts, &groups, &tree, &grants, settings, cx));
    settings_section(
        SettingsSectionSpec {
            id: GRANTS_SECTION_ID,
            icon: Some(FOLDER_TREE),
            title: page.text(cx, keys::mcp::GRANTS_TITLE),
            description: Some(page.text(cx, keys::mcp::GRANTS_DESCRIPTION)),
            theme,
            typography,
        },
        vec![content.into_any_element()],
    )
}

fn baseline_strip(
    page: &McpSetting,
    settings: &McpSettings,
    cx: &mut Context<McpSetting>,
) -> Stateful<Div> {
    let colors = page.theme.colors;
    let default_label = page.text(cx, level_key(settings.default_access));
    let ceiling_label = page.text(cx, level_key(settings.access_ceiling));
    let sudo_key = if settings.capabilities.sudo {
        keys::mcp::GRANTS_BASELINE_SUDO_ON
    } else {
        keys::mcp::GRANTS_BASELINE_SUDO_OFF
    };
    let sudo_label = page.text(cx, sudo_key);
    let arguments = [
        ("default", ArgumentValue::Text(default_label.as_str())),
        ("ceiling", ArgumentValue::Text(ceiling_label.as_str())),
        ("sudo", ArgumentValue::Text(sudo_label.as_str())),
    ];
    let summary = page.translated(
        cx,
        TranslationRequest::new(keys::mcp::GRANTS_BASELINE_SUMMARY).arguments(&arguments),
    );
    let edit = action_button(
        page,
        ActionButtonSpec {
            id: GRANTS_BASELINE_EDIT_POLICY_ID.to_string(),
            label: page.text(cx, keys::mcp::GRANTS_BASELINE_EDIT_POLICY),
            variant: Variant::Ghost,
            size: ButtonSize::Xs,
            disabled: false,
        },
        |this, cx| this.select_tab(McpSubTab::Policy, cx),
        cx,
    );
    div()
        .id(GRANTS_BASELINE_ID)
        .debug_selector(|| GRANTS_BASELINE_ID.to_string())
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.border, 1.0))
        .bg(hsla(colors.muted, 0.35))
        .px(px(12.0))
        .py(px(8.0))
        .child(
            div()
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(hsla(colors.foreground, 1.0))
                .child(summary),
        )
        .child(edit)
}

fn toolbar(
    page: &McpSetting,
    tree: &GrantTree,
    groups: &[ProfileGroup],
    cx: &mut Context<McpSetting>,
) -> Div {
    let theme = page.theme;
    let colors = theme.colors;
    let alpha = theme.card_alpha();
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .p(px(16.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.border, if alpha < 1.0 { 0.55 } else { 1.0 }))
        .bg(hsla(colors.card, alpha))
        .text_color(hsla(colors.card_foreground, 1.0))
        .child(toolbar_top_row(page, tree, groups, cx))
        .child(filter_row(page, tree, cx))
}

fn toolbar_top_row(
    page: &McpSetting,
    tree: &GrantTree,
    groups: &[ProfileGroup],
    cx: &mut Context<McpSetting>,
) -> Div {
    let visible_ids = collect_tree_host_ids(tree);
    let all_selected = !visible_ids.is_empty()
        && visible_ids
            .iter()
            .all(|id| page.state.grants_ui.selected_host_ids.contains(id));
    let select_disabled = visible_ids.is_empty() || all_selected;
    let no_nodes = groups.is_empty() && tree.ungrouped.is_empty();
    let select_all = action_button(
        page,
        ActionButtonSpec {
            id: GRANTS_SELECT_ALL_ID.to_string(),
            label: page.text(cx, keys::mcp::GRANTS_SELECT_ALL),
            variant: Variant::Outline,
            size: ButtonSize::Sm,
            disabled: select_disabled,
        },
        move |this, cx| {
            this.state.grants_ui.set_hosts_selected(&visible_ids, true);
            cx.notify();
        },
        cx,
    );
    let expand = action_button(
        page,
        ActionButtonSpec {
            id: GRANTS_EXPAND_ALL_ID.to_string(),
            label: page.text(cx, keys::mcp::GRANTS_EXPAND_ALL),
            variant: Variant::Ghost,
            size: ButtonSize::Sm,
            disabled: no_nodes,
        },
        |this, cx| {
            this.state.grants_ui.expand_all();
            cx.notify();
        },
        cx,
    );
    let collapse_groups = groups.to_vec();
    let collapse = action_button(
        page,
        ActionButtonSpec {
            id: GRANTS_COLLAPSE_ALL_ID.to_string(),
            label: page.text(cx, keys::mcp::GRANTS_COLLAPSE_ALL),
            variant: Variant::Ghost,
            size: ButtonSize::Sm,
            disabled: no_nodes,
        },
        move |this, cx| {
            this.state.grants_ui.collapse_all(&collapse_groups);
            cx.notify();
        },
        cx,
    );
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .child(search_field(page, cx))
        .child(select_all)
        .child(expand)
        .child(collapse)
}

fn search_field(page: &McpSetting, cx: &mut Context<McpSetting>) -> Stateful<Div> {
    let theme = page.theme;
    let mut field = div().flex_1().min_w(px(220.0));
    if let Some(input_state) = &page.grants_search {
        let clear = (!input_state.read(cx).value().is_empty()).then(|| SearchClearButton {
            id: GRANTS_SEARCH_CLEAR_ID,
            aria_label: page.text(cx, keys::TAB_CLEAR),
            on_click: Box::new(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.clear_grants_search(window, cx);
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
    field
        .id(GRANTS_SEARCH_INPUT_ID)
        .debug_selector(|| GRANTS_SEARCH_INPUT_ID.to_string())
}

fn filter_row(page: &McpSetting, tree: &GrantTree, cx: &mut Context<McpSetting>) -> Div {
    let theme = page.theme;
    let colors = theme.colors;
    let saving = page.state.saving;
    let mut chips =
        SegmentedControl::compact("settings-mcp-grants-filters", theme, page.typography(cx));
    for filter in GrantsFilter::ALL {
        let id = format!("{GRANTS_FILTER_PREFIX}{}", filter.as_str());
        let label = page.text(cx, filter_label_key(filter));
        chips = chips.option(
            Segment::new(id, label, page.state.grants_ui.filter == filter).disabled(saving),
            cx.listener(move |this, _, _, cx| this.set_grants_filter(filter, cx)),
        );
    }
    let shown = tree.matched_hosts.to_string();
    let total = tree.total_hosts.to_string();
    let arguments = [
        ("shown", ArgumentValue::Text(shown.as_str())),
        ("total", ArgumentValue::Text(total.as_str())),
    ];
    let count = page.translated(
        cx,
        TranslationRequest::new(keys::mcp::GRANTS_MATCH_COUNT).arguments(&arguments),
    );
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(chips)
        .child(
            div()
                .id(GRANTS_MATCH_COUNT_ID)
                .debug_selector(|| GRANTS_MATCH_COUNT_ID.to_string())
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(count),
        )
}

fn filter_label_key(filter: GrantsFilter) -> TranslationKey {
    match filter {
        GrantsFilter::All => keys::mcp::GRANTS_FILTER_ALL,
        GrantsFilter::Exposed => keys::mcp::GRANTS_FILTER_EXPOSED,
        GrantsFilter::Overridden => keys::mcp::GRANTS_FILTER_OVERRIDDEN,
        GrantsFilter::Protected => keys::mcp::GRANTS_FILTER_PROTECTED,
        GrantsFilter::SudoEnabled => keys::mcp::GRANTS_FILTER_SUDO,
    }
}

fn selection_bar(page: &McpSetting, cx: &mut Context<McpSetting>) -> Stateful<Div> {
    let colors = page.theme.colors;
    let selected_count = page.state.grants_ui.selected_host_ids.len();
    let count_label = page.translated(
        cx,
        TranslationRequest::new(keys::mcp::GRANTS_SELECTED_COUNT).count(selected_count as f64),
    );
    let clear = action_button(
        page,
        ActionButtonSpec {
            id: GRANTS_CLEAR_SELECTION_ID.to_string(),
            label: page.text(cx, keys::mcp::GRANTS_CLEAR_SELECTION),
            variant: Variant::Ghost,
            size: ButtonSize::Xs,
            disabled: false,
        },
        |this, cx| {
            this.state.grants_ui.clear_selection();
            cx.notify();
        },
        cx,
    );
    div()
        .id(GRANTS_SELECTION_BAR_ID)
        .debug_selector(|| GRANTS_SELECTION_BAR_ID.to_string())
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.border, 1.0))
        .bg(hsla(colors.muted, 0.4))
        .px(px(14.0))
        .py(px(10.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .font_weight(FontWeight(500.0))
                        .child(count_label),
                )
                .child(clear),
        )
        .child(batch_controls(page, cx))
}

fn uniform_selected_override(page: &McpSetting) -> Option<Option<McpAccessLevel>> {
    let mut levels = page
        .state
        .grants_ui
        .selected_host_ids
        .iter()
        .map(|id| page.state.grants.hosts.get(id).copied());
    let first = levels.next()?;
    if levels.all(|level| level == first) {
        Some(first)
    } else {
        None
    }
}

fn batch_controls(page: &McpSetting, cx: &mut Context<McpSetting>) -> Div {
    let saving = page.state.saving;
    let uniform = uniform_selected_override(page);
    let mut options = Vec::with_capacity(ACCESS_LEVELS.len() + 1);
    options.push(controls::LevelMenuOption {
        id: GRANTS_BATCH_INHERIT_ID.to_string(),
        label: page.text(cx, keys::mcp::GRANTS_BATCH_INHERIT),
        selected: uniform == Some(None),
        on_pick: Box::new(|this, cx| this.batch_set_level(None, cx)),
    });
    for level in ACCESS_LEVELS {
        options.push(controls::LevelMenuOption {
            id: format!("{GRANTS_BATCH_LEVEL_PREFIX}{}", level.as_str()),
            label: page.text(cx, level_key(level)),
            selected: uniform == Some(Some(level)),
            on_pick: Box::new(move |this, cx| this.batch_set_level(Some(level), cx)),
        });
    }
    let dropdown = controls::level_dropdown(
        page,
        controls::LevelDropdownSpec {
            trigger_id: GRANTS_BATCH_LEVEL_TRIGGER_ID.to_string(),
            label: page.text(cx, keys::mcp::GRANTS_BATCH_LEVEL),
            emphasized: false,
            disabled: saving,
            target: GrantLevelMenuTarget::Batch,
            options,
        },
        cx,
    );
    let (eligible_sudo, _skipped) = page.selected_sudo_eligibility();
    let protect = action_button(
        page,
        ActionButtonSpec {
            id: GRANTS_BATCH_PROTECT_ID.to_string(),
            label: page.text(cx, keys::mcp::GRANTS_BATCH_PROTECT),
            variant: Variant::Outline,
            size: ButtonSize::Xs,
            disabled: saving,
        },
        |this, cx| this.batch_set_protected(true, cx),
        cx,
    );
    let unprotect = action_button(
        page,
        ActionButtonSpec {
            id: GRANTS_BATCH_UNPROTECT_ID.to_string(),
            label: page.text(cx, keys::mcp::GRANTS_BATCH_UNPROTECT),
            variant: Variant::Outline,
            size: ButtonSize::Xs,
            disabled: saving,
        },
        |this, cx| this.batch_set_protected(false, cx),
        cx,
    );
    let sudo_on = action_button(
        page,
        ActionButtonSpec {
            id: GRANTS_BATCH_SUDO_ON_ID.to_string(),
            label: page.text(cx, keys::mcp::GRANTS_BATCH_SUDO_ON),
            variant: Variant::Outline,
            size: ButtonSize::Xs,
            disabled: saving || eligible_sudo.is_empty(),
        },
        |this, cx| this.request_batch_sudo(true, cx),
        cx,
    );
    let sudo_off = action_button(
        page,
        ActionButtonSpec {
            id: GRANTS_BATCH_SUDO_OFF_ID.to_string(),
            label: page.text(cx, keys::mcp::GRANTS_BATCH_SUDO_OFF),
            variant: Variant::Outline,
            size: ButtonSize::Xs,
            disabled: saving,
        },
        |this, cx| this.request_batch_sudo(false, cx),
        cx,
    );
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.0))
        .child(dropdown)
        .child(protect)
        .child(unprotect)
        .child(sudo_on)
        .child(sudo_off)
}

fn body(
    page: &mut McpSetting,
    hosts: &[McpHostRecord],
    groups: &[ProfileGroup],
    tree: &GrantTree,
    grants: &McpGrants,
    settings: &McpSettings,
    cx: &mut Context<McpSetting>,
) -> AnyElement {
    let theme = page.theme;
    if hosts.is_empty() && groups.is_empty() {
        let text = page.text(cx, keys::mcp::NO_HOSTS);
        return card(theme)
            .id(HOSTS_LIST_ID)
            .debug_selector(|| HOSTS_LIST_ID.to_string())
            .p(px(14.0))
            .child(muted_line(theme, text))
            .into_any_element();
    }
    if page.state.grants_ui.is_filtering() && tree.roots.is_empty() && tree.ungrouped.is_empty() {
        return search_empty(page, cx).into_any_element();
    }
    let sudo_global_enabled = page
        .state
        .settings
        .as_ref()
        .is_some_and(|settings| settings.capabilities.sudo);
    tree::render_tree(
        page,
        &tree::TreeRenderContext {
            tree,
            all_groups: groups,
            all_hosts: hosts,
            grants,
            default_access: settings.default_access,
            access_ceiling: settings.access_ceiling,
            sudo_global_enabled,
        },
        cx,
    )
    .into_any_element()
}

fn search_empty(page: &McpSetting, cx: &mut Context<McpSetting>) -> Stateful<Div> {
    let colors = page.theme.colors;
    let title = page.text(cx, keys::mcp::GRANTS_SEARCH_EMPTY);
    let description = page.text(cx, keys::mcp::GRANTS_SEARCH_EMPTY_DESCRIPTION);
    div()
        .id(GRANTS_SEARCH_EMPTY_ID)
        .debug_selector(|| GRANTS_SEARCH_EMPTY_ID.to_string())
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(4.0))
        .px(px(16.0))
        .py(px(32.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.border, 1.0))
        .text_color(hsla(colors.muted_foreground, 1.0))
        .child(
            div()
                .text_size(px(14.0))
                .line_height(px(18.0))
                .font_weight(FontWeight(500.0))
                .text_color(hsla(colors.foreground, 1.0))
                .child(title),
        )
        .child(
            div()
                .mt(px(4.0))
                .text_size(px(12.0))
                .line_height(px(16.0))
                .child(description),
        )
}

fn muted_line(theme: Theme, text: String) -> Div {
    div()
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(hsla(theme.colors.muted_foreground, 1.0))
        .child(text)
}

struct ActionButtonSpec {
    id: String,
    label: String,
    variant: Variant,
    size: ButtonSize,
    disabled: bool,
}

fn action_button(
    page: &McpSetting,
    spec: ActionButtonSpec,
    on_click: impl Fn(&mut McpSetting, &mut Context<McpSetting>) + 'static,
    cx: &mut Context<McpSetting>,
) -> Stateful<Div> {
    let theme = page.theme;
    let disabled = spec.disabled;
    let selector_id = spec.id.clone();
    let label = spec.label.clone();
    let mut view = button(
        spec.id,
        spec.label,
        spec.variant,
        spec.size,
        ButtonState {
            disabled,
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(move || selector_id.clone())
    .role(Role::Button)
    .aria_label(label);
    if !disabled {
        view = view.on_click(cx.listener(move |this, _, _, cx| on_click(this, cx)));
    }
    view
}
