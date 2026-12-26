//! The left column of the log library: filter input and logged sessions, newest first.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, ClickEvent, Context, Div, Entity, Role, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_ui::components::badge::{BadgeVariant, badge};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::search_input::{SearchClearButton, SearchInputOptions, search_input};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::data::{LogEntry, format_size};
use super::model::LoadState;
use super::{
    FILTER_CLEAR_ID, FILTER_ID, LIST_EMPTY_ID, LIST_ERROR_ID, LIST_ID, LIST_LOADING_ID,
    LIST_NO_MATCH_ID, LIST_RETRY_ID, LogLibrary, row_id,
};

/// Lazily builds the list filter input on the first frame that needs a window.
fn ensure_filter_input(
    library: &mut LogLibrary,
    window: &mut Window,
    cx: &mut Context<LogLibrary>,
) -> Entity<InputState> {
    if let Some(state) = &library.filter_input {
        return state.clone();
    }
    let placeholder = library.text(cx, keys::log_library::FILTER);
    let state = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
    library._filter_sub =
        Some(
            cx.subscribe_in(&state, window, |library, input, event, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    library.filter = input.read(cx).value().to_string();
                    cx.notify();
                }
            }),
        );
    library.filter_input = Some(state.clone());
    state
}

/// The list column, including its filter, loading, empty and failure states.
pub(super) fn render(
    library: &mut LogLibrary,
    window: &mut Window,
    cx: &mut Context<LogLibrary>,
) -> AnyElement {
    let theme = library.theme;
    let colors = theme.colors;
    let filter_state = ensure_filter_input(library, window, cx);
    let clear = (!filter_state.read(cx).value().is_empty()).then(|| SearchClearButton {
        id: FILTER_CLEAR_ID,
        aria_label: library.text(cx, keys::TAB_CLEAR),
        on_click: Box::new(cx.listener(|library, _: &ClickEvent, window, cx| {
            library.clear_filter(window, cx);
        })),
    });
    let filter_box = div()
        .px(px(8.0))
        .pt(px(8.0))
        .pb(px(4.0))
        .child(search_input(
            &filter_state,
            SearchInputOptions {
                height: 30.0,
                input_id: Some(FILTER_ID),
                ..SearchInputOptions::new(theme)
            },
            clear,
        ));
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
        .px(px(8.0))
        .py(px(4.0))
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
            let filtered: Vec<&LogEntry> = library
                .entries
                .iter()
                .filter(|entry| entry.matches_filter(&library.filter))
                .collect();
            if filtered.is_empty() {
                list = list.child(
                    div()
                        .id(LIST_NO_MATCH_ID)
                        .debug_selector(|| LIST_NO_MATCH_ID.to_string())
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(6.0))
                        .p(px(12.0))
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(library.text(cx, keys::log_library::NO_MATCH)),
                );
            } else {
                for entry in filtered {
                    let selected = library.selected.as_deref() == Some(entry.id.as_str());
                    list = list.child(row(
                        library, entry, selected, &local, &unknown, &recording, cx,
                    ));
                }
            }
        }
    }
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.0))
        .child(filter_box)
        .child(ScrollContainer::with_vertical_scrollbar(LIST_ID, list))
        .into_any_element()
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
        .on_click(cx.listener(move |library, _, window, cx| {
            library.select_from_list(id.clone(), window, cx)
        }))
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
