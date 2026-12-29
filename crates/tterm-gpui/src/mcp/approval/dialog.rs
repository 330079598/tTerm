//! The MCP approval dialog: caller, action, target, arguments and choices.
//!
//! The dialog renders one request at a time above the whole window. Deny is
//! the default focus, and allowing requires a click or the platform's
//! Cmd/Ctrl+Enter chord so an accidental Enter never approves an agent command.

use gpui_kit::base::FocusTrapElement;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, FocusHandle, MouseButton, Role, Window, div, px};
use tterm_core::events::mcp::McpApprovalRequest;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_core::mcp::{ApprovalDecision, ToolClass};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{SERVER, TRIANGLE_ALERT, icon};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::surface::{
    modal_border, modal_destructive_badge_bg, modal_foreground, modal_max_height,
    modal_recessed_surface, modal_scrim, modal_shadow, modal_surface, modal_width,
};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use crate::app::window::Prototype;
use crate::locale::Locale;

use super::diff::diff_section;
use super::escape::visible_text;
use super::model::{action_summary, translate};
use super::state::McpApprovalModal;

const DIALOG_WIDTH: f32 = 640.0;
const DIALOG_PADDING: f32 = 24.0;
const DIALOG_RADIUS: f32 = 8.0;
const CODE_MAX_HEIGHT: f32 = 160.0;
const TEN_MINUTES_SECS: u64 = 600;
const FIFTEEN_MINUTES_SECS: u64 = 900;

pub(crate) const DIALOG_ID: &str = "mcp-approval-dialog";
pub(crate) const OVERLAY_ID: &str = "mcp-approval-overlay";
pub(crate) const DENY_ID: &str = "mcp-approval-deny";
pub(crate) const ALLOW_ONCE_ID: &str = "mcp-approval-allow-once";
pub(crate) const ALLOW_TEN_ID: &str = "mcp-approval-allow-ten";
pub(crate) const ALLOW_FIFTEEN_ID: &str = "mcp-approval-allow-fifteen";
pub(crate) const DENY_ALL_ID: &str = "mcp-approval-deny-all";

struct DialogText {
    title: String,
    queue: String,
    caller: String,
    client: String,
    client_version: String,
    parent_process: String,
    unknown: String,
    target: String,
    local_target: String,
    host: String,
    group_path: String,
    address: String,
    protected_banner: String,
    snippet: String,
    command: String,
    stdin: String,
    working_directory: String,
    timeout: String,
    timeout_seconds: String,
    file_path: String,
    content_size: String,
    content_size_bytes: String,
    diff: String,
    show_diff: String,
    hide_diff: String,
    new_file: String,
    diff_unavailable: String,
    no_diff_lines: String,
    diff_truncated: String,
    source_path: String,
    destination_path: String,
    session_warning: String,
    action: String,
    deny: String,
    allow_once: String,
    allow_ten: String,
    allow_fifteen: String,
    deny_all: String,
}

