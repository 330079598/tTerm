//! The MCP audit viewer: recent calls, filters, retention, clear and export.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, FontWeight, Role, Stateful, Window, div, px,
};
use tterm_core::config::mcp_file::McpSettings;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::mcp::audit::store::{delete_all, list};
use tterm_core::mcp::audit::{AuditFilter, AuditRecord, AuditResult};
use tterm_platform::native::run_blocking;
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
use super::operations::save_audit_settings;
use super::state::AuditInputs;
use super::view::{alert, option_chip};
use super::{
    AUDIT_APPLY_ID, AUDIT_CLEAR_ERROR_ID, AUDIT_CLEAR_ID, AUDIT_CLIENT_FILTER_ID, AUDIT_EMPTY_ID,
    AUDIT_EXPORT_ERROR_ID, AUDIT_EXPORT_ID, AUDIT_HOST_FILTER_ID, AUDIT_LOAD_ERROR_ID,
    AUDIT_RESULT_FILTER_PREFIX, AUDIT_RETENTION_INPUT_ID, AUDIT_RETENTION_ROW_ID, AUDIT_ROW_PREFIX,
    AUDIT_SECTION_ID, AUDIT_TOTAL_ID,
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
    div()
        .flex()
        .flex_wrap()
        .items_end()
        .gap(px(12.0))
        .child(host_box)
        .child(client_box)
        .child(result_box)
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
        .on_click(cx.listener(|this, _, _, cx| this.clear_audit(cx)));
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

fn count_line(page: &McpSetting, theme: Theme, cx: &App) -> Stateful<Div> {
    let shown = page.state.audit_rows.len().to_string();
    let total = page.state.audit_total.to_string();
    let text = page.translated(
        cx,
        TranslationRequest::new(keys::mcp::AUDIT_COUNT).arguments(&[
            ("shown", ArgumentValue::Text(shown.as_str())),
            ("total", ArgumentValue::Text(total.as_str())),
        ]),
    );
    div()
        .id(AUDIT_TOTAL_ID)
        .debug_selector(|| AUDIT_TOTAL_ID.to_string())
        .child(muted_text(theme, text))
}

fn table(page: &mut McpSetting, theme: Theme, cx: &mut Context<McpSetting>) -> AnyElement {
    if page.state.audit_rows.is_empty() {
        if page.state.audit_load_error.is_some() {
            return div().into_any_element();
        }
        if !page.state.audit_loaded || page.state.audit_loading {
            let loading = page.text(cx, keys::mcp::AUDIT_LOADING);
            return div().child(muted_text(theme, loading)).into_any_element();
        }
        let empty = page.text(cx, keys::mcp::AUDIT_EMPTY);
        return div()
            .id(AUDIT_EMPTY_ID)
            .debug_selector(|| AUDIT_EMPTY_ID.to_string())
            .child(muted_text(theme, empty))
            .into_any_element();
    }
    let rows = page.state.audit_rows.clone();
    let header = table_header(page, theme, cx);
    let mut table = div().flex().flex_col().gap(px(4.0)).child(header);
    for record in &rows {
        table = table.child(audit_row(page, theme, record, cx));
    }
    table.into_any_element()
}

fn table_header(page: &mut McpSetting, theme: Theme, cx: &mut Context<McpSetting>) -> Div {
    let time = page.text(cx, keys::mcp::AUDIT_COL_TIME);
    let client = page.text(cx, keys::mcp::AUDIT_COL_CLIENT);
    let tool = page.text(cx, keys::mcp::AUDIT_COL_TOOL);
    let host = page.text(cx, keys::mcp::AUDIT_COL_HOST);
    let argument = page.text(cx, keys::mcp::AUDIT_COL_ARGUMENT);
    let result = page.text(cx, keys::mcp::AUDIT_COL_RESULT);
    let duration = page.text(cx, keys::mcp::AUDIT_COL_DURATION);
    let approved = page.text(cx, keys::mcp::AUDIT_COL_APPROVED);
    div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .pb(px(4.0))
        .text_size(px(11.0))
        .line_height(px(16.0))
        .font_weight(FontWeight(600.0))
        .child(column_cell(theme, time, Some(130.0), false, true))
        .child(column_cell(theme, client, Some(120.0), false, true))
        .child(column_cell(theme, tool, Some(100.0), false, true))
        .child(column_cell(theme, host, Some(120.0), false, true))
        .child(column_cell(theme, argument, None, true, true))
        .child(column_cell(theme, result, Some(80.0), false, true))
        .child(column_cell(theme, duration, Some(80.0), false, true))
        .child(column_cell(theme, approved, Some(64.0), false, true))
}

fn audit_row(
    page: &mut McpSetting,
    theme: Theme,
    record: &AuditRecord,
    cx: &mut Context<McpSetting>,
) -> Stateful<Div> {
    let unknown = page.text(cx, keys::mcp::UNKNOWN);
    let time = format_timestamp(record.created_at_ms);
    let client = client_text(record, &unknown);
    let host = host_text(record, &unknown);
    let result = page.text(cx, audit_result_key(record.result));
    let ms = record.duration_ms.to_string();
    let duration = page.text_argument(
        cx,
        keys::mcp::AUDIT_DURATION_MS,
        "ms",
        ArgumentValue::Text(ms.as_str()),
    );
    let approved = page.text(
        cx,
        if record.approved {
            keys::mcp::AUDIT_APPROVED_YES
        } else {
            keys::mcp::AUDIT_APPROVED_NO
        },
    );
    let row_id = format!("{AUDIT_ROW_PREFIX}{}", record.id);
    let summary = if record.argument_summary.is_empty() {
        "—".to_string()
    } else {
        record.argument_summary.clone()
    };
    div()
        .id(row_id.clone())
        .debug_selector(move || row_id.clone())
        .flex()
        .items_center()
        .gap(px(8.0))
        .py(px(4.0))
        .border_t(px(1.0))
        .border_color(hsla(theme.colors.border, 0.5))
        .child(column_cell(theme, time, Some(130.0), false, false))
        .child(column_cell(theme, client, Some(120.0), false, false))
        .child(column_cell(
            theme,
            record.tool.clone(),
            Some(100.0),
            false,
            false,
        ))
        .child(column_cell(theme, host, Some(120.0), false, false))
        .child(column_cell(theme, summary, None, true, false))
        .child(column_cell(theme, result, Some(80.0), false, false))
        .child(column_cell(theme, duration, Some(80.0), false, false))
        .child(column_cell(theme, approved, Some(64.0), false, false))
}

fn column_cell(theme: Theme, text: String, width: Option<f32>, grow: bool, muted: bool) -> Div {
    let color = if muted {
        theme.colors.muted_foreground
    } else {
        theme.colors.foreground
    };
    let mut cell = div()
        .min_w(px(0.0))
        .truncate()
        .text_size(px(11.0))
        .line_height(px(16.0))
        .text_color(hsla(color, 1.0))
        .child(text);
    if let Some(width) = width {
        cell = cell.w(px(width)).flex_none();
    }
    if grow {
        cell = cell.flex_1();
    }
    cell
}

fn muted_text(theme: Theme, text: String) -> Div {
    div()
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(hsla(theme.colors.muted_foreground, 1.0))
        .child(text)
}

fn format_timestamp(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_else(|| "—".to_string())
}

fn client_text(record: &AuditRecord, unknown: &str) -> String {
    let name = record
        .client_name
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .unwrap_or(unknown);
    let version = record
        .client_version
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty());
    match version {
        Some(version) => format!("{name} {version}"),
        None => name.to_string(),
    }
}

