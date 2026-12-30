//! The default policy, capability, visibility and timeout controls.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Stateful, Window, div, px};
use tterm_core::config::mcp_file::McpSettings;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::mcp::McpAccessLevel;
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::components::settings_layout::{
    SettingsRowSpec, SettingsSectionSpec, settings_row, settings_section,
};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::McpSetting;
use super::state::{ACCESS_LEVELS, PolicyToggle};
use super::view::{SwitchRowSpec, level_key, option_chip, switch_row};
use super::{
    ACCESS_CEILING_PREFIX, ACCESS_CEILING_ROW_ID, ALLOW_LAUNCH_ROW_ID, ALLOW_LAUNCH_SWITCH_ID,
    APPROVAL_TIMEOUT_INPUT_ID, APPROVAL_TIMEOUT_ROW_ID, CAPABILITY_EXEC_ROW_ID,
    CAPABILITY_EXEC_SWITCH_ID, CAPABILITY_SESSIONS_ROW_ID, CAPABILITY_SESSIONS_SWITCH_ID,
    CAPABILITY_SFTP_ROW_ID, CAPABILITY_SFTP_SWITCH_ID, CAPABILITY_SUDO_ROW_ID,
    CAPABILITY_SUDO_SWITCH_ID, CAPABILITY_TUNNELS_ROW_ID, CAPABILITY_TUNNELS_SWITCH_ID,
    CAPABILITY_UI_HANDOFF_ROW_ID, CAPABILITY_UI_HANDOFF_SWITCH_ID, DEFAULT_ACCESS_PREFIX,
    DEFAULT_ACCESS_ROW_ID, EXPOSE_ADDRESSES_ROW_ID, EXPOSE_ADDRESSES_SWITCH_ID,
    LOCAL_SESSIONS_ROW_ID, LOCAL_SESSIONS_SWITCH_ID, POLICY_SECTION_ID,
};

pub(super) fn render(
    page: &mut McpSetting,
    window: &mut Window,
    settings: &McpSettings,
    typography: UiTypography,
    cx: &mut Context<McpSetting>,
) -> Stateful<Div> {
    page.ensure_timeout_input(window, cx);
    let mut rows = Vec::new();
    rows.push(
        level_row(
            page,
            LevelRow {
                row_id: DEFAULT_ACCESS_ROW_ID,
                title_key: keys::mcp::DEFAULT_ACCESS,
                description_key: keys::mcp::DEFAULT_ACCESS_DESCRIPTION,
                selected: settings.default_access,
                prefix: DEFAULT_ACCESS_PREFIX,
                on_pick: McpSetting::set_default_access,
            },
            typography,
            cx,
        )
        .into_any_element(),
    );
    rows.push(
        level_row(
            page,
            LevelRow {
                row_id: ACCESS_CEILING_ROW_ID,
                title_key: keys::mcp::ACCESS_CEILING,
                description_key: keys::mcp::ACCESS_CEILING_DESCRIPTION,
                selected: settings.access_ceiling,
                prefix: ACCESS_CEILING_PREFIX,
                on_pick: McpSetting::set_access_ceiling,
            },
            typography,
            cx,
        )
        .into_any_element(),
    );
    let capabilities = [
        (
            CAPABILITY_EXEC_ROW_ID,
            CAPABILITY_EXEC_SWITCH_ID,
            keys::mcp::CAPABILITY_EXEC,
            PolicyToggle::Exec,
            settings.capabilities.exec,
        ),
        (
            CAPABILITY_SFTP_ROW_ID,
            CAPABILITY_SFTP_SWITCH_ID,
            keys::mcp::CAPABILITY_SFTP,
            PolicyToggle::Sftp,
            settings.capabilities.sftp,
        ),
        (
            CAPABILITY_SESSIONS_ROW_ID,
            CAPABILITY_SESSIONS_SWITCH_ID,
            keys::mcp::CAPABILITY_SESSIONS,
            PolicyToggle::Sessions,
            settings.capabilities.sessions,
        ),
        (
            CAPABILITY_TUNNELS_ROW_ID,
            CAPABILITY_TUNNELS_SWITCH_ID,
            keys::mcp::CAPABILITY_TUNNELS,
            PolicyToggle::Tunnels,
            settings.capabilities.tunnels,
        ),
        (
            CAPABILITY_UI_HANDOFF_ROW_ID,
            CAPABILITY_UI_HANDOFF_SWITCH_ID,
            keys::mcp::CAPABILITY_UI_HANDOFF,
            PolicyToggle::UiHandoff,
            settings.capabilities.ui_handoff,
        ),
        (
            LOCAL_SESSIONS_ROW_ID,
            LOCAL_SESSIONS_SWITCH_ID,
            keys::mcp::LOCAL_SESSIONS_VISIBLE,
            PolicyToggle::LocalSessions,
            settings.local_sessions_visible,
        ),
        (
            EXPOSE_ADDRESSES_ROW_ID,
            EXPOSE_ADDRESSES_SWITCH_ID,
            keys::mcp::EXPOSE_ADDRESSES,
            PolicyToggle::ExposeAddresses,
            settings.expose_addresses,
        ),
        (
            ALLOW_LAUNCH_ROW_ID,
            ALLOW_LAUNCH_SWITCH_ID,
            keys::mcp::ALLOW_LAUNCH_FROM_BRIDGE,
            PolicyToggle::AllowLaunchFromBridge,
            settings.allow_launch_from_bridge,
        ),
    ];
    for (row_id, switch_id, title_key, toggle, checked) in capabilities {
        let description = match title_key {
            keys::mcp::LOCAL_SESSIONS_VISIBLE => keys::mcp::LOCAL_SESSIONS_VISIBLE_DESCRIPTION,
            keys::mcp::EXPOSE_ADDRESSES => keys::mcp::EXPOSE_ADDRESSES_DESCRIPTION,
            keys::mcp::ALLOW_LAUNCH_FROM_BRIDGE => keys::mcp::ALLOW_LAUNCH_FROM_BRIDGE_DESC,
            _ => keys::mcp::CAPABILITIES_DESCRIPTION,
        };
        let row = switch_row(
            page.theme,
            typography,
            SwitchRowSpec {
                row_id,
                switch_id,
                title: page.text(cx, title_key),
                description: page.text(cx, description),
                checked,
                disabled: page.state.saving,
            },
            move |this, next, cx| this.toggle_policy(toggle, next, cx),
            cx,
        );
        rows.push(row.into_any_element());
    }
    let sudo_row = switch_row(
        page.theme,
        typography,
        SwitchRowSpec {
            row_id: CAPABILITY_SUDO_ROW_ID,
            switch_id: CAPABILITY_SUDO_SWITCH_ID,
            title: page.text(cx, keys::mcp::CAPABILITY_SUDO),
            description: page.text(cx, keys::mcp::CAPABILITY_SUDO_DESC),
            checked: settings.capabilities.sudo,
            disabled: page.state.saving,
        },
        |this, next, cx| this.request_sudo_capability(next, cx),
        cx,
    );
    rows.push(sudo_row.into_any_element());
    rows.push(timeout_row(page, typography, cx).into_any_element());
    let section = settings_section(
        SettingsSectionSpec {
            id: POLICY_SECTION_ID,
            icon: Some(tterm_ui::components::icons::SHIELD),
            title: page.text(cx, keys::mcp::POLICY_TITLE),
            description: Some(page.text(cx, keys::mcp::POLICY_DESCRIPTION)),
            theme: page.theme,
            typography,
        },
        rows,
    );
    section.child(page.local_paths_section(window, cx))
}

