//! The floating broadcast panel.
//!
//! The panel is a card anchored directly below the title bar's broadcast
//! trigger, above a full-window backdrop that closes it on an outside click.
//! It lists every
//! terminal with its last write, picks the targets and the live primary input,
//! and hands the bottom of the card to the mode's controls in
//! [`super::controls`]. Its confirmations are drawn by [`super`], above the
//! whole window, so they are never clipped by the card.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Bounds, Context, Div, FontWeight, MouseButton, Pixels, Role, Stateful, Window, div,
    px,
};
use tterm_core::core::batch_write::PtyWriteStatus;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_ui::components::card::card;
use tterm_ui::components::icons::{CHECK, CHEVRON_DOWN, KEYBOARD, REFRESH_CW, X, icon};
use tterm_ui::tokens::gpui::hsla;

use super::BroadcastManagerView;
use super::store::{BroadcastConnectionState, BroadcastMode, BroadcastTabInfo};

/// The floating panel.
pub const BROADCAST_PANEL_ID: &str = "broadcast-panel";
/// The full-window layer the panel and its backdrop live in.
pub const BROADCAST_OVERLAY_ID: &str = "broadcast-overlay";
/// The transparent backdrop a click outside the panel closes it through.
pub const BROADCAST_BACKDROP_ID: &str = "broadcast-backdrop";
/// The panel's close button.
pub const BROADCAST_CLOSE_ID: &str = "broadcast-close";
/// The command mode tab.
pub const BROADCAST_MODE_COMMAND_ID: &str = "broadcast-mode-command";
/// The live mode tab.
pub const BROADCAST_MODE_LIVE_ID: &str = "broadcast-mode-live";
/// The Select visible action.
pub const BROADCAST_SELECT_VISIBLE_ID: &str = "broadcast-select-visible";
/// The Select all action.
pub const BROADCAST_SELECT_ALL_ID: &str = "broadcast-select-all";
/// The Clear action.
pub const BROADCAST_CLEAR_ID: &str = "broadcast-clear";
/// The Reconnect action.
pub const BROADCAST_RECONNECT_ID: &str = "broadcast-reconnect";
/// The scrolling target list.
pub const BROADCAST_TARGET_LIST_ID: &str = "broadcast-target-list";
/// One target row's id prefix, followed by the tab id.
pub const BROADCAST_TARGET_PREFIX: &str = "broadcast-target-";
/// The button that expands the primary-input chooser.
pub const BROADCAST_PRIMARY_SELECT_ID: &str = "broadcast-primary-select";
/// One primary-input option's id prefix, followed by the tab id.
pub const BROADCAST_PRIMARY_OPTION_PREFIX: &str = "broadcast-primary-option-";

/// The widest the panel may be, matching the WebView's `PANEL_WIDTH`.
const PANEL_WIDTH: f32 = 420.0;
/// The panel's tallest size, matching the WebView's `max-h-[440px]`.
const PANEL_MAX_HEIGHT: f32 = 520.0;
/// The room the scrolling target list gets under the controls.
const LIST_MAX_HEIGHT: f32 = 200.0;
/// The gap between the panel and the window edge.
const PANEL_MARGIN: f32 = 12.0;
/// The gap between the trigger and the panel, matching the WebView's `mt-2`.
const PANEL_GAP: f32 = 8.0;
/// Where the panel starts below the top of the window until the trigger is measured.
const PANEL_TOP: f32 = 48.0;

/// Places the panel directly below the trigger, clamping it to the window margins
/// as the WebView's `updatePanelPosition` does.
pub(super) fn panel_origin(
    trigger: Bounds<Pixels>,
    viewport_width: f32,
    panel_width: f32,
) -> (f32, f32) {
    let max_left = (viewport_width - PANEL_MARGIN - panel_width).max(PANEL_MARGIN);
    let left = f32::from(trigger.left()).clamp(PANEL_MARGIN, max_left);
    let top = f32::from(trigger.bottom()) + PANEL_GAP;
    (left, top)
}

