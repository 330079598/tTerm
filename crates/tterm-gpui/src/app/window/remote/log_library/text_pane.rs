//! The right column of the log library: the selected session, view toggle, and content.

use gpui_kit::component::input::Textarea;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, Role, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{DOWNLOAD, FILE_DOWN, FOLDER_OPEN, TRASH_2};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::data::format_size;
use super::model::{LogViewMode, TextState};
use super::{
    ACTION_ERROR_ID, DELETE_ID, EXPORT_ID, EXPORT_REDACT_ID, EXPORT_TEXT_ID, LogLibrary, NOTICE_ID,
    REVEAL_ID, TEXT_ERROR_ID, TEXT_ID, TEXT_LOADING_ID, TEXT_MISSING_ID, TEXT_RETRY_ID,
    TEXT_TRUNCATED_ID, VIEW_REPLAY_ID, VIEW_TEXT_ID, replay_pane,
};

/// The selected session's header and text, or the empty-state message.
pub(super) fn render(
    library: &mut LogLibrary,
    window: &mut Window,
    cx: &mut Context<LogLibrary>,
) -> AnyElement {
    if library.selected_entry().is_none() {
        return empty(library, cx);
    }
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .child(detail_header(library, cx))
        .children(notice(library, cx))
        .children(action_error(library, cx))
        .child(content(library, window, cx))
        .into_any_element()
}

/// The message the right column shows before a session is picked.
fn empty(library: &LogLibrary, cx: &mut Context<LogLibrary>) -> AnyElement {
    let colors = library.theme.colors;
    let message = library
        .notice
        .clone()
        .unwrap_or_else(|| library.text(cx, keys::log_library::SELECT_SESSION));
    div()
        .flex()
        .flex_1()
        .items_center()
        .justify_center()
        .p(px(24.0))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(hsla(colors.muted_foreground, 1.0))
        .child(message)
        .into_any_element()
}

/// The selected session's name, facts and actions.
fn detail_header(library: &LogLibrary, cx: &mut Context<LogLibrary>) -> Div {
    let theme = library.theme;
    let colors = theme.colors;
    let local = library.text(cx, keys::log_library::LOCAL);
    let unknown = library.text(cx, keys::log_library::UNKNOWN_TIME);
    let Some(entry) = library.selected_entry() else {
        return div();
    };
    let title = entry.title(&local);
    let mut facts: Vec<String> = Vec::new();
    if let Some(target) = entry.target() {
        facts.push(target);
    }
    if !entry.folder().is_empty() {
        facts.push(entry.folder().to_string());
    }
    facts.push(entry.started_label(&unknown));
    facts.push(format_size(entry.size_bytes()));
    let actions = detail_actions(library, entry, cx);
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .px(px(16.0))
        .py(px(12.0))
        .border_b(px(1.0))
        .border_color(hsla(colors.border, 0.8))
        .child(
            div()
                .flex()
                .items_start()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w(px(0.0))
                        .gap(px(2.0))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(14.0))
                                .line_height(px(20.0))
                                .font_weight(gpui_kit::FontWeight(600.0))
                                .child(title),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(11.0))
                                .line_height(px(16.0))
                                .text_color(hsla(colors.muted_foreground, 1.0))
                                .child(facts.join(" · ")),
                        ),
                )
                .child(actions),
        )
}

