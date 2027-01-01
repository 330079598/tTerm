//! One saved profile as a draggable, selectable row.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, FontWeight, Role, Stateful, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_core::profiles::types::SavedProfile;
use tterm_ui::components::badge::{BadgeVariant, badge};
use tterm_ui::components::icons::{
    CHECK, GRIP_VERTICAL, PENCIL, PLUG_ZAP, SERVER, TERMINAL, TRASH_2, USB, icon,
};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::card::{TreeView, icon_button};
use super::drag::{DragPreview, ProfileGroupsDrag, ProfileGroupsDropTarget};
use super::state::{ProfileBadge, ProfileDetail, group_key, profile_badge, profile_detail};
use super::{
    ProfileGroupsSetting, profile_connect_id, profile_delete_id, profile_drag_count_id,
    profile_edit_id, profile_row_id, profile_select_id,
};

pub(super) fn profile_row(
    page: &ProfileGroupsSetting,
    profile: &SavedProfile,
    view: &TreeView<'_>,
    cx: &mut Context<ProfileGroupsSetting>,
) -> Stateful<Div> {
    let theme = view.theme;
    let colors = theme.colors;
    let id = profile.id.clone();
    let selected = page.state.selected_ids.contains(&id);
    let dragged_count = view
        .dragging
        .map(|drag| {
            if drag.profile_ids().iter().any(|dragged| dragged == &id) {
                drag.profile_ids().len()
            } else {
                0
            }
        })
        .unwrap_or(0);
    let drop_disabled = view
        .blocked
        .contains(group_key(profile.group_id.as_deref()))
        || dragged_count > 0;
    let selector = profile_row_id(&id);
    let mut row = div()
        .id(selector.clone())
        .debug_selector(move || selector.clone())
        .relative()
        .flex()
        .items_start()
        .gap(px(12.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(
            if selected { colors.ring } else { colors.border },
            0.7,
        ))
        .when(selected, |row| row.bg(hsla(colors.primary, 0.05)))
        .px(px(12.0))
        .py(px(10.0))
        .child(checkbox(page, profile, selected, cx))
        .child(icon(
            GRIP_VERTICAL,
            hsla(colors.muted_foreground, 1.0),
            15.0,
        ))
        .child(icon(
            type_icon(profile),
            hsla(colors.muted_foreground, 1.0),
            15.0,
        ))
        .child(content(page, profile, theme, cx))
        .child(actions(page, &id, cx));
    let payload = drag_payload(page, profile, selected, cx);
    let entity = cx.entity();
    row = row.on_drag(payload, move |drag, _, _, cx| {
        let label = drag.label().to_owned();
        entity.update(cx, |this, cx| {
            this.state.dragging = Some(drag.clone());
            cx.notify();
        });
        cx.new(|_| DragPreview { label, theme })
    });
    if !drop_disabled {
        let target = ProfileGroupsDropTarget::Profile(id);
        row = row.on_drop(
            cx.listener(move |this, drag: &ProfileGroupsDrag, window, cx| {
                this.drop_on(drag, target.clone(), window, cx);
            }),
        );
    }
    if dragged_count > 1 {
        row = row.child(drag_count_badge(page, &profile.id, dragged_count, cx));
    }
    row
}

fn type_icon(profile: &SavedProfile) -> &'static [u8] {
    match profile_badge(profile) {
        ProfileBadge::Local => TERMINAL,
        ProfileBadge::Serial => USB,
        ProfileBadge::Ssh | ProfileBadge::Network(_) => SERVER,
    }
}

/// The profiles a drag that starts on this row carries.
fn drag_payload(
    page: &ProfileGroupsSetting,
    profile: &SavedProfile,
    selected: bool,
    cx: &mut Context<ProfileGroupsSetting>,
) -> ProfileGroupsDrag {
    let mut ids = if selected {
        page.state.selected_in_list_order()
    } else {
        vec![profile.id.clone()]
    };
    if ids.is_empty() {
        ids.push(profile.id.clone());
    }
    let label = if ids.len() > 1 {
        page.translated(
            cx,
            TranslationRequest::new(keys::profile_groups::DRAG_COUNT).count(ids.len() as f64),
        )
    } else {
        profile.name.clone()
    };
    ProfileGroupsDrag::Profiles { ids, name: label }
}

