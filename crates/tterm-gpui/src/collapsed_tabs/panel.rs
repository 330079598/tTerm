//! The floating collapsed-tabs panel.
//!
//! The panel is a card anchored under the title bar's right edge, above a
//! full-window backdrop that closes it on an outside click. Its header carries
//! Collapse All and Close; its body lists the sets newest first, each drawn by
//! [`super::set_item`], or the empty state while nothing is put away.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Div, FontWeight, MouseButton, Role, Stateful, StatefulInteractiveElement,
    TestSupportExt as _, Window, div, px,
};
use tterm_core::i18n::keys;
use tterm_core::workspace::collapsed_tabs::has_unpinned_collapsed_sets;
use tterm_ui::components::card::card;
use tterm_ui::components::icons::{X, icon};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::tokens::gpui::hsla;

use super::{COLLAPSED_TABS_ICON, CollapsedTabsView};

/// The full-window layer the panel and its backdrop live in.
pub const COLLAPSED_TABS_OVERLAY_ID: &str = "collapsed-tabs-overlay";
/// The transparent backdrop a click outside the panel closes it through.
pub const COLLAPSED_TABS_BACKDROP_ID: &str = "collapsed-tabs-backdrop";
/// The floating panel.
pub const COLLAPSED_TABS_PANEL_ID: &str = "collapsed-tabs-panel";
/// The button that puts every session tab away.
pub const COLLAPSED_TABS_COLLAPSE_ALL_ID: &str = "collapsed-tabs-collapse-all";
/// The button that drops every unpinned set after a second confirming click.
pub const COLLAPSED_TABS_CLEAR_ALL_ID: &str = "collapsed-tabs-clear-all";
/// The button that disarms an armed Clear All confirmation.
pub const COLLAPSED_TABS_CLEAR_CANCEL_ID: &str = "collapsed-tabs-clear-cancel";
/// The panel's close button.
pub const COLLAPSED_TABS_CLOSE_ID: &str = "collapsed-tabs-close";
/// The scrolling set list.
pub const COLLAPSED_TABS_LIST_ID: &str = "collapsed-tabs-list";
/// The empty state shown while no set exists.
pub const COLLAPSED_TABS_EMPTY_ID: &str = "collapsed-tabs-empty";

/// The widest the panel may be, matching the WebView's `PANEL_WIDTH`.
const PANEL_WIDTH: f32 = 380.0;
/// The narrowest the panel may become in a small window.
const PANEL_MIN_WIDTH: f32 = 260.0;
/// The gap between the panel and the window edge.
const PANEL_MARGIN: f32 = 12.0;
/// Where the panel starts below the top of the window.
const PANEL_TOP: f32 = 48.0;
/// The share of the window height the card may use, capped at the WebView's
/// `max-h-[480px]` equivalent.
const PANEL_MAX_HEIGHT_SHARE: f32 = 0.6;
const PANEL_MAX_HEIGHT_CAP: f32 = 480.0;
/// The room the scrolling list gets, from 60% of the window height.
const LIST_MIN_HEIGHT: f32 = 180.0;
const LIST_MAX_HEIGHT_CAP: f32 = 420.0;
/// The hit area of a header icon button.
const ICON_BUTTON_SIZE: f32 = 24.0;

impl CollapsedTabsView {
    /// The full-window overlay with the open panel, or `None` while it is
    /// closed.
    pub fn overlay_element(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.open {
            return None;
        }
        let viewport = window.viewport_size();
        let viewport_width = f32::from(viewport.width);
        let viewport_height = f32::from(viewport.height);
        let panel_width =
            PANEL_WIDTH.min((viewport_width - PANEL_MARGIN * 2.0).max(PANEL_MIN_WIDTH));
        let backdrop = div()
            .id(COLLAPSED_TABS_BACKDROP_ID)
            .debug_selector(|| COLLAPSED_TABS_BACKDROP_ID.to_string())
            .absolute()
            .inset_0()
            .occlude()
            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        let anchor = div()
            .absolute()
            .top(px(PANEL_TOP))
            .right(px(PANEL_MARGIN))
            .w(px(panel_width))
            .child(self.panel_card(viewport_height, cx));
        Some(
            div()
                .id(COLLAPSED_TABS_OVERLAY_ID)
                .debug_selector(|| COLLAPSED_TABS_OVERLAY_ID.to_string())
                .absolute()
                .inset_0()
                .occlude()
                .child(backdrop)
                .child(anchor)
                .into_any_element(),
        )
    }