/// The view switcher, exports, redaction toggle, reveal and delete buttons.
fn detail_actions(
    library: &LogLibrary,
    entry: &super::data::LogEntry,
    cx: &mut Context<LogLibrary>,
) -> Div {
    let theme = library.theme;
    let export_id = entry.id.clone();
    let export_text_id = entry.id.clone();
    let reveal_id = entry.id.clone();
    let delete_id = entry.id.clone();
    let has_raw = entry.has_raw;
    let has_plain = entry.has_plain;
    let recording = entry.recording;
    let exporting = library.exporting;
    let redact_export = library.redact_export;
    let switcher = view_switcher(library, entry, cx);
    let export = library.text(
        cx,
        if exporting {
            keys::log_library::EXPORTING
        } else {
            keys::log_library::EXPORT_CAST
        },
    );
    let export_text = library.text(
        cx,
        if exporting {
            keys::log_library::EXPORTING
        } else {
            keys::log_library::EXPORT_TEXT
        },
    );
    let redact = library.text(cx, keys::log_library::REDACT_SECRETS);
    let reveal = library.text(cx, keys::log_library::REVEAL);
    let delete = library.text(cx, keys::log_library::DELETE);
    let delete_recording = library.text(cx, keys::log_library::DELETE_RECORDING);
    let mut actions = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.0))
        .child(switcher);
    actions = actions.child(detail_button(
        theme,
        DetailAction {
            id: EXPORT_ID,
            label: export,
            leading: FILE_DOWN,
            variant: Variant::Outline,
            disabled: !has_raw || exporting,
        },
        cx,
        move |library, _, cx| library.export(export_id.clone(), cx),
    ));
    actions = actions.child(detail_button(
        theme,
        DetailAction {
            id: EXPORT_TEXT_ID,
            label: export_text,
            leading: DOWNLOAD,
            variant: Variant::Outline,
            disabled: !has_plain || exporting,
        },
        cx,
        move |library, _, cx| library.export_text(export_text_id.clone(), cx),
    ));
    actions = actions.child(detail_button(
        theme,
        DetailAction {
            id: EXPORT_REDACT_ID,
            label: redact,
            leading: FILE_DOWN,
            variant: if redact_export {
                Variant::Secondary
            } else {
                Variant::Outline
            },
            disabled: !has_raw || exporting,
        },
        cx,
        move |library, _, cx| {
            if library.selected_entry().is_some_and(|entry| entry.has_raw) {
                library.toggle_redact_export(cx);
            }
        },
    ));
    actions = actions.child(detail_button(
        theme,
        DetailAction {
            id: REVEAL_ID,
            label: reveal,
            leading: FOLDER_OPEN,
            variant: Variant::Outline,
            disabled: false,
        },
        cx,
        move |library, _, cx| library.reveal(reveal_id.clone(), cx),
    ));
    let delete_button = detail_button(
        theme,
        DetailAction {
            id: DELETE_ID,
            label: delete,
            leading: TRASH_2,
            variant: Variant::Outline,
            disabled: recording,
        },
        cx,
        move |library, _, cx| library.request_delete(&delete_id, cx),
    );
    // A session that is still being written cannot be deleted; the reason is
    // its accessible description as well as the backend's own refusal.
    actions.child(if recording {
        delete_button.aria_description(delete_recording)
    } else {
        delete_button
    })
}