fn checkbox(
    page: &ProfileGroupsSetting,
    profile: &SavedProfile,
    selected: bool,
    cx: &mut Context<ProfileGroupsSetting>,
) -> Stateful<Div> {
    let colors = page.theme.colors;
    let selector = profile_select_id(&profile.id);
    let label = page.translated(
        cx,
        TranslationRequest::new(keys::profile_groups::SELECT_CONNECTION)
            .arguments(&[("name", ArgumentValue::Text(profile.name.as_str()))]),
    );
    let mut view = div()
        .id(selector.clone())
        .debug_selector(move || selector.clone())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .mt(px(1.0))
        .size(px(14.0))
        .rounded(px(3.0))
        .border(px(1.0))
        .border_color(hsla(
            if selected {
                colors.primary
            } else {
                colors.input
            },
            1.0,
        ))
        .bg(hsla(colors.primary, if selected { 1.0 } else { 0.0 }))
        .role(Role::CheckBox)
        .aria_label(label)
        .aria_selected(selected)
        .cursor_pointer()
        .on_click(cx.listener({
            let id = profile.id.clone();
            move |this, _, _, cx| this.toggle_selected(&id, cx)
        }));
    if selected {
        view = view.child(icon(CHECK, hsla(colors.primary_foreground, 1.0), 10.0));
    }
    view
}

fn content(
    page: &ProfileGroupsSetting,
    profile: &SavedProfile,
    theme: Theme,
    cx: &mut Context<ProfileGroupsSetting>,
) -> Div {
    let colors = theme.colors;
    let badge_label = match profile_badge(profile) {
        ProfileBadge::Local => page.text(cx, keys::profile_groups::LOCAL_BADGE),
        ProfileBadge::Serial => page.text(cx, keys::profile_groups::SERIAL_BADGE),
        ProfileBadge::Network(label) => label.into(),
        ProfileBadge::Ssh => "SSH".to_owned(),
    };
    let detail = match profile_detail(profile) {
        ProfileDetail::Local => page.text(cx, keys::profile_groups::LOCAL_TERMINAL),
        ProfileDetail::Serial(port) => port,
        ProfileDetail::Host(host) => host,
        ProfileDetail::Unavailable => {
            page.text(cx, keys::profile_groups::CONNECTION_DETAILS_UNAVAILABLE)
        }
    };
    div()
        .min_w(px(0.0))
        .flex_1()
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .min_w(px(0.0))
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .min_w(px(0.0))
                        .truncate()
                        .text_size(px(14.0))
                        .line_height(px(18.0))
                        .font_weight(FontWeight(500.0))
                        .child(profile.name.clone()),
                )
                .child(badge(
                    badge_label,
                    BadgeVariant::Outline,
                    theme,
                    UiTypography::default(),
                )),
        )
        .child(
            div()
                .mt(px(4.0))
                .truncate()
                .text_size(px(12.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(detail),
        )
}

fn actions(
    page: &ProfileGroupsSetting,
    profile_id: &str,
    cx: &mut Context<ProfileGroupsSetting>,
) -> Div {
    let connect = page.text(cx, keys::profile_groups::CONNECT);
    let edit = page.text(cx, keys::PROFILES_EDIT);
    let delete = page.text(cx, keys::profile_groups::DELETE_PROFILE);
    let connect_target = profile_id.to_owned();
    let edit_target = profile_id.to_owned();
    let delete_target = profile_id.to_owned();
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(2.0))
        .self_center()
        .child(icon_button(
            profile_connect_id(profile_id),
            connect,
            PLUG_ZAP,
            false,
            page.theme,
            cx,
            move |_, _, cx| {
                cx.emit(super::ProfileGroupsEvent::ConnectProfile(
                    connect_target.clone(),
                ));
            },
        ))
        .child(icon_button(
            profile_edit_id(profile_id),
            edit,
            PENCIL,
            false,
            page.theme,
            cx,
            move |_, _, cx| {
                cx.emit(super::ProfileGroupsEvent::EditProfile(edit_target.clone()));
            },
        ))
        .child(icon_button(
            profile_delete_id(profile_id),
            delete,
            TRASH_2,
            false,
            page.theme,
            cx,
            move |this, _, cx| this.request_delete_profile(&delete_target, cx),
        ))
}

fn drag_count_badge(
    page: &ProfileGroupsSetting,
    profile_id: &str,
    count: usize,
    cx: &mut Context<ProfileGroupsSetting>,
) -> Stateful<Div> {
    let colors = page.theme.colors;
    let label = page.translated(
        cx,
        TranslationRequest::new(keys::profile_groups::DRAG_COUNT).count(count as f64),
    );
    let selector = profile_drag_count_id(profile_id);
    div()
        .id(selector.clone())
        .debug_selector(move || selector.clone())
        .absolute()
        .top(px(-8.0))
        .right(px(-8.0))
        .px(px(6.0))
        .rounded_full()
        .bg(hsla(colors.primary, 1.0))
        .text_size(px(10.0))
        .line_height(px(16.0))
        .text_color(hsla(colors.primary_foreground, 1.0))
        .child(label)
}
