//! The remote-access (SSH tunnel) section and its first-enable risk dialog.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, Role, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::card::card;
use tterm_ui::components::icons::GLOBE;
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::components::settings_layout::{
    SettingsRowSpec, SettingsSectionSpec, settings_row, settings_section,
};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::McpSetting;
use super::remote_lan_ops::MODE_LAN_HTTPS;
use super::remote_ops::ssh_tunnel_example;
use super::risk_view::{ConfirmationSpec, render_confirmation};
use super::view::{SwitchRowSpec, alert, switch_row};
use super::{
    REMOTE_ENABLE_ID, REMOTE_PORT_APPLY_ID, REMOTE_PORT_INPUT_ID, REMOTE_RISK_CANCEL_ID,
    REMOTE_RISK_CONFIRM_ID, REMOTE_RISK_DIALOG_ID, REMOTE_SECTION_ID, REMOTE_SSH_COPY_ID,
    REMOTE_STATUS_ID, REMOTE_TOKEN_COPY_ID, REMOTE_TOKEN_ROTATE_ID,
};

impl McpSetting {
    /// The remote-access section with switch, status, port, token and SSH hint.
    pub(super) fn remote_section(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.ensure_remote_port_input(window, cx);
        self.sync_remote_port_input(window, cx);
        let typography = self.typography(cx);
        let theme = self.theme;
        let Some(settings) = self.state.settings.clone() else {
            return div().id(REMOTE_SECTION_ID);
        };
        let saving = self.state.saving;
        let enable_row = switch_row(
            theme,
            typography,
            SwitchRowSpec {
                row_id: "settings-mcp-remote-enable-row",
                switch_id: REMOTE_ENABLE_ID,
                title: self.text(cx, keys::mcp::REMOTE_ENABLE_LABEL),
                description: self.text(cx, keys::mcp::REMOTE_ENABLE_DESC),
                checked: settings.remote_access.enabled,
                disabled: saving,
            },
            |this, next, cx| this.request_remote_toggle(next, cx),
            cx,
        );
        let mut rows: Vec<AnyElement> = vec![enable_row.into_any_element()];
        rows.push(self.status_card(cx));
        rows.push(self.remote_mode_row(&settings.remote_access.mode, saving, typography, cx));
        rows.push(self.port_row(saving, typography, cx));
        rows.push(self.token_row(saving, typography, cx));
        if settings.remote_access.mode == MODE_LAN_HTTPS {
            rows.extend(self.remote_lan_rows(window, saving, typography, cx));
        } else {
            rows.push(self.ssh_row(settings.remote_access.port, saving, cx));
        }
        let error = self
            .state
            .remote_error
            .clone()
            .or_else(|| self.state.remote_status.last_error.clone());
        if let Some(error) = error {
            rows.push(alert(theme, "settings-mcp-remote-error", &error).into_any_element());
        }
        if let Some(error) = self.state.remote_port_error.clone() {
            rows.push(alert(theme, "settings-mcp-remote-port-error", &error).into_any_element());
        }
        let title = self.text(cx, keys::mcp::REMOTE_TITLE);
        let description = self.text(cx, keys::mcp::REMOTE_DESCRIPTION);
        settings_section(
            SettingsSectionSpec {
                id: REMOTE_SECTION_ID,
                icon: Some(GLOBE),
                title,
                description: Some(description),
                theme,
                typography,
            },
            rows,
        )
    }

    /// The first-enable risk confirmation for remote access.
    pub(super) fn remote_risk_dialog(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let spec = ConfirmationSpec {
            dialog_id: REMOTE_RISK_DIALOG_ID,
            trap_id: "settings-mcp-remote-risk-trap",
            cancel_id: REMOTE_RISK_CANCEL_ID,
            confirm_id: REMOTE_RISK_CONFIRM_ID,
            scroll_id: "settings-mcp-remote-risk-body-scroll",
            body_id: "settings-mcp-remote-risk-body",
            title: self.text(cx, keys::mcp::REMOTE_RISK_TITLE),
            description: self.text(cx, keys::mcp::REMOTE_RISK_BODY),
            cancel_label: self.text(cx, keys::mcp::RISK_CANCEL),
            confirm_label: self.text(cx, keys::mcp::REMOTE_RISK_CONFIRM),
            confirm_variant: Variant::Default,
            on_cancel: McpSetting::cancel_remote_risk,
            on_confirm: McpSetting::confirm_remote_risk,
        };
        render_confirmation(self, window, spec, cx)
    }

