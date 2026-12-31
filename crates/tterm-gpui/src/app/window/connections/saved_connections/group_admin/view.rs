//! The group panel's rendering: the footer entry, the panel body and the two
//! pickers nested in it, for a subgroup's parent and for a move's target.

use std::collections::HashMap;

use gpui_kit::base::FocusTrapElement;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, FontWeight, MouseButton, Role, Stateful, Window, div, px,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::profiles::groups::group_paths;
use tterm_core::profiles::types::ProfileGroup;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{TRIANGLE_ALERT, X, icon};
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::surface::{
    modal_border, modal_close_hover, modal_destructive_badge_bg, modal_foreground, modal_scrim,
    modal_shadow, modal_surface, modal_viewport_frame,
};
use tterm_ui::tokens::gpui::hsla;

use super::super::SavedConnectionsUi;
use super::super::view::status_line;
use super::{
    GROUP_ADMIN_BUTTON_ID, GROUP_ADMIN_CLEAR_PARENT_ID, GROUP_ADMIN_CREATE_ID,
    GROUP_ADMIN_DELETE_CANCEL_ID, GROUP_ADMIN_DELETE_CLOSE_ID, GROUP_ADMIN_DELETE_CONFIRM_ID,
    GROUP_ADMIN_DELETE_DIALOG_ID, GROUP_ADMIN_DELETE_ID, GROUP_ADMIN_MOVE_ID,
    GROUP_ADMIN_MOVE_PANEL_ID, GROUP_ADMIN_MOVE_TARGET_PREFIX, GROUP_ADMIN_MOVE_TOP_ID,
    GROUP_ADMIN_NEW_SUBGROUP_ID, GROUP_ADMIN_PANEL_ID, GROUP_ADMIN_PARENT_ID,
    GROUP_ADMIN_RENAME_ID, GROUP_ADMIN_ROW_PREFIX, GroupDeleteConfirm, GroupPanel,
    can_move_group_to, valid_move_parents,
};

const GROUP_ADMIN_NAME_ID: &str = "saved-connections-groups-name";
const GROUP_ADMIN_CANCEL_ID: &str = "saved-connections-groups-cancel";
const GROUP_ADMIN_LOADING_ID: &str = "saved-connections-groups-loading";
const GROUP_ADMIN_EMPTY_ID: &str = "saved-connections-groups-empty";
const GROUP_ADMIN_ERROR_ID: &str = "saved-connections-groups-error";
const GROUP_ADMIN_NOTICE_ID: &str = "saved-connections-groups-notice";
const GROUP_ADMIN_HINT_ID: &str = "saved-connections-groups-hint";
const GROUP_ADMIN_MOVE_EMPTY_ID: &str = "saved-connections-groups-move-empty";
const GROUP_ADMIN_DELETE_TRAP_ID: &str = "saved-connections-groups-delete-focus-trap";

/// A group's display path, or its name when the path comes back empty.
fn path_or_name(groups: &[ProfileGroup], paths: &HashMap<String, String>, id: &str) -> String {
    let name = groups
        .iter()
        .find(|group| group.id == id)
        .map(|group| group.name.clone())
        .unwrap_or_default();
    paths
        .get(id)
        .filter(|path| !path.is_empty())
        .cloned()
        .unwrap_or(name)
}

