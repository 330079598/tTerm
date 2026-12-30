//! The MCP audit section shell: retention, filters, actions and errors.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, Role, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey};
use tterm_core::mcp::audit::AuditResult;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::card::card;
use tterm_ui::components::icons::LIST_CHECKS;
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::components::settings_layout::{
    SettingsRowSpec, SettingsSectionSpec, settings_row, settings_section,
};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::McpSetting;
use super::audit_table::{count_line, muted_text, table};
use super::view::{alert, option_chip};
use super::{
    AUDIT_APPLY_ID, AUDIT_CLEAR_ERROR_ID, AUDIT_CLEAR_ID, AUDIT_CLIENT_FILTER_ID,
    AUDIT_EXPORT_ERROR_ID, AUDIT_EXPORT_ID, AUDIT_FILTER_REMOTE_ID, AUDIT_HOST_FILTER_ID,
    AUDIT_LOAD_ERROR_ID, AUDIT_RESULT_FILTER_PREFIX, AUDIT_RETENTION_INPUT_ID,
    AUDIT_RETENTION_ROW_ID, AUDIT_SECTION_ID,
};

const RESULTS: [(AuditResult, TranslationKey); 4] = [
    (AuditResult::Success, keys::mcp::AUDIT_RESULT_SUCCESS),
    (AuditResult::Failure, keys::mcp::AUDIT_RESULT_FAILURE),
    (AuditResult::Denied, keys::mcp::AUDIT_RESULT_DENIED),
    (AuditResult::TimedOut, keys::mcp::AUDIT_RESULT_TIMED_OUT),
];

pub(super) fn render(
    page: &mut McpSetting,
    window: &mut Window,
    typography: UiTypography,
    cx: &mut Context<McpSetting>,
) -> Stateful<Div> {
    page.ensure_audit_inputs(window, cx);
    page.sync_audit_inputs(window, cx);
    let theme = page.theme;
    let retention = retention_row(page, typography, cx);
    let alerts = error_alerts(page, theme, cx);
    let mut content = card(theme)
        .p(px(14.0))
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(filters(page, cx))
        .child(actions(page, cx));
    for alert in alerts {
        content = content.child(alert);
    }
    if page.state.audit_loaded {
        content = content.child(count_line(page, theme, cx));
    }
    content = content.child(table(page, theme, cx));
    settings_section(
        SettingsSectionSpec {
            id: AUDIT_SECTION_ID,
            icon: Some(LIST_CHECKS),
            title: page.text(cx, keys::mcp::AUDIT_TITLE),
            description: Some(page.text(cx, keys::mcp::AUDIT_DESCRIPTION)),
            theme,
            typography,
        },
        vec![retention.into_any_element(), content.into_any_element()],
    )
}

fn retention_row(
    page: &mut McpSetting,
    typography: UiTypography,
    cx: &mut Context<McpSetting>,
) -> Stateful<Div> {
    let theme = page.theme;
    let disabled = page.state.saving;
    let field = page
        .audit_inputs
        .as_ref()
        .map(|inputs| inputs.retention.clone())
        .map(|retention| {
            input(
                &retention,
                InputOptions {
                    theme: Some(theme),
                    disabled,
                    height: 32.0,
                    ..InputOptions::default()
                },
            )
            .id(AUDIT_RETENTION_INPUT_ID)
            .debug_selector(|| AUDIT_RETENTION_INPUT_ID.to_string())
        });
    let unit = page.text(cx, keys::mcp::AUDIT_RETENTION_UNIT);
    let mut body = div().flex().items_center().gap(px(8.0));
    if let Some(field) = field {
        body = body.child(div().w(px(96.0)).child(field));
    }
    body = body.child(muted_text(theme, unit));
    settings_row(SettingsRowSpec {
        id: AUDIT_RETENTION_ROW_ID,
        title: page.text(cx, keys::mcp::AUDIT_RETENTION),
        description: Some(page.text(cx, keys::mcp::AUDIT_RETENTION_DESCRIPTION)),
        icon: None,
        action: None,
        body: Some(body.into_any_element()),
        theme,
        typography,
    })
}

