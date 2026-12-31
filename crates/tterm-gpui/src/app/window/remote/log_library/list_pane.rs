//! The left column of the log library: filter input and logged sessions, newest first.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, ClickEvent, Context, Div, Entity, MouseButton, Role, Stateful, Window, div, px,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::badge::{BadgeVariant, badge};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{CHECK, SEARCH, icon};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::search_input::{SearchClearButton, SearchInputOptions, search_input};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::data::{LogEntry, format_size};
use super::model::LoadState;
use super::{
    DELETE_SELECTED_ID, FILTER_CLEAR_ID, FILTER_CONTENT_ID, FILTER_ID, LIST_EMPTY_ID,
    LIST_ERROR_ID, LIST_ID, LIST_LOADING_ID, LIST_NO_MATCH_ID, LIST_RETRY_ID, LIST_SEARCHING_ID,
    LogLibrary, SELECT_ALL_ID, row_check_id, row_id,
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
                    library.on_filter_changed(cx);
                }
            }),
        );
    library.filter_input = Some(state.clone());
    state
}

/// The list column, including its filter, batch bar, loading, empty and failure states.
pub(super) fn render(
    library: &mut LogLibrary,
    window: &mut Window,
    cx: &mut Context<LogLibrary>,
) -> AnyElement {
    let theme = library.theme;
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
    let visible = library.visible_entries();
    let toolbar = list_toolbar(library, &visible, cx);
    let list = list_body(library, &visible, cx);
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.0))
        .child(filter_box)
        .child(toolbar)
        .child(ScrollContainer::with_vertical_scrollbar(LIST_ID, list))
        .into_any_element()
}

