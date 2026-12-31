//! The list side of the library: the search, the mode switcher, the tag
//! filter and the saved or recent commands.
//!
//! The list keeps the WebView's shape: a search over every field, three
//! segments for All, Favorites and Recent, and one row per command with its
//! favorite star. The states the list can be in — loading, a failed load,
//! nothing found and nothing saved — each replace the rows.

use gpui_kit::prelude::*;
use gpui_kit::{BoxShadow, ClickEvent, Context, Div, MouseButton, Role, Stateful, div, px};
use tterm_core::command_library::models::SavedCommand;
use tterm_core::command_library::recent::RecentCommand;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey};
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::badge::{BadgeVariant, badge};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{CLOCK, FILE_CODE_2, PLUS, STAR, icon};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::search_input::{SearchClearButton, SearchInputOptions, search_input};
use tterm_ui::tokens::gpui::hsla;

use super::{
    COMMAND_LIBRARY_EMPTY_NEW_ID, COMMAND_LIBRARY_ERROR_ID, COMMAND_LIBRARY_LIST_ID,
    COMMAND_LIBRARY_RETRY_ID, COMMAND_LIBRARY_SEARCH_CLEAR_ID, COMMAND_LIBRARY_SEARCH_ID,
    COMMAND_LIBRARY_STATUS_ID, CommandLibraryMode, CommandLibraryView, data, favorite_id, mode_id,
    row_id, tag_filter_id, typography,
};

/// The search field's height.
const FILTER_HEIGHT: f32 = 34.0;

/// The rows the list shows and the selection among them.
struct ListRows<'a> {
    saved: &'a [SavedCommand],
    recent: &'a [RecentCommand],
    favorite_pending: &'a Option<String>,
}

/// Renders the search, the filters and the commands they show.
pub(super) fn render(view: &mut CommandLibraryView, cx: &mut Context<CommandLibraryView>) -> Div {
    let theme = view.theme;
    let colors = theme.colors;
    let saved = view.visible_saved();
    let recent = view.visible_recent();
    let favorite_pending = view.favorite_pending.clone();
    let rows = ListRows {
        saved: &saved,
        recent: &recent,
        favorite_pending: &favorite_pending,
    };
    let selected_saved = view.selected_saved_id();
    let selected_recent = view.selected_recent_id();
    let tags = view.tags.clone();
    let mode = view.mode;
    let tag_filter = view.tag_filter.clone();
    let loading = view.loading;
    let load_error = view.load_error.clone();
    let filtering = view.is_filtering();
    let mut pane = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .px(px(12.0))
                .py(px(10.0))
                .border_b(px(1.0))
                .border_color(hsla(colors.border, 0.7))
                .child(search_row(view, cx)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .px(px(12.0))
                .py(px(8.0))
                .border_b(px(1.0))
                .border_color(hsla(colors.border, 0.7))
                .child(mode_switcher(view, mode, cx))
                .children(
                    (!mode.is_recent() && !tags.is_empty())
                        .then(|| tag_pills(view, &tags, tag_filter.as_deref(), cx)),
                ),
        );
    if loading {
        pane = pane.child(status(
            cx,
            view,
            COMMAND_LIBRARY_STATUS_ID,
            None,
            keys::command_library::LOADING,
            None,
        ));
    } else if let Some(error) = load_error {
        pane = pane.child(failed_load(view, &error, cx));
    } else if mode.is_recent() && rows.recent.is_empty() {
        pane = pane.child(empty_state(
            view,
            cx,
            CLOCK,
            keys::command_library::RECENT_EMPTY,
            keys::command_library::RECENT_EMPTY_HINT,
            false,
        ));
    } else if !mode.is_recent() && rows.saved.is_empty() {
        pane = pane.child(empty_state(
            view,
            cx,
            FILE_CODE_2,
            if filtering {
                keys::command_library::NO_RESULTS
            } else {
                keys::command_library::EMPTY
            },
            if filtering {
                keys::command_library::NO_RESULTS_HINT
            } else {
                keys::command_library::EMPTY_HINT
            },
            !filtering,
        ));
    } else {
        pane = pane.child(list(view, cx, &rows, selected_saved, selected_recent));
    }
    pane
}

/// The search icon and its field.
fn search_row(view: &mut CommandLibraryView, cx: &mut Context<CommandLibraryView>) -> Div {
    let theme = view.theme;
    let Some(search) = view.search_input.clone() else {
        return div();
    };
    let label = view.text(cx, keys::command_library::SEARCH_PLACEHOLDER);
    let clear = (!search.read(cx).value().is_empty()).then(|| SearchClearButton {
        id: COMMAND_LIBRARY_SEARCH_CLEAR_ID,
        aria_label: view.text(cx, keys::TAB_CLEAR),
        on_click: Box::new(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.clear_search(window, cx);
        })),
    });
    search_input(
        &search,
        SearchInputOptions {
            height: FILTER_HEIGHT,
            input_id: Some(COMMAND_LIBRARY_SEARCH_ID),
            aria_label: Some(label),
            ..SearchInputOptions::new(theme)
        },
        clear,
    )
}

