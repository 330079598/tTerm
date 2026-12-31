//! The floating collapsed-tabs panel.
//!
//! The panel is a card anchored under the title bar's right edge, above a
//! full-window backdrop that closes it on an outside click. Its header carries
//! Collapse All and Close; its body lists the sets newest first, each drawn by
//! [`super::set_item`], or the empty state while nothing is put away.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, ClickEvent, Context, Div, Focusable as _, FontWeight, MouseButton, Role, Stateful,
    StatefulInteractiveElement, TestSupportExt as _, Window, div, px,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::workspace::collapsed_tabs::{
    CollapsedSet, count_collapsed_groups, count_pinned_collapsed_groups,
    filter_collapsed_sets_by_query, filter_pinned_collapsed_sets, has_pinned_collapsed_items,
    has_unpinned_collapsed_sets,
};
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::card::card;
use tterm_ui::components::icons::{SEARCH, STAR, X};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::search_input::{SearchClearButton, SearchInputOptions, search_input};
use tterm_ui::tokens::gpui::hsla;

use super::{COLLAPSED_TABS_ICON, CollapsedTabsFilter, CollapsedTabsView};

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
/// The filter tab that lists every set and group.
pub const COLLAPSED_TABS_FILTER_ALL_ID: &str = "collapsed-tabs-filter-all";
/// The filter tab that lists only pinned sets and groups.
pub const COLLAPSED_TABS_FILTER_PINNED_ID: &str = "collapsed-tabs-filter-pinned";
/// The empty state shown while no set exists.
pub const COLLAPSED_TABS_EMPTY_ID: &str = "collapsed-tabs-empty";
/// The empty state shown while no pinned item exists.
pub const COLLAPSED_TABS_EMPTY_PINNED_ID: &str = "collapsed-tabs-empty-pinned";
/// The button that opens and closes the inline search bar.
pub const COLLAPSED_TABS_SEARCH_TOGGLE_ID: &str = "collapsed-tabs-search-toggle";
/// The inline search input, for the selector tests.
pub const COLLAPSED_TABS_SEARCH_INPUT_ID: &str = "collapsed-tabs-search-input";
/// The clear button inside the inline search bar.
pub const COLLAPSED_TABS_SEARCH_CLEAR_ID: &str = "collapsed-tabs-search-clear";
/// The empty state shown while a search query matches nothing.
pub const COLLAPSED_TABS_EMPTY_SEARCH_ID: &str = "collapsed-tabs-empty-search";