impl BroadcastManagerView {
    /// The full-window overlay with the open panel and its confirmation.
    ///
    /// A confirmation can outlive the panel, because a command composer can
    /// ask for a multiline send while the panel is closed, so the dialog is
    /// drawn whenever it is open even if the card is not.
    pub(super) fn overlay_element(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.open && self.confirm.is_none() {
            return None;
        }
        let viewport_width = f32::from(window.viewport_size().width);
        let panel_width = PANEL_WIDTH.min((viewport_width - PANEL_MARGIN * 2.0).max(280.0));
        let (left, top) = self.trigger_bounds.get().map_or_else(
            || (viewport_width - PANEL_MARGIN - panel_width, PANEL_TOP),
            |trigger| panel_origin(trigger, viewport_width, panel_width),
        );
        let mut overlay = div()
            .id(BROADCAST_OVERLAY_ID)
            .debug_selector(|| BROADCAST_OVERLAY_ID.to_string())
            .absolute()
            .inset_0()
            .occlude();
        if self.open {
            let backdrop = div()
                .id(BROADCAST_BACKDROP_ID)
                .debug_selector(|| BROADCAST_BACKDROP_ID.to_string())
                .absolute()
                .inset_0()
                .occlude()
                .on_click(cx.listener(|this, _, window, cx| this.close_panel(window, cx)));
            let anchor = div()
                .absolute()
                .top(px(top))
                .left(px(left))
                .w(px(panel_width))
                .child(self.panel_card(window, cx));
            overlay = overlay.child(backdrop).child(anchor);
        }
        if let Some(dialog) = self.dialog_element(cx) {
            overlay = overlay.child(dialog);
        }
        Some(overlay.into_any_element())
    }

    /// The panel card: header, modes, targets and the mode's own controls.
    fn panel_card(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let live = self.store.mode() == BroadcastMode::Live;
        let mut card = card(self.theme)
            .id(BROADCAST_PANEL_ID)
            .debug_selector(|| BROADCAST_PANEL_ID.to_string())
            .flex()
            .flex_col()
            .w_full()
            .max_h(px(PANEL_MAX_HEIGHT))
            .overflow_hidden()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(self.panel_header(cx))
            .child(self.mode_tabs(cx))
            .child(self.target_actions(cx));
        if live {
            card = card.child(self.primary_input_picker(cx));
        }
        card = card.child(self.target_list(cx));
        if live {
            card = card.child(self.live_controls(cx));
        } else {
            card = card.child(self.command_editor(window, cx));
        }
        card.into_any_element()
    }

