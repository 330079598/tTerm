//! The left column of the log library: every logged session, newest first.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, Role, Stateful, div, px};
use tterm_core::i18n::keys;
use tterm_ui::components::badge::{BadgeVariant, badge};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::data::{LogEntry, format_size};
use super::model::LoadState;
use super::{
    LIST_EMPTY_ID, LIST_ERROR_ID, LIST_ID, LIST_LOADING_ID, LIST_RETRY_ID, LogLibrary, row_id,
};

/// The list column, including its loading, empty and failure states.
pub(super) fn render(library: &LogLibrary, cx: &mut Context<LogLibrary>) -> AnyElement {
    let theme = library.theme;
    let colors = theme.colors;
    let local = library.text(cx, keys::log_library::LOCAL);
    let unknown = library.text(cx, keys::log_library::UNKNOWN_TIME);
    let recording = library.text(cx, keys::log_library::RECORDING);
    let mut list = div()
        .id(LIST_ID)
        .debug_selector(|| LIST_ID.to_string())
        .flex()
        .flex_col()
        .gap(px(2.0))
        .flex_1()
        .min_h(px(0.0))
        .overflow_y_scroll()
        .px(px(8.0))
        .py(px(8.0))
        .role(Role::ListBox);
    match &library.load_state {
        LoadState::Loading if library.entries.is_empty() => {
            list = list.child(
                div()
                    .id(LIST_LOADING_ID)
                    .debug_selector(|| LIST_LOADING_ID.to_string())
                    .p(px(8.0))
                    .text_size(px(12.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(library.text(cx, keys::log_library::LOADING)),
            );
        }
        LoadState::Failed(error) => {
            list = list.child(
                div()
                    .id(LIST_ERROR_ID)
                    .debug_selector(|| LIST_ERROR_ID.to_string())
                    .role(Role::Alert)
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .p(px(8.0))
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(hsla(colors.destructive, 1.0))
                    .child(error.clone())
                    .child(
                        button(
                            LIST_RETRY_ID,
                            library.text(cx, keys::log_library::RETRY),
                            Variant::Outline,
                            ButtonSize::Sm,
                            ButtonState::default(),
                            theme,
                        )
                        .debug_selector(|| LIST_RETRY_ID.to_string())
                        .role(Role::Button)
                        .on_click(cx.listener(|library, _, _, cx| library.load(cx))),
                    ),
            );
        }
        _ if library.entries.is_empty() => {
            list = list.child(
                div()
                    .id(LIST_EMPTY_ID)
                    .debug_selector(|| LIST_EMPTY_ID.to_string())
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.0))
                    .p(px(12.0))
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(library.text(cx, keys::log_library::EMPTY)),
            );
        }
        _ => {
            for entry in &library.entries {
                let selected = library.selected.as_deref() == Some(entry.id.as_str());
                list = list.child(row(
                    library, entry, selected, &local, &unknown, &recording, cx,
                ));
            }
        }
    }
    list.into_any_element()
}

/// One session row: its title, target, start and size.
fn row(
    library: &LogLibrary,
    entry: &LogEntry,
    selected: bool,
    local: &str,
    unknown: &str,
    recording: &str,
    cx: &mut Context<LogLibrary>,
) -> Stateful<Div> {
    let theme = library.theme;
    let colors = theme.colors;
    let title = entry.title(local);
    let id = entry.id.clone();
    let selector = row_id(&entry.id);
    let mut row = div()
        .id(selector.clone())
        .debug_selector(move || selector.clone())
        .flex()
        .flex_col()
        .gap(px(2.0))
        .px(px(9.0))
        .py(px(7.0))
        .rounded(px(6.0))
        .cursor_pointer()
        .role(Role::ListBoxOption)
        .aria_selected(selected)
        .aria_label(title.clone())
        .when(selected, |row| row.bg(hsla(colors.muted, 1.0)))
        .when(!selected, |row| {
            row.hover(|style| style.bg(hsla(colors.muted, 0.6)))
        })
        .on_click(cx.listener(move |library, _, _, cx| library.select(id.clone(), cx)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .min_w(px(0.0))
                        .flex_1()
                        .truncate()
                        .text_size(px(13.0))
                        .font_weight(gpui_kit::FontWeight(500.0))
                        .child(title),
                )
                .when(entry.recording, |line| {
                    line.child(badge(
                        recording.to_string(),
                        BadgeVariant::Destructive,
                        theme,
                        UiTypography::for_scale(100),
                    ))
                }),
        );
    if let Some(target) = entry.target() {
        row = row.child(
            div()
                .truncate()
                .text_size(px(11.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(target),
        );
    }
    row.child(
        div()
            .flex()
            .justify_between()
            .gap(px(8.0))
            .text_size(px(11.0))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .child(
                div()
                    .min_w(px(0.0))
                    .truncate()
                    .child(entry.started_label(unknown)),
            )
            .child(div().flex_none().child(format_size(entry.size_bytes()))),
    )
}
