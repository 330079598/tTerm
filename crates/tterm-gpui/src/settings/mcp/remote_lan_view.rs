//! The LAN HTTPS mode switch, bind address, CIDR allowlist and certificate
//! controls under the MCP remote-access section.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, Role, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::components::settings_layout::{SettingsRowSpec, settings_row};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::McpSetting;
use super::remote_lan_ops::{MODE_LAN_HTTPS, MODE_SSH_TUNNEL};
use super::view::alert;
use super::{
    REMOTE_BIND_INPUT_ID, REMOTE_CERT_EXPORT_CA_ID, REMOTE_CERT_FINGERPRINT_ID,
    REMOTE_CERT_GENERATE_ID, REMOTE_CERT_IMPORT_ID, REMOTE_CIDRS_INPUT_ID, REMOTE_LAN_APPLY_ID,
    REMOTE_MODE_LAN_ID, REMOTE_MODE_SSH_ID,
};

impl McpSetting {
    /// The remote transport mode row with the SSH and LAN choices.
    pub(super) fn remote_mode_row(
        &mut self,
        mode: &str,
        disabled: bool,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let mut buttons = div().flex().items_center();
        for (id, choice, key) in [
            (
                REMOTE_MODE_SSH_ID,
                MODE_SSH_TUNNEL,
                keys::mcp::REMOTE_MODE_SSH_TUNNEL,
            ),
            (
                REMOTE_MODE_LAN_ID,
                MODE_LAN_HTTPS,
                keys::mcp::REMOTE_MODE_LAN_HTTPS,
            ),
        ] {
            let label = self.text(cx, key);
            let variant = if mode == choice {
                Variant::Default
            } else {
                Variant::Outline
            };
            let button = button_base(id, &label, variant, disabled, theme);
            let button = button
                .aria_label(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_remote_mode(choice, cx);
                }));
            buttons = buttons.child(button);
        }
        let buttons = buttons.gap(px(8.0));
        settings_row(SettingsRowSpec {
            id: "settings-mcp-remote-mode-row",
            title: self.text(cx, keys::mcp::REMOTE_MODE_LABEL),
            description: None,
            icon: None,
            action: None,
            body: Some(buttons.into_any_element()),
            theme,
            typography,
        })
        .into_any_element()
    }

    /// The LAN HTTPS configuration, certificate and feedback rows.
    pub(super) fn remote_lan_rows(
        &mut self,
        window: &mut Window,
        disabled: bool,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        self.ensure_remote_lan_inputs(window, cx);
        self.sync_remote_lan_inputs(window, cx);
        let theme = self.theme;
        let mut rows = Vec::new();

        let bind_title = self.text(cx, keys::mcp::REMOTE_BIND_LABEL);
        let bind_desc = self.text(cx, keys::mcp::REMOTE_BIND_DESC);
        let bind_body = self.remote_lan.as_ref().map(|lan| {
            let field = input(&lan.bind_address, lan_input_options(theme, disabled));
            let field = field
                .id(REMOTE_BIND_INPUT_ID)
                .debug_selector(|| REMOTE_BIND_INPUT_ID.to_string());
            div().w_full().child(field).into_any_element()
        });
        rows.push(
            settings_row(SettingsRowSpec {
                id: "settings-mcp-remote-bind-row",
                title: bind_title,
                description: Some(bind_desc),
                icon: None,
                action: None,
                body: bind_body,
                theme,
                typography,
            })
            .into_any_element(),
        );

        let cidrs_title = self.text(cx, keys::mcp::REMOTE_CIDRS_LABEL);
        let cidrs_desc = self.text(cx, keys::mcp::REMOTE_CIDRS_DESC);
        let apply_label = self.text(cx, keys::mcp::REMOTE_LAN_APPLY);
        let apply = outline_button(REMOTE_LAN_APPLY_ID, &apply_label, disabled, theme);
        let apply = apply
            .aria_label(apply_label)
            .on_click(cx.listener(|this, _, _, cx| this.apply_remote_lan_config(cx)));
        let cidrs_body = self.remote_lan.as_ref().map(|lan| {
            let field = input(&lan.cidrs, lan_input_options(theme, disabled));
            let field = field
                .id(REMOTE_CIDRS_INPUT_ID)
                .debug_selector(|| REMOTE_CIDRS_INPUT_ID.to_string());
            let field_box = div().flex_1().min_w(px(0.0)).child(field);
            let body = div().flex().items_center().gap(px(8.0));
            let body = body.child(field_box).child(div().flex_none().child(apply));
            body.into_any_element()
        });
        rows.push(
            settings_row(SettingsRowSpec {
                id: "settings-mcp-remote-cidrs-row",
                title: cidrs_title,
                description: Some(cidrs_desc),
                icon: None,
                action: None,
                body: cidrs_body,
                theme,
                typography,
            })
            .into_any_element(),
        );

        rows.push(self.certificate_row(disabled, typography, cx));
        let safety = self.text(cx, keys::mcp::REMOTE_LAN_NOTICE);
        rows.push(note_line(theme, false, safety));
        if let Some(notice) = self.state.remote_lan_notice.clone() {
            rows.push(note_line(theme, true, notice));
        }
        if let Some(error) = self.state.remote_lan_error.clone() {
            rows.push(alert(theme, "settings-mcp-remote-lan-error", &error).into_any_element());
        }
        rows
    }

    fn certificate_row(
        &mut self,
        disabled: bool,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let title = self.text(cx, keys::mcp::REMOTE_CERT_LABEL);
        let has_fingerprint = self.state.remote_tls_fingerprint.is_some();
        let fingerprint_text = match self.state.remote_tls_fingerprint.clone() {
            Some(fingerprint) => fingerprint,
            None => self.text(cx, keys::mcp::REMOTE_CERT_MISSING),
        };
        let color = if has_fingerprint {
            theme.colors.foreground
        } else {
            theme.colors.muted_foreground
        };
        let fingerprint = div().id(REMOTE_CERT_FINGERPRINT_ID);
        let fingerprint = fingerprint.debug_selector(|| REMOTE_CERT_FINGERPRINT_ID.to_string());
        let fingerprint = fingerprint.font_family("monospace").text_size(px(12.0));
        let fingerprint = fingerprint.line_height(px(18.0)).child(fingerprint_text);
        let fingerprint = fingerprint.text_color(hsla(color, 1.0));

        let generate_label = self.text(cx, keys::mcp::REMOTE_CERT_GENERATE);
        let generate = outline_button(REMOTE_CERT_GENERATE_ID, &generate_label, disabled, theme);
        let generate = generate
            .aria_label(generate_label)
            .on_click(cx.listener(|this, _, _, cx| this.generate_remote_cert(cx)));
        let export_label = self.text(cx, keys::mcp::REMOTE_CERT_EXPORT_CA);
        let export_disabled = disabled || !self.state.remote_tls_has_ca;
        let export = outline_button(
            REMOTE_CERT_EXPORT_CA_ID,
            &export_label,
            export_disabled,
            theme,
        );
        let export =
            export
                .aria_label(export_label)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.export_remote_ca_cert(window, cx);
                }));
        let import_label = self.text(cx, keys::mcp::REMOTE_CERT_IMPORT);
        let import = outline_button(REMOTE_CERT_IMPORT_ID, &import_label, disabled, theme);
        let import =
            import
                .aria_label(import_label)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.import_remote_cert(window, cx);
                }));
        let controls = div().flex().flex_wrap().items_center();
        let controls = controls
            .gap(px(8.0))
            .child(generate)
            .child(export)
            .child(import);
        let body = div().flex().flex_col();
        let body = body.gap(px(8.0)).child(fingerprint).child(controls);
        settings_row(SettingsRowSpec {
            id: "settings-mcp-remote-cert-row",
            title,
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

fn lan_input_options(theme: Theme, disabled: bool) -> InputOptions {
    InputOptions {
        theme: Some(theme),
        disabled,
        height: 32.0,
        ..InputOptions::default()
    }
}

fn note_line(theme: Theme, success: bool, text: String) -> AnyElement {
    let color = if success {
        theme.colors.success
    } else {
        theme.colors.muted_foreground
    };
    div()
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(hsla(color, 1.0))
        .child(text)
        .into_any_element()
}

fn button_base(
    id: &'static str,
    label: &str,
    variant: Variant,
    disabled: bool,
    theme: Theme,
) -> Stateful<Div> {
    button(
        id,
        label.to_string(),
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
}

fn outline_button(id: &'static str, label: &str, disabled: bool, theme: Theme) -> Stateful<Div> {
    button_base(id, label, Variant::Outline, disabled, theme)
}
