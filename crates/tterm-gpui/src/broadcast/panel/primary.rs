//! The live mode's highlighted primary-input section and its chooser.

use gpui_kit::prelude::*;
use gpui_kit::{Context, CursorStyle, Div, FontWeight, Role, Stateful, div, px, relative};
use tterm_core::i18n::keys;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::icons::{CHEVRON_DOWN, KEYBOARD, icon};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::tokens::gpui::hsla;

use super::super::BroadcastManagerView;
use super::super::layout::{CONTROL_RADIUS, PanelLayout, primary_options_max_height};
use super::super::store::BroadcastTabInfo;
use super::{
    BROADCAST_PRIMARY_INPUT_ID, BROADCAST_PRIMARY_OPTION_PREFIX, BROADCAST_PRIMARY_OPTIONS_ID,
    BROADCAST_PRIMARY_SELECT_ID,
};

impl BroadcastManagerView {
    /// The highlighted primary-input section of live mode.
    pub(super) fn primary_input_picker(
        &self,
        layout: PanelLayout,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let primary = self
            .store
            .effective_primary_input_tab_id()
            .map(str::to_owned);
        let primary_title = primary
            .as_deref()
            .and_then(|tab_id| self.store.tab(tab_id))
            .map_or_else(
                || self.text(cx, keys::broadcast::NO_TERMINALS),
                |tab| tab.title.clone(),
            );
        let disabled = self.store.is_live_running()
            || self.store.is_preparing()
            || self.store.tabs().is_empty();
        let mut controls = div()
            .flex()
            .w_full()
            .gap(px(if layout.compact { 8.0 } else { 16.0 }));
        controls = if layout.compact {
            controls.flex_col().items_stretch()
        } else {
            controls.items_center().justify_between()
        };
        let mut picker = div()
            .id(BROADCAST_PRIMARY_INPUT_ID)
            .debug_selector(|| BROADCAST_PRIMARY_INPUT_ID.to_string())
            .flex_none()
            .flex()
            .flex_col()
            .w_full()
            .py(px(10.0))
            .px(px(12.0))
            .mb(px(8.0))
            .rounded(px(CONTROL_RADIUS))
            .border(px(1.0))
            .border_color(hsla(colors.primary, 0.35))
            .bg(hsla(colors.primary, 0.08))
            .child(
                controls
                    .child(self.primary_heading(layout.compact, cx))
                    .child(self.primary_select(primary_title, disabled, layout.compact, cx)),
            );
        if self.primary_open && !disabled {
            picker = picker.child(self.primary_options(
                primary_options_max_height(layout),
                primary.as_deref(),
                cx,
            ));
        }
        picker
    }

    /// The icon, label and description beside the chooser.
    fn primary_heading(&self, compact: bool, cx: &Context<Self>) -> Div {
        let colors = self.theme.colors;
        div()
            .flex()
            .items_center()
            .gap(px(9.0))
            .min_w(px(0.0))
            .when(!compact, |this| this.flex_1())
            .when(compact, |this| this.w_full())
            .child(icon(KEYBOARD, hsla(colors.primary, 1.0), 16.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .min_w(px(0.0))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .line_height(px(18.0))
                            .font_weight(FontWeight(650.0))
                            .text_color(hsla(colors.foreground, 1.0))
                            .child(self.text(cx, keys::broadcast::PRIMARY_INPUT)),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .line_height(px(15.0))
                            .text_color(hsla(colors.muted_foreground, 1.0))
                            .child(self.text(cx, keys::broadcast::PRIMARY_INPUT_DESCRIPTION)),
                    ),
            )
    }

    /// The closed select that expands the chooser.
    fn primary_select(
        &self,
        title: String,
        disabled: bool,
        compact: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let expanded = self.primary_open && !disabled;
        let mut select = div()
            .id(BROADCAST_PRIMARY_SELECT_ID)
            .debug_selector(|| BROADCAST_PRIMARY_SELECT_ID.to_string())
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .min_h(px(32.0))
            .py(px(4.0))
            .pl(px(9.0))
            .pr(px(9.0))
            .rounded(px(CONTROL_RADIUS))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .bg(hsla(colors.background, 1.0))
            .text_size(px(12.0))
            .line_height(px(16.0))
            .text_color(hsla(colors.foreground, 1.0))
            .role(Role::ComboBox)
            .aria_expanded(expanded)
            .aria_label(title.clone())
            .opacity(if disabled { 0.72 } else { 1.0 })
            .cursor(if disabled {
                CursorStyle::OperationNotAllowed
            } else {
                CursorStyle::PointingHand
            });
        select = if compact {
            select.w_full()
        } else {
            select.w(relative(0.42)).max_w(px(260.0)).min_w(px(0.0))
        };
        if !disabled {
            select = select.on_click(cx.listener(|this, _, _, cx| {
                this.primary_open = !this.primary_open;
                cx.notify();
            }));
        }
        select
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(title),
            )
            .action_icon_if(
                !disabled,
                CHEVRON_DOWN,
                hsla(colors.muted_foreground, 1.0),
                12.0,
            )
    }

    /// The expanded, height-limited list of primary-input choices.
    fn primary_options(
        &self,
        max_height: f32,
        primary: Option<&str>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let colors = self.theme.colors;
        let mut options = div()
            .id(BROADCAST_PRIMARY_OPTIONS_ID)
            .debug_selector(|| BROADCAST_PRIMARY_OPTIONS_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(2.0))
            .p(px(4.0))
            .mt(px(8.0))
            .rounded(px(CONTROL_RADIUS))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .bg(hsla(colors.popover, 1.0))
            .max_h(px(max_height))
            .role(Role::ListBox);
        for tab in self.store.tabs() {
            let selected = primary == Some(tab.tab_id.as_str());
            options = options.child(self.primary_option(tab, selected, cx));
        }
        ScrollContainer::with_vertical_scrollbar("broadcast-primary-options-scroll", options)
    }

    /// One row of the expanded primary-input chooser.
    fn primary_option(
        &self,
        tab: &BroadcastTabInfo,
        selected: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let selector = format!("{BROADCAST_PRIMARY_OPTION_PREFIX}{}", tab.tab_id);
        let tab_id = tab.tab_id.clone();
        let title = tab.title.clone();
        let local = self.text(cx, keys::broadcast::LOCAL);
        div()
            .id(selector.clone())
            .debug_selector(move || selector.clone())
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .h(px(26.0))
            .px(px(8.0))
            .rounded(px(CONTROL_RADIUS))
            .cursor_pointer()
            .role(Role::ListBoxOption)
            .aria_selected(selected)
            .text_size(px(12.0))
            .line_height(px(16.0))
            .text_color(hsla(colors.popover_foreground, 1.0))
            .when(selected, |this| this.bg(hsla(colors.accent, 1.0)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.select_primary(&tab_id, cx);
            }))
            .child(
                div()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(title),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(10.0))
                    .line_height(px(14.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(if tab.is_ssh { "SSH".to_owned() } else { local }),
            )
    }

    /// Chooses one primary input and closes the chooser.
    fn select_primary(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        if self.store.is_live_running() || self.store.is_preparing() {
            return;
        }
        self.primary_open = false;
        self.store.set_primary_input(tab_id);
        cx.notify();
    }
}
