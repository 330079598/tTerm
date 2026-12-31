//! The detail side of the library: the selected command, what it does, and
//! the actions that insert, hand over, copy, edit or delete it.
//!
//! Inserting a saved command asks for its variables first when it has any, and
//! for a plain confirmation when it asks for one before it runs. The recent
//! pane shows the run's text, its profile, its count and the two actions it
//! offers.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Role, Stateful, div, px};
use tterm_core::command_library::models::SavedCommand;
use tterm_core::command_library::recent::RecentCommand;
use tterm_core::command_library::variables::{active_variables, format_placeholder};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::badge::{BadgeVariant, badge};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{
    BRACES, COMMAND_CARDS, COPY, FILE_CODE_2, PENCIL, STAR, TRASH_2, icon,
};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::tokens::gpui::hsla;

use super::{
    COMMAND_LIBRARY_COMPOSER_ID, COMMAND_LIBRARY_COPY_ID, COMMAND_LIBRARY_DELETE_ID,
    COMMAND_LIBRARY_DETAIL_ID, COMMAND_LIBRARY_EDIT_ID, COMMAND_LIBRARY_INSERT_ID,
    COMMAND_LIBRARY_PREVIEW_ID, COMMAND_LIBRARY_RECENT_SAVE_ID, CommandLibraryView, typography,
};

/// Renders the selected command, or the hint that asks for one.
pub(super) fn render(
    view: &mut CommandLibraryView,
    cx: &mut Context<CommandLibraryView>,
) -> impl IntoElement {
    let theme = view.theme;
    let colors = theme.colors;
    let mut pane = div()
        .id(COMMAND_LIBRARY_DETAIL_ID)
        .debug_selector(|| COMMAND_LIBRARY_DETAIL_ID.to_string())
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.0));
    if view.mode.is_recent() {
        if let Some(recent) = view.selected_recent_command() {
            pane = pane.child(recent_detail(view, cx, &recent));
            return ScrollContainer::with_vertical_scrollbar("command-library-detail-scroll", pane);
        }
    } else if let Some(command) = view.selected_saved_command() {
        pane = pane.child(saved_detail(view, cx, &command));
        return ScrollContainer::with_vertical_scrollbar("command-library-detail-scroll", pane);
    }
    pane = pane.child(
        div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .flex_1()
            .px(px(24.0))
            .py(px(48.0))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .child(icon(
                COMMAND_CARDS,
                hsla(colors.muted_foreground, 1.0),
                24.0,
            ))
            .child(
                div()
                    .text_size(px(12.0))
                    .child(view.text(cx, keys::command_library::SELECT_HINT)),
            ),
    );
    ScrollContainer::with_vertical_scrollbar("command-library-detail-scroll", pane)
}