    fn status_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let status = self.state.remote_status.clone();
        let text = if status.listening {
            let url = status.url.unwrap_or_default();
            self.text_argument(
                cx,
                keys::mcp::REMOTE_STATUS_LISTENING,
                "url",
                ArgumentValue::Text(url.as_str()),
            )
        } else {
            self.text(cx, keys::mcp::REMOTE_STATUS_STOPPED)
        };
        let color = if status.listening {
            theme.colors.success
        } else {
            theme.colors.muted_foreground
        };
        let line = div()
            .id(REMOTE_STATUS_ID)
            .debug_selector(|| REMOTE_STATUS_ID.to_string())
            .text_size(px(12.0))
            .line_height(px(18.0))
            .text_color(hsla(color, 1.0))
            .child(text);
        card(theme).p(px(12.0)).child(line).into_any_element()
    }

    fn port_row(
        &mut self,
        disabled: bool,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let label = self.text(cx, keys::mcp::AUDIT_APPLY);
        let apply = action_button(
            REMOTE_PORT_APPLY_ID,
            label,
            Variant::Outline,
            disabled,
            theme,
            McpSetting::apply_remote_port,
            cx,
        );
        let mut body = div().flex().items_center().gap(px(8.0));
        if let Some(remote) = self.remote_port.as_ref() {
            let field = input(
                &remote.input,
                InputOptions {
                    theme: Some(theme),
                    disabled,
                    height: 32.0,
                    ..InputOptions::default()
                },
            )
            .id(REMOTE_PORT_INPUT_ID)
            .debug_selector(|| REMOTE_PORT_INPUT_ID.to_string());
            body = body.child(div().w(px(96.0)).child(field));
        }
        body = body.child(apply);
        settings_row(SettingsRowSpec {
            id: "settings-mcp-remote-port-row",
            title: self.text(cx, keys::mcp::REMOTE_PORT_LABEL),
            description: Some(self.text(cx, keys::mcp::REMOTE_PORT_DESC)),
            icon: None,
            action: None,
            body: Some(body.into_any_element()),
            theme,
            typography,
        })
        .into_any_element()
    }

    fn token_row(
        &mut self,
        disabled: bool,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let preview = self
            .state
            .remote_token_preview
            .clone()
            .unwrap_or_else(|| "••••".to_string());
        let copy_label = self.text(cx, keys::mcp::REMOTE_TOKEN_COPY);
        let copy = action_button(
            REMOTE_TOKEN_COPY_ID,
            copy_label,
            Variant::Outline,
            disabled,
            theme,
            McpSetting::copy_remote_token,
            cx,
        );
        let rotate_label = self.text(cx, keys::mcp::REMOTE_TOKEN_ROTATE);
        let rotate = action_button(
            REMOTE_TOKEN_ROTATE_ID,
            rotate_label,
            Variant::Outline,
            disabled,
            theme,
            McpSetting::rotate_remote_token,
            cx,
        );
        let mut controls = div().flex().items_center().gap(px(8.0));
        controls = controls.child(copy).child(rotate);
        if self.state.remote_token_copied {
            let copied = self.text(cx, keys::mcp::REMOTE_TOKEN_COPIED);
            let copied_text = div()
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(hsla(theme.colors.success, 1.0))
                .child(copied);
            controls = controls.child(copied_text);
        }
        let preview_text = div()
            .font_family("monospace")
            .text_size(px(12.0))
            .line_height(px(18.0))
            .child(preview);
        let body = div().flex().flex_col().gap(px(6.0));
        let body = body.child(preview_text).child(controls);
        settings_row(SettingsRowSpec {
            id: "settings-mcp-remote-token-row",
            title: self.text(cx, keys::mcp::REMOTE_TOKEN_LABEL),
            description: None,
            icon: None,
            action: None,
            body: Some(body.into_any_element()),
            theme,
            typography,
        })
        .into_any_element()
    }

    fn ssh_row(&mut self, port: u16, disabled: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let typography = self.typography(cx);
        let label = self.text(cx, keys::mcp::REMOTE_SSH_EXAMPLE_COPY);
        let copy = action_button(
            REMOTE_SSH_COPY_ID,
            label,
            Variant::Outline,
            disabled,
            theme,
            McpSetting::copy_ssh_tunnel_command,
            cx,
        );
        let command = div()
            .flex_1()
            .min_w(px(0.0))
            .font_family("monospace")
            .text_size(px(12.0))
            .line_height(px(18.0))
            .truncate()
            .child(ssh_tunnel_example(port));
        let body = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .child(command)
            .child(div().flex_none().child(copy));
        settings_row(SettingsRowSpec {
            id: "settings-mcp-remote-ssh-row",
            title: self.text(cx, keys::mcp::REMOTE_SSH_EXAMPLE_LABEL),
            description: None,
            icon: None,
            action: None,
            body: Some(body.into_any_element()),
            theme,
            typography,
        })
        .into_any_element()
    }
}

fn action_button(
    id: &'static str,
    label: String,
    variant: Variant,
    disabled: bool,
    theme: Theme,
    action: fn(&mut McpSetting, &mut Context<McpSetting>),
    cx: &mut Context<McpSetting>,
) -> AnyElement {
    button(
        id,
        label.clone(),
        variant,
        ButtonSize::Xs,
        ButtonState {
            disabled,
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(move || id.to_string())
    .role(Role::Button)
    .aria_label(label)
    .on_click(cx.listener(move |this, _, _, cx| action(this, cx)))
    .into_any_element()
}