/// The widest the panel may be, matching the WebView's `PANEL_WIDTH`.
const PANEL_WIDTH: f32 = 380.0;
/// The narrowest the panel may become in a small window.
const PANEL_MIN_WIDTH: f32 = 260.0;
/// The gap between the panel and the window edge.
const PANEL_MARGIN: f32 = 12.0;
/// Where the panel starts below the top of the window when no trigger bounds
/// have been recorded yet.
const PANEL_TOP: f32 = 48.0;
/// The gap between the trigger button and the panel it opens.
const PANEL_GAP: f32 = 4.0;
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
        let (left, top) = match self.trigger_bounds.get() {
            Some(trigger) => {
                let max_left = (viewport_width - PANEL_MARGIN - panel_width).max(PANEL_MARGIN);
                let left = f32::from(trigger.left()).clamp(PANEL_MARGIN, max_left);
                let top = f32::from(trigger.bottom()) + PANEL_GAP;
                (left, top)
            }
            None => (viewport_width - PANEL_MARGIN - panel_width, PANEL_TOP),
        };
        let backdrop = div()
            .id(COLLAPSED_TABS_BACKDROP_ID)
            .debug_selector(|| COLLAPSED_TABS_BACKDROP_ID.to_string())
            .absolute()
            .inset_0()
            .occlude()
            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        let anchor = div()
            .absolute()
            .top(px(top))
            .left(px(left))
            .w(px(panel_width))
            .child(self.panel_card(viewport_height, window, cx));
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
    fn panel_card(&self, viewport_height: f32, window: &Window, cx: &Context<Self>) -> AnyElement {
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
            .child(self.panel_body(viewport_height, window, cx))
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
        let any_pinned = has_pinned_collapsed_items(&self.sets);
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
            .action_icon_if(
                enabled,
                COLLAPSED_TABS_ICON,
                hsla(colors.muted_foreground, 1.0),
                12.0,
            )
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
            .action_icon(X, hsla(colors.foreground, 1.0), 12.0)
    }

    /// The body under the header: the filter tabs, the inline search bar and
    /// the empty state or scrolling sets.
    fn panel_body(&self, viewport_height: f32, window: &Window, cx: &Context<Self>) -> Div {
        let colors = self.theme.colors;
        let body = div()
            .flex()
            .flex_col()
            .min_h(px(0.0))
            .border_t(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .child(self.filter_bar(cx))
            .children(self.search_row(window, cx));
        let mut max_height =
            (viewport_height * PANEL_MAX_HEIGHT_SHARE).clamp(LIST_MIN_HEIGHT, LIST_MAX_HEIGHT_CAP);
        if self.search.is_some() {
            max_height = (max_height - 41.0).max(140.0);
        }
        let (base, pinned_only) = if self.filter == CollapsedTabsFilter::Pinned {
            let pinned = filter_pinned_collapsed_sets(&self.sets);
            if pinned.is_empty() {
                return body.child(self.empty_pinned_state(cx));
            }
            (pinned, true)
        } else {
            if self.sets.is_empty() {
                return body.child(self.empty_state(cx));
            }
            (self.sets.clone(), false)
        };
        if !self.search_query().trim().is_empty() {
            let filtered = filter_collapsed_sets_by_query(&base, self.search_query());
            if filtered.is_empty() {
                return body.child(self.empty_search_state(cx));
            }
            return body.child(self.set_list(&filtered, pinned_only, max_height, cx));
        }
        body.child(self.set_list(&base, pinned_only, max_height, cx))
    }

    /// The inline search bar shown under the filter tabs while searching.
    fn search_row(&self, window: &Window, cx: &Context<Self>) -> Option<Div> {
        let search = self.search.as_ref()?;
        let colors = self.theme.colors;
        let focused = search.input.read(cx).focus_handle(cx).is_focused(window);
        let clear = (!search.query.is_empty()).then(|| SearchClearButton {
            id: COLLAPSED_TABS_SEARCH_CLEAR_ID,
            aria_label: self.text(cx, keys::TAB_CLEAR),
            on_click: Box::new(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.clear_search(window, cx);
            })),
        });
        let field = search_input(
            &search.input,
            SearchInputOptions {
                height: 28.0,
                icon_size: 12.0,
                padding_x: 8.0,
                focused,
                input_id: Some(COLLAPSED_TABS_SEARCH_INPUT_ID),
                aria_label: Some(self.text(cx, keys::collapsed_tabs::SEARCH)),
                ..SearchInputOptions::new(self.theme)
            },
            clear,
        );
        Some(
            div()
                .px(px(12.0))
                .py(px(6.0))
                .border_b(px(1.0))
                .border_color(hsla(colors.border, 1.0))
                .child(field),
        )
    }

    /// The compact All / Pinned segmented filter bar at the top of the body,
    /// with the search toggle at its right edge.
    fn filter_bar(&self, cx: &Context<Self>) -> Div {
        let colors = self.theme.colors;
        let all_count = count_collapsed_groups(&self.sets);
        let pinned_count = count_pinned_collapsed_groups(&self.sets);
        let mut all_label = self.text(cx, keys::collapsed_tabs::FILTER_ALL);
        if all_count > 0 {
            all_label = format!("{all_label} ({all_count})");
        }
        let mut pinned_label = self.text(cx, keys::collapsed_tabs::FILTER_PINNED);
        if pinned_count > 0 {
            pinned_label = format!("{pinned_label} ({pinned_count})");
        }
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(4.0))
            .px(px(12.0))
            .py(px(6.0))
            .border_b(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(self.filter_button(
                        COLLAPSED_TABS_FILTER_ALL_ID,
                        all_label,
                        self.filter == CollapsedTabsFilter::All,
                        false,
                        CollapsedTabsFilter::All,
                        cx,
                    ))
                    .child(self.filter_button(
                        COLLAPSED_TABS_FILTER_PINNED_ID,
                        pinned_label,
                        self.filter == CollapsedTabsFilter::Pinned,
                        true,
                        CollapsedTabsFilter::Pinned,
                        cx,
                    )),
            )
            .child(self.search_toggle_button(cx))
    }

    /// The icon button that shows or hides the inline search bar.
    fn search_toggle_button(&self, cx: &Context<Self>) -> impl IntoElement {
        let colors = self.theme.colors;
        let label = self.text(cx, keys::collapsed_tabs::SEARCH);
        let tooltip = label.clone();
        let active = self.search.is_some();
        let icon_color = if active {
            colors.foreground
        } else {
            colors.muted_foreground
        };
        div()
            .id(COLLAPSED_TABS_SEARCH_TOGGLE_ID)
            .debug_selector(|| COLLAPSED_TABS_SEARCH_TOGGLE_ID.to_string())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(ICON_BUTTON_SIZE))
            .rounded(px(4.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label)
            .when(active, |button| button.bg(hsla(colors.muted, 1.0)))
            .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_search(window, cx)))
            .action_icon(SEARCH, hsla(icon_color, 1.0), 12.0)
            .test_support()
    }

    /// One segmented filter tab.
    fn filter_button(
        &self,
        id: &'static str,
        label: String,
        active: bool,
        show_star: bool,
        filter: CollapsedTabsFilter,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let colors = self.theme.colors;
        let text_color = if active {
            colors.foreground
        } else {
            colors.muted_foreground
        };
        let mut button = div()
            .id(id)
            .debug_selector(move || id.to_string())
            .flex()
            .items_center()
            .justify_center()
            .gap(px(4.0))
            .h(px(ICON_BUTTON_SIZE))
            .px(px(8.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .role(Role::Tab)
            .aria_selected(active)
            .aria_label(label.clone())
            .text_size(px(12.0))
            .font_weight(FontWeight(if active { 600.0 } else { 400.0 }))
            .text_color(hsla(text_color, 1.0))
            .when(active, |tab| tab.bg(hsla(colors.muted, 1.0)))
            .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
            .on_click(cx.listener(move |this, _, _, cx| this.set_filter(filter, cx)));
        if show_star {
            button = button.action_icon(STAR, hsla(text_color, 1.0), 10.0);
        }
        button.child(label).test_support()
    }

    /// The scrolling list of sets.
    fn set_list(
        &self,
        sets: &[CollapsedSet],
        pinned_only_view: bool,
        max_height: f32,
        cx: &Context<Self>,
    ) -> ScrollContainer {
        let mut list = div()
            .id(COLLAPSED_TABS_LIST_ID)
            .debug_selector(|| COLLAPSED_TABS_LIST_ID.to_string())
            .flex()
            .flex_col()
            .px(px(8.0))
            .py(px(8.0))
            .max_h(px(max_height));
        let now = chrono::Utc::now().timestamp_millis();
        let last = sets.len().saturating_sub(1);
        for (index, set) in sets.iter().enumerate() {
            let original_group_count = self
                .sets
                .iter()
                .find(|original| original.id == set.id)
                .map(|original| original.groups.len());
            let is_partial = original_group_count.is_some_and(|count| set.groups.len() < count);
            let allow_delete = (!pinned_only_view || set.pinned) && !is_partial;
            list = list.child(self.set_item_element(set, index == last, now, allow_delete, cx));
        }
        ScrollContainer::with_tracked_vertical_scrollbar(
            "collapsed-tabs-list-scroll",
            &self.scroll,
            list,
        )
    }

    /// The muted note shown while nothing is put away.
    fn empty_state(&self, cx: &Context<Self>) -> Stateful<Div> {
        self.empty_state_with(
            COLLAPSED_TABS_EMPTY_ID,
            keys::collapsed_tabs::EMPTY,
            keys::collapsed_tabs::EMPTY_DESCRIPTION,
            cx,
        )
    }

    /// The muted note shown while no item is pinned.
    fn empty_pinned_state(&self, cx: &Context<Self>) -> Stateful<Div> {
        self.empty_state_with(
            COLLAPSED_TABS_EMPTY_PINNED_ID,
            keys::collapsed_tabs::EMPTY_PINNED,
            keys::collapsed_tabs::EMPTY_PINNED_DESCRIPTION,
            cx,
        )
    }

    /// The muted note shown while a search query matches no set.
    fn empty_search_state(&self, cx: &Context<Self>) -> Stateful<Div> {
        self.empty_state_with(
            COLLAPSED_TABS_EMPTY_SEARCH_ID,
            keys::collapsed_tabs::EMPTY_SEARCH,
            keys::collapsed_tabs::EMPTY_SEARCH_DESCRIPTION,
            cx,
        )
    }

    /// One centered empty-state card with a heading and a description.
    fn empty_state_with(
        &self,
        id: &'static str,
        title: TranslationKey,
        description: TranslationKey,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .debug_selector(move || id.to_string())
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
                    .child(self.text(cx, title)),
            )
            .child(div().child(self.text(cx, description)))
    }
}