/// One saved command's detail.
fn saved_detail(
    view: &mut CommandLibraryView,
    cx: &mut Context<CommandLibraryView>,
    command: &SavedCommand,
) -> Div {
    let theme = view.theme;
    let colors = theme.colors;
    let variables = active_variables(&command.command_text, &command.variables);
    let scope = if command.scope_type == "profile" {
        view.text(cx, keys::command_library::SCOPE_PROFILE_BADGE)
    } else {
        view.text(cx, keys::command_library::SCOPE_GLOBAL)
    };
    let uses = view.text_argument(
        cx,
        keys::command_library::USED_COUNT,
        "count",
        ArgumentValue::Number(command.use_count as f64),
    );
    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .px(px(18.0))
        .py(px(16.0));
    body = body.child(saved_header(view, cx, command));
    body = body.child(preview(view, cx, &command.command_text));
    body = body.child(
        div()
            .flex()
            .flex_wrap()
            .gap(px(16.0))
            .child(detail_fact(
                view,
                cx,
                keys::command_library::SCOPE_LABEL,
                scope,
            ))
            .child(detail_fact(
                view,
                cx,
                keys::command_library::USED_LABEL,
                uses,
            )),
    );
    if !variables.is_empty() {
        let mut badges = div().flex().flex_wrap().gap(px(6.0));
        for variable in &variables {
            let type_key = variable_type_key(&variable.value_type);
            badges = badges.child(badge(
                format_placeholder(&variable.name),
                BadgeVariant::Outline,
                theme,
                typography(),
            ));
            let _ = type_key;
        }
        body = body.child(detail_section(
            view,
            cx,
            keys::command_library::VARIABLES_TITLE,
            badges,
        ));
    }
    if command.confirm_before_run {
        body = body.child(detail_section(
            view,
            cx,
            keys::command_library::FORM_CONFIRM_BEFORE_RUN,
            div()
                .text_size(px(12.0))
                .child(view.text(cx, keys::command_library::CONFIRM_ENABLED)),
        ));
    }
    let mut tag_row = div().flex().flex_wrap().gap(px(6.0));
    if command.tags.is_empty() {
        tag_row = tag_row.child(
            div()
                .text_size(px(11.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(view.text(cx, keys::command_library::NO_TAGS)),
        );
    }
    for tag in &command.tags {
        tag_row = tag_row.child(badge(
            tag.clone(),
            BadgeVariant::Secondary,
            theme,
            typography(),
        ));
    }
    body = body.child(detail_section(
        view,
        cx,
        keys::command_library::TAGS_LABEL,
        tag_row,
    ));
    body = body.child(actions(view, cx, command));
    body
}

/// One recent run's detail.
fn recent_detail(
    view: &mut CommandLibraryView,
    cx: &mut Context<CommandLibraryView>,
    recent: &RecentCommand,
) -> Div {
    let theme = view.theme;
    let colors = theme.colors;
    let saved = super::data::saved_command_for_recent(&view.commands, recent).cloned();
    let favorite = saved.as_ref().is_some_and(|command| command.is_favorite);
    let profile = recent
        .profile_name
        .clone()
        .unwrap_or_else(|| view.text(cx, keys::command_library::SCOPE_GLOBAL));
    let uses = view.text_argument(
        cx,
        keys::command_library::RECENT_USE_COUNT,
        "count",
        ArgumentValue::Number(recent.use_count as f64),
    );
    let save_id = recent.id.clone();
    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .px(px(18.0))
        .py(px(16.0));
    body = body.child(
        div()
            .flex()
            .items_start()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .min_w(px(0.0))
                    .child(
                        div()
                            .text_size(px(15.0))
                            .line_height(px(20.0))
                            .font_weight(gpui_kit::FontWeight(600.0))
                            .child(view.text(cx, keys::command_library::RECENT_COMMAND)),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(hsla(colors.muted_foreground, 1.0))
                            .child(profile),
                    ),
            )
            .child(icon_button(
                view,
                cx,
                COMMAND_LIBRARY_RECENT_SAVE_ID,
                if favorite {
                    keys::command_library::UNFAVORITE
                } else {
                    keys::command_library::FAVORITE
                },
                STAR,
                if favorite {
                    IconTone::Star
                } else {
                    IconTone::Default
                },
                move |this, _, cx| {
                    this.toggle_recent_favorite(&save_id, cx);
                },
            )),
    );
    body = body.child(preview(view, cx, &recent.command_text));
    body = body.child(
        div()
            .flex()
            .flex_wrap()
            .gap(px(16.0))
            .child(detail_fact(
                view,
                cx,
                keys::command_library::USED_LABEL,
                uses,
            ))
            .child(detail_fact(
                view,
                cx,
                keys::command_library::LAST_USED_LABEL,
                format_timestamp(recent.last_used_at),
            )),
    );
    body.child(recent_actions(view, cx, recent))
}

/// The Insert, Composer, Copy actions and the hint that explains a disabled
/// Insert.
fn actions(
    view: &mut CommandLibraryView,
    cx: &mut Context<CommandLibraryView>,
    command: &SavedCommand,
) -> Div {
    let theme = view.theme;
    let colors = theme.colors;
    let can_insert = view.can_insert;
    let inserting = view.inserting;
    let insert_label = if inserting {
        view.text(cx, keys::command_library::INSERTING)
    } else {
        view.text(cx, keys::command_library::INSERT)
    };
    let composer_label = view.text(cx, keys::command_library::INSERT_INTO_COMPOSER);
    let insert_command = command.clone();
    let composer_command = command.clone();
    let copy_command = command.command_text.clone();
    let has_composer = view.hooks.on_load_in_composer.is_some();
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .pt(px(4.0))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(8.0))
                .child(
                    button(
                        COMMAND_LIBRARY_INSERT_ID,
                        "",
                        Variant::Default,
                        ButtonSize::Sm,
                        ButtonState {
                            disabled: !can_insert || inserting,
                            ..ButtonState::default()
                        },
                        theme,
                    )
                    .debug_selector(|| COMMAND_LIBRARY_INSERT_ID.to_string())
                    .role(Role::Button)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let command = insert_command.clone();
                        this.inserting = true;
                        this.insert_saved(&command, window, cx);
                        this.inserting = false;
                    }))
                    .action_icon_if(
                        can_insert && !inserting,
                        FILE_CODE_2,
                        hsla(theme.colors.primary_foreground, 1.0),
                        13.0,
                    )
                    .child(insert_label),
                )
                .children(has_composer.then(|| {
                    button(
                        COMMAND_LIBRARY_COMPOSER_ID,
                        "",
                        Variant::Outline,
                        ButtonSize::Sm,
                        ButtonState {
                            disabled: inserting,
                            ..ButtonState::default()
                        },
                        theme,
                    )
                    .debug_selector(|| COMMAND_LIBRARY_COMPOSER_ID.to_string())
                    .role(Role::Button)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let command = composer_command.clone();
                        this.load_in_composer_saved(&command, window, cx);
                    }))
                    .action_icon_if(!inserting, PENCIL, hsla(theme.colors.foreground, 1.0), 13.0)
                    .child(composer_label)
                }))
                .child(icon_button(
                    view,
                    cx,
                    COMMAND_LIBRARY_COPY_ID,
                    keys::TERMINAL_CONTEXT_COPY,
                    COPY,
                    IconTone::Default,
                    move |this, _, cx| this.copy_command(copy_command.clone(), cx),
                )),
        )
        .children((!can_insert).then(|| {
            div()
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(view.text(cx, keys::command_library::SELECT_TERMINAL_HINT))
        }))
}