fn host_text(record: &AuditRecord, unknown: &str) -> String {
    record
        .host_name
        .as_deref()
        .or(record.host_id.as_deref())
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .unwrap_or(unknown)
        .to_string()
}

fn audit_result_key(result: AuditResult) -> TranslationKey {
    match result {
        AuditResult::Success => keys::mcp::AUDIT_RESULT_SUCCESS,
        AuditResult::Failure => keys::mcp::AUDIT_RESULT_FAILURE,
        AuditResult::Denied => keys::mcp::AUDIT_RESULT_DENIED,
        AuditResult::TimedOut => keys::mcp::AUDIT_RESULT_TIMED_OUT,
    }
}

fn non_empty(text: String) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn write_retention_text(
    input: &Entity<InputState>,
    value: u32,
    window: &mut Window,
    cx: &mut Context<McpSetting>,
) {
    input.update(cx, |state, cx| {
        state.set_value(value.to_string(), window, cx);
    });
}

impl McpSetting {
    fn ensure_audit_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.audit_inputs.is_some() {
            return;
        }
        let saved = self
            .state
            .settings
            .as_ref()
            .map_or(30, |settings| settings.audit.retention_days);
        let host = cx.new(|cx| InputState::new(window, cx));
        let client = cx.new(|cx| InputState::new(window, cx));
        let retention = cx.new(|cx| InputState::new(window, cx));
        write_retention_text(&retention, saved, window, cx);
        let host_sub = cx.subscribe_in(&host, window, move |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.apply_audit_filters(cx);
            }
        });
        let client_sub = cx.subscribe_in(
            &client,
            window,
            move |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.apply_audit_filters(cx);
                }
            },
        );
        let retention_sub = cx.subscribe_in(
            &retention,
            window,
            move |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.commit_retention(window, cx);
                }
            },
        );
        self.input_events.push(host_sub);
        self.input_events.push(client_sub);
        self.input_events.push(retention_sub);
        self.audit_inputs = Some(AuditInputs {
            host,
            client,
            retention,
            retention_synced: saved,
        });
    }

    fn sync_audit_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.saving {
            return;
        }
        let Some(saved) = self
            .state
            .settings
            .as_ref()
            .map(|settings| settings.audit.retention_days)
        else {
            return;
        };
        let Some(inputs) = self.audit_inputs.as_mut() else {
            return;
        };
        if inputs.retention_synced == saved {
            return;
        }
        inputs.retention_synced = saved;
        let input = inputs.retention.clone();
        write_retention_text(&input, saved, window, cx);
    }

    pub(crate) fn load_audit(&mut self, cx: &mut Context<Self>) {
        self.apply_audit_filters(cx);
    }

    pub(crate) fn apply_audit_filters(&mut self, cx: &mut Context<Self>) {
        let (host, client) = match self.audit_inputs.as_ref() {
            Some(inputs) => (
                inputs.host.read(cx).value().to_string(),
                inputs.client.read(cx).value().to_string(),
            ),
            None => (String::new(), String::new()),
        };
        let filter = AuditFilter {
            host: non_empty(host),
            client: non_empty(client),
            result: self.state.audit_result_filter,
        };
        self.query_audit(filter, cx);
    }

    fn set_audit_result_filter(&mut self, result: Option<AuditResult>, cx: &mut Context<Self>) {
        self.state.audit_result_filter = result;
        self.apply_audit_filters(cx);
    }

    fn query_audit(&mut self, filter: AuditFilter, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        let generation = self.generation;
        self.state.audit_loading = true;
        self.state.audit_load_error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result =
                run_blocking(move || tterm_core::db::read(|connection| list(connection, &filter)))
                    .await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.state.audit_loading = false;
                this.state.audit_loaded = true;
                match result {
                    Ok(page) => {
                        this.state.audit_rows = page.rows;
                        this.state.audit_total = page.total;
                        this.state.audit_load_error = None;
                    }
                    Err(error) => {
                        this.state.audit_load_error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn commit_retention(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.saving {
            return;
        }
        let Some(current) = self.state.settings.clone() else {
            return;
        };
        let Some(input) = self
            .audit_inputs
            .as_ref()
            .map(|inputs| inputs.retention.clone())
        else {
            return;
        };
        let saved = current.audit.retention_days;
        let draft = input.read(cx).value().trim().to_string();
        let Ok(parsed) = draft.parse::<u32>() else {
            write_retention_text(&input, saved, window, cx);
            if let Some(inputs) = self.audit_inputs.as_mut() {
                inputs.retention_synced = saved;
            }
            return;
        };
        write_retention_text(&input, parsed, window, cx);
        if let Some(inputs) = self.audit_inputs.as_mut() {
            inputs.retention_synced = parsed;
        }
        if parsed == saved {
            return;
        }
        self.save_retention(current, parsed, cx);
    }

    fn save_retention(
        &mut self,
        current: McpSettings,
        retention_days: u32,
        cx: &mut Context<Self>,
    ) {
        if self.state.saving {
            return;
        }
        self.state.saving = true;
        self.state.save_error = None;
        cx.notify();
        let generation = self.generation;
        let config_dir = self.config_dir.clone();
        cx.spawn(async move |this, cx| {
            let result =
                run_blocking(move || save_audit_settings(&config_dir, &current, retention_days))
                    .await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.state.saving = false;
                match result {
                    Ok(next) => {
                        this.state.settings = Some(next);
                        this.state.save_error = None;
                    }
                    Err(error) => this.state.save_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn clear_audit(&mut self, cx: &mut Context<Self>) {
        let generation = self.generation;
        self.state.audit_clear_error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result =
                run_blocking(|| tterm_core::db::write(|transaction| delete_all(transaction))).await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                match result {
                    Ok(_) => {
                        this.state.audit_clear_error = None;
                        this.state.audit_rows.clear();
                        this.state.audit_total = 0;
                        this.load_audit(cx);
                    }
                    Err(error) => {
                        this.state.audit_clear_error = Some(error);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn export_audit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.state.audit_export_error = None;
        let rows = self.state.audit_rows.clone();
        let json = match serde_json::to_string_pretty(&rows) {
            Ok(json) => json,
            Err(error) => {
                self.state.audit_export_error = Some(error.to_string());
                cx.notify();
                return;
            }
        };
        let suggested = self.text(cx, keys::mcp::AUDIT_EXPORT_FILENAME);
        let receiver = cx.prompt_for_new_path(&self.download_dir, Some(&suggested));
        let generation = self.generation;
        let open = self.open;
        cx.spawn_in(window, async move |this, cx| {
            let selected = match receiver.await {
                Ok(Ok(Some(path))) => Some(path),
                _ => None,
            };
            let Some(path) = selected else {
                return;
            };
            let written = run_blocking(move || {
                std::fs::write(&path, json).map_err(|error| error.to_string())
            })
            .await;
            let _ = cx.update(|_, app| {
                let _ = this.update(app, |this, cx| {
                    if !open || !this.open || this.generation != generation {
                        return;
                    }
                    match written {
                        Ok(()) => this.state.audit_export_error = None,
                        Err(error) => this.state.audit_export_error = Some(error),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }
}