/// The three segments that pick the list.
fn mode_switcher(
    view: &mut CommandLibraryView,
    mode: CommandLibraryMode,
    cx: &mut Context<CommandLibraryView>,
) -> Div {
    let theme = view.theme;
    let colors = theme.colors;
    let mut row = div()
        .flex()
        .rounded(px(6.0))
        .bg(hsla(colors.muted, 0.55))
        .p(px(2.0));
    for candidate in [
        CommandLibraryMode::All,
        CommandLibraryMode::Favorites,
        CommandLibraryMode::Recent,
    ] {
        let id = mode_id(candidate);
        let label = view.text(cx, candidate.label_key());
        let chosen = candidate == mode;
        row = row.child(
            div()
                .id(id.clone())
                .debug_selector(move || id.clone())
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .h(px(28.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .role(Role::Button)
                .aria_label(label.clone())
                .text_size(px(12.0))
                .font_weight(gpui_kit::FontWeight(500.0))
                .when(chosen, |this| {
                    this.bg(hsla(colors.background, 1.0))
                        .text_color(hsla(colors.foreground, 1.0))
                        .shadow(vec![
                            BoxShadow::new(px(0.0), px(1.0), gpui_kit::black().opacity(0.05))
                                .blur_radius(px(1.0)),
                        ])
                })
                .when(!chosen, |this| {
                    this.text_color(hsla(colors.muted_foreground, 1.0))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_mode(candidate, cx);
                }))
                .child(label),
        );
    }
    row
}

/// One pill per tag; choosing a pill filters, choosing it again clears.
fn tag_pills(
    view: &mut CommandLibraryView,
    tags: &[String],
    chosen: Option<&str>,
    cx: &mut Context<CommandLibraryView>,
) -> Div {
    let theme = view.theme;
    let colors = theme.colors;
    let mut row = div().flex().flex_wrap().gap(px(6.0));
    for tag in tags {
        let id = tag_filter_id(tag);
        let value = tag.clone();
        let is_chosen = chosen.is_some_and(|current| current.to_lowercase() == tag.to_lowercase());
        row = row.child(
            div()
                .id(id.clone())
                .debug_selector(move || id.clone())
                .flex()
                .items_center()
                .h(px(24.0))
                .px(px(8.0))
                .rounded_full()
                .border(px(1.0))
                .cursor_pointer()
                .role(Role::Button)
                .aria_label(tag.clone())
                .text_size(px(11.0))
                .line_height(px(14.0))
                .when(is_chosen, |this| {
                    this.border_color(hsla(colors.primary, 1.0))
                        .bg(hsla(colors.primary, 0.12))
                        .text_color(hsla(colors.primary, 1.0))
                })
                .when(!is_chosen, |this| {
                    this.border_color(hsla(colors.border, 1.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_tag_filter(&value, cx);
                }))
                .child(tag.clone()),
        );
    }
    row
}

/// The scrolling list of saved or recent commands.
fn list(
    view: &mut CommandLibraryView,
    cx: &mut Context<CommandLibraryView>,
    rows: &ListRows<'_>,
    selected_saved: Option<String>,
    selected_recent: Option<String>,
) -> impl IntoElement {
    let mut list = div()
        .id(COMMAND_LIBRARY_LIST_ID)
        .debug_selector(|| COMMAND_LIBRARY_LIST_ID.to_string())
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.0));
    if view.mode.is_recent() {
        for command in rows.recent {
            list = list.child(recent_row(
                view,
                cx,
                command,
                selected_recent.as_deref() == Some(command.id.as_str()),
                rows.favorite_pending,
            ));
        }
    } else {
        for command in rows.saved {
            list = list.child(saved_row(
                view,
                cx,
                command,
                selected_saved.as_deref() == Some(command.id.as_str()),
                rows.favorite_pending,
            ));
        }
    }
    ScrollContainer::with_tracked_vertical_scrollbar(
        "command-library-list-scroll",
        &view.scroll,
        list,
    )
}