/// The monospace command preview with its caption.
fn preview(
    view: &mut CommandLibraryView,
    cx: &mut Context<CommandLibraryView>,
    command_text: &str,
) -> Div {
    let theme = view.theme;
    let colors = theme.colors;
    let caption = view.text(cx, keys::command_library::COMMAND_PREVIEW);
    div()
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.border, 0.8))
        .bg(hsla(colors.muted, 0.3))
        .p(px(10.0))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .text_size(px(10.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(icon(BRACES, hsla(colors.muted_foreground, 1.0), 12.0))
                .child(caption),
        )
        .child(
            div()
                .id(COMMAND_LIBRARY_PREVIEW_ID)
                .debug_selector(|| COMMAND_LIBRARY_PREVIEW_ID.to_string())
                .font_family("monospace")
                .text_size(px(12.0))
                .line_height(px(18.0))
                .flex()
                .flex_wrap()
                .child(command_text.to_owned()),
        )
}

/// One caption-and-value pair in the facts row.
fn detail_fact(
    view: &CommandLibraryView,
    cx: &mut Context<CommandLibraryView>,
    caption: tterm_core::i18n::translate::TranslationKey,
    value: String,
) -> Div {
    let theme = view.theme;
    div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(
            div()
                .text_size(px(10.0))
                .line_height(px(14.0))
                .text_color(hsla(theme.colors.muted_foreground, 1.0))
                .child(view.text(cx, caption)),
        )
        .child(
            div()
                .text_size(px(12.0))
                .line_height(px(18.0))
                .font_weight(gpui_kit::FontWeight(500.0))
                .child(value),
        )
}