    /// The title, the selected count, the LIVE badge and the close button.
    fn panel_header(&self, cx: &Context<Self>) -> Div {
        let colors = self.theme.colors;
        let title = self.text(cx, keys::broadcast::TITLE);
        let count = self.store.selected_count();
        let subtitle = self.text_count(cx, keys::broadcast::SELECTED, count);
        let close_label = self.text(cx, keys::broadcast::CLOSE);
        let mut badges = div().flex().items_center().gap(px(6.0));
        if self.store.is_live_running() {
            badges = badges.child(
                div()
                    .flex()
                    .items_center()
                    .h(px(16.0))
                    .px(px(6.0))
                    .rounded(px(4.0))
                    .bg(hsla(colors.destructive, 1.0))
                    .text_color(hsla(colors.destructive_foreground, 1.0))
                    .text_size(px(10.0))
                    .font_weight(FontWeight(700.0))
                    .child(self.text(cx, keys::broadcast::LIVE_BADGE)),
            );
        }
        badges = badges.child(
            div()
                .id(BROADCAST_CLOSE_ID)
                .debug_selector(|| BROADCAST_CLOSE_ID.to_string())
                .flex()
                .items_center()
                .justify_center()
                .size(px(24.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .role(Role::Button)
                .aria_label(close_label)
                .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
                .on_click(cx.listener(|this, _, window, cx| this.close_panel(window, cx)))
                .child(icon(X, hsla(colors.foreground, 1.0), 12.0)),
        );
        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .px(px(16.0))
            .pt(px(14.0))
            .pb(px(10.0))
            .border_b(px(1.0))
            .border_color(hsla(colors.border, 0.8))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight(600.0))
                            .text_color(hsla(colors.foreground, 1.0))
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(hsla(colors.muted_foreground, 1.0))
                            .child(subtitle),
                    ),
            )
            .child(badges)
    }

    /// The command and live mode tabs, which a running broadcast holds.
    fn mode_tabs(&self, cx: &Context<Self>) -> Div {
        let disabled = self.store.is_live_running() || self.store.is_preparing();
        div()
            .flex_none()
            .flex()
            .gap(px(4.0))
            .px(px(16.0))
            .pt(px(10.0))
            .child(self.mode_tab(
                BROADCAST_MODE_COMMAND_ID,
                keys::broadcast::COMMAND_MODE,
                BroadcastMode::Command,
                disabled,
                cx,
            ))
            .child(self.mode_tab(
                BROADCAST_MODE_LIVE_ID,
                keys::broadcast::LIVE_MODE,
                BroadcastMode::Live,
                disabled,
                cx,
            ))
    }

    /// One mode tab, filled while it is the current mode.
    fn mode_tab(
        &self,
        id: &'static str,
        key: TranslationKey,
        mode: BroadcastMode,
        disabled: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let label = self.text(cx, key);
        let active = self.store.mode() == mode;
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .flex()
            .items_center()
            .justify_center()
            .h(px(26.0))
            .px(px(10.0))
            .rounded(px(6.0))
            .cursor_pointer()
            .role(Role::Tab)
            .aria_label(label.clone())
            .aria_selected(active)
            .text_size(px(12.0))
            .opacity(if disabled { 0.5 } else { 1.0 })
            .text_color(hsla(
                if active {
                    colors.primary_foreground
                } else {
                    colors.foreground
                },
                1.0,
            ))
            .bg(hsla(
                if active { colors.primary } else { colors.muted },
                if active { 1.0 } else { 0.6 },
            ))
            .when(!disabled, |this| {
                this.on_click(cx.listener(move |this, _, _, cx| {
                    if this.store.set_mode(mode) {
                        this.primary_open = false;
                        cx.notify();
                    }
                }))
            })
            .child(label)
    }

    /// Select visible, Select all, Clear and Reconnect.
    fn target_actions(&self, cx: &Context<Self>) -> Div {
        let preparing = self.store.is_preparing();
        let tab_count = self.store.tabs().len();
        let selected = self.store.selected_tab_ids().len();
        let (reconnect_key, reconnect_count) = if selected == 0 {
            (keys::broadcast::RECONNECT_ALL, tab_count)
        } else {
            (keys::broadcast::RECONNECT_SELECTED, selected)
        };
        let reconnect = self.text_count(cx, reconnect_key, reconnect_count);
        let reconnect_disabled = preparing || tab_count == 0;
        div()
            .flex_none()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(4.0))
            .px(px(16.0))
            .py(px(8.0))
            .child(self.action_button(
                BROADCAST_SELECT_VISIBLE_ID,
                keys::broadcast::SELECT_VISIBLE,
                preparing,
                cx,
            ))
            .child(self.action_button(
                BROADCAST_SELECT_ALL_ID,
                keys::broadcast::SELECT_ALL,
                preparing,
                cx,
            ))
            .child(self.action_button(BROADCAST_CLEAR_ID, keys::broadcast::CLEAR, preparing, cx))
            .child(
                self.button_shell(
                    BROADCAST_RECONNECT_ID,
                    reconnect,
                    Some(REFRESH_CW),
                    reconnect_disabled,
                )
                .gap(px(4.0))
                .when(!reconnect_disabled, |this| {
                    this.on_click(cx.listener(|this, _, window, cx| {
                        this.request_reconnect(window, cx);
                    }))
                }),
            )
    }

    /// One target action: a label-only button that runs one store change.
    fn action_button(
        &self,
        id: &'static str,
        key: TranslationKey,
        disabled: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let label = self.text(cx, key);
        let button = self.button_shell(id, label.clone(), None, disabled);
        if disabled {
            return button;
        }
        match id {
            BROADCAST_SELECT_VISIBLE_ID => button.on_click(cx.listener(|this, _, _, cx| {
                this.store.select_visible();
                cx.notify();
            })),
            BROADCAST_SELECT_ALL_ID => button.on_click(cx.listener(|this, _, _, cx| {
                this.store.select_all();
                cx.notify();
            })),
            _ => button.on_click(cx.listener(|this, _, _, cx| {
                this.store.clear();
                this.publish_live_state(cx);
                cx.notify();
            })),
        }
    }

    /// The shared shell of one small panel action, with an optional leading
    /// icon drawn before its label.
    fn button_shell(
        &self,
        id: &'static str,
        label: String,
        leading: Option<&'static [u8]>,
        disabled: bool,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let mut shell = div()
            .id(id)
            .debug_selector(move || id.to_string())
            .flex()
            .items_center()
            .justify_center()
            .h(px(24.0))
            .px(px(8.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label.clone())
            .text_size(px(11.0))
            .text_color(hsla(
                if disabled {
                    colors.muted_foreground
                } else {
                    colors.foreground
                },
                1.0,
            ))
            .opacity(if disabled { 0.5 } else { 1.0 })
            .hover(move |style| style.bg(hsla(colors.muted, 1.0)));
        if let Some(leading) = leading {
            shell = shell.child(icon(leading, hsla(colors.muted_foreground, 1.0), 12.0));
        }
        shell.child(label)
    }

    /// The primary-input chooser of live mode.
    fn primary_input_picker(&self, cx: &Context<Self>) -> Div {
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
        let disabled = self.store.is_live_running() || self.store.is_preparing();
        // The heading keeps the description, so the combobox shows only the
        // selected connection's title and the two never overlap.
        let heading = div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .items_start()
            .gap(px(9.0))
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
                            .font_weight(FontWeight(600.0))
                            .child(self.text(cx, keys::broadcast::PRIMARY_INPUT)),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .line_height(px(15.0))
                            .text_color(hsla(colors.muted_foreground, 1.0))
                            .child(self.text(cx, keys::broadcast::PRIMARY_INPUT_DESCRIPTION)),
                    ),
            );
        let mut picker = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .px(px(16.0))
            .pb(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(heading)
                    .child(
                        div()
                            .id(BROADCAST_PRIMARY_SELECT_ID)
                            .debug_selector(|| BROADCAST_PRIMARY_SELECT_ID.to_string())
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .w(px(180.0))
                            .h(px(28.0))
                            .px(px(8.0))
                            .rounded(px(6.0))
                            .border(px(1.0))
                            .border_color(hsla(colors.input, 1.0))
                            .bg(hsla(colors.background, 1.0))
                            .text_size(px(12.0))
                            .text_color(hsla(colors.foreground, 1.0))
                            .role(Role::ComboBox)
                            .aria_expanded(self.primary_open)
                            .aria_label(primary_title.clone())
                            .opacity(if disabled { 0.5 } else { 1.0 })
                            .when(!disabled, |this| {
                                this.cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.primary_open = !this.primary_open;
                                        cx.notify();
                                    }))
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(primary_title),
                            )
                            .child(icon(CHEVRON_DOWN, hsla(colors.muted_foreground, 1.0), 12.0)),
                    ),
            );
        if self.primary_open && !disabled {
            let mut options = div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .p(px(4.0))
                .rounded(px(6.0))
                .border(px(1.0))
                .border_color(hsla(colors.border, 1.0))
                .bg(hsla(colors.popover, 1.0));
            for tab in self.store.tabs() {
                let selected = primary.as_deref() == Some(tab.tab_id.as_str());
                options = options.child(self.primary_option(tab, selected, cx));
            }
            picker = picker.child(options);
        }
        picker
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
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .h(px(26.0))
            .px(px(8.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .role(Role::ListBoxOption)
            .aria_selected(selected)
            .text_size(px(12.0))
            .text_color(hsla(colors.popover_foreground, 1.0))
            .when(selected, |this| this.bg(hsla(colors.accent, 1.0)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.select_primary(&tab_id, cx);
            }))
            .child(div().child(title))
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(if tab.is_ssh { "SSH".to_owned() } else { local }),
            )
    }

    /// Chooses one primary input and closes the chooser.
    fn select_primary(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        self.primary_open = false;
        self.store.set_primary_input(tab_id);
        cx.notify();
    }

    /// Every listed tab with its last write.
    fn target_list(&self, cx: &Context<Self>) -> Stateful<Div> {
        let mut list = div()
            .id(BROADCAST_TARGET_LIST_ID)
            .debug_selector(|| BROADCAST_TARGET_LIST_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(2.0))
            .px(px(12.0))
            .py(px(4.0))
            .max_h(px(LIST_MAX_HEIGHT))
            .overflow_y_scroll()
            .role(Role::ListBox);
        if self.store.tabs().is_empty() {
            return list.child(
                div()
                    .px(px(4.0))
                    .py(px(12.0))
                    .text_size(px(12.0))
                    .text_color(hsla(self.theme.colors.muted_foreground, 1.0))
                    .child(self.text(cx, keys::broadcast::NO_TERMINALS)),
            );
        }
        for tab in self.store.tabs() {
            list = list.child(self.target_row(tab, cx));
        }
        list
    }

    /// One target row: its checkbox, title, kind and last write.
    fn target_row(&self, tab: &BroadcastTabInfo, cx: &Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let primary = self.store.mode() == BroadcastMode::Live
            && self.store.effective_primary_input_tab_id() == Some(tab.tab_id.as_str());
        let selected = self.store.selected_tab_ids().contains(&tab.tab_id);
        let kind = self.kind_badge(primary, cx);
        let (status, writable) = self.status_label(tab, cx);
        let local = self.text(cx, keys::broadcast::LOCAL);
        let kind_label = if tab.is_ssh { "SSH".to_owned() } else { local };
        let selector = format!("{BROADCAST_TARGET_PREFIX}{}", tab.tab_id);
        let tab_id = tab.tab_id.clone();
        let checkbox_color = if selected {
            colors.primary
        } else {
            colors.border
        };
        let mut checkbox = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(14.0))
            .rounded(px(3.0))
            .border(px(1.0))
            .border_color(hsla(checkbox_color, 1.0))
            .when(selected, |this| this.bg(hsla(colors.primary, 1.0)));
        if selected {
            checkbox = checkbox.child(icon(CHECK, hsla(colors.primary_foreground, 1.0), 10.0));
        }
        let mut row = div()
            .id(selector.clone())
            .debug_selector(move || selector.clone())
            .flex()
            .items_center()
            .gap(px(8.0))
            .h(px(28.0))
            .px(px(4.0))
            .rounded(px(4.0))
            .role(Role::ListItem)
            .aria_selected(selected)
            .when(primary, |this| this.bg(hsla(colors.primary, 0.06)))
            .when(!primary, |this| {
                this.cursor_pointer()
                    .hover(move |style| style.bg(hsla(colors.accent, 0.7)))
            })
            .child(checkbox)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(12.0))
                    .text_color(hsla(colors.foreground, 1.0))
                    .child(tab.title.clone()),
            );
        if primary {
            row = row.child(kind);
        } else {
            row = row.child(
                div()
                    .flex_none()
                    .text_size(px(10.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(kind_label),
            );
        }
        row = row.child(
            div()
                .flex_none()
                .text_size(px(10.0))
                .text_color(hsla(
                    if writable {
                        colors.success
                    } else {
                        colors.muted_foreground
                    },
                    1.0,
                ))
                .child(status),
        );
        if primary {
            return row;
        }
        row.on_click(cx.listener(move |this, _, _, cx| {
            this.store.toggle_target(&tab_id);
            cx.notify();
        }))
    }

    /// The `Primary input` badge of the live source, or nothing.
    fn kind_badge(&self, primary: bool, cx: &Context<Self>) -> Div {
        if !primary {
            return div();
        }
        let colors = self.theme.colors;
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.0))
            .h(px(16.0))
            .px(px(5.0))
            .rounded(px(3.0))
            .bg(hsla(colors.secondary, 1.0))
            .text_color(hsla(colors.secondary_foreground, 1.0))
            .text_size(px(10.0))
            .child(icon(KEYBOARD, hsla(colors.secondary_foreground, 1.0), 10.0))
            .child(self.text(cx, keys::broadcast::PRIMARY_INPUT))
    }

    /// What the last write or the connection says about one target.
    fn status_label(&self, tab: &BroadcastTabInfo, cx: &Context<Self>) -> (String, bool) {
        if let Some(result) = self.store.latest_result(&tab.tab_id) {
            return (
                self.text(cx, keys::broadcast::write_status_key(result.status.clone())),
                result.status == PtyWriteStatus::Written,
            );
        }
        match tab.connection_state {
            BroadcastConnectionState::Connected => {
                (self.text(cx, keys::broadcast::CONNECTED), true)
            }
            BroadcastConnectionState::Connecting => {
                (self.text(cx, keys::broadcast::CONNECTING), false)
            }
            BroadcastConnectionState::Reconnecting => {
                (self.text(cx, keys::broadcast::STATUS_RECONNECTING), false)
            }
            BroadcastConnectionState::Disconnected => {
                (self.text(cx, keys::broadcast::UNAVAILABLE), false)
            }
        }
    }
}