fn load_text(
    locale: &Entity<Locale>,
    prompt: &McpApprovalRequest,
    queue_len: usize,
    cx: &App,
) -> DialogText {
    let locale = locale.read(cx);
    let queue_args = [("count", ArgumentValue::Number(queue_len as f64))];
    DialogText {
        title: translate(locale, TranslationRequest::new(keys::mcp::APPROVAL_TITLE)),
        queue: translate(
            locale,
            TranslationRequest::new(keys::mcp::APPROVAL_QUEUE).arguments(&queue_args),
        ),
        caller: translate(locale, TranslationRequest::new(keys::mcp::APPROVAL_CALLER)),
        client: translate(locale, TranslationRequest::new(keys::mcp::APPROVAL_CLIENT)),
        client_version: translate(
            locale,
            TranslationRequest::new(keys::mcp::APPROVAL_CLIENT_VERSION),
        ),
        parent_process: translate(
            locale,
            TranslationRequest::new(keys::mcp::APPROVAL_PARENT_PROCESS),
        ),
        unknown: translate(locale, TranslationRequest::new(keys::mcp::APPROVAL_UNKNOWN)),
        target: translate(locale, TranslationRequest::new(keys::mcp::APPROVAL_TARGET)),
        local_target: translate(
            locale,
            TranslationRequest::new(keys::mcp::APPROVAL_LOCAL_TARGET),
        ),
        host: translate(locale, TranslationRequest::new(keys::mcp::APPROVAL_HOST)),
        group_path: translate(
            locale,
            TranslationRequest::new(keys::mcp::APPROVAL_GROUP_PATH),
        ),
        address: translate(locale, TranslationRequest::new(keys::mcp::APPROVAL_ADDRESS)),
        protected_banner: translate(
            locale,
            TranslationRequest::new(keys::mcp::APPROVAL_PROTECTED_BANNER),
        ),
        snippet: translate(locale, TranslationRequest::new(keys::mcp::APPROVAL_SNIPPET)),
        command: translate(locale, TranslationRequest::new(keys::mcp::APPROVAL_COMMAND)),
        stdin: translate(locale, TranslationRequest::new(keys::mcp::APPROVAL_STDIN)),
        working_directory: translate(
            locale,
            TranslationRequest::new(keys::mcp::APPROVAL_WORKING_DIRECTORY),
        ),
        timeout: translate(locale, TranslationRequest::new(keys::mcp::APPROVAL_TIMEOUT)),
        timeout_seconds: translate(
            locale,
            TranslationRequest::new(keys::mcp::APPROVAL_TIMEOUT_SECONDS),
        ),
        file_path: translate(
            locale,
            TranslationRequest::new(keys::mcp::APPROVAL_FILE_PATH),
        ),
        content_size: translate(
            locale,
            TranslationRequest::new(keys::mcp::APPROVAL_CONTENT_SIZE),
        ),
        content_size_bytes: translate(
            locale,
            TranslationRequest::new(keys::mcp::APPROVAL_CONTENT_SIZE_BYTES),
        ),
        diff: translate(locale, TranslationRequest::new(keys::mcp::APPROVAL_DIFF)),
        show_diff: translate(
            locale,
            TranslationRequest::new(keys::mcp::APPROVAL_SHOW_DIFF),
        ),
        hide_diff: translate(
            locale,
            TranslationRequest::new(keys::mcp::APPROVAL_HIDE_DIFF),
        ),
        new_file: translate(
            locale,
            TranslationRequest::new(keys::mcp::APPROVAL_NEW_FILE),
        ),
        diff_unavailable: translate(
            locale,
            TranslationRequest::new(keys::mcp::APPROVAL_DIFF_UNAVAILABLE),
        ),
        no_diff_lines: translate(
            locale,
            TranslationRequest::new(keys::mcp::APPROVAL_NO_DIFF_LINES),
        ),
        diff_truncated: translate(
            locale,
            TranslationRequest::new(keys::mcp::APPROVAL_DIFF_TRUNCATED),
        ),
        source_path: translate(
            locale,
            TranslationRequest::new(keys::mcp::APPROVAL_SOURCE_PATH),
        ),
        destination_path: translate(
            locale,
            TranslationRequest::new(keys::mcp::APPROVAL_DESTINATION_PATH),
        ),
        session_warning: translate(
            locale,
            TranslationRequest::new(keys::mcp::APPROVAL_SESSION_READ_WARNING),
        ),
        action: action_summary(locale, prompt),
        deny: translate(locale, TranslationRequest::new(keys::mcp::APPROVAL_DENY)),
        allow_once: translate(
            locale,
            TranslationRequest::new(keys::mcp::APPROVAL_ALLOW_ONCE),
        ),
        allow_ten: translate(
            locale,
            TranslationRequest::new(keys::mcp::APPROVAL_ALLOW_TEN_MINUTES),
        ),
        allow_fifteen: translate(
            locale,
            TranslationRequest::new(keys::mcp::APPROVAL_ALLOW_FIFTEEN_MINUTES),
        ),
        deny_all: translate(
            locale,
            TranslationRequest::new(keys::mcp::APPROVAL_DENY_ALL),
        ),
    }
}

