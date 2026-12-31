//! Read-only details for one recorded MCP call.

use gpui_kit::base::FocusTrapElement;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, Div, FocusHandle, FontWeight, KeyDownEvent,
    MouseButton, Role, Window, div, px,
};
use tterm_core::i18n::keys::{self, mcp};
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey};
use tterm_core::mcp::audit::{AuditAuthorization, AuditRecord, COMMAND_TEXT_MAX_BYTES};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::surface::{
    modal_border, modal_foreground, modal_max_height, modal_recessed_surface, modal_scrim,
    modal_shadow, modal_surface, modal_viewport_frame, modal_width,
};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::audit_table::{audit_result_key, format_timestamp, result_badge};
use super::{
    AUDIT_COPY_COMMAND_ID, AUDIT_COPY_JSON_ID, AUDIT_DETAIL_CLOSE_ID, AUDIT_DETAIL_ID, McpSetting,
};
use crate::mcp::approval::escape::visible_text;

/// A snapshot keeps the displayed record and clipboard actions in sync across list refreshes.
pub(super) struct AuditDetail {
    record: AuditRecord,
    return_focus: Option<FocusHandle>,
    feedback: Option<TranslationKey>,
}

impl McpSetting {
    pub(super) fn open_audit_detail(
        &mut self,
        id: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(record) = self.state.audit_rows.iter().find(|row| row.id == id) else {
            return;
        };
        self.audit_detail = Some(AuditDetail {
            record: record.clone(),
            return_focus: window.focused(cx),
            feedback: None,
        });
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn close_audit_detail(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(detail) = self.audit_detail.take() {
            if let Some(focus) = detail.return_focus {
                focus.focus(window, cx);
            }
            cx.notify();
        }
    }

    fn handle_detail_action(
        &mut self,
        action: DetailAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(detail) = &mut self.audit_detail else {
            return;
        };
        let text = match action {
            DetailAction::Close => return self.close_audit_detail(window, cx),
            DetailAction::Command => detail.record.command_text.clone(),
            DetailAction::Json => serde_json::to_string_pretty(&detail.record).ok(),
        };
        detail.feedback = Some(if let Some(text) = text {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            mcp::AUDIT_COPIED
        } else {
            mcp::AUDIT_COPY_FAILED
        });
        cx.notify();
    }
}

#[derive(Clone, Copy)]
enum DetailAction {
    Command,
    Json,
    Close,
}

impl AuditDetail {
    pub(super) fn render(
        &self,
        page: &McpSetting,
        window: &Window,
        cx: &mut Context<McpSetting>,
    ) -> AnyElement {
        let theme = page.theme.with_card_alpha(1.0);
        let title = page.text(cx, mcp::AUDIT_DETAIL_TITLE);
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .text_size(px(17.0))
            .font_weight(FontWeight(600.0))
            .child(title.clone())
            .child(
                div()
                    .id("settings-mcp-audit-detail-result")
                    .debug_selector(|| "settings-mcp-audit-detail-result".to_string())
                    .child(result_badge(
                        theme,
                        self.record.result,
                        page.text(cx, audit_result_key(self.record.result)),
                    )),
            );
        let body = div()
            .id("settings-mcp-audit-detail-body")
            .debug_selector(|| "settings-mcp-audit-detail-body".to_string())
            .flex()
            .flex_col()
            .min_h_0()
            .flex_1()
            .gap(px(8.0))
            .pr(px(12.0))
            .text_size(px(13.0))
            .line_height(px(19.0))
            .children(
                self.fields(page, cx)
                    .into_iter()
                    .map(|(key, value)| field(theme, page.text(cx, key), value, key)),
            );
        let card = div()
            .id(AUDIT_DETAIL_ID)
            .debug_selector(|| AUDIT_DETAIL_ID.to_string())
            .role(Role::Dialog)
            .aria_label(title)
            .w(modal_width(window.viewport_size(), 680.0))
            .max_w_full()
            .max_h(modal_max_height(window.viewport_size(), 660.0))
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .p(px(20.0))
            .rounded(px(8.0))
            .border(px(1.0))
            .border_color(modal_border(theme, false))
            .bg(modal_surface(theme))
            .text_color(modal_foreground(theme))
            .shadow(modal_shadow(theme))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(header)
            .child(
                ScrollContainer::with_vertical_scrollbar("settings-mcp-audit-detail-scroll", body)
                    .stop_scroll_propagation(),
            )
            .child(self.footer(page, theme, cx))
            .focus_trap(AUDIT_DETAIL_ID, &page.focus);
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(modal_scrim(theme))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.close_audit_detail(window, cx);
                }),
            )
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.close_audit_detail(window, cx);
                }
            }))
            .child(modal_viewport_frame(card))
            .into_any_element()
    }

    fn fields(&self, page: &McpSetting, cx: &App) -> Vec<(TranslationKey, String)> {
        let row = &self.record;
        let mut fields = vec![
            (mcp::AUDIT_COL_TIME, format_timestamp(row.created_at_ms)),
            (mcp::AUDIT_COL_TOOL, row.tool.clone()),
        ];
        if let Some(command) = self.command() {
            fields.push((mcp::APPROVAL_COMMAND, command.to_owned()));
            // Truncation can back up by three bytes to a UTF-8 boundary.
            if command.len() >= COMMAND_TEXT_MAX_BYTES - 3 {
                fields.push((mcp::AUDIT_COMMAND_LIMIT, String::new()));
            }
        }
        if !row.argument_summary.is_empty() && self.command() != Some(row.argument_summary.as_str())
        {
            fields.push((mcp::AUDIT_SUMMARY, row.argument_summary.clone()));
        }
        let authorization = match row.authorization {
            AuditAuthorization::Allowed => mcp::AUDIT_ALLOWED,
            AuditAuthorization::AllowedAfterApproval => mcp::AUDIT_APPROVED,
            AuditAuthorization::Denied => mcp::AUDIT_RESULT_DENIED,
            AuditAuthorization::TimedOut => mcp::AUDIT_RESULT_TIMED_OUT,
        };
        fields.push((mcp::AUDIT_AUTHORIZATION, page.text(cx, authorization)));
        fields.push((
            mcp::AUDIT_COL_APPROVED,
            page.text(
                cx,
                if row.approved {
                    mcp::AUDIT_APPROVED_YES
                } else {
                    mcp::AUDIT_APPROVED_NO
                },
            ),
        ));
        for (key, value) in [
            (mcp::AUDIT_DENY_REASON, &row.deny_reason),
            (mcp::AUDIT_ERROR, &row.error_text),
            (mcp::AUDIT_COL_HOST, &row.host_name),
            (mcp::AUDIT_HOST_ID, &row.host_id),
            (mcp::AUDIT_COL_CLIENT, &row.client_name),
            (mcp::APPROVAL_CLIENT_VERSION, &row.client_version),
            (mcp::APPROVAL_PARENT_PROCESS, &row.parent_name),
        ] {
            if let Some(text) = value.as_ref().filter(|text| !text.is_empty()) {
                fields.push((key, text.clone()));
            }
        }
        fields.push((
            mcp::AUDIT_SOURCE,
            page.text(
                cx,
                if row.is_remote {
                    mcp::AUDIT_REMOTE_BADGE
                } else {
                    mcp::APPROVAL_LOCAL_TARGET
                },
            ),
        ));
        if let Some(address) = &row.remote_addr {
            fields.push((mcp::AUDIT_SOURCE_ADDRESS, address.clone()));
        }
        fields.push((mcp::AUDIT_CONNECTION_ID, row.connection_id.clone()));
        fields.push((
            mcp::AUDIT_COL_DURATION,
            page.text_argument(
                cx,
                mcp::AUDIT_DURATION_MS,
                "ms",
                ArgumentValue::Text(&row.duration_ms.to_string()),
            ),
        ));
        if let Some(code) = row.exit_status {
            fields.push((mcp::AUDIT_EXIT_STATUS, code.to_string()));
        }
        if let Some(bytes) = row.output_bytes {
            fields.push((
                mcp::AUDIT_OUTPUT_SIZE,
                page.text_argument(
                    cx,
                    mcp::APPROVAL_CONTENT_SIZE_BYTES,
                    "bytes",
                    ArgumentValue::Text(&bytes.to_string()),
                ),
            ));
        }
        if let Some(hash) = &row.output_sha256 {
            fields.push((mcp::AUDIT_OUTPUT_HASH, hash.clone()));
        }
        if let Some(prefix) = &row.output_prefix {
            fields.push((mcp::AUDIT_OUTPUT_PREFIX, prefix.clone()));
        }
        fields
    }

    fn command(&self) -> Option<&str> {
        self.record
            .command_text
            .as_deref()
            .filter(|text| !text.is_empty())
    }

    fn footer(&self, page: &McpSetting, theme: Theme, cx: &mut Context<McpSetting>) -> Div {
        let control = |id: &'static str, key, variant, action| {
            let label = page.text(cx, key);
            button(
                id,
                label.clone(),
                variant,
                ButtonSize::Sm,
                ButtonState::default(),
                theme,
            )
            .debug_selector(move || id.to_string())
            .role(Role::Button)
            .aria_label(label)
            .tab_index(0)
            .focus_visible(move |style| style.border_color(hsla(theme.colors.ring, 1.0)))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.handle_detail_action(action, window, cx);
            }))
        };
        div()
            .flex()
            .flex_wrap()
            .flex_none()
            .items_center()
            .justify_end()
            .gap(px(8.0))
            .when_some(self.feedback, |bar, key| {
                bar.child(super::audit_table::muted_text(theme, page.text(cx, key)))
            })
            .when(self.command().is_some(), |bar| {
                bar.child(control(
                    AUDIT_COPY_COMMAND_ID,
                    mcp::AUDIT_COPY_COMMAND,
                    Variant::Outline,
                    DetailAction::Command,
                ))
            })
            .child(control(
                AUDIT_COPY_JSON_ID,
                mcp::AUDIT_COPY_JSON,
                Variant::Outline,
                DetailAction::Json,
            ))
            .child(control(
                AUDIT_DETAIL_CLOSE_ID,
                keys::COMMON_CLOSE,
                Variant::Default,
                DetailAction::Close,
            ))
    }
}

fn field(theme: Theme, label: String, value: String, key: TranslationKey) -> Div {
    if key == mcp::AUDIT_COMMAND_LIMIT {
        return super::audit_table::muted_text(theme, label);
    }
    let code = key == mcp::APPROVAL_COMMAND || key == mcp::AUDIT_OUTPUT_PREFIX;
    div()
        .flex()
        .flex_none()
        .gap(px(10.0))
        .child(
            div()
                .w(px(124.0))
                .flex_none()
                .text_color(hsla(theme.colors.muted_foreground, 1.0))
                .child(label),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .whitespace_normal()
                .when(code, |body| {
                    body.font_family("monospace")
                        .bg(modal_recessed_surface(theme))
                        .rounded(px(4.0))
                        .p(px(8.0))
                })
                .child(visible_text(&value)),
        )
}
