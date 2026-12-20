//! The trusted host keys: searching them, selecting several and removing one
//! or the whole selection.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Role, Stateful, Toggled, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_core::ssh::store::KnownHostEntry;
use tterm_ui::components::button::Variant;
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::SecuritySetting;
use super::state::known_host_details;
use super::view_common::{action_button, badge, card, card_heading, hint, text_input};
use super::{
    KNOWN_HOST_DELETE_PREFIX, KNOWN_HOST_ROW_PREFIX, KNOWN_HOST_TOGGLE_PREFIX, KNOWN_HOSTS_CARD_ID,
    KNOWN_HOSTS_COUNT_ID, KNOWN_HOSTS_DELETE_SELECTED_ID, KNOWN_HOSTS_EMPTY_ID,
    KNOWN_HOSTS_ERROR_ID, KNOWN_HOSTS_NO_MATCHES_ID, KNOWN_HOSTS_SEARCH_ID,
    KNOWN_HOSTS_SELECT_ALL_ID,
};

/// The trusted host keys, filtered by the search field.
pub(super) fn render(
    page: &mut SecuritySetting,
    cx: &mut Context<SecuritySetting>,
) -> Stateful<Div> {
    let theme = page.theme;
    let colors = theme.colors;
    let title = page.text(cx, keys::security::KNOWN_HOSTS_TITLE);
    let description = page.text(cx, keys::security::KNOWN_HOSTS_DESCRIPTION);
    let count = page.translated(
        cx,
        TranslationRequest::new(keys::security::KNOWN_HOSTS_COUNT)
            .count(page.state.known_hosts.len() as f64),
    );
    let search = page.input(|inputs| &inputs.known_hosts_query);
    let visible = page.state.filtered_known_hosts().len();
    let selected = page.state.selected_known_host_ids.len();
    let all_selected = visible > 0 && selected >= visible;
    let select_label = page.text(
        cx,
        if all_selected {
            keys::security::KNOWN_HOSTS_CLEAR_SELECTION
        } else {
            keys::security::KNOWN_HOSTS_SELECT_ALL
        },
    );
    let delete_label = page.text(cx, keys::security::KNOWN_HOSTS_DELETE_SELECTED);
    let mut body = div().flex().flex_col().gap(px(12.0)).child(
        div()
            .flex()
            .items_start()
            .justify_between()
            .gap(px(12.0))
            .child(card_heading(theme, title, description))
            .child(div().flex_shrink(0.0).child(badge(
                theme,
                KNOWN_HOSTS_COUNT_ID.to_string(),
                count,
                false,
            ))),
    );
    if let Some(search) = search {
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(div().flex().min_w(px(0.0)).flex_1().child(text_input(
                    theme,
                    KNOWN_HOSTS_SEARCH_ID,
                    &search,
                    false,
                )))
                .child(action_button(
                    theme,
                    KNOWN_HOSTS_SELECT_ALL_ID.to_string(),
                    select_label,
                    Variant::Outline,
                    visible == 0,
                    cx,
                    |this, _, cx| this.select_all_filtered_known_hosts(cx),
                ))
                .children((selected > 0).then(|| {
                    action_button(
                        theme,
                        KNOWN_HOSTS_DELETE_SELECTED_ID.to_string(),
                        format!("{delete_label} ({selected})"),
                        Variant::Destructive,
                        false,
                        cx,
                        |this, _, cx| this.request_delete_selected_known_hosts(cx),
                    )
                })),
        );
    }
    if let Some(error) = page.state.known_hosts_error.clone() {
        let message = page.translated(
            cx,
            TranslationRequest::new(keys::security::KNOWN_HOSTS_LOAD_FAILED)
                .arguments(&[("error", ArgumentValue::Text(&error))]),
        );
        body = body.child(
            div()
                .id(KNOWN_HOSTS_ERROR_ID)
                .debug_selector(|| KNOWN_HOSTS_ERROR_ID.to_string())
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.destructive, 1.0))
                .child(message),
        );
    } else if page.state.known_hosts.is_empty() {
        body = body.child(
            div()
                .id(KNOWN_HOSTS_EMPTY_ID)
                .debug_selector(|| KNOWN_HOSTS_EMPTY_ID.to_string())
                .child(hint(
                    theme,
                    page.text(cx, keys::security::KNOWN_HOSTS_EMPTY),
                )),
        );
    } else if visible == 0 {
        body = body.child(
            div()
                .id(KNOWN_HOSTS_NO_MATCHES_ID)
                .debug_selector(|| KNOWN_HOSTS_NO_MATCHES_ID.to_string())
                .child(hint(
                    theme,
                    page.text(cx, keys::security::KNOWN_HOSTS_NO_MATCHES),
                )),
        );
    } else {
        let entries: Vec<KnownHostEntry> = page
            .state
            .filtered_known_hosts()
            .into_iter()
            .cloned()
            .collect();
        let last = entries.len().saturating_sub(1);
        let mut rows = div()
            .id(KNOWN_HOSTS_CARD_ID)
            .flex()
            .flex_col()
            .max_h(px(320.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0));
        for (index, entry) in entries.iter().enumerate() {
            rows = rows.child(host_row(page, entry, index < last, cx));
        }
        body = body.child(
            ScrollContainer::with_vertical_scrollbar("known-hosts-rows-scroll", rows)
                .stop_scroll_propagation(),
        );
    }
    card(theme)
        .id(KNOWN_HOSTS_CARD_ID)
        .debug_selector(|| KNOWN_HOSTS_CARD_ID.to_string())
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(body)
}