/// Segmented Replay / Text switcher for the selected session.
fn view_switcher(
    library: &LogLibrary,
    entry: &super::data::LogEntry,
    cx: &mut Context<LogLibrary>,
) -> Stateful<Div> {
    let theme = library.theme;
    let has_raw = entry.has_raw;
    let has_plain = entry.has_plain;
    let shown = library.shown_view(entry);
    let view_label = library.text(cx, keys::log_library::VIEW);
    let replay_label = library.text(cx, keys::log_library::VIEW_REPLAY);
    let text_label = library.text(cx, keys::log_library::VIEW_TEXT);
    div()
        .id("log-library-view-group")
        .flex()
        .items_center()
        .gap(px(2.0))
        .p(px(2.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(theme.colors.border, 1.0))
        .role(Role::Group)
        .aria_label(view_label)
        .child(view_mode_button(
            VIEW_REPLAY_ID,
            replay_label,
            shown == Some(LogViewMode::Replay),
            !has_raw,
            theme,
            cx,
            move |library, window, cx| {
                if has_raw {
                    library.set_view_mode(LogViewMode::Replay, window, cx);
                }
            },
        ))
        .child(view_mode_button(
            VIEW_TEXT_ID,
            text_label,
            shown == Some(LogViewMode::Text),
            !has_plain,
            theme,
            cx,
            move |library, window, cx| {
                if has_plain {
                    library.set_view_mode(LogViewMode::Text, window, cx);
                }
            },
        ))
}

/// One view-mode toggle button inside the Replay / Text switcher.
fn view_mode_button(
    id: &'static str,
    label: String,
    active: bool,
    disabled: bool,
    theme: Theme,
    cx: &mut Context<LogLibrary>,
    on_click: impl Fn(&mut LogLibrary, &mut gpui_kit::Window, &mut Context<LogLibrary>) + 'static,
) -> Stateful<Div> {
    button(
        id,
        label.clone(),
        if active {
            Variant::Secondary
        } else {
            Variant::Ghost
        },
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
    .on_click(cx.listener(move |library, _, window, cx| on_click(library, window, cx)))
}

/// The visible parts of one detail action.
struct DetailAction {
    id: &'static str,
    label: String,
    leading: &'static [u8],
    variant: Variant,
    disabled: bool,
}

/// One detail action with a leading icon and a visible label.
fn detail_button(
    theme: Theme,
    action: DetailAction,
    cx: &mut Context<LogLibrary>,
    on_click: impl Fn(&mut LogLibrary, &mut gpui_kit::Window, &mut Context<LogLibrary>) + 'static,
) -> Stateful<Div> {
    let DetailAction {
        id,
        label,
        leading,
        variant,
        disabled,
    } = action;
    button(
        id,
        "",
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
    .aria_label(gpui_kit::SharedString::from(label.clone()))
    .on_click(cx.listener(move |library, _, window, cx| on_click(library, window, cx)))
    .action_icon_if(!disabled, leading, hsla(theme.colors.foreground, 1.0), 14.0)
    .child(label)
}

/// The positive note left by an export.
fn notice(library: &LogLibrary, _cx: &mut Context<LogLibrary>) -> Option<Stateful<Div>> {
    let notice = library.notice.as_ref()?;
    Some(
        div()
            .id(NOTICE_ID)
            .debug_selector(|| NOTICE_ID.to_string())
            .role(Role::Status)
            .mx(px(16.0))
            .mt(px(8.0))
            .p(px(8.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(library.theme.colors.primary, 0.4))
            .bg(hsla(library.theme.colors.primary, 0.1))
            .text_size(px(11.0))
            .line_height(px(16.0))
            .child(notice.clone()),
    )
}

/// The last failed action, shown until the next selection or refresh.
fn action_error(library: &LogLibrary, _cx: &mut Context<LogLibrary>) -> Option<Stateful<Div>> {
    let error = library.action_error.as_ref()?;
    Some(
        div()
            .id(ACTION_ERROR_ID)
            .debug_selector(|| ACTION_ERROR_ID.to_string())
            .role(Role::Alert)
            .mx(px(16.0))
            .mt(px(8.0))
            .p(px(8.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(library.theme.colors.destructive, 0.5))
            .bg(hsla(library.theme.colors.destructive, 0.1))
            .text_size(px(11.0))
            .line_height(px(16.0))
            .text_color(hsla(library.theme.colors.destructive, 1.0))
            .child(error.clone()),
    )
}

/// The detail area: replay view, plain-text log, loading or error state.
fn content(
    library: &mut LogLibrary,
    window: &mut Window,
    cx: &mut Context<LogLibrary>,
) -> AnyElement {
    let theme = library.theme;
    let colors = theme.colors;
    let shown = library
        .selected_entry()
        .and_then(|entry| library.shown_view(entry));
    match shown {
        Some(LogViewMode::Replay) => {
            return replay_pane::render(library, window, cx).into_any_element();
        }
        Some(LogViewMode::Text) => {}
        None => {
            return message(
                TEXT_MISSING_ID,
                library.text(cx, keys::log_library::TEXT_MISSING),
                colors.muted_foreground,
            )
            .into_any_element();
        }
    }
    let loading = library.text(cx, keys::log_library::LOADING);
    let missing = library.text(cx, keys::log_library::TEXT_MISSING);
    let retry = library.text(cx, keys::log_library::RETRY);
    let truncated_label = library.text(cx, keys::log_library::TEXT_TRUNCATED);
    match &mut library.text {
        TextState::Loaded(loaded) => {
            let truncated = loaded.is_truncated();
            let pane = loaded.ensure_pane(window, cx);
            let mut column = div()
                .id(TEXT_ID)
                .debug_selector(|| TEXT_ID.to_string())
                .flex()
                .flex_col()
                .gap(px(6.0))
                .flex_1()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .overflow_hidden()
                .px(px(16.0))
                .py(px(10.0));
            if truncated {
                column = column.child(
                    div()
                        .id(TEXT_TRUNCATED_ID)
                        .debug_selector(|| TEXT_TRUNCATED_ID.to_string())
                        .role(Role::Status)
                        .flex_none()
                        .p(px(6.0))
                        .rounded(px(6.0))
                        .border(px(1.0))
                        .border_color(hsla(colors.border, 0.8))
                        .bg(hsla(colors.muted, 0.5))
                        .text_size(px(11.0))
                        .line_height(px(16.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(truncated_label),
                );
            }
            column
                .child(
                    Textarea::new(&pane)
                        .readonly(true)
                        .appearance(false)
                        .bordered(false)
                        .size_full()
                        .font_family(library.font_family.clone())
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .text_color(hsla(colors.foreground, 1.0)),
                )
                .into_any_element()
        }
        TextState::Loading => {
            message(TEXT_LOADING_ID, loading, colors.muted_foreground).into_any_element()
        }
        TextState::Failed(error) => {
            let error = error.clone();
            message(TEXT_ERROR_ID, error, colors.destructive)
                .child(
                    button(
                        TEXT_RETRY_ID,
                        retry,
                        Variant::Outline,
                        ButtonSize::Sm,
                        ButtonState::default(),
                        theme,
                    )
                    .debug_selector(|| TEXT_RETRY_ID.to_string())
                    .role(Role::Button)
                    .on_click(cx.listener(|library, _, _, cx| library.retry_text(cx))),
                )
                .into_any_element()
        }
        TextState::Unavailable | TextState::None => {
            message(TEXT_MISSING_ID, missing, colors.muted_foreground).into_any_element()
        }
    }
}

/// A centred status line that owns the rest of the pane.
fn message(id: &'static str, text: String, color: tterm_ui::tokens::color::Hsl) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(8.0))
        .p(px(24.0))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(hsla(color, 1.0))
        .child(text)
}