/// A captioned block in the detail pane.
fn detail_section(
    view: &CommandLibraryView,
    cx: &mut Context<CommandLibraryView>,
    caption: tterm_core::i18n::translate::TranslationKey,
    body: Div,
) -> Div {
    let theme = view.theme;
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(theme.colors.border, 0.7))
        .bg(hsla(theme.colors.muted, 0.15))
        .p(px(8.0))
        .child(
            div()
                .text_size(px(10.0))
                .line_height(px(14.0))
                .text_color(hsla(theme.colors.muted_foreground, 1.0))
                .child(view.text(cx, caption)),
        )
        .child(body)
}

/// The colour and hover a small icon button uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IconTone {
    /// The ordinary foreground, with no hover colour.
    Default,
    /// The foreground, turning destructive on hover.
    Destructive,
    /// The favourite star's warning colour.
    Star,
}

/// The small ghost button the panes use for one action.
fn icon_button(
    view: &mut CommandLibraryView,
    cx: &mut Context<CommandLibraryView>,
    id: &'static str,
    label_key: tterm_core::i18n::translate::TranslationKey,
    leading: &'static [u8],
    tone: IconTone,
    on_click: impl Fn(&mut CommandLibraryView, &mut gpui_kit::Window, &mut Context<CommandLibraryView>)
    + 'static,
) -> Stateful<Div> {
    let theme = view.theme;
    let label = view.text(cx, label_key);
    let color = match tone {
        IconTone::Star => theme.colors.warning,
        IconTone::Default | IconTone::Destructive => theme.colors.foreground,
    };
    button(
        id,
        "",
        Variant::Ghost,
        ButtonSize::IconSm,
        ButtonState::default(),
        theme,
    )
    .debug_selector(move || id.to_string())
    .role(Role::Button)
    .aria_label(label)
    .when(tone == IconTone::Destructive, |this| {
        this.hover(move |this| this.text_color(hsla(theme.colors.destructive, 1.0)))
    })
    .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)))
    .action_icon(leading, hsla(color, 1.0), 14.0)
}

/// The catalogue key of one variable type's label.
fn variable_type_key(value_type: &str) -> tterm_core::i18n::translate::TranslationKey {
    match value_type {
        "number" => keys::command_library::VARIABLE_TYPE_NUMBER,
        "choice" => keys::command_library::VARIABLE_TYPE_CHOICE,
        "secret" => keys::command_library::VARIABLE_TYPE_SECRET,
        _ => keys::command_library::VARIABLE_TYPE_TEXT,
    }
}

/// A run's time as a short local date and time.
fn format_timestamp(milliseconds: i64) -> String {
    let Some(moment) = chrono::DateTime::from_timestamp_millis(milliseconds) else {
        return String::new();
    };
    moment
        .with_timezone(&chrono::Local)
        .format("%Y-%m-%d %H:%M")
        .to_string()
}