/// One saved command's row.
fn saved_row(
    view: &mut CommandLibraryView,
    cx: &mut Context<CommandLibraryView>,
    command: &SavedCommand,
    selected: bool,
    favorite_pending: &Option<String>,
) -> Stateful<Div> {
    let theme = view.theme;
    let colors = theme.colors;
    let id = row_id(&command.id);
    let star_id = favorite_id(&command.id);
    let select_id = command.id.clone();
    let star_command_id = command.id.clone();
    let pending = favorite_pending.as_deref() == Some(command.id.as_str());
    let favorite = command.is_favorite;
    let favorite_label = view.text(
        cx,
        if favorite {
            keys::command_library::UNFAVORITE
        } else {
            keys::command_library::FAVORITE
        },
    );
    let mut tags = div().flex().items_center().flex_wrap().gap(px(4.0));
    if command.scope_type == "profile" {
        tags = tags.child(badge(
            view.text(cx, keys::command_library::SCOPE_PROFILE_BADGE),
            BadgeVariant::Outline,
            theme,
            typography(),
        ));
    }
    for tag in command.tags.iter().take(2) {
        tags = tags.child(badge(
            tag.clone(),
            BadgeVariant::Secondary,
            theme,
            typography(),
        ));
    }
    div()
        .id(id.clone())
        .debug_selector(move || id.clone())
        .flex()
        .items_start()
        .gap(px(4.0))
        .w_full()
        .border_b(px(1.0))
        .border_color(hsla(colors.border, 0.6))
        .when(selected, |this| this.bg(hsla(colors.primary, 0.08)))
        .hover(move |this| this.bg(hsla(colors.muted, 0.4)))
        .cursor_pointer()
        .role(Role::Button)
        .aria_label(command.name.clone())
        .on_click(cx.listener(move |this, _, _, cx| {
            this.select_saved(&select_id, cx);
        }))
        .child(
            div()
                .flex_none()
                .w(px(2.0))
                .self_stretch()
                .when(selected, |this| this.bg(hsla(colors.primary, 1.0))),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .flex_1()
                .min_w(px(0.0))
                .px(px(14.0))
                .py(px(10.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .font_weight(gpui_kit::FontWeight(500.0))
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .child(command.name.clone()),
                )
                .child(
                    div()
                        .font_family("monospace")
                        .text_size(px(11.0))
                        .line_height(px(16.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .child(command.command_text.clone()),
                )
                .child(tags),
        )
        .child(
            div()
                .id(star_id.clone())
                .debug_selector(move || star_id.clone())
                .flex()
                .items_center()
                .justify_center()
                .size(px(26.0))
                .mt(px(8.0))
                .mr(px(6.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .role(Role::Button)
                .aria_label(favorite_label)
                .when(favorite, |this| this.text_color(hsla(colors.warning, 1.0)))
                .when(!pending, |this| {
                    this.on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_favorite(&star_command_id, cx);
                    }))
                })
                .action_icon_if(
                    !pending,
                    STAR,
                    if favorite {
                        hsla(colors.warning, 1.0)
                    } else {
                        hsla(colors.muted_foreground, 1.0)
                    },
                    14.0,
                ),
        )
}

/// One recent run's row.
fn recent_row(
    view: &mut CommandLibraryView,
    cx: &mut Context<CommandLibraryView>,
    command: &RecentCommand,
    selected: bool,
    favorite_pending: &Option<String>,
) -> Stateful<Div> {
    let theme = view.theme;
    let colors = theme.colors;
    let id = row_id(&command.id);
    let star_id = favorite_id(&command.id);
    let select_id = command.id.clone();
    let star_command_id = command.id.clone();
    let pending = favorite_pending.as_deref() == Some(command.id.as_str());
    let favorite = data::saved_command_for_recent(&view.commands, command)
        .is_some_and(|saved| saved.is_favorite);
    let favorite_label = view.text(
        cx,
        if favorite {
            keys::command_library::UNFAVORITE
        } else {
            keys::command_library::FAVORITE
        },
    );
    let profile = command
        .profile_name
        .clone()
        .unwrap_or_else(|| view.text(cx, keys::command_library::SCOPE_GLOBAL));
    let uses = view.text_argument(
        cx,
        keys::command_library::RECENT_USE_COUNT,
        "count",
        ArgumentValue::Number(command.use_count as f64),
    );
    div()
        .id(id.clone())
        .debug_selector(move || id.clone())
        .flex()
        .items_start()
        .gap(px(4.0))
        .w_full()
        .border_b(px(1.0))
        .border_color(hsla(colors.border, 0.6))
        .when(selected, |this| this.bg(hsla(colors.primary, 0.08)))
        .hover(move |this| this.bg(hsla(colors.muted, 0.4)))
        .cursor_pointer()
        .role(Role::Button)
        .aria_label(command.command_text.clone())
        .on_click(cx.listener(move |this, _, _, cx| {
            this.select_recent(&select_id, cx);
        }))
        .child(
            div()
                .flex_none()
                .w(px(2.0))
                .self_stretch()
                .when(selected, |this| this.bg(hsla(colors.primary, 1.0))),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .flex_1()
                .min_w(px(0.0))
                .px(px(14.0))
                .py(px(10.0))
                .child(
                    div()
                        .font_family("monospace")
                        .text_size(px(12.0))
                        .line_height(px(17.0))
                        .font_weight(gpui_kit::FontWeight(500.0))
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .child(command.command_text.clone()),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .text_size(px(11.0))
                        .line_height(px(15.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(profile)
                        .child(div().child("·"))
                        .child(uses),
                ),
        )
        .child(
            div()
                .id(star_id.clone())
                .debug_selector(move || star_id.clone())
                .flex()
                .items_center()
                .justify_center()
                .size(px(26.0))
                .mt(px(8.0))
                .mr(px(6.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .role(Role::Button)
                .aria_label(favorite_label)
                .when(favorite, |this| this.text_color(hsla(colors.warning, 1.0)))
                .when(!pending, |this| {
                    this.on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_recent_favorite(&star_command_id, cx);
                    }))
                })
                .action_icon_if(
                    !pending,
                    STAR,
                    if favorite {
                        hsla(colors.warning, 1.0)
                    } else {
                        hsla(colors.muted_foreground, 1.0)
                    },
                    14.0,
                ),
        )
}

/// The loading row or one empty list's message.
fn status(
    cx: &mut Context<CommandLibraryView>,
    view: &CommandLibraryView,
    id: &'static str,
    leading: Option<&'static [u8]>,
    title: TranslationKey,
    hint: Option<TranslationKey>,
) -> Stateful<Div> {
    let theme = view.theme;
    let colors = theme.colors;
    let mut body = div()
        .id(id)
        .debug_selector(move || id.to_string())
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(4.0))
        .px(px(20.0))
        .py(px(40.0))
        .flex_1();
    if let Some(leading) = leading {
        body = body.child(icon(leading, hsla(colors.muted_foreground, 1.0), 20.0));
    }
    body = body.child(
        div()
            .text_size(px(12.0))
            .line_height(px(18.0))
            .font_weight(gpui_kit::FontWeight(500.0))
            .child(view.text(cx, title)),
    );
    if let Some(hint) = hint {
        body = body.child(
            div()
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(view.text(cx, hint)),
        );
    }
    body
}

/// The empty state and, when nothing is filtered out, a New Command button.
fn empty_state(
    view: &mut CommandLibraryView,
    cx: &mut Context<CommandLibraryView>,
    leading: &'static [u8],
    title: TranslationKey,
    hint: TranslationKey,
    offer_new: bool,
) -> Stateful<Div> {
    let mut body = status(
        cx,
        view,
        COMMAND_LIBRARY_STATUS_ID,
        Some(leading),
        title,
        Some(hint),
    );
    if offer_new {
        let theme = view.theme;
        let label = view.text(cx, keys::command_library::NEW_COMMAND);
        body = body.child(
            div().mt(px(8.0)).child(
                button(
                    COMMAND_LIBRARY_EMPTY_NEW_ID,
                    "",
                    Variant::Outline,
                    ButtonSize::Sm,
                    ButtonState::default(),
                    theme,
                )
                .debug_selector(|| COMMAND_LIBRARY_EMPTY_NEW_ID.to_string())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_editor(None, window, cx);
                }))
                .action_icon(PLUS, hsla(theme.colors.foreground, 1.0), 13.0)
                .child(label),
            ),
        );
    }
    body
}

