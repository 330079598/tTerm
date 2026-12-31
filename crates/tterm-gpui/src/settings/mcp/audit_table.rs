//! The MCP audit table rows, client badges and pagination control.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, FontWeight, Role, Stateful, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::mcp::audit::{AuditRecord, AuditResult};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{BAN, CHECK_CIRCLE_2, CLOCK, X_CIRCLE, icon};
use tterm_ui::tokens::color::Hsl;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::McpSetting;
use super::view::badge;
use super::{
    AUDIT_EMPTY_ID, AUDIT_LOAD_MORE_ID, AUDIT_REMOTE_BADGE_PREFIX, AUDIT_ROW_PREFIX, AUDIT_TOTAL_ID,
};

pub(super) fn count_line(page: &McpSetting, theme: Theme, cx: &App) -> Stateful<Div> {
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

pub(super) fn table(page: &McpSetting, theme: Theme, cx: &mut Context<McpSetting>) -> AnyElement {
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
    let header = table_header(page, theme, cx);
    let mut table = div().flex().flex_col().gap(px(4.0)).child(header);
    for record in &page.state.audit_rows {
        table = table.child(audit_row(page, theme, record, cx));
    }
    if (page.state.audit_rows.len() as u64) < page.state.audit_total {
        table = table.child(load_more(page, theme, cx));
    }
    table.into_any_element()
}

fn load_more(page: &McpSetting, theme: Theme, cx: &mut Context<McpSetting>) -> Div {
    let label = page.text(cx, keys::mcp::AUDIT_LOAD_MORE);
    let control = button(
        AUDIT_LOAD_MORE_ID,
        label.clone(),
        Variant::Outline,
        ButtonSize::Sm,
        ButtonState {
            disabled: page.state.audit_loading,
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(|| AUDIT_LOAD_MORE_ID.to_string())
    .role(Role::Button)
    .aria_label(label)
    .on_click(cx.listener(|this, _, _, cx| this.load_more_audit(cx)));
    div().flex().justify_center().pt(px(8.0)).child(control)
}

fn table_header(page: &McpSetting, theme: Theme, cx: &mut Context<McpSetting>) -> Div {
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
    page: &McpSetting,
    theme: Theme,
    record: &AuditRecord,
    cx: &mut Context<McpSetting>,
) -> Stateful<Div> {
    let unknown = page.text(cx, keys::mcp::UNKNOWN);
    let time = format_timestamp(record.created_at_ms);
    let host = host_text(record, &unknown);
    let result = page.text(cx, audit_result_key(record.result));
    let ms = record.duration_ms.to_string();
    let duration = page.text_argument(
        cx,
        keys::mcp::AUDIT_DURATION_MS,
        "ms",
        ArgumentValue::Text(ms.as_str()),
    );
    let approved_key = if record.approved {
        keys::mcp::AUDIT_APPROVED_YES
    } else {
        keys::mcp::AUDIT_APPROVED_NO
    };
    let approved = page.text(cx, approved_key);
    let id = record.id;
    let row_id = format!("{AUDIT_ROW_PREFIX}{id}");
    let summary = if record.argument_summary.is_empty() {
        "—".to_string()
    } else {
        record.argument_summary.clone()
    };
    let client = client_cell(page, theme, record, &unknown, cx);
    div()
        .id(row_id.clone())
        .debug_selector(move || row_id.clone())
        .role(Role::Button)
        .aria_label(format!("{time} · {} · {host} · {result}", record.tool))
        .tab_index(0)
        .cursor_pointer()
        .hover(move |style| style.bg(hsla(theme.colors.accent, 0.1)))
        .focus_visible(move |style| style.bg(hsla(theme.colors.accent, 0.18)))
        .on_click(cx.listener(move |this, _, window, cx| this.open_audit_detail(id, window, cx)))
        .flex()
        .items_center()
        .gap(px(8.0))
        .py(px(4.0))
        .border_t(px(1.0))
        .border_color(hsla(theme.colors.border, 0.5))
        .child(column_cell(theme, time, Some(130.0), false, false))
        .child(client)
        .child(column_cell(
            theme,
            record.tool.clone(),
            Some(100.0),
            false,
            false,
        ))
        .child(column_cell(theme, host, Some(120.0), false, false))
        .child(column_cell(theme, summary, None, true, false))
        .child(div().w(px(80.0)).flex_none().flex().child(result_badge(
            theme,
            record.result,
            result,
        )))
        .child(column_cell(theme, duration, Some(80.0), false, false))
        .child(column_cell(theme, approved, Some(64.0), false, false))
}

fn client_cell(
    page: &McpSetting,
    theme: Theme,
    record: &AuditRecord,
    unknown: &str,
    cx: &mut Context<McpSetting>,
) -> Div {
    let mut cell = div()
        .w(px(120.0))
        .min_w(px(0.0))
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(2.0));
    cell = cell.child(
        div()
            .min_w(px(0.0))
            .truncate()
            .text_size(px(11.0))
            .line_height(px(16.0))
            .text_color(hsla(theme.colors.foreground, 1.0))
            .child(client_text(record, unknown)),
    );
    if record.is_remote {
        let label = page.text(cx, keys::mcp::AUDIT_REMOTE_BADGE);
        let id = format!("{AUDIT_REMOTE_BADGE_PREFIX}{}", record.id);
        cell = cell.child(badge(theme, id, label, true));
    }
    if let Some(address) = record
        .remote_addr
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
    {
        cell = cell.child(
            div()
                .min_w(px(0.0))
                .truncate()
                .text_size(px(10.0))
                .line_height(px(14.0))
                .text_color(hsla(theme.colors.muted_foreground, 1.0))
                .child(address.to_string()),
        );
    }
    cell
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

pub(super) fn muted_text(theme: Theme, text: String) -> Div {
    div()
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(hsla(theme.colors.muted_foreground, 1.0))
        .child(text)
}

pub(super) fn format_timestamp(ms: i64) -> String {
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

/// The table and details use the same icon and tint, with a readable text label in every theme.
pub(super) fn result_badge(theme: Theme, result: AuditResult, label: String) -> Div {
    let (symbol, tint) = result_style(theme, result);
    div()
        .flex()
        .items_center()
        .gap(px(4.0))
        .rounded_full()
        .px(px(6.0))
        .py(px(2.0))
        .bg(hsla(tint, 0.12))
        .text_size(px(11.0))
        .line_height(px(16.0))
        .font_weight(FontWeight(500.0))
        .text_color(hsla(theme.colors.foreground, 1.0))
        .whitespace_nowrap()
        .child(icon(symbol, hsla(tint, 1.0), 12.0))
        .child(label)
}

fn result_style(theme: Theme, result: AuditResult) -> (&'static [u8], Hsl) {
    match result {
        AuditResult::Success => (CHECK_CIRCLE_2, theme.colors.success),
        AuditResult::Failure => (X_CIRCLE, theme.colors.destructive),
        AuditResult::Denied => (BAN, theme.colors.warning),
        // The primary colour doubles as success in some themes. Keep timeouts distinct.
        AuditResult::TimedOut => (
            CLOCK,
            if theme.uses_dark_variant() {
                Hsl::new(258.0, 90.0, 66.0)
            } else {
                Hsl::new(262.0, 83.0, 58.0)
            },
        ),
    }
}

pub(super) fn audit_result_key(result: AuditResult) -> TranslationKey {
    match result {
        AuditResult::Success => keys::mcp::AUDIT_RESULT_SUCCESS,
        AuditResult::Failure => keys::mcp::AUDIT_RESULT_FAILURE,
        AuditResult::Denied => keys::mcp::AUDIT_RESULT_DENIED,
        AuditResult::TimedOut => keys::mcp::AUDIT_RESULT_TIMED_OUT,
    }
}

pub(super) fn non_empty(text: String) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tterm_ui::tokens::palette::THEMES;

    #[test]
    fn audit_results_have_distinct_icons_and_tints_in_all_presets() {
        for theme in THEMES {
            let styles = [
                AuditResult::Success,
                AuditResult::Failure,
                AuditResult::Denied,
                AuditResult::TimedOut,
            ]
            .map(|result| result_style(theme, result));
            for (index, (symbol, tint)) in styles.iter().enumerate() {
                for (other_symbol, other_tint) in &styles[..index] {
                    assert_ne!(tint, other_tint, "duplicate audit tint in {}", theme.id);
                    assert!(
                        symbol != other_symbol,
                        "duplicate audit icon in {}",
                        theme.id
                    );
                }
            }
        }
    }
}