/// Renders the approval dialog above the workspace.
pub(crate) fn dialog(
    theme: Theme,
    locale: &Entity<Locale>,
    prompt: &McpApprovalRequest,
    queue_len: usize,
    state: &McpApprovalModal,
    window: &Window,
    cx: &mut Context<Prototype>,
) -> AnyElement {
    let text = load_text(locale, prompt, queue_len, cx);
    let viewport = window.viewport_size();
    let colors = theme.colors;
    let accent = if prompt.protected {
        hsla(colors.destructive, 1.0)
    } else {
        hsla(colors.foreground, 1.0)
    };
    let icon_color = accent;
    let header_icon = if prompt.protected {
        div()
            .size(px(24.0))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .bg(modal_destructive_badge_bg(theme))
            .child(icon(TRIANGLE_ALERT, icon_color, 14.0))
            .into_any_element()
    } else {
        icon(SERVER, icon_color, 16.0).into_any_element()
    };
    let header = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .w_full()
        .min_w_0()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .w_full()
                .min_w_0()
                .text_size(px(16.0))
                .font_weight(gpui_kit::FontWeight(600.0))
                .text_color(accent)
                .child(header_icon)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .child(text.title.clone()),
                ),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .text_size(px(14.0))
                .line_height(px(22.0))
                .child(text.action.clone()),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(text.queue.clone()),
        );
    let mut body = div().flex().flex_col().gap(px(12.0)).w_full().min_w_0();
    if prompt.protected {
        body = body.child(protected_banner(theme, &text.protected_banner));
    }
    body = body.child(caller_section(theme, prompt, &text));
    body = body.child(target_section(theme, prompt, &text));
    body = body.child(arguments_section(theme, locale, prompt, &text, state, cx));
    if prompt.tool_class == ToolClass::SessionRead {
        body = body.child(warning(theme, &text.session_warning));
    }
    let buttons = buttons(theme, prompt, &text, state, window, cx);
    let dialog = div()
        .id(DIALOG_ID)
        .debug_selector(|| DIALOG_ID.to_string())
        .role(Role::Dialog)
        .aria_label(text.title.clone())
        .w(modal_width(viewport, DIALOG_WIDTH))
        .max_h(modal_max_height(viewport, 760.0))
        .p(px(DIALOG_PADDING))
        .flex()
        .flex_col()
        .gap(px(16.0))
        .rounded(px(DIALOG_RADIUS))
        .border(px(1.0))
        .border_color(modal_border(theme, prompt.protected))
        .bg(modal_surface(theme))
        .text_color(modal_foreground(theme))
        .shadow(modal_shadow(theme))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(header)
        .child(ScrollContainer::with_vertical_scrollbar(
            "mcp-approval-body-scroll",
            body.id("mcp-approval-body"),
        ))
        .child(buttons);
    let trapped = dialog.focus_trap("mcp-approval-focus-trap", &state.dialog);
    div()
        .id(OVERLAY_ID)
        .debug_selector(|| OVERLAY_ID.to_string())
        .absolute()
        .inset_0()
        .occlude()
        .bg(modal_scrim(theme))
        .flex()
        .items_center()
        .justify_center()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(trapped)
        .into_any_element()
}