struct LevelRow {
    row_id: &'static str,
    title_key: TranslationKey,
    description_key: TranslationKey,
    selected: McpAccessLevel,
    prefix: &'static str,
    on_pick: fn(&mut McpSetting, McpAccessLevel, &mut Context<McpSetting>),
}

fn level_row(
    page: &mut McpSetting,
    spec: LevelRow,
    typography: UiTypography,
    cx: &mut Context<McpSetting>,
) -> Stateful<Div> {
    let mut chips = div().flex().flex_wrap().gap(px(6.0));
    let disabled = page.state.saving;
    for level in ACCESS_LEVELS {
        let id = format!("{}{}", spec.prefix, level.as_str());
        let label = page.text(cx, level_key(level));
        let action = spec.on_pick;
        chips = chips.child(option_chip(
            page.theme,
            id,
            label,
            level == spec.selected,
            disabled,
            cx,
            move |this, _, cx| action(this, level, cx),
        ));
    }
    settings_row(SettingsRowSpec {
        id: spec.row_id,
        title: page.text(cx, spec.title_key),
        description: Some(page.text(cx, spec.description_key)),
        icon: None,
        action: None,
        body: Some(chips.into_any_element()),
        theme: page.theme,
        typography,
    })
}

fn timeout_row(
    page: &mut McpSetting,
    typography: UiTypography,
    cx: &mut Context<McpSetting>,
) -> Stateful<Div> {
    let theme = page.theme;
    let colors = theme.colors;
    let disabled = page.state.saving;
    let field = page.timeout.as_ref().map(|timeout| {
        input(
            &timeout.input,
            InputOptions {
                theme: Some(theme),
                disabled,
                height: 32.0,
                ..InputOptions::default()
            },
        )
        .id(APPROVAL_TIMEOUT_INPUT_ID)
        .debug_selector(|| APPROVAL_TIMEOUT_INPUT_ID.to_string())
    });
    let unit = page.text(cx, keys::mcp::POLICY_APPROVAL_TIMEOUT_UNIT);
    let range = page.text(cx, keys::mcp::POLICY_APPROVAL_TIMEOUT_RANGE);
    let mut body = div().flex().items_center().gap(px(8.0));
    if let Some(field) = field {
        body = body.child(div().w(px(96.0)).child(field));
    }
    body = body
        .child(
            div()
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(unit),
        )
        .child(
            div()
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(range),
        );
    settings_row(SettingsRowSpec {
        id: APPROVAL_TIMEOUT_ROW_ID,
        title: page.text(cx, keys::mcp::POLICY_APPROVAL_TIMEOUT),
        description: Some(page.text(cx, keys::mcp::POLICY_APPROVAL_TIMEOUT_DESCRIPTION)),
        icon: None,
        action: None,
        body: Some(body.into_any_element()),
        theme,
        typography,
    })
}
