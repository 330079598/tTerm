//! The proxies panel: the device default and the saved servers.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, FontWeight, Role, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_core::proxy::ProxyServerEntry;
use tterm_core::proxy::forms::proxy_summary;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{PLUS, SQUARE_TERMINAL, icon};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::ProxySetting;
use super::{
    ADD_ID, DEFAULT_BADGE_PREFIX, DEFAULT_CHOICES_ID, DEFAULT_MISSING_ID, DEFAULT_NONE_ID,
    DEFAULT_OPTION_PREFIX, DEFAULT_ROW_ID, DEFAULT_SAVE_ERROR_ID, DELETE_ERROR_ID, DELETE_PREFIX,
    EDIT_PREFIX, EMPTY_ID, FIRST_HOP_NOTE_ID, LINE_ERROR_ID, LIST_CARD_ID, PAGE_ID, ROW_PREFIX,
    SUMMARY_PREFIX,
};

/// The section header's icon and text sizes.
const HEADER_ICON: f32 = 16.0;

pub(super) fn render(page: &mut ProxySetting, cx: &mut Context<ProxySetting>) -> AnyElement {
    let theme = page.theme;
    let colors = theme.colors;
    let title = page.text(cx, keys::proxies::TITLE);
    let description = page.text(cx, keys::proxies::DESCRIPTION);
    let mut panel = div()
        .id(PAGE_ID)
        .debug_selector(|| PAGE_ID.to_string())
        .flex()
        .flex_col()
        .gap(px(20.0))
        .text_color(hsla(colors.foreground, 1.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .text_size(px(14.0))
                        .line_height(px(18.0))
                        .font_weight(FontWeight(600.0))
                        .child(icon(
                            SQUARE_TERMINAL,
                            hsla(colors.foreground, 1.0),
                            HEADER_ICON,
                        ))
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(description),
                ),
        )
        .child(default_row(page, cx));
    if let Some(error) = page.state.default_save_error.clone() {
        panel = panel.child(default_error(page, &error, cx));
    }
    panel.child(list_card(page, cx)).into_any_element()
}

/// The device default row: its description and one choice per saved proxy.
fn default_row(page: &mut ProxySetting, cx: &mut Context<ProxySetting>) -> Stateful<Div> {
    let theme = page.theme;
    let colors = theme.colors;
    let missing = page.state.default_missing();
    let title = page.text(cx, keys::proxies::DEFAULT_TITLE);
    let description = page.text(
        cx,
        if missing {
            keys::proxies::DEFAULT_MISSING
        } else {
            keys::proxies::DEFAULT_DESCRIPTION
        },
    );
    let selected = page.state.default_proxy_id.clone();
    let disabled = page.state.default_saving;
    let choices = default_choices(page, cx);
    let mut chips = div().flex().flex_wrap().gap(px(6.0));
    for (id, label) in choices {
        let chip_id = default_chip_id(&id, &selected, missing);
        let chosen = id == selected;
        let target = id;
        chips = chips.child(option_chip(
            theme,
            chip_id,
            label,
            chosen,
            disabled,
            cx,
            move |this, _window, cx| this.choose_default_proxy(target.clone(), cx),
        ));
    }
    div()
        .id(DEFAULT_ROW_ID)
        .debug_selector(|| DEFAULT_ROW_ID.to_string())
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .font_weight(FontWeight(500.0))
                .child(title),
        )
        .child(
            div()
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(hsla(
                    if missing {
                        colors.destructive
                    } else {
                        colors.muted_foreground
                    },
                    1.0,
                ))
                .child(description),
        )
        .child(
            div()
                .id(DEFAULT_CHOICES_ID)
                .debug_selector(|| DEFAULT_CHOICES_ID.to_string())
                .child(chips),
        )
}

fn default_choices(page: &ProxySetting, cx: &App) -> Vec<(String, String)> {
    let mut choices = vec![(String::new(), page.text(cx, keys::proxies::DEFAULT_NONE))];
    for entry in &page.state.servers {
        choices.push((entry.server.id.clone(), entry.server.name.clone()));
    }
    if page.state.default_missing() {
        choices.push((
            page.state.default_proxy_id.clone(),
            page.text(cx, keys::proxies::DELETED_OPTION),
        ));
    }
    choices
}

fn default_chip_id(id: &str, selected: &str, missing: bool) -> String {
    if id.is_empty() {
        DEFAULT_NONE_ID.to_string()
    } else if missing && id == selected {
        DEFAULT_MISSING_ID.to_string()
    } else {
        format!("{DEFAULT_OPTION_PREFIX}{id}")
    }
}

fn default_error(page: &ProxySetting, error: &str, cx: &App) -> Stateful<Div> {
    let title = page.text(cx, keys::ERRORS_CONFIG_SAVE_FAILED);
    alert(
        page.theme,
        DEFAULT_SAVE_ERROR_ID,
        &format!("{title}: {error}"),
    )
}