impl SavedConnectionsUi {
    /// The footer entry to the group panel.
    pub(in crate::app::window::connections::saved_connections) fn group_admin_button(
        &self,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let label = self.text(cx, keys::SAVED_CONNECTIONS_GROUPS);
        let disabled = self.loading
            || self.opening
            || self.editor.is_some()
            || self.import.is_some()
            || self.delete_confirm_is_open();
        button(
            GROUP_ADMIN_BUTTON_ID,
            label.clone(),
            Variant::Outline,
            ButtonSize::Default,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(|| GROUP_ADMIN_BUTTON_ID.to_string())
        .role(Role::Button)
        .aria_label(label)
        .when(!disabled, |groups| {
            groups.on_click(cx.listener(|this, _, window, cx| {
                this.open_group_admin(window, cx);
            }))
        })
    }

    /// The panel shown under the search controls while it is open.
    pub(in crate::app::window::connections::saved_connections) fn group_admin_panel(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let panel = self.group_admin.panel.as_ref()?;
        let colors = self.theme.colors;
        let title = self.text(cx, keys::SAVED_CONNECTIONS_GROUP_PANEL_TITLE);
        let hint = self.text(cx, keys::SAVED_CONNECTIONS_GROUP_HINT);
        let mut body = div()
            .id(GROUP_ADMIN_PANEL_ID)
            .debug_selector(|| GROUP_ADMIN_PANEL_ID.to_string())
            .role(Role::Group)
            .aria_label(title.clone())
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(10.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .bg(hsla(colors.muted, 0.35))
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(FontWeight(600.0))
                    .child(title),
            )
            .child(
                div()
                    .id(GROUP_ADMIN_HINT_ID)
                    .text_size(px(11.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(hint),
            );
        if panel.loading {
            body = body.child(status_line(
                GROUP_ADMIN_LOADING_ID,
                self.text(cx, keys::SAVED_CONNECTIONS_GROUP_LOADING),
                colors.muted_foreground,
                Role::Status,
            ));
        } else {
            if let Some(error) = &panel.error {
                body = body.child(status_line(
                    GROUP_ADMIN_ERROR_ID,
                    error.clone(),
                    colors.destructive,
                    Role::Status,
                ));
            }
            if let Some(notice) = &panel.notice {
                body = body.child(status_line(
                    GROUP_ADMIN_NOTICE_ID,
                    notice.clone(),
                    colors.success,
                    Role::Status,
                ));
            }
            body = body.child(self.group_admin_rows(panel, cx));
            if panel.moving
                && let Some(section) = self.group_admin_move_section(panel, cx)
            {
                body = body.child(section);
            }
            if let Some(banner) = self.group_admin_parent_banner(panel, cx) {
                body = body.child(banner);
            }
            body = body.child(self.group_admin_name_field(panel, cx));
            body = body.child(self.group_admin_actions(panel, cx));
        }
        Some(body)
    }

    fn group_admin_rows(&self, panel: &GroupPanel, cx: &mut Context<Self>) -> AnyElement {
        if panel.groups.is_empty() {
            return div()
                .id("saved-connections-groups-empty-wrap")
                .child(status_line(
                    GROUP_ADMIN_EMPTY_ID,
                    self.text(cx, keys::SAVED_CONNECTIONS_GROUP_EMPTY),
                    self.theme.colors.muted_foreground,
                    Role::Status,
                ))
                .into_any_element();
        }
        let colors = self.theme.colors;
        let paths = group_paths(&panel.groups);
        let mut targets: Vec<(&ProfileGroup, String)> = panel
            .groups
            .iter()
            .map(|group| {
                let path = paths
                    .get(&group.id)
                    .filter(|path| !path.is_empty())
                    .cloned()
                    .unwrap_or_else(|| group.name.clone());
                (group, path)
            })
            .collect();
        targets.sort_by(|left, right| left.1.cmp(&right.1));
        let mut list = div()
            .id("saved-connections-groups-list")
            .flex()
            .flex_col()
            .gap(px(2.0))
            .max_h(px(150.0))
            .role(Role::ListBox)
            .aria_label(self.text(cx, keys::SAVED_CONNECTIONS_GROUPS));
        for (group, path) in targets {
            let selected = panel.selected.as_deref() == Some(group.id.as_str());
            let selector = format!("{GROUP_ADMIN_ROW_PREFIX}{}", group.id);
            let debug_selector = selector.clone();
            let id = group.id.clone();
            let aria_label = self.group_select_label(&path, cx);
            list = list.child(
                div()
                    .id(selector)
                    .debug_selector(move || debug_selector.clone())
                    .role(Role::Button)
                    .aria_label(aria_label)
                    .aria_selected(selected)
                    .w_full()
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(4.0))
                    .text_size(px(13.0))
                    .cursor_pointer()
                    .hover(|style| style.bg(hsla(colors.accent, 0.65)))
                    .when(selected, |row| row.bg(hsla(colors.accent, 0.9)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_group_for_admin(&id, window, cx);
                    }))
                    .child(path),
            );
        }
        ScrollContainer::with_vertical_scrollbar("saved-connections-groups-list", list)
            .into_any_element()
    }

    fn group_select_label(&self, name: &str, cx: &Context<Self>) -> String {
        let arguments = [("name", ArgumentValue::Text(name))];
        self.locale
            .read(cx)
            .translate(
                TranslationRequest::new(keys::SAVED_CONNECTIONS_GROUP_SELECT).arguments(&arguments),
            )
            .unwrap_or_else(|_| name.to_string())
    }

    /// The pending subgroup parent, shown above the name it will hold.
    fn group_admin_parent_banner(
        &self,
        panel: &GroupPanel,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let colors = self.theme.colors;
        let parent_id = panel.create_parent.as_deref()?;
        let paths = group_paths(&panel.groups);
        let path = path_or_name(&panel.groups, &paths, parent_id);
        let arguments = [("name", ArgumentValue::Text(&path))];
        let label = self
            .locale
            .read(cx)
            .translate(
                TranslationRequest::new(keys::SAVED_CONNECTIONS_GROUP_CREATE_PARENT)
                    .arguments(&arguments),
            )
            .unwrap_or_else(|_| path.clone());
        let clear_label = self.text(cx, keys::SAVED_CONNECTIONS_GROUP_CREATE_TOP_LEVEL);
        let clear = button(
            GROUP_ADMIN_CLEAR_PARENT_ID,
            clear_label.clone(),
            Variant::Ghost,
            ButtonSize::Sm,
            ButtonState::default(),
            self.theme,
        )
        .debug_selector(|| GROUP_ADMIN_CLEAR_PARENT_ID.to_string())
        .role(Role::Button)
        .aria_label(clear_label)
        .on_click(cx.listener(|this, _, _, cx| this.clear_create_parent_from_admin(cx)));
        let banner = div()
            .id(GROUP_ADMIN_PARENT_ID)
            .debug_selector(|| GROUP_ADMIN_PARENT_ID.to_string())
            .role(Role::Status)
            .aria_label(label.clone())
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(4.0))
            .bg(hsla(colors.accent, 0.6))
            .child(div().text_size(px(12.0)).child(label))
            .child(clear);
        Some(banner)
    }