fn protected_banner(theme: Theme, label: &str) -> AnyElement {
    let colors = theme.colors;
    div()
        .id("mcp-approval-protected-banner")
        .role(Role::Alert)
        .flex()
        .items_center()
        .gap(px(8.0))
        .w_full()
        .min_w_0()
        .px(px(12.0))
        .py(px(10.0))
        .rounded(px(6.0))
        .bg(modal_destructive_badge_bg(theme))
        .text_color(hsla(colors.destructive, 1.0))
        .text_size(px(13.0))
        .font_weight(gpui_kit::FontWeight(600.0))
        .child(icon(TRIANGLE_ALERT, hsla(colors.destructive, 1.0), 14.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .whitespace_normal()
                .child(label.to_string()),
        )
        .into_any_element()
}

fn caller_section(theme: Theme, prompt: &McpApprovalRequest, text: &DialogText) -> AnyElement {
    let values = [
        (&text.client, prompt.client_name.as_deref()),
        (&text.client_version, prompt.client_version.as_deref()),
        (&text.parent_process, prompt.parent_name.as_deref()),
    ];
    let rows: Vec<(String, String)> = values
        .into_iter()
        .map(|(label, value)| (label.clone(), visible_text(value.unwrap_or(&text.unknown))))
        .collect();
    info_card(theme, "mcp-approval-caller", &text.caller, &rows)
}

fn target_section(theme: Theme, prompt: &McpApprovalRequest, text: &DialogText) -> AnyElement {
    let mut rows = Vec::new();
    if prompt.host_id.is_some() {
        let name = prompt
            .host_name
            .as_deref()
            .or(prompt.host_id.as_deref())
            .unwrap_or(&text.unknown);
        rows.push((text.host.clone(), visible_text(name)));
        if let Some(group_path) = prompt.host_group_path.as_deref() {
            rows.push((text.group_path.clone(), visible_text(group_path)));
        }
        if let Some(address) = prompt.host_address.as_deref() {
            rows.push((text.address.clone(), visible_text(address)));
        }
    } else {
        rows.push((text.target.clone(), visible_text(&text.local_target)));
    }
    info_card(theme, "mcp-approval-target", &text.target, &rows)
}

fn info_card(theme: Theme, id: &'static str, title: &str, rows: &[(String, String)]) -> AnyElement {
    let colors = theme.colors;
    let mut card = div()
        .id(id)
        .flex()
        .flex_col()
        .gap(px(4.0))
        .w_full()
        .min_w_0()
        .px(px(12.0))
        .py(px(10.0))
        .rounded(px(6.0))
        .bg(modal_recessed_surface(theme))
        .text_size(px(12.0))
        .line_height(px(19.0));
    card = card.child(
        div()
            .w_full()
            .min_w_0()
            .text_size(px(11.0))
            .font_weight(gpui_kit::FontWeight(600.0))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .child(title.to_string()),
    );
    for (label, value) in rows {
        card = card.child(
            div()
                .flex()
                .gap(px(8.0))
                .w_full()
                .min_w_0()
                .child(
                    div()
                        .flex_none()
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(format!("{label}:")),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .child(value.clone()),
                ),
        );
    }
    card.into_any_element()
}

fn arguments_section(
    theme: Theme,
    locale: &Entity<Locale>,
    prompt: &McpApprovalRequest,
    text: &DialogText,
    state: &McpApprovalModal,
    cx: &mut Context<Prototype>,
) -> AnyElement {
    let mut section = div().flex().flex_col().gap(px(10.0)).w_full().min_w_0();
    if let Some(preview) = &prompt.session_preview {
        section = section.child(super::session::session_preview_section(
            theme,
            locale.read(cx),
            preview,
        ));
    }
    if let Some(command) = argument_text(prompt, "command") {
        section = section.child(code_section(
            theme,
            "mcp-approval-command",
            &text.command,
            &visible_text(command),
        ));
    }
    if let Some(stdin) = argument_text(prompt, "stdin").filter(|value| !value.is_empty()) {
        section = section.child(code_section(
            theme,
            "mcp-approval-stdin",
            &text.stdin,
            &visible_text(stdin),
        ));
    }
    let mut rows = Vec::new();
    if let Some(snippet) = argument_text(prompt, "snippet_name") {
        rows.push((text.snippet.clone(), visible_text(snippet)));
    }
    if let Some(cwd) = argument_text(prompt, "cwd") {
        rows.push((text.working_directory.clone(), visible_text(cwd)));
    }
    if let Some(timeout) = prompt
        .arguments
        .get("timeout_secs")
        .and_then(|v| v.as_u64())
    {
        let value = replace_placeholder(&text.timeout_seconds, "seconds", &timeout.to_string());
        rows.push((text.timeout.clone(), value));
    }
    if let Some(preview) = &prompt.write_preview {
        rows.push((text.file_path.clone(), visible_text(&preview.path)));
        let value = replace_placeholder(
            &text.content_size_bytes,
            "bytes",
            &preview.content_bytes.to_string(),
        );
        rows.push((text.content_size.clone(), value));
    } else {
        if let Some(path) = argument_text(prompt, "path") {
            rows.push((text.file_path.clone(), visible_text(path)));
        }
        if let Some(source) = argument_text(prompt, "source") {
            rows.push((text.source_path.clone(), visible_text(source)));
        }
        if let Some(destination) = argument_text(prompt, "destination") {
            rows.push((text.destination_path.clone(), visible_text(destination)));
        }
    }
    rows.extend(super::tunnel::argument_rows(locale.read(cx), prompt));
    if !rows.is_empty() {
        section = section.child(info_card(theme, "mcp-approval-arguments", "", &rows));
    }
    if let Some(preview) = &prompt.write_preview {
        if preview.is_new {
            section = section.child(notice(theme, "mcp-approval-new-file", &text.new_file));
        } else if let Some(previous) = &preview.previous_text {
            let label = if state.diff_expanded {
                &text.hide_diff
            } else {
                &text.show_diff
            };
            let toggle = button(
                "mcp-approval-diff-toggle",
                label.clone(),
                Variant::Ghost,
                ButtonSize::Sm,
                ButtonState::default(),
                theme,
            )
            .debug_selector(|| "mcp-approval-diff-toggle".to_string())
            .role(Role::Button)
            .aria_label(label.clone())
            .on_click(cx.listener(|this, _, _, cx| this.toggle_mcp_approval_diff(cx)));
            section = section.child(toggle);
            if state.diff_expanded {
                section = section.child(diff_section(
                    theme,
                    &text.diff,
                    &text.no_diff_lines,
                    &text.diff_truncated,
                    previous,
                    &preview.new_text,
                ));
            }
        } else {
            section = section.child(notice(
                theme,
                "mcp-approval-diff-unavailable",
                &text.diff_unavailable,
            ));
        }
    }
    section.into_any_element()
}

pub(super) fn notice(theme: Theme, id: &'static str, label: &str) -> AnyElement {
    div()
        .id(id)
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .px(px(12.0))
        .py(px(8.0))
        .rounded(px(6.0))
        .bg(modal_recessed_surface(theme))
        .text_size(px(12.0))
        .line_height(px(19.0))
        .child(label.to_string())
        .into_any_element()
}

fn replace_placeholder(template: &str, name: &str, value: &str) -> String {
    template.replace(&format!("{{{{{name}}}}}"), value)
}

fn argument_text<'a>(prompt: &'a McpApprovalRequest, key: &str) -> Option<&'a str> {
    prompt.arguments.get(key).and_then(|value| value.as_str())
}