    /// The panel card: its header and the scrolling set list.
    fn panel_card(&self, viewport_height: f32, cx: &Context<Self>) -> AnyElement {
        let max_height = (viewport_height * PANEL_MAX_HEIGHT_SHARE).min(PANEL_MAX_HEIGHT_CAP);
        card(self.theme)
            .id(COLLAPSED_TABS_PANEL_ID)
            .debug_selector(|| COLLAPSED_TABS_PANEL_ID.to_string())
            .flex()
            .flex_col()
            .w_full()
            .max_h(px(max_height))
            .overflow_hidden()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(self.panel_header(cx))
            .child(self.panel_body(viewport_height, cx))
            .into_any_element()
    }

    /// The title and the Collapse All, Clear All and Close controls.
    fn panel_header(&self, cx: &Context<Self>) -> Div {
        let colors = self.theme.colors;
        let title = self.text(cx, keys::collapsed_tabs::TITLE);
        let can_clear = !self.sets.is_empty() && has_unpinned_collapsed_sets(&self.sets);
        let clear_armed = can_clear && self.confirm_clear;
        let clear_all = can_clear.then(|| self.clear_all_button(cx));
        let cancel_clear = clear_armed.then(|| self.clear_cancel_button(cx));
        let collapse_all = (!clear_armed).then(|| self.collapse_all_button(cx));
        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .px(px(16.0))
            .pt(px(14.0))
            .pb(px(10.0))
            .child(
                div()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(14.0))
                    .font_weight(FontWeight(600.0))
                    .text_color(hsla(colors.foreground, 1.0))
                    .child(title),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.0))
                    .children(clear_all)
                    .children(cancel_clear)
                    .children(collapse_all)
                    .child(self.close_button(cx)),
            )
    }

    /// The header button that drops every unpinned set, armed on the first
    /// click and confirmed on the second.
    fn clear_all_button(&self, cx: &Context<Self>) -> impl IntoElement {
        let colors = self.theme.colors;
        let armed = self.confirm_clear;
        let any_pinned = self.sets.iter().any(|set| set.pinned);
        let key = if armed {
            keys::collapsed_tabs::CLEAR_CONFIRM
        } else if any_pinned {
            keys::collapsed_tabs::CLEAR_UNPINNED
        } else {
            keys::collapsed_tabs::CLEAR_ALL
        };
        let label = self.text(cx, key);
        let text_color = if armed {
            colors.destructive
        } else {
            colors.foreground
        };
        div()
            .id(COLLAPSED_TABS_CLEAR_ALL_ID)
            .debug_selector(|| COLLAPSED_TABS_CLEAR_ALL_ID.to_string())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(px(ICON_BUTTON_SIZE))
            .px(px(8.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label.clone())
            .text_size(px(12.0))
            .text_color(hsla(text_color, 1.0))
            .when(armed, |button| button.bg(hsla(colors.destructive, 0.12)))
            .hover(move |style| {
                style.bg(hsla(
                    if armed {
                        colors.destructive
                    } else {
                        colors.muted
                    },
                    if armed { 0.2 } else { 1.0 },
                ))
            })
            .on_click(cx.listener(|this, _, window, cx| {
                if this.confirm_clear {
                    this.confirm_clear = false;
                    cx.notify();
                    let hook = this.hooks.on_clear_all.clone();
                    hook(window, cx);
                } else {
                    this.confirm_clear = true;
                    cx.notify();
                }
            }))
            .child(label)
            .test_support()
    }

    /// The button beside an armed Clear All that cancels without clearing.
    fn clear_cancel_button(&self, cx: &Context<Self>) -> impl IntoElement {
        let colors = self.theme.colors;
        let label = self.text(cx, keys::COMMON_CANCEL);
        div()
            .id(COLLAPSED_TABS_CLEAR_CANCEL_ID)
            .debug_selector(|| COLLAPSED_TABS_CLEAR_CANCEL_ID.to_string())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(px(ICON_BUTTON_SIZE))
            .px(px(8.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label.clone())
            .text_size(px(12.0))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
            .on_click(cx.listener(|this, _, _, cx| this.disarm_clear(cx)))
            .child(label)
            .test_support()
    }

    /// The ghost button that puts every session tab away.
    fn collapse_all_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let label = self.text(cx, keys::collapsed_tabs::COLLAPSE_ALL);
        let enabled = self.can_collapse;
        let button = div()
            .id(COLLAPSED_TABS_COLLAPSE_ALL_ID)
            .debug_selector(|| COLLAPSED_TABS_COLLAPSE_ALL_ID.to_string())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(4.0))
            .h(px(ICON_BUTTON_SIZE))
            .px(px(8.0))
            .rounded(px(4.0))
            .role(Role::Button)
            .aria_label(label.clone())
            .text_size(px(12.0))
            .text_color(hsla(
                if enabled {
                    colors.foreground
                } else {
                    colors.muted_foreground
                },
                1.0,
            ))
            .opacity(if enabled { 1.0 } else { 0.5 })
            .child(icon(
                COLLAPSED_TABS_ICON,
                hsla(colors.muted_foreground, 1.0),
                12.0,
            ))
            .child(label);
        if !enabled {
            return button;
        }
        button
            .cursor_pointer()
            .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
            .on_click(cx.listener(|this, _, window, cx| {
                this.close(window, cx);
                let hook = this.hooks.on_collapse_all.clone();
                hook(window, cx);
            }))
    }

    /// The icon button that closes the panel.
    fn close_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let label = self.text(cx, keys::COMMON_CLOSE);
        let tooltip = label.clone();
        div()
            .id(COLLAPSED_TABS_CLOSE_ID)
            .debug_selector(|| COLLAPSED_TABS_CLOSE_ID.to_string())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(ICON_BUTTON_SIZE))
            .rounded(px(4.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label)
            .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)))
            .child(icon(X, hsla(colors.foreground, 1.0), 12.0))
    }

    /// The body under the header: the empty state, or the scrolling sets.
    fn panel_body(&self, viewport_height: f32, cx: &Context<Self>) -> Div {
        let colors = self.theme.colors;
        let body = div()
            .flex()
            .flex_col()
            .min_h(px(0.0))
            .border_t(px(1.0))
            .border_color(hsla(colors.border, 1.0));
        if self.sets.is_empty() {
            return body.child(self.empty_state(cx));
        }
        let max_height =
            (viewport_height * PANEL_MAX_HEIGHT_SHARE).clamp(LIST_MIN_HEIGHT, LIST_MAX_HEIGHT_CAP);
        let mut list = div()
            .id(COLLAPSED_TABS_LIST_ID)
            .debug_selector(|| COLLAPSED_TABS_LIST_ID.to_string())
            .flex()
            .flex_col()
            .px(px(8.0))
            .py(px(8.0))
            .max_h(px(max_height));
        let now = chrono::Utc::now().timestamp_millis();
        let last = self.sets.len().saturating_sub(1);
        for (index, set) in self.sets.iter().enumerate() {
            list = list.child(self.set_item_element(set, index == last, now, cx));
        }
        let list = ScrollContainer::with_tracked_vertical_scrollbar(
            "collapsed-tabs-list-scroll",
            &self.scroll,
            list,
        );
        body.child(list)
    }

    /// The muted note shown while nothing is put away.
    fn empty_state(&self, cx: &Context<Self>) -> Stateful<Div> {
        div()
            .id(COLLAPSED_TABS_EMPTY_ID)
            .debug_selector(|| COLLAPSED_TABS_EMPTY_ID.to_string())
            .flex()
            .flex_col()
            .w_full()
            .gap(px(4.0))
            .px(px(16.0))
            .py(px(24.0))
            .whitespace_normal()
            .text_center()
            .text_size(px(12.0))
            .line_height(px(18.0))
            .text_color(hsla(self.theme.colors.muted_foreground, 1.0))
            .child(
                div()
                    .font_weight(FontWeight(500.0))
                    .text_color(hsla(self.theme.colors.foreground, 1.0))
                    .child(self.text(cx, keys::collapsed_tabs::EMPTY)),
            )
            .child(div().child(self.text(cx, keys::collapsed_tabs::EMPTY_DESCRIPTION)))
    }
}