/// One trusted host key: its endpoint, when it was trusted and its actions.
fn host_row(
    page: &mut SecuritySetting,
    entry: &KnownHostEntry,
    divided: bool,
    cx: &mut Context<SecuritySetting>,
) -> Stateful<Div> {
    let theme = page.theme;
    let colors = theme.colors;
    let endpoint = format!("{}:{}", entry.host, entry.port);
    let checked = page.state.selected_known_host_ids.contains(&entry.id);
    let row_id = format!("{KNOWN_HOST_ROW_PREFIX}{}", entry.id);
    let selector = row_id.clone();
    let jump_selector = format!("{row_id}-jump");
    let toggle_id = format!("{KNOWN_HOST_TOGGLE_PREFIX}{}", entry.id);
    let delete_id = format!("{KNOWN_HOST_DELETE_PREFIX}{}", entry.id);
    let trusted_at = chrono::DateTime::from_timestamp_millis(entry.trusted_at)
        .map(|value| value.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default();
    let trusted = page.translated(
        cx,
        TranslationRequest::new(keys::security::KNOWN_HOSTS_TRUSTED_AT)
            .arguments(&[("date", ArgumentValue::Text(&trusted_at))]),
    );
    let jump = page.text(cx, keys::security::KNOWN_HOSTS_JUMP_HOST);
    let delete = page.text(cx, keys::security::KNOWN_HOSTS_DELETE);
    let details = known_host_details(entry.profile_name.as_deref(), &entry.algorithm, &trusted);
    let id = entry.id;
    let target = entry.clone();
    div()
        .id(row_id)
        .debug_selector(move || selector.clone())
        .flex()
        .items_start()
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
                .flex()
                .flex_1()
                .items_start()
                .gap(px(8.0))
                .child(checkbox(
                    theme,
                    toggle_id,
                    checked,
                    endpoint.clone(),
                    cx,
                    move |this, _, cx| this.toggle_known_host(id, cx),
                ))
                .child(
                    div()
                        .min_w(px(0.0))
                        .flex()
                        .flex_1()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .truncate()
                                        .font_family("monospace")
                                        .text_size(px(12.0))
                                        .line_height(px(18.0))
                                        .child(endpoint),
                                )
                                .children(
                                    entry
                                        .is_jump_host
                                        .then(|| badge(theme, jump_selector.clone(), jump, false)),
                                ),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(11.0))
                                .line_height(px(16.0))
                                .text_color(hsla(colors.muted_foreground, 1.0))
                                .child(details),
                        )
                        .child(
                            div()
                                .truncate()
                                .font_family("monospace")
                                .text_size(px(11.0))
                                .line_height(px(16.0))
                                .text_color(hsla(colors.muted_foreground, 1.0))
                                .child(entry.fingerprint.clone()),
                        ),
                ),
        )
        .child(div().flex_shrink(0.0).child(action_button(
            theme,
            delete_id,
            delete,
            Variant::Ghost,
            false,
            cx,
            move |this, _, cx| this.request_delete_known_host(&target, cx),
        )))
}

/// A square checkbox with the state the accessibility tree reads.
fn checkbox(
    theme: Theme,
    id: String,
    checked: bool,
    label: String,
    cx: &mut Context<SecuritySetting>,
    on_click: impl Fn(&mut SecuritySetting, &mut gpui_kit::Window, &mut Context<SecuritySetting>)
    + 'static,
) -> Stateful<Div> {
    let colors = theme.colors;
    let selector = id.clone();
    div()
        .id(id)
        .debug_selector(move || selector.clone())
        .flex_shrink_0()
        .mt(px(2.0))
        .size(px(14.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(3.0))
        .border(px(1.0))
        .border_color(hsla(
            if checked {
                colors.primary
            } else {
                colors.input
            },
            1.0,
        ))
        .when(checked, |box_view| {
            box_view.bg(hsla(colors.primary, 1.0)).child(
                div()
                    .text_size(px(10.0))
                    .text_color(hsla(colors.primary_foreground, 1.0))
                    .child("✓"),
            )
        })
        .cursor_pointer()
        .role(Role::CheckBox)
        .aria_toggled(if checked {
            Toggled::True
        } else {
            Toggled::False
        })
        .aria_label(label)
        .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)))
}