pub(super) fn code_section(theme: Theme, id: &'static str, label: &str, value: &str) -> AnyElement {
    let colors = theme.colors;
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .w_full()
        .min_w_0()
        .child(
            div()
                .w_full()
                .min_w_0()
                .text_size(px(12.0))
                .font_weight(gpui_kit::FontWeight(600.0))
                .text_color(hsla(colors.foreground, 1.0))
                .child(label.to_string()),
        )
        .child(ScrollContainer::with_vertical_scrollbar(
            id,
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .w_full()
                .min_w_0()
                .max_h(px(CODE_MAX_HEIGHT))
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(6.0))
                .bg(modal_recessed_surface(theme))
                .font_family("monospace")
                .text_size(px(12.0))
                .line_height(px(20.0))
                .whitespace_normal()
                .child(value.to_string()),
        ))
        .into_any_element()
}

fn warning(theme: Theme, label: &str) -> AnyElement {
    let colors = theme.colors;
    div()
        .id("mcp-approval-session-warning")
        .role(Role::Alert)
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .px(px(12.0))
        .py(px(8.0))
        .rounded(px(6.0))
        .bg(modal_destructive_badge_bg(theme))
        .text_color(hsla(colors.destructive, 1.0))
        .text_size(px(12.0))
        .line_height(px(19.0))
        .child(label.to_string())
        .into_any_element()
}

fn buttons(
    theme: Theme,
    prompt: &McpApprovalRequest,
    text: &DialogText,
    state: &McpApprovalModal,
    window: &Window,
    cx: &mut Context<Prototype>,
) -> gpui_kit::Div {
    let deny = dialog_button(
        DENY_ID,
        &text.deny,
        Variant::Outline,
        &state.deny,
        window,
        theme,
    )
    .on_click(cx.listener(|this, _, window, cx| {
        this.answer_mcp_approval(ApprovalDecision::Deny, window, cx)
    }));
    let allow_once = dialog_button(
        ALLOW_ONCE_ID,
        &text.allow_once,
        Variant::Default,
        &state.allow_once,
        window,
        theme,
    )
    .on_click(cx.listener(|this, _, window, cx| {
        this.answer_mcp_approval(ApprovalDecision::AllowOnce, window, cx)
    }));
    let mut choices = div().flex().items_center().gap(px(8.0)).child(deny);
    if prompt.temporary_grant_eligible {
        let allow_ten = dialog_button(
            ALLOW_TEN_ID,
            &text.allow_ten,
            Variant::Secondary,
            &state.allow_ten_minutes,
            window,
            theme,
        )
        .on_click(cx.listener(|this, _, window, cx| {
            this.answer_mcp_approval(
                ApprovalDecision::AllowTemporary {
                    duration_secs: TEN_MINUTES_SECS,
                },
                window,
                cx,
            )
        }));
        let allow_fifteen = dialog_button(
            ALLOW_FIFTEEN_ID,
            &text.allow_fifteen,
            Variant::Secondary,
            &state.allow_fifteen_minutes,
            window,
            theme,
        )
        .on_click(cx.listener(|this, _, window, cx| {
            this.answer_mcp_approval(
                ApprovalDecision::AllowTemporary {
                    duration_secs: FIFTEEN_MINUTES_SECS,
                },
                window,
                cx,
            )
        }));
        choices = choices.child(allow_ten).child(allow_fifteen);
    }
    choices = choices.child(allow_once);
    let deny_all = dialog_button(
        DENY_ALL_ID,
        &text.deny_all,
        Variant::Outline,
        &state.deny_all,
        window,
        theme,
    )
    .on_click(cx.listener(|this, _, window, cx| this.deny_all_mcp_approvals(window, cx)));
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .w_full()
        .min_w_0()
        .child(deny_all)
        .child(choices)
}

fn dialog_button(
    id: &'static str,
    label: &str,
    variant: Variant,
    focus: &FocusHandle,
    window: &Window,
    theme: Theme,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    button(
        id,
        label.to_string(),
        variant,
        ButtonSize::Default,
        ButtonState {
            focused: focus.is_focused(window),
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(move || id.to_string())
    .role(Role::Button)
    .aria_label(label.to_string())
    .track_focus(focus)
    .tab_index(0)
}