fn filters(page: &mut McpSetting, cx: &mut Context<McpSetting>) -> Div {
    let theme = page.theme;
    let disabled = page.state.saving;
    let Some(inputs) = page.audit_inputs.as_ref() else {
        return div();
    };
    let host_input = inputs.host.clone();
    let client_input = inputs.client.clone();
    let host_field = input(
        &host_input,
        InputOptions {
            theme: Some(theme),
            disabled,
            height: 32.0,
            ..InputOptions::default()
        },
    )
    .id(AUDIT_HOST_FILTER_ID)
    .debug_selector(|| AUDIT_HOST_FILTER_ID.to_string());
    let client_field = input(
        &client_input,
        InputOptions {
            theme: Some(theme),
            disabled,
            height: 32.0,
            ..InputOptions::default()
        },
    )
    .id(AUDIT_CLIENT_FILTER_ID)
    .debug_selector(|| AUDIT_CLIENT_FILTER_ID.to_string());
    let host_label = page.text(cx, keys::mcp::AUDIT_FILTER_HOST);
    let client_label = page.text(cx, keys::mcp::AUDIT_FILTER_CLIENT);
    let result_label = page.text(cx, keys::mcp::AUDIT_FILTER_RESULT);
    let host_box = labeled_field(theme, host_label, host_field);
    let client_box = labeled_field(theme, client_label, client_field);
    let mut chips = div().flex().flex_wrap().items_center().gap(px(6.0));
    let all_label = page.text(cx, keys::mcp::AUDIT_FILTER_ALL);
    chips = chips.child(option_chip(
        theme,
        format!("{AUDIT_RESULT_FILTER_PREFIX}all"),
        all_label,
        page.state.audit_result_filter.is_none(),
        disabled,
        cx,
        move |this, _, cx| this.set_audit_result_filter(None, cx),
    ));
    for (result, key) in RESULTS {
        let label = page.text(cx, key);
        let selected = page.state.audit_result_filter == Some(result);
        chips = chips.child(option_chip(
            theme,
            format!("{AUDIT_RESULT_FILTER_PREFIX}{}", result.as_str()),
            label,
            selected,
            disabled,
            cx,
            move |this, _, cx| this.set_audit_result_filter(Some(result), cx),
        ));
    }
    let result_box = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(field_label(theme, result_label))
        .child(chips);
    let remote_label = page.text(cx, keys::mcp::AUDIT_FILTER_REMOTE);
    let remote_chip = option_chip(
        theme,
        AUDIT_FILTER_REMOTE_ID.to_string(),
        remote_label,
        page.state.audit_remote_only,
        disabled,
        cx,
        move |this, _, cx| this.toggle_audit_remote_only(cx),
    );
    div()
        .flex()
        .flex_wrap()
        .items_end()
        .gap(px(12.0))
        .child(host_box)
        .child(client_box)
        .child(result_box)
        .child(div().h(px(32.0)).flex().items_center().child(remote_chip))
}

fn labeled_field(theme: Theme, label: String, field: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(field_label(theme, label))
        .child(div().w(px(200.0)).child(field))
}

fn field_label(theme: Theme, label: String) -> Div {
    div()
        .text_size(px(11.0))
        .line_height(px(16.0))
        .text_color(hsla(theme.colors.muted_foreground, 1.0))
        .child(label)
}

fn actions(page: &mut McpSetting, cx: &mut Context<McpSetting>) -> Div {
    let theme = page.theme;
    let disabled = page.state.saving;
    let apply_label = page.text(cx, keys::mcp::AUDIT_APPLY);
    let clear_label = page.text(cx, keys::mcp::AUDIT_CLEAR);
    let export_label = page.text(cx, keys::mcp::AUDIT_EXPORT);
    let apply = action_button(
        AUDIT_APPLY_ID,
        apply_label,
        Variant::Outline,
        disabled,
        theme,
    )
    .on_click(cx.listener(|this, _, _, cx| this.apply_audit_filters(cx)));
    let clear = action_button(AUDIT_CLEAR_ID, clear_label, Variant::Ghost, disabled, theme)
        .on_click(cx.listener(|this, _, _, cx| this.request_clear_audit(cx)));
    let export = action_button(
        AUDIT_EXPORT_ID,
        export_label,
        Variant::Outline,
        disabled,
        theme,
    )
    .on_click(cx.listener(|this, _, window, cx| this.export_audit(window, cx)));
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .child(apply)
        .child(clear)
        .child(export)
}

fn action_button(
    id: &'static str,
    label: String,
    variant: Variant,
    disabled: bool,
    theme: Theme,
) -> Stateful<Div> {
    button(
        id,
        label.clone(),
        variant,
        ButtonSize::Sm,
        ButtonState {
            disabled,
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(move || id.to_string())
    .role(Role::Button)
    .aria_label(label)
}

fn error_alerts(page: &McpSetting, theme: Theme, cx: &mut Context<McpSetting>) -> Vec<AnyElement> {
    let mut alerts = Vec::new();
    if let Some(error) = page.state.audit_load_error.clone() {
        let text = page.text_argument(
            cx,
            keys::mcp::AUDIT_LOAD_FAILED,
            "error",
            ArgumentValue::Text(error.as_str()),
        );
        alerts.push(alert(theme, AUDIT_LOAD_ERROR_ID, &text).into_any_element());
    }
    if let Some(error) = page.state.audit_clear_error.clone() {
        let text = page.text_argument(
            cx,
            keys::mcp::AUDIT_CLEAR_FAILED,
            "error",
            ArgumentValue::Text(error.as_str()),
        );
        alerts.push(alert(theme, AUDIT_CLEAR_ERROR_ID, &text).into_any_element());
    }
    if let Some(error) = page.state.audit_export_error.clone() {
        let text = page.text_argument(
            cx,
            keys::mcp::AUDIT_EXPORT_FAILED,
            "error",
            ArgumentValue::Text(error.as_str()),
        );
        alerts.push(alert(theme, AUDIT_EXPORT_ERROR_ID, &text).into_any_element());
    }
    alerts
}