/// The saved proxies card: rows, the add action and the first-hop note.
fn list_card(page: &mut ProxySetting, cx: &mut Context<ProxySetting>) -> Stateful<Div> {
    let theme = page.theme;
    let list_title = page.text(cx, keys::proxies::LIST_TITLE);
    let add = page.text(cx, keys::proxies::ADD);
    let state = ButtonState::default();
    let mut card = card(theme)
        .id(LIST_CARD_ID)
        .debug_selector(|| LIST_CARD_ID.to_string())
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .font_weight(FontWeight(600.0))
                        .child(list_title),
                )
                .child(
                    button(
                        ADD_ID,
                        add.clone(),
                        Variant::Outline,
                        ButtonSize::Sm,
                        state,
                        theme,
                    )
                    .debug_selector(|| ADD_ID.to_string())
                    .role(Role::Button)
                    .aria_label(add)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.start_editor(None, window, cx);
                    }))
                    .child(icon(
                        PLUS,
                        hsla(theme.colors.foreground, 1.0),
                        14.0,
                    )),
                ),
        );
    if let Some(error) = page.state.load_error.clone() {
        card = card.child(alert(
            theme,
            LINE_ERROR_ID,
            &load_error_text(page, &error, cx),
        ));
    } else if page.state.servers.is_empty() {
        card = card.child(
            div()
                .id(EMPTY_ID)
                .debug_selector(|| EMPTY_ID.to_string())
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(hsla(theme.colors.muted_foreground, 1.0))
                .child(page.text(cx, keys::proxies::EMPTY)),
        );
    } else {
        let mut rows = div()
            .flex()
            .flex_col()
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(theme.colors.border, 1.0));
        let last = page.state.servers.len().saturating_sub(1);
        for (index, entry) in page.state.servers.clone().into_iter().enumerate() {
            rows = rows.child(server_row(page, &entry, index < last, cx));
        }
        card = card.child(rows);
    }
    card = card.child(
        div()
            .id(FIRST_HOP_NOTE_ID)
            .debug_selector(|| FIRST_HOP_NOTE_ID.to_string())
            .text_size(px(11.0))
            .line_height(px(16.0))
            .text_color(hsla(theme.colors.muted_foreground, 1.0))
            .child(page.text(cx, keys::proxies::FIRST_HOP_NOTE)),
    );
    if let Some(error) = page.state.delete_error.clone() {
        card = card.child(alert(
            theme,
            DELETE_ERROR_ID,
            &delete_error_text(page, &error, cx),
        ));
    }
    card
}

fn load_error_text(page: &ProxySetting, error: &str, cx: &App) -> String {
    let arguments = [("error", ArgumentValue::Text(error))];
    page.translated(
        cx,
        TranslationRequest::new(keys::proxies::LOAD_FAILED).arguments(&arguments),
    )
}

fn delete_error_text(page: &ProxySetting, error: &str, cx: &App) -> String {
    let title = page.text(cx, keys::proxies::DELETE_FAILED);
    format!("{title}: {error}")
}