/// The slim bar under the filter: content search, select all and batch delete.
fn list_toolbar(library: &LogLibrary, visible: &[&LogEntry], cx: &mut Context<LogLibrary>) -> Div {
    let theme = library.theme;
    let colors = theme.colors;
    let search_label = library.text(cx, keys::log_library::SEARCH_CONTENT);
    let select_all_label = library.text(cx, keys::log_library::SELECT_ALL);
    let delete_selected_label = library.text(cx, keys::log_library::DELETE_SELECTED);
    let searching_label = library.text(cx, keys::log_library::SEARCHING_CONTENT);
    let has_selectable = visible.iter().any(|entry| !entry.recording);
    let checked_count = library.checked.len();
    let selected_label = (checked_count > 0)
        .then(|| library.text_count(cx, keys::log_library::SELECTED_COUNT, checked_count, &[]));
    let mut bar = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.0))
        .px(px(8.0))
        .pb(px(4.0))
        .child(toolbar_button(
            FILTER_CONTENT_ID,
            search_label,
            Some(SEARCH),
            if library.content_search {
                Variant::Secondary
            } else {
                Variant::Outline
            },
            theme,
            cx,
            |library, cx| library.toggle_content_search(cx),
        ));
    if has_selectable {
        bar = bar.child(toolbar_button(
            SELECT_ALL_ID,
            select_all_label,
            Some(CHECK),
            Variant::Outline,
            theme,
            cx,
            |library, cx| library.select_all_visible(cx),
        ));
    }
    if let Some(label) = selected_label {
        bar = bar.child(
            div()
                .text_size(px(11.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(label),
        );
        bar = bar.child(toolbar_button(
            DELETE_SELECTED_ID,
            delete_selected_label,
            None,
            Variant::Destructive,
            theme,
            cx,
            |library, cx| library.delete_selected(cx),
        ));
    }
    if library.content_searching {
        bar = bar.child(
            div()
                .id(LIST_SEARCHING_ID)
                .debug_selector(|| LIST_SEARCHING_ID.to_string())
                .role(Role::Status)
                .text_size(px(11.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(searching_label),
        );
    }
    bar
}

/// One compact toolbar button with optional leading icon and accessible label.
fn toolbar_button(
    id: &'static str,
    label: String,
    leading: Option<&'static [u8]>,
    variant: Variant,
    theme: Theme,
    cx: &mut Context<LogLibrary>,
    on_click: impl Fn(&mut LogLibrary, &mut Context<LogLibrary>) + 'static,
) -> Stateful<Div> {
    let mut view = button(
        id,
        "",
        variant,
        ButtonSize::Sm,
        ButtonState::default(),
        theme,
    )
    .debug_selector(move || id.to_string())
    .role(Role::Button)
    .aria_label(gpui_kit::SharedString::from(label.clone()))
    .on_click(cx.listener(move |library, _, _, cx| on_click(library, cx)));
    if let Some(leading) = leading {
        view = view.action_icon(leading, hsla(theme.colors.foreground, 1.0), 12.0);
    }
    view.child(label)
}

/// Builds the scrolling list for the current load state and visible rows.
fn list_body(
    library: &LogLibrary,
    visible: &[&LogEntry],
    cx: &mut Context<LogLibrary>,
) -> Stateful<Div> {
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
        .px(px(8.0))
        .py(px(4.0))
        .role(Role::ListBox);
    match &library.load_state {
        LoadState::Loading if library.entries.is_empty() => {
            list = list.child(status_line(
                LIST_LOADING_ID,
                library.text(cx, keys::log_library::LOADING),
                colors.muted_foreground,
            ));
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
            list = list.child(status_line(
                LIST_EMPTY_ID,
                library.text(cx, keys::log_library::EMPTY),
                colors.muted_foreground,
            ));
        }
        _ if library.content_searching && visible.is_empty() => {}
        _ if visible.is_empty() => {
            list = list.child(status_line(
                LIST_NO_MATCH_ID,
                library.text(cx, keys::log_library::NO_MATCH),
                colors.muted_foreground,
            ));
        }
        _ => {
            for entry in visible {
                let selected = library.selected.as_deref() == Some(entry.id.as_str());
                list = list.child(row(
                    library, entry, selected, &local, &unknown, &recording, cx,
                ));
            }
        }
    }
    list
}

/// One centred status line inside the list.
fn status_line(
    id: &'static str,
    text: String,
    color: tterm_ui::tokens::color::Hsl,
) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .flex()
        .flex_col()
        .items_center()
        .gap(px(6.0))
        .p(px(12.0))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(hsla(color, 1.0))
        .child(text)
}

/// One session's selection checkbox; recording rows do not get one.
fn row_checkbox(
    library: &LogLibrary,
    entry: &LogEntry,
    title: &str,
    cx: &mut Context<LogLibrary>,
) -> Stateful<Div> {
    let colors = library.theme.colors;
    let checked = library.checked.contains(&entry.id);
    let selector = row_check_id(&entry.id);
    let debug_selector = selector.clone();
    let aria_label = library.text_args(
        cx,
        keys::log_library::SELECT,
        &[("name", ArgumentValue::Text(title))],
    );
    let id = entry.id.clone();
    div()
        .id(selector)
        .debug_selector(move || debug_selector.clone())
        .role(Role::Button)
        .aria_label(aria_label)
        .aria_selected(checked)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(16.0))
        .rounded(px(4.0))
        .border(px(1.0))
        .border_color(hsla(colors.border, 1.0))
        .cursor_pointer()
        .when(checked, |checkbox| {
            checkbox.bg(hsla(colors.accent, 1.0)).child(icon(
                CHECK,
                hsla(colors.foreground, 1.0),
                12.0,
            ))
        })
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |library, _, _, cx| {
            cx.stop_propagation();
            library.toggle_checked(&id, cx);
        }))
}

/// One session row: its checkbox, title, target, start and size.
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
    let checkbox = (!entry.recording).then(|| row_checkbox(library, entry, &title, cx));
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
                .when_some(checkbox, |line, checkbox| line.child(checkbox))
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