/// The failed-load state with its message and Retry button.
fn failed_load(
    view: &mut CommandLibraryView,
    error: &str,
    cx: &mut Context<CommandLibraryView>,
) -> Stateful<Div> {
    let theme = view.theme;
    let colors = theme.colors;
    let retry = view.text(cx, keys::command_library::RETRY);
    div()
        .id(COMMAND_LIBRARY_STATUS_ID)
        .debug_selector(|| COMMAND_LIBRARY_STATUS_ID.to_string())
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .px(px(20.0))
        .py(px(40.0))
        .flex_1()
        .child(
            div()
                .text_size(px(12.0))
                .font_weight(gpui_kit::FontWeight(500.0))
                .child(view.text(cx, keys::command_library::LOAD_FAILED)),
        )
        .child(
            div()
                .id(COMMAND_LIBRARY_ERROR_ID)
                .debug_selector(|| COMMAND_LIBRARY_ERROR_ID.to_string())
                .max_w(px(280.0))
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(error.to_owned()),
        )
        .child(
            div().mt(px(6.0)).child(
                button(
                    COMMAND_LIBRARY_RETRY_ID,
                    retry,
                    Variant::Outline,
                    ButtonSize::Sm,
                    ButtonState::default(),
                    theme,
                )
                .debug_selector(|| COMMAND_LIBRARY_RETRY_ID.to_string())
                .on_click(cx.listener(|this, _, window, cx| this.retry(window, cx))),
            ),
        )
}
