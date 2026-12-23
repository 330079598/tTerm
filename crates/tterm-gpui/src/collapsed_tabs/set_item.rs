//! One collapsed set: its heading, the buttons that open or drop it, and the
//! rows of the tabs of the bar it holds.
//!
//! The heading is the WebView's `3 tabs · 08-14 09:30` line; each row leads
//! with the icon of its group's first tab, joins its panes' titles with ` | `
//! and adds where the focused pane reached, so a set of split tabs reads the
//! way the tab bar read before it was put away.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Div, Hsla, Role, Stateful, StatefulInteractiveElement,
    TestSupportExt as _, div, px,
};
use tterm_core::config::tab_icons::TabIconConfig as SavedTabIconConfig;
use tterm_core::i18n::keys;
use tterm_core::workspace::collapsed_tabs::{
    CollapsedGroup, CollapsedSet, is_group_pinned, tab_detail,
};
use tterm_core::workspace::tab_icons::{
    TabIconConfig, TabIconStyle, has_local_badge, resolve_tab_icon,
};
use tterm_core::workspace::tabs_state::reopen::history::ClosedTab;
use tterm_ui::components::icons::{CHECK, PENCIL, ROTATE_CCW, STAR, TRASH_2, X, icon};
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::components::tab_icons::{TabIconGlyphProps, tab_icon_glyph};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::palette::Colors;

use super::CollapsedTabsView;

/// One set's Restore All button, followed by the set's id.
pub const COLLAPSED_SET_RESTORE_PREFIX: &str = "collapsed-set-restore-";
/// One set's Delete button, followed by the set's id.
pub const COLLAPSED_SET_DELETE_PREFIX: &str = "collapsed-set-delete-";
/// One set's pin toggle button, followed by the set's id.
pub const COLLAPSED_SET_PIN_PREFIX: &str = "collapsed-set-pin-";
/// One set's rename button, followed by the set's id.
pub const COLLAPSED_SET_RENAME_PREFIX: &str = "collapsed-set-rename-";
/// The field shown while a set is being renamed inline.
pub const COLLAPSED_SET_RENAME_INPUT_ID: &str = "collapsed-set-rename-input";
/// The button that commits an inline rename.
pub const COLLAPSED_SET_RENAME_CONFIRM_ID: &str = "collapsed-set-rename-confirm";
/// The button that cancels an inline rename.
pub const COLLAPSED_SET_RENAME_CANCEL_ID: &str = "collapsed-set-rename-cancel";
/// One group's row container, followed by the group's id.
pub const COLLAPSED_GROUP_ROW_PREFIX: &str = "collapsed-group-row-";
/// One group's restore button, followed by the group's id.
pub const COLLAPSED_GROUP_RESTORE_PREFIX: &str = "collapsed-group-restore-";
/// One group's pin toggle button, followed by the group's id.
pub const COLLAPSED_GROUP_PIN_PREFIX: &str = "collapsed-group-pin-";
/// One group's remove button, followed by the group's id.
pub const COLLAPSED_GROUP_DELETE_PREFIX: &str = "collapsed-group-delete-";
/// One group's pane count badge, followed by the group's id.
pub const COLLAPSED_GROUP_PANES_PREFIX: &str = "collapsed-group-panes-";
/// The icon slot in front of a group's titles, as `CollapsedSetItem.tsx`
/// draws it.
const ICON_SLOT_SIZE: f32 = 16.0;
const ICON_SIZE: f32 = 14.0;
/// The hit area of a row's remove button and the size of its glyph.
const ROW_BUTTON_SIZE: f32 = 24.0;
const ACTION_ICON_SIZE: f32 = 12.0;

impl CollapsedTabsView {
    /// One set with its heading and every tab of the bar it holds.
    ///
    /// `last` drops the closing border so the list ends on the card's own
    /// edge, and `now` selects the heading's year as the WebView does.
    pub(super) fn set_item_element(
        &self,
        set: &CollapsedSet,
        last: bool,
        now: i64,
        pinned_only_view: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let colors = self.theme.colors;
        let icons = workspace_icon_config(&self.tab_icons);
        let mut section = div()
            .flex()
            .flex_col()
            .px(px(2.0))
            .py(px(8.0))
            .when(!last, |this| {
                this.border_b(px(1.0))
                    .border_color(hsla(colors.border, 1.0))
            })
            .child(self.set_header(set, now, pinned_only_view, cx));
        for group in &set.groups {
            section = section.child(self.group_row(set, group, &icons, cx));
        }
        section.into_any_element()
    }