    /// The move-target picker for the selected group, while a move is pending.
    fn group_admin_move_section(
        &self,
        panel: &GroupPanel,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let selected_id = panel.selected.as_deref()?;
        let colors = self.theme.colors;
        let paths = group_paths(&panel.groups);
        let title =
            self.group_admin_move_title(&path_or_name(&panel.groups, &paths, selected_id), cx);
        let section = div()
            .id(GROUP_ADMIN_MOVE_PANEL_ID)
            .debug_selector(|| GROUP_ADMIN_MOVE_PANEL_ID.to_string())
            .role(Role::Group)
            .aria_label(title.clone())
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(FontWeight(500.0))
                    .child(title),
            );
        let mut list = div()
            .id("saved-connections-groups-move-targets")
            .flex()
            .flex_col()
            .gap(px(2.0))
            .max_h(px(120.0));
        let mut targets = 0;
        if can_move_group_to(&panel.groups, selected_id, None) {
            targets += 1;
            let label = self.text(cx, keys::SAVED_CONNECTIONS_GROUP_MOVE_TO_TOP);
            list = list.child(self.group_admin_move_row(
                GROUP_ADMIN_MOVE_TOP_ID.to_string(),
                label,
                None,
                cx,
            ));
        }
        let mut parents: Vec<(&ProfileGroup, String)> =
            valid_move_parents(&panel.groups, selected_id)
                .into_iter()
                .map(|group| {
                    let path = paths
                        .get(&group.id)
                        .filter(|path| !path.is_empty())
                        .cloned()
                        .unwrap_or_else(|| group.name.clone());
                    (group, path)
                })
                .collect();
        parents.sort_by(|left, right| left.1.cmp(&right.1));
        for (group, path) in parents {
            targets += 1;
            list = list.child(self.group_admin_move_row(
                format!("{GROUP_ADMIN_MOVE_TARGET_PREFIX}{}", group.id),
                path,
                Some(group.id.clone()),
                cx,
            ));
        }
        if targets == 0 {
            return Some(section.child(status_line(
                GROUP_ADMIN_MOVE_EMPTY_ID,
                self.text(cx, keys::SAVED_CONNECTIONS_GROUP_MOVE_EMPTY),
                colors.muted_foreground,
                Role::Status,
            )));
        }
        Some(section.child(ScrollContainer::with_vertical_scrollbar(
            "saved-connections-groups-move-targets",
            list,
        )))
    }

    fn group_admin_move_title(&self, path: &str, cx: &Context<Self>) -> String {
        let arguments = [("name", ArgumentValue::Text(path))];
        self.locale
            .read(cx)
            .translate(
                TranslationRequest::new(keys::SAVED_CONNECTIONS_GROUP_MOVE_TITLE)
                    .arguments(&arguments),
            )
            .unwrap_or_else(|_| path.to_string())
    }

    /// One destination row; `parent_id` is the target, `None` for the top.
    fn group_admin_move_row(
        &self,
        selector: String,
        label: String,
        parent_id: Option<String>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let debug_selector = selector.clone();
        let aria_label = label.clone();
        div()
            .id(selector)
            .debug_selector(move || debug_selector.clone())
            .role(Role::Button)
            .aria_label(aria_label)
            .w_full()
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(4.0))
            .text_size(px(13.0))
            .cursor_pointer()
            .hover(|style| style.bg(hsla(colors.accent, 0.65)))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.move_group_from_admin(parent_id.clone(), window, cx);
            }))
            .child(label)
    }

    fn group_admin_name_field(&self, panel: &GroupPanel, cx: &mut Context<Self>) -> Div {
        let label = self.text(cx, keys::SAVED_CONNECTIONS_GROUP_NAME);
        let aria_label = label.clone();
        let Some(name) = panel.name.as_ref() else {
            return div();
        };
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(FontWeight(500.0))
                    .child(label),
            )
            .child(
                div()
                    .id(GROUP_ADMIN_NAME_ID)
                    .debug_selector(|| GROUP_ADMIN_NAME_ID.to_string())
                    .aria_label(aria_label)
                    .child(input(
                        name,
                        InputOptions {
                            theme: Some(self.theme),
                            ..InputOptions::default()
                        },
                    )),
            )
    }

    fn group_admin_actions(&self, panel: &GroupPanel, cx: &mut Context<Self>) -> Div {
        let disabled = panel.loading || panel.busy;
        let has_selection = panel.selected.is_some();
        let create = self.group_admin_action_button(
            GROUP_ADMIN_CREATE_ID,
            keys::SAVED_CONNECTIONS_GROUP_CREATE,
            disabled,
            cx,
            |this, window, cx| this.create_group_from_admin(window, cx),
        );
        let subgroup = self.group_admin_action_button(
            GROUP_ADMIN_NEW_SUBGROUP_ID,
            keys::PROFILE_GROUPS_ADD_SUBGROUP,
            disabled || !has_selection,
            cx,
            |this, window, cx| this.start_subgroup_from_admin(window, cx),
        );
        let rename = self.group_admin_action_button(
            GROUP_ADMIN_RENAME_ID,
            keys::SAVED_CONNECTIONS_GROUP_RENAME,
            disabled || !has_selection,
            cx,
            |this, window, cx| this.rename_group_from_admin(window, cx),
        );
        let delete = self.group_admin_action_button(
            GROUP_ADMIN_DELETE_ID,
            keys::SAVED_CONNECTIONS_GROUP_DELETE,
            disabled || !has_selection,
            cx,
            |this, window, cx| this.delete_group_from_admin(window, cx),
        );
        let move_button = self.group_admin_action_button(
            GROUP_ADMIN_MOVE_ID,
            keys::SAVED_CONNECTIONS_GROUP_MOVE,
            disabled || !has_selection,
            cx,
            |this, _, cx| this.toggle_move_group_from_admin(cx),
        );
        let cancel_label = self.text(cx, keys::COMMON_CANCEL);
        let cancel = button(
            GROUP_ADMIN_CANCEL_ID,
            cancel_label.clone(),
            Variant::Ghost,
            ButtonSize::Sm,
            ButtonState::default(),
            self.theme,
        )
        .debug_selector(|| GROUP_ADMIN_CANCEL_ID.to_string())
        .role(Role::Button)
        .aria_label(cancel_label)
        .on_click(cx.listener(|this, _, _, cx| this.close_group_admin(cx)));
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(create)
            .child(subgroup)
            .child(rename)
            .child(delete)
            .child(move_button)
            .child(div().flex_1())
            .child(cancel)
    }

    /// The centered destructive confirmation for deleting the selected group.
    pub(in crate::app::window::connections::saved_connections) fn group_admin_delete_modal(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pending = self.group_admin.delete_confirm.as_ref()?;
        let colors = self.theme.colors;
        let title = self.text(cx, keys::profile_groups::DELETE);
        let description = group_delete_description(self, pending, cx);
        let title_row = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .pr(px(20.0))
            .child(
                div()
                    .size(px(24.0))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.0))
                    .bg(modal_destructive_badge_bg(self.theme))
                    .child(icon(TRIANGLE_ALERT, hsla(colors.destructive, 1.0), 14.0)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(18.0))
                    .line_height(px(22.0))
                    .font_weight(FontWeight(600.0))
                    .child(title.clone()),
            );
        let card = div()
            .id(GROUP_ADMIN_DELETE_DIALOG_ID)
            .debug_selector(|| GROUP_ADMIN_DELETE_DIALOG_ID.to_string())
            .relative()
            .role(Role::AlertDialog)
            .aria_label(title)
            .aria_description(description.clone())
            .w(px(448.0))
            .max_w_full()
            .min_w_0()
            .max_h_full()
            .min_h_0()
            .p(px(24.0))
            .flex()
            .flex_col()
            .gap(px(16.0))
            .rounded(px(8.0))
            .border(px(1.0))
            .border_color(modal_border(self.theme, true))
            .bg(modal_surface(self.theme))
            .text_color(modal_foreground(self.theme))
            .shadow(modal_shadow(self.theme))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(title_row)
            .child(
                div()
                    .text_size(px(14.0))
                    .line_height(px(20.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(description),
            )
            .child(self.group_delete_footer(cx))
            .child(self.group_delete_close_button(cx));
        let trapped = card.focus_trap(GROUP_ADMIN_DELETE_TRAP_ID, &self.focus_handle);
        Some(
            div()
                .id("saved-connections-groups-delete-overlay")
                .absolute()
                .inset_0()
                .occlude()
                .bg(modal_scrim(self.theme))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.cancel_group_delete(cx);
                    }),
                )
                .child(modal_viewport_frame(trapped))
                .into_any_element(),
        )
    }

    fn group_delete_footer(&self, cx: &mut Context<Self>) -> Div {
        let cancel_label = self.text(cx, keys::COMMON_CANCEL);
        let confirm_label = self.text(cx, keys::profile_groups::DELETE);
        let cancel = button(
            GROUP_ADMIN_DELETE_CANCEL_ID,
            cancel_label.clone(),
            Variant::Outline,
            ButtonSize::Default,
            ButtonState::default(),
            self.theme,
        )
        .debug_selector(|| GROUP_ADMIN_DELETE_CANCEL_ID.to_string())
        .role(Role::Button)
        .aria_label(cancel_label)
        .on_click(cx.listener(|this, _, _, cx| this.cancel_group_delete(cx)));
        let confirm = button(
            GROUP_ADMIN_DELETE_CONFIRM_ID,
            confirm_label.clone(),
            Variant::Destructive,
            ButtonSize::Default,
            ButtonState::default(),
            self.theme,
        )
        .debug_selector(|| GROUP_ADMIN_DELETE_CONFIRM_ID.to_string())
        .role(Role::Button)
        .aria_label(confirm_label)
        .on_click(cx.listener(|this, _, window, cx| this.confirm_group_delete(window, cx)));
        div()
            .flex()
            .justify_end()
            .gap(px(8.0))
            .child(cancel)
            .child(confirm)
    }

    fn group_delete_close_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let close_label = self.text(cx, keys::COMMON_CLOSE);
        let tooltip_label = close_label.clone();
        let hover = modal_close_hover(self.theme);
        div()
            .id(GROUP_ADMIN_DELETE_CLOSE_ID)
            .debug_selector(|| GROUP_ADMIN_DELETE_CLOSE_ID.to_string())
            .role(Role::Button)
            .aria_label(close_label)
            .absolute()
            .top(px(16.0))
            .right(px(16.0))
            .size(px(24.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.0))
            .cursor_pointer()
            .opacity(0.7)
            .hover(move |style| style.bg(hover).opacity(1.0))
            .tooltip(move |window, cx| Tooltip::new(tooltip_label.clone()).build(window, cx))
            .on_click(cx.listener(|this, _, _, cx| this.cancel_group_delete(cx)))
            .action_icon(X, hsla(colors.foreground, 1.0), 16.0)
    }

    fn group_admin_action_button(
        &self,
        id: &'static str,
        label_key: TranslationKey,
        disabled: bool,
        cx: &mut Context<Self>,
        on_click: fn(&mut Self, &mut Window, &mut Context<Self>),
    ) -> Stateful<Div> {
        let label = self.text(cx, label_key);
        button(
            id,
            label.clone(),
            Variant::Outline,
            ButtonSize::Sm,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(move || id.to_string())
        .role(Role::Button)
        .aria_label(label)
        .when(!disabled, |action| {
            action.on_click(cx.listener(move |this, _, window, cx| {
                on_click(this, window, cx);
            }))
        })
    }
}

/// The group delete sentence, naming the group, its profile count and the
/// parent its contents move to.
pub(super) fn group_delete_description(
    page: &SavedConnectionsUi,
    pending: &GroupDeleteConfirm,
    cx: &App,
) -> String {
    if let Some(parent) = pending.parent_path.as_deref() {
        let arguments = [
            ("name", ArgumentValue::Text(pending.name.as_str())),
            ("parent", ArgumentValue::Text(parent)),
        ];
        return page.translated(
            cx,
            TranslationRequest::new(keys::profile_groups::DELETE_CONFIRM_NESTED)
                .count(pending.count as f64)
                .arguments(&arguments),
        );
    }
    let arguments = [("name", ArgumentValue::Text(pending.name.as_str()))];
    page.translated(
        cx,
        TranslationRequest::new(keys::profile_groups::DELETE_CONFIRM)
            .count(pending.count as f64)
            .arguments(&arguments),
    )
}
