//! The groups page's outer layout: the section header, the toolbar, the
//! selection bar, the tree and the empty search state.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, FontWeight, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationRequest;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{FOLDER_TREE, TRASH_2, icon};
use tterm_ui::components::settings_layout::{SettingsSectionSpec, settings_section};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::card::{self, TreeView};
use super::{
    CLEAR_SELECTION_ID, DELETE_SELECTED_ID, EMPTY_SEARCH_ID, LOAD_ERROR_ID, PAGE_ID,
    ProfileGroupsSetting, SECTION_ID, SELECTION_BAR_ID, STATUS_ID, toolbar,
};

pub(super) fn render(
    page: &mut ProfileGroupsSetting,
    cx: &mut Context<ProfileGroupsSetting>,
) -> AnyElement {
    // A cancelled drag never reports a drop, so the overlay and the faded
    // rows are dropped on the next frame after its gesture ended.
    if page.state.dragging.is_some() && !cx.has_active_drag() {
        page.state.dragging = None;
    }
    let theme = page.theme;
    let typography = UiTypography::default();
    let title = page.text(cx, keys::profile_groups::TITLE);
    let description = page.text(cx, keys::profile_groups::PAGE_DESCRIPTION);
    let tree = page.state.view_tree();
    let collapsed = page.state.collapsed();
    let dragging = page.state.dragging.clone();
    let blocked = dragging
        .as_ref()
        .and_then(|drag| drag.group_id())
        .map(|id| tterm_core::connections::profile_groups::group_and_descendant_ids(&tree, id))
        .unwrap_or_default();
    let view = TreeView {
        collapsed: &collapsed,
        dragging: dragging.as_ref(),
        blocked: &blocked,
        theme,
    };
    let mut children = vec![toolbar::toolbar(page, dragging.as_ref(), cx)];
    if !page.state.selected_ids.is_empty() {
        children.push(selection_bar(page, cx));
    }
    if let Some(error) = page.state.load_error.clone() {
        let title = page.text(cx, keys::profile_groups::LOAD_FAILED);
        children.push(alert(theme, LOAD_ERROR_ID, &format!("{title}: {error}")));
    }
    if let Some(status) = page.state.status.clone() {
        children.push(status_line(page, &status));
    }
    if page.state.is_filtering() && page.state.matched_profiles().is_empty() {
        children.push(search_empty(page, cx));
    } else {
        children.push(card::tree(page, &tree, &view, cx).into_any_element());
    }
    div()
        .id(PAGE_ID)
        .debug_selector(|| PAGE_ID.to_string())
        .track_focus(&page.focus)
        .flex()
        .flex_col()
        .w_full()
        .child(settings_section(
            SettingsSectionSpec {
                id: SECTION_ID,
                icon: Some(FOLDER_TREE),
                title,
                description: Some(description),
                theme,
                typography,
            },
            children,
        ))
        .into_any_element()
}

/// The bar that counts the ticked profiles and clears or deletes them.
fn selection_bar(
    page: &ProfileGroupsSetting,
    cx: &mut Context<ProfileGroupsSetting>,
) -> AnyElement {
    let theme = page.theme;
    let colors = theme.colors;
    let count = page.state.selected_ids.len();
    let label = page.translated(
        cx,
        TranslationRequest::new(keys::profile_groups::SELECTED_COUNT).count(count as f64),
    );
    let clear_label = page.text(cx, keys::profile_groups::CLEAR_SELECTION);
    let delete_label = page.text(cx, keys::profile_groups::DELETE_SELECTED);
    let busy = page.state.selection_busy;
    let state = ButtonState {
        disabled: busy,
        ..ButtonState::default()
    };
    let mut clear = button(
        CLEAR_SELECTION_ID,
        clear_label.clone(),
        Variant::Ghost,
        ButtonSize::Sm,
        state,
        theme,
    )
    .debug_selector(|| CLEAR_SELECTION_ID.to_string())
    .aria_label(clear_label);
    if !busy {
        clear = clear.on_click(cx.listener(|this, _, _, cx| this.clear_selection(cx)));
    }
    let mut delete = button(
        DELETE_SELECTED_ID,
        "",
        Variant::Destructive,
        ButtonSize::Sm,
        state,
        theme,
    )
    .debug_selector(|| DELETE_SELECTED_ID.to_string())
    .aria_label(delete_label.clone())
    .child(
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(icon(
                TRASH_2,
                hsla(colors.destructive_foreground, 1.0),
                14.0,
            ))
            .child(delete_label),
    );
    if !busy {
        delete = delete.on_click(cx.listener(|this, _, _, cx| this.request_delete_selected(cx)));
    }
    div()
        .id(SELECTION_BAR_ID)
        .debug_selector(|| SELECTION_BAR_ID.to_string())
        .flex()
        .items_center()
        .justify_between()
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.border, 1.0))
        .bg(hsla(colors.muted, 0.4))
        .px(px(16.0))
        .py(px(8.0))
        .child(
            div()
                .text_size(px(14.0))
                .line_height(px(18.0))
                .font_weight(FontWeight(500.0))
                .child(label),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(clear)
                .child(delete),
        )
        .into_any_element()
}

fn status_line(page: &ProfileGroupsSetting, status: &super::state::StatusMessage) -> AnyElement {
    if status.destructive {
        return alert(page.theme, STATUS_ID, &status.message);
    }
    let colors = page.theme.colors;
    div()
        .id(STATUS_ID)
        .debug_selector(|| STATUS_ID.to_string())
        .p(px(10.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.border, 1.0))
        .bg(hsla(colors.muted, 0.4))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .child(status.message.clone())
        .into_any_element()
}

fn alert(theme: tterm_ui::tokens::theme::Theme, id: &'static str, text: &str) -> AnyElement {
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
        .child(text.to_owned())
        .into_any_element()
}

/// The dashed panel a search with no match shows instead of the tree.
fn search_empty(page: &ProfileGroupsSetting, cx: &mut Context<ProfileGroupsSetting>) -> AnyElement {
    let theme = page.theme;
    let title = page.text(cx, keys::PROFILES_SEARCH_EMPTY);
    let description = page.text(cx, keys::PROFILES_SEARCH_EMPTY_DESCRIPTION);
    div()
        .id(EMPTY_SEARCH_ID)
        .debug_selector(|| EMPTY_SEARCH_ID.to_string())
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(4.0))
        .px(px(16.0))
        .py(px(32.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(theme.colors.border, 1.0))
        .text_color(hsla(theme.colors.muted_foreground, 1.0))
        .child(
            div()
                .text_size(px(14.0))
                .line_height(px(18.0))
                .font_weight(FontWeight(500.0))
                .text_color(hsla(theme.colors.foreground, 1.0))
                .child(title),
        )
        .child(
            div()
                .mt(px(4.0))
                .text_size(px(12.0))
                .line_height(px(16.0))
                .child(description),
        )
        .into_any_element()
}