    /// The set's heading with its pin, rename, Restore All and Delete
    /// controls, or the inline rename field while it is open.
    fn set_header(
        &self,
        set: &CollapsedSet,
        now: i64,
        pinned_only_view: bool,
        cx: &Context<Self>,
    ) -> Div {
        if self
            .renaming
            .as_ref()
            .is_some_and(|renaming| renaming.set_id == set.id)
        {
            return self.rename_header(cx);
        }
        let colors = self.theme.colors;
        let show_delete = !pinned_only_view || set.pinned;
        div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .px(px(8.0))
            .pb(px(4.0))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(12.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(self.set_title(set, now, cx)),
            )
            .child(self.pin_set_button(set, cx))
            .child(self.rename_set_button(set, cx))
            .child(self.restore_all_button(set, cx))
            .when(show_delete, |header| {
                header.child(self.delete_set_button(set, cx))
            })
    }

    /// The inline rename field with its confirm and cancel buttons.
    fn rename_header(&self, cx: &Context<Self>) -> Div {
        let colors = self.theme.colors;
        let Some(renaming) = self.renaming.as_ref() else {
            return div();
        };
        let confirm_label = self.text(cx, keys::COMMON_SAVE);
        let cancel_label = self.text(cx, keys::COMMON_CANCEL);
        let field = div()
            .id(COLLAPSED_SET_RENAME_INPUT_ID)
            .debug_selector(|| COLLAPSED_SET_RENAME_INPUT_ID.to_string())
            .flex_1()
            .min_w(px(0.0))
            .child(input(
                &renaming.input,
                InputOptions {
                    theme: Some(self.theme),
                    height: 26.0,
                    padding_right: 8.0,
                    ..InputOptions::default()
                },
            ));
        div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .px(px(8.0))
            .pb(px(4.0))
            .child(field)
            .child(
                div()
                    .id(COLLAPSED_SET_RENAME_CONFIRM_ID)
                    .debug_selector(|| COLLAPSED_SET_RENAME_CONFIRM_ID.to_string())
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(ROW_BUTTON_SIZE))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .role(Role::Button)
                    .aria_label(confirm_label)
                    .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
                    .on_click(cx.listener(|this, _, window, cx| this.commit_rename(window, cx)))
                    .child(icon(CHECK, hsla(colors.foreground, 1.0), ACTION_ICON_SIZE)),
            )
            .child(
                div()
                    .id(COLLAPSED_SET_RENAME_CANCEL_ID)
                    .debug_selector(|| COLLAPSED_SET_RENAME_CANCEL_ID.to_string())
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(ROW_BUTTON_SIZE))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .role(Role::Button)
                    .aria_label(cancel_label)
                    .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
                    .on_click(cx.listener(|this, _, window, cx| this.cancel_rename(window, cx)))
                    .child(icon(
                        X,
                        hsla(colors.muted_foreground, 1.0),
                        ACTION_ICON_SIZE,
                    )),
            )
    }

    /// The star button that pins or unpins one set.
    fn pin_set_button(&self, set: &CollapsedSet, cx: &Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let key = if set.pinned {
            keys::collapsed_tabs::UNPIN_SET
        } else {
            keys::collapsed_tabs::PIN_SET
        };
        let label = self.text(cx, key);
        let tooltip = label.clone();
        let selector = format!("{COLLAPSED_SET_PIN_PREFIX}{}", set.id);
        let set_id = set.id.clone();
        let color = if set.pinned {
            colors.primary
        } else {
            colors.muted_foreground
        };
        div()
            .id(selector.clone())
            .debug_selector(move || selector.clone())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(ROW_BUTTON_SIZE))
            .rounded(px(4.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label)
            .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                let hook = this.hooks.on_toggle_pin_set.clone();
                hook(set_id.clone(), window, cx);
            }))
            .child(icon(STAR, hsla(color, 1.0), ACTION_ICON_SIZE))
    }

    /// The pencil button that opens the set's inline rename field.
    fn rename_set_button(&self, set: &CollapsedSet, cx: &Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let label = self.text(cx, keys::collapsed_tabs::RENAME_SET);
        let tooltip = label.clone();
        let selector = format!("{COLLAPSED_SET_RENAME_PREFIX}{}", set.id);
        let set_id = set.id.clone();
        div()
            .id(selector.clone())
            .debug_selector(move || selector.clone())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(ROW_BUTTON_SIZE))
            .rounded(px(4.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label)
            .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.start_rename(&set_id, window, cx);
            }))
            .child(icon(
                PENCIL,
                hsla(colors.muted_foreground, 1.0),
                ACTION_ICON_SIZE,
            ))
    }

    /// The ghost button that opens every group of one set.
    fn restore_all_button(&self, set: &CollapsedSet, cx: &Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let label = self.text(cx, keys::collapsed_tabs::RESTORE_ALL);
        let selector = format!("{COLLAPSED_SET_RESTORE_PREFIX}{}", set.id);
        let target = set.clone();
        div()
            .id(selector.clone())
            .debug_selector(move || selector.clone())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(4.0))
            .h(px(ROW_BUTTON_SIZE))
            .px(px(8.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label.clone())
            .text_size(px(12.0))
            .text_color(hsla(colors.foreground, 1.0))
            .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
            .on_click(cx.listener(move |this, _, window, cx| {
                let hook = this.hooks.on_restore_set.clone();
                hook(target.clone(), window, cx);
            }))
            .child(icon(
                ROTATE_CCW,
                hsla(colors.muted_foreground, 1.0),
                ACTION_ICON_SIZE,
            ))
            .child(label)
    }

    /// The icon button that drops one set.
    fn delete_set_button(&self, set: &CollapsedSet, cx: &Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let label = self.text(cx, keys::collapsed_tabs::DELETE_SET);
        let tooltip = label.clone();
        let selector = format!("{COLLAPSED_SET_DELETE_PREFIX}{}", set.id);
        let set_id = set.id.clone();
        div()
            .id(selector.clone())
            .debug_selector(move || selector.clone())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(ROW_BUTTON_SIZE))
            .rounded(px(4.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label)
            .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                let hook = this.hooks.on_delete_set.clone();
                hook(set_id.clone(), window, cx);
            }))
            .child(icon(
                TRASH_2,
                hsla(colors.muted_foreground, 1.0),
                ACTION_ICON_SIZE,
            ))
    }

    /// One group's row: its icon, titles, destination and pane count, then the
    /// button that removes it.
    fn group_row(
        &self,
        set: &CollapsedSet,
        group: &CollapsedGroup,
        icons: &TabIconConfig,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let title = group
            .tabs
            .iter()
            .map(ClosedTab::title)
            .collect::<Vec<_>>()
            .join(" | ");
        let detail = group
            .tabs
            .get(group.active_index)
            .or_else(|| group.tabs.first())
            .and_then(tab_detail);
        let accessible = match &detail {
            Some(detail) => format!("{title} {detail}"),
            None => title.clone(),
        };
        let restore_label = self.text(cx, keys::collapsed_tabs::RESTORE_TAB);
        let restore_tooltip = restore_label.clone();
        let selector = format!("{COLLAPSED_GROUP_RESTORE_PREFIX}{}", group.id);
        let restore_set = set.id.clone();
        let restore_group = group.clone();
        let mut labels = div().flex().flex_col().flex_1().min_w(px(0.0)).child(
            div()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(px(13.0))
                .text_color(hsla(colors.foreground, 1.0))
                .child(title),
        );
        if let Some(detail) = detail {
            labels = labels.child(
                div()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(11.0))
                    .line_height(px(15.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(detail),
            );
        }
        let mut restore = div()
            .id(selector.clone())
            .debug_selector(move || selector.clone())
            .flex()
            .items_center()
            .flex_1()
            .min_w(px(0.0))
            .gap(px(8.0))
            .px(px(8.0))
            .py(px(6.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(accessible)
            .tooltip(move |window, cx| Tooltip::new(restore_tooltip.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                let hook = this.hooks.on_restore_group.clone();
                hook(restore_set.clone(), restore_group.clone(), window, cx);
            }))
            .children(group_icon(
                group,
                icons,
                hsla(colors.foreground, 1.0),
                colors,
            ))
            .child(labels);
        if group.tabs.len() > 1 {
            restore = restore.child(self.pane_count_badge(group, cx));
        }
        // Give the row an element id so GPUI tracks its hover state and
        // notifies the view immediately on mouse move instead of waiting for a
        // later tooltip or blink repaint.
        let row_selector = format!("{COLLAPSED_GROUP_ROW_PREFIX}{}", group.id);
        div()
            .id(row_selector.clone())
            .debug_selector(move || row_selector.clone())
            .flex()
            .items_center()
            .gap(px(4.0))
            .rounded(px(6.0))
            .pr(px(4.0))
            .hover(move |style| style.bg(hsla(colors.accent, 1.0)))
            .child(restore.test_support())
            .child(self.pin_group_button(set, group, cx))
            .child(self.remove_group_button(&set.id, group, cx))
    }

    /// The `2 panes` badge beside a split group's titles.
    fn pane_count_badge(&self, group: &CollapsedGroup, cx: &Context<Self>) -> impl IntoElement {
        let label = self.text_count(cx, keys::window::WORKSPACE_PANE_COUNT, group.tabs.len());
        let selector = format!("{COLLAPSED_GROUP_PANES_PREFIX}{}", group.id);
        div()
            .id(selector.clone())
            .debug_selector(move || selector.clone())
            .flex()
            .flex_none()
            .text_size(px(11.0))
            .text_color(hsla(self.theme.colors.muted_foreground, 1.0))
            .aria_label(label.clone())
            .child(label)
            .test_support()
    }

    /// The star button that pins or unpins one group.
    fn pin_group_button(
        &self,
        set: &CollapsedSet,
        group: &CollapsedGroup,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let colors = self.theme.colors;
        let pinned = is_group_pinned(set, group);
        let key = if pinned {
            keys::collapsed_tabs::UNPIN_TAB
        } else {
            keys::collapsed_tabs::PIN_TAB
        };
        let label = self.text(cx, key);
        let tooltip = label.clone();
        let selector = format!("{COLLAPSED_GROUP_PIN_PREFIX}{}", group.id);
        let set_id = set.id.clone();
        let group_id = group.id.clone();
        let color = if pinned {
            colors.primary
        } else {
            colors.muted_foreground
        };
        div()
            .id(selector.clone())
            .debug_selector(move || selector.clone())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(ROW_BUTTON_SIZE))
            .rounded(px(4.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label)
            .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                let hook = this.hooks.on_toggle_pin_group.clone();
                hook(set_id.clone(), group_id.clone(), window, cx);
            }))
            .child(icon(STAR, hsla(color, 1.0), ACTION_ICON_SIZE))
            .test_support()
    }

    /// The button that removes one group from its set.
    fn remove_group_button(
        &self,
        set_id: &str,
        group: &CollapsedGroup,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let label = self.text(cx, keys::collapsed_tabs::DELETE_TAB);
        let tooltip = label.clone();
        let selector = format!("{COLLAPSED_GROUP_DELETE_PREFIX}{}", group.id);
        let set_id = set_id.to_owned();
        let group_id = group.id.clone();
        div()
            .id(selector.clone())
            .debug_selector(move || selector.clone())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(ROW_BUTTON_SIZE))
            .rounded(px(4.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label)
            .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                let hook = this.hooks.on_delete_group.clone();
                hook(set_id.clone(), group_id.clone(), window, cx);
            }))
            .child(icon(
                X,
                hsla(colors.muted_foreground, 1.0),
                ACTION_ICON_SIZE,
            ))
    }
}

