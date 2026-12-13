//! The right column of the log library: the selected session and its text.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, Role, Stateful, div, px};
use tterm_core::i18n::keys;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{FILE_DOWN, FOLDER_OPEN, TRASH_2, icon};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::data::format_size;
use super::model::{ReplayState, TextState};
use super::{
    ACTION_ERROR_ID, DELETE_ID, EXPORT_ID, LogLibrary, NOTICE_ID, REVEAL_ID, TEXT_ERROR_ID,
    TEXT_ID, TEXT_LOADING_ID, TEXT_MISSING_ID, TEXT_RETRY_ID,
};

const REPLAY_ID: &str = "log-library-replay";

/// The selected session's header and text, or the empty-state message.
pub(super) fn render(library: &mut LogLibrary, cx: &mut Context<LogLibrary>) -> AnyElement {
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
        .child(content(library, cx))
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
    let export_id = entry.id.clone();
    let reveal_id = entry.id.clone();
    let has_raw = entry.has_raw;
    let recording = entry.recording;
    let mut facts: Vec<String> = Vec::new();
    if let Some(target) = entry.target() {
        facts.push(target);
    }
    if !entry.folder().is_empty() {
        facts.push(entry.folder().to_string());
    }
    facts.push(entry.started_label(&unknown));
    facts.push(format_size(entry.size_bytes()));
    let export = library.text(cx, keys::log_library::EXPORT_CAST);
    let reveal = library.text(cx, keys::log_library::REVEAL);
    let delete = library.text(cx, keys::log_library::DELETE);
    let delete_recording = library.text(cx, keys::log_library::DELETE_RECORDING);
    let mut actions = div().flex().flex_wrap().items_center().gap(px(6.0));
    actions = actions.child(detail_button(
        theme,
        DetailAction {
            id: EXPORT_ID,
            label: export,
            leading: FILE_DOWN,
            variant: Variant::Outline,
            disabled: !has_raw,
        },
        cx,
        move |library, _, cx| library.export(export_id.clone(), cx),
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
    let delete_id = entry.id.clone();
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
    actions = actions.child(if recording {
        delete_button.aria_description(delete_recording)
    } else {
        delete_button
    });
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
    .child(icon(leading, hsla(theme.colors.foreground, 1.0), 14.0))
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

/// The text area: loading, the failure with its Retry, the missing-log note
/// or the log itself.
fn content(library: &mut LogLibrary, cx: &mut Context<LogLibrary>) -> Stateful<Div> {
    if let Some(replay) = replay_content(library, cx) {
        return replay;
    }
    let theme = library.theme;
    let colors = theme.colors;
    match &library.text {
        TextState::Loading => message(
            TEXT_LOADING_ID,
            library.text(cx, keys::log_library::LOADING),
            colors.muted_foreground,
        ),
        TextState::Failed(error) => {
            let error = error.clone();
            let retry = library.text(cx, keys::log_library::RETRY);
            message(TEXT_ERROR_ID, error, colors.destructive).child(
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
        }
        TextState::Unavailable | TextState::None => message(
            TEXT_MISSING_ID,
            library.text(cx, keys::log_library::TEXT_MISSING),
            colors.muted_foreground,
        ),
        TextState::Loaded(text) => {
            let text = text.clone();
            div()
                .id(TEXT_ID)
                .debug_selector(|| TEXT_ID.to_string())
                .flex_1()
                .min_h(px(0.0))
                .overflow_y_scroll()
                .px(px(16.0))
                .py(px(10.0))
                .font_family("monospace")
                .text_size(px(12.0))
                .line_height(px(18.0))
                .child(text)
        }
    }
}

/// Displays the selected raw recording without attaching it to a live session.
fn replay_content(library: &mut LogLibrary, cx: &mut Context<LogLibrary>) -> Option<Stateful<Div>> {
    let (_, state) = library.replay_snapshot()?;
    match state {
        ReplayState::Loading => None,
        ReplayState::Failed(error) => {
            let _ = error;
            None
        }
        ReplayState::Ready(bytes) => {
            if bytes.is_empty() {
                return None;
            }
            let text = library.replay_text_for_render()?;
            let playing = library
                .replay
                .player()
                .is_some_and(|player| player.is_playing());
            Some(
                div()
                    .id(REPLAY_ID)
                    .debug_selector(|| REPLAY_ID.to_string())
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .px(px(16.0))
                    .py(px(10.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(replay_controls(library, playing, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_h(px(0.0))
                            .font_family("monospace")
                            .text_size(px(12.0))
                            .line_height(px(18.0))
                            .child(text),
                    ),
            )
        }
    }
}

fn replay_controls(library: &LogLibrary, playing: bool, cx: &mut Context<LogLibrary>) -> Div {
    let theme = library.theme;
    div()
        .flex()
        .gap(px(6.0))
        .child(
            button(
                "log-library-replay-play",
                if playing { "Pause" } else { "Play" },
                Variant::Outline,
                ButtonSize::Sm,
                ButtonState::default(),
                theme,
            )
            .on_click(cx.listener(|library, _, _, cx| {
                library.replay_toggle_playing();
                library.replay_sync_timer(cx);
                cx.notify();
            })),
        )
        .child(
            button(
                "log-library-replay-slower",
                "-",
                Variant::Outline,
                ButtonSize::Sm,
                ButtonState::default(),
                theme,
            )
            .on_click(cx.listener(|library, _, _, cx| {
                let speed = library.replay.player().map_or(1.0, |player| player.speed());
                library.replay_set_speed(speed / 2.0);
                cx.notify();
            })),
        )
        .child(
            button(
                "log-library-replay-faster",
                "+",
                Variant::Outline,
                ButtonSize::Sm,
                ButtonState::default(),
                theme,
            )
            .on_click(cx.listener(|library, _, _, cx| {
                let speed = library.replay.player().map_or(1.0, |player| player.speed());
                library.replay_set_speed(speed * 2.0);
                cx.notify();
            })),
        )
        .child(
            button(
                "log-library-replay-font-smaller",
                "A-",
                Variant::Outline,
                ButtonSize::Sm,
                ButtonState::default(),
                theme,
            )
            .on_click(cx.listener(|library, _, _, cx| {
                let size = library
                    .replay
                    .player()
                    .map_or(14.0, |player| player.font_size());
                library.replay_set_font_size(size - 1.0);
                cx.notify();
            })),
        )
        .child(
            button(
                "log-library-replay-font-larger",
                "A+",
                Variant::Outline,
                ButtonSize::Sm,
                ButtonState::default(),
                theme,
            )
            .on_click(cx.listener(|library, _, _, cx| {
                let size = library
                    .replay
                    .player()
                    .map_or(14.0, |player| player.font_size());
                library.replay_set_font_size(size + 1.0);
                cx.notify();
            })),
        )
        .child(
            button(
                "log-library-replay-restart",
                "Restart",
                Variant::Outline,
                ButtonSize::Sm,
                ButtonState::default(),
                theme,
            )
            .on_click(cx.listener(|library, _, _, cx| {
                library.replay_seek_fraction(0.0);
                cx.notify();
            })),
        )
        .child(
            button(
                "log-library-replay-end",
                "End",
                Variant::Outline,
                ButtonSize::Sm,
                ButtonState::default(),
                theme,
            )
            .on_click(cx.listener(|library, _, _, cx| {
                library.replay_seek_fraction(1.0);
                cx.notify();
            })),
        )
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