/// The saved command's title, description and edit and delete buttons.
fn saved_header(
    view: &mut CommandLibraryView,
    cx: &mut Context<CommandLibraryView>,
    command: &SavedCommand,
) -> Div {
    let colors = view.theme.colors;
    let mut title_row = div()
        .flex()
        .items_start()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .min_w(px(0.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(15.0))
                                .line_height(px(20.0))
                                .font_weight(gpui_kit::FontWeight(600.0))
                                .child(command.name.clone()),
                        )
                        .children(
                            command
                                .is_favorite
                                .then(|| icon(STAR, hsla(colors.warning, 1.0), 13.0)),
                        ),
                )
                .children((!command.description.is_empty()).then(|| {
                    div()
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(command.description.clone())
                })),
        );
    let edit_id = command.id.clone();
    let delete_command = command.clone();
    title_row = title_row.child(
        div()
            .flex()
            .items_center()
            .gap(px(2.0))
            .child(icon_button(
                view,
                cx,
                COMMAND_LIBRARY_EDIT_ID,
                keys::command_library::EDIT,
                PENCIL,
                IconTone::Default,
                move |this, window, cx| {
                    let command = this
                        .commands
                        .iter()
                        .find(|candidate| candidate.id == edit_id)
                        .cloned();
                    this.open_editor(command.as_ref(), window, cx);
                },
            ))
            .child(icon_button(
                view,
                cx,
                COMMAND_LIBRARY_DELETE_ID,
                keys::command_library::DELETE_ACTION,
                TRASH_2,
                IconTone::Destructive,
                move |this, window, cx| {
                    let command = delete_command.clone();
                    this.ask_delete(&command, window, cx);
                },
            )),
    );
    title_row
}

/// The recent run's insert and compose buttons.
fn recent_actions(
    view: &mut CommandLibraryView,
    cx: &mut Context<CommandLibraryView>,
    recent: &RecentCommand,
) -> Div {
    let insert_text = recent.command_text.clone();
    let composer_text = recent.command_text.clone();
    let theme = view.theme;
    let colors = theme.colors;
    let can_insert = view.can_insert;
    let inserting = view.inserting;
    let insert_label = if inserting {
        view.text(cx, keys::command_library::INSERTING)
    } else {
        view.text(cx, keys::command_library::INSERT)
    };
    let composer_label = view.text(cx, keys::command_library::INSERT_INTO_COMPOSER);
    div().child(
        div()
            .flex()
            .flex_wrap()
            .gap(px(8.0))
            .pt(px(4.0))
            .child(
                button(
                    COMMAND_LIBRARY_INSERT_ID,
                    "",
                    Variant::Default,
                    ButtonSize::Sm,
                    ButtonState {
                        disabled: !can_insert || inserting,
                        ..ButtonState::default()
                    },
                    theme,
                )
                .debug_selector(|| COMMAND_LIBRARY_INSERT_ID.to_string())
                .role(Role::Button)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.inserting = true;
                    if (this.hooks.on_insert_command)(insert_text.clone(), None, window, cx) {
                        this.toast(
                            tterm_ui::components::toast::ToastVariant::Default,
                            keys::command_library::MESSAGE_INSERTED,
                            None,
                            cx,
                        );
                        this.close(window, cx);
                    } else {
                        this.toast(
                            tterm_ui::components::toast::ToastVariant::Destructive,
                            keys::command_library::MESSAGE_INSERT_FAILED,
                            None,
                            cx,
                        );
                    }
                    this.inserting = false;
                }))
                .action_icon_if(
                    can_insert && !inserting,
                    FILE_CODE_2,
                    hsla(theme.colors.primary_foreground, 1.0),
                    13.0,
                )
                .child(insert_label),
            )
            .child(
                button(
                    COMMAND_LIBRARY_COMPOSER_ID,
                    "",
                    Variant::Outline,
                    ButtonSize::Sm,
                    ButtonState {
                        disabled: inserting,
                        ..ButtonState::default()
                    },
                    theme,
                )
                .role(Role::Button)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.load_in_composer(composer_text.clone(), false, window, cx);
                }))
                .action_icon_if(!inserting, PENCIL, hsla(theme.colors.foreground, 1.0), 13.0)
                .child(composer_label),
            )
            .children((!can_insert).then(|| {
                div()
                    .text_size(px(11.0))
                    .line_height(px(16.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(view.text(cx, keys::command_library::SELECT_TERMINAL_HINT))
            })),
    )
}