/// One saved server: its name, default badge, summary and row actions.
fn server_row(
    page: &mut ProxySetting,
    entry: &ProxyServerEntry,
    divided: bool,
    cx: &mut Context<ProxySetting>,
) -> Stateful<Div> {
    let theme = page.theme;
    let colors = theme.colors;
    let server = &entry.server;
    let id = server.id.clone();
    let is_default = id == page.state.default_proxy_id;
    let summary = match &server.username {
        Some(username) => format!("{} · {username}", proxy_summary(server)),
        None => proxy_summary(server),
    };
    let row_id = format!("{ROW_PREFIX}{id}");
    let summary_id = format!("{SUMMARY_PREFIX}{id}");
    let badge_id = format!("{DEFAULT_BADGE_PREFIX}{id}");
    let badge_text = page.text(cx, keys::proxies::DEFAULT_BADGE);
    let edit_label = page.translated(
        cx,
        TranslationRequest::new(keys::proxies::EDIT_LABEL)
            .arguments(&[("name", ArgumentValue::Text(server.name.as_str()))]),
    );
    let delete_label = page.translated(
        cx,
        TranslationRequest::new(keys::proxies::DELETE_LABEL)
            .arguments(&[("name", ArgumentValue::Text(server.name.as_str()))]),
    );
    let edit = page.text(cx, keys::proxies::EDIT);
    let delete = page.text(cx, keys::proxies::DELETE);
    let deleting = page.state.deleting_id.is_some();
    let edit_id = format!("{EDIT_PREFIX}{id}");
    let delete_id = format!("{DELETE_PREFIX}{id}");
    let edit_target = id.clone();
    let delete_target = id.clone();
    let mut name_line = div().flex().items_center().gap(px(8.0)).child(
        div()
            .min_w(px(0.0))
            .truncate()
            .text_size(px(13.0))
            .line_height(px(18.0))
            .child(server.name.clone()),
    );
    if is_default {
        name_line = name_line.child(state_badge(theme, badge_id, badge_text));
    }
    let edit_button = button(
        edit_id.clone(),
        edit,
        Variant::Ghost,
        ButtonSize::Xs,
        ButtonState::default(),
        theme,
    )
    .debug_selector(move || edit_id.clone())
    .role(Role::Button)
    .aria_label(edit_label)
    .on_click(cx.listener(move |this, _, window, cx| {
        let entry = this
            .state
            .servers
            .iter()
            .find(|saved| saved.server.id == edit_target)
            .cloned();
        if let Some(entry) = entry {
            this.start_editor(Some(&entry), window, cx);
        }
    }));
    let delete_state = ButtonState {
        disabled: deleting,
        ..ButtonState::default()
    };
    let mut delete_button = button(
        delete_id.clone(),
        delete,
        Variant::Ghost,
        ButtonSize::Xs,
        delete_state,
        theme,
    )
    .debug_selector(move || delete_id.clone())
    .role(Role::Button)
    .aria_label(delete_label);
    if !deleting {
        delete_button = delete_button.on_click(cx.listener(move |this, _, window, cx| {
            let entry = this
                .state
                .servers
                .iter()
                .find(|saved| saved.server.id == delete_target)
                .cloned();
            if let Some(entry) = entry {
                this.focus.focus(window, cx);
                this.request_delete(entry, cx);
            }
        }));
    }
    div()
        .id(row_id.clone())
        .debug_selector(move || row_id.clone())
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .px(px(10.0))
        .py(px(8.0))
        .when(divided, |row| {
            row.border_b(px(1.0)).border_color(hsla(colors.border, 1.0))
        })
        .child(
            div()
                .min_w(px(0.0))
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(name_line)
                .child(
                    div()
                        .id(summary_id.clone())
                        .debug_selector(move || summary_id.clone())
                        .truncate()
                        .font_family("monospace")
                        .text_size(px(11.0))
                        .line_height(px(16.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(summary),
                ),
        )
        .child(
            div()
                .flex()
                .flex_shrink(0.0)
                .items_center()
                .gap(px(2.0))
                .child(edit_button)
                .child(delete_button),
        )
}

/// A section card with the shared border and padding.
pub(super) fn card(theme: Theme) -> Div {
    let colors = theme.colors;
    let alpha = theme.card_alpha();
    div()
        .p(px(14.0))
        .rounded(px(8.0))
        .border(px(1.0))
        .border_color(hsla(colors.border, if alpha < 1.0 { 0.55 } else { 1.0 }))
        .bg(hsla(colors.card, alpha))
        .text_color(hsla(colors.card_foreground, 1.0))
}

/// A field label above its control.
pub(super) fn label(theme: Theme, text: String) -> Div {
    let colors = theme.colors;
    div()
        .mb(px(5.0))
        .text_size(px(12.0))
        .line_height(px(16.0))
        .font_weight(FontWeight(500.0))
        .text_color(hsla(colors.foreground, 1.0))
        .child(text)
}

/// A muted explanatory line under a control.
pub(super) fn hint(theme: Theme, text: String) -> Div {
    let colors = theme.colors;
    div()
        .text_size(px(11.0))
        .line_height(px(16.0))
        .text_color(hsla(colors.muted_foreground, 1.0))
        .child(text)
}

/// An inline validation message under one field.
pub(super) fn field_error(theme: Theme, id: &'static str, text: String) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .mt(px(4.0))
        .text_size(px(11.0))
        .line_height(px(16.0))
        .text_color(hsla(theme.colors.destructive, 1.0))
        .child(text)
}

/// A bordered destructive message for an operation that failed.
pub(super) fn alert(theme: Theme, id: &'static str, text: &str) -> Stateful<Div> {
    let colors = theme.colors;
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .p(px(10.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.destructive, 0.5))
        .bg(hsla(colors.destructive, 0.1))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(hsla(colors.destructive, 1.0))
        .child(text.to_string())
}

/// A compact state badge beside a name.
pub(super) fn state_badge(theme: Theme, id: String, text: String) -> Stateful<Div> {
    div()
        .id(id.clone())
        .debug_selector(move || id.clone())
        .px(px(6.0))
        .py(px(1.0))
        .rounded(px(4.0))
        .border(px(1.0))
        .border_color(hsla(theme.colors.border, 1.0))
        .text_size(px(10.0))
        .line_height(px(14.0))
        .text_color(hsla(theme.colors.muted_foreground, 1.0))
        .child(text)
}

/// One single-choice option, drawn as a bordered chip.
pub(super) fn option_chip(
    theme: Theme,
    id: String,
    label: String,
    selected: bool,
    disabled: bool,
    cx: &mut Context<ProxySetting>,
    on_click: impl Fn(&mut ProxySetting, &mut Window, &mut Context<ProxySetting>) + 'static,
) -> Stateful<Div> {
    let colors = theme.colors;
    div()
        .id(id.clone())
        .debug_selector(move || id.clone())
        .h(px(28.0))
        .px(px(9.0))
        .flex()
        .items_center()
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(
            if selected { colors.ring } else { colors.border },
            1.0,
        ))
        .when(selected, |chip| chip.bg(hsla(colors.primary, 0.1)))
        .when(disabled, |chip| chip.opacity(0.5))
        .cursor_pointer()
        .role(Role::Button)
        .aria_selected(selected)
        .aria_label(label.clone())
        .on_click(cx.listener(move |this, _, window, cx| {
            if !disabled {
                on_click(this, window, cx);
            }
        }))
        .child(label)
}