/// The icon of the group's first tab, or an empty slot while icons are off or
/// the saved tab no longer parses.
fn group_icon(
    group: &CollapsedGroup,
    icons: &TabIconConfig,
    fallback_color: Hsla,
    colors: Colors,
) -> Option<AnyElement> {
    let tab = group.tabs.first()?.to_tab()?;
    let icon = resolve_tab_icon(&tab, icons, None)?;
    let local_badge = has_local_badge(tab.tab_type.clone(), tab.shell_name.as_deref(), &icon);
    Some(
        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(px(ICON_SLOT_SIZE))
            .child(tab_icon_glyph(TabIconGlyphProps {
                icon: &icon.icon,
                color: &icon.color,
                fallback_color,
                size: ICON_SIZE,
                local_badge,
                badge_fg: hsla(colors.background, 1.0),
                badge_bg: hsla(colors.foreground, 1.0),
            }))
            .into_any_element(),
    )
}

/// The icon settings in the shape `tterm-core`'s resolver reads.
///
/// The saved settings and the rules that resolve them live apart in the core,
/// so the panel translates between the two. A window has a handful of shells
/// at most, so the map stays small enough to clone per set.
fn workspace_icon_config(config: &SavedTabIconConfig) -> TabIconConfig {
    TabIconConfig {
        enabled: config.enabled,
        agents: config.agents,
        shells: config
            .shells
            .iter()
            .map(|(key, style)| {
                (
                    key.clone(),
                    TabIconStyle {
                        icon: style.icon.clone(),
                        color: style.color.clone(),
                    },
                )
            })
            .collect(),
    }
}
