//! The floating transfer panel and its full-window backdrop.
//!
//! The panel is a card anchored directly below the title bar's transfer trigger.
//! It lists the active rows first and the finished ones below, and draws the
//! batch files of every expanded folder straight from the store's flattened rows.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Bounds, Context, Div, FontWeight, MouseButton, Pixels, Role, Stateful,
    StatefulInteractiveElement, Window, div, px,
};
use tterm_core::i18n::keys;
use tterm_core::sftp::view::transfer::TransferDirectionPreference;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::card::card;
use tterm_ui::components::icons::{
    ARROW_DOWN_TO_LINE, ARROW_DOWN_UP, ARROW_UP_FROM_LINE, PAUSE, PLAY, X,
};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::tokens::gpui::hsla;

use super::TransferManagerView;
use super::store::{PanelRow, PanelSection};

/// The floating panel.
pub const TRANSFER_PANEL_ID: &str = "transfer-manager-panel";
/// The scrolling list inside the panel.
pub const TRANSFER_LIST_ID: &str = "transfer-manager-list";
/// The button that cycles queue direction preference.
pub const TRANSFER_PREFERENCE_ID: &str = "transfer-manager-preference";
/// The button that pauses all active SFTP transfers.
pub const TRANSFER_PAUSE_ALL_ID: &str = "transfer-manager-pause-all";
/// The button that resumes all paused SFTP transfers.
pub const TRANSFER_RESUME_ALL_ID: &str = "transfer-manager-resume-all";
/// The button that drops every finished transfer.
pub const TRANSFER_CLEAR_COMPLETED_ID: &str = "transfer-manager-clear-completed";
/// The panel's close button.
pub const TRANSFER_CLOSE_ID: &str = "transfer-manager-close";
/// The transparent backdrop a click outside the panel closes it through.
pub const TRANSFER_BACKDROP_ID: &str = "transfer-manager-backdrop";

/// The widest the panel may be, matching the WebView's `PANEL_WIDTH`.
const PANEL_WIDTH: f32 = 420.0;
/// The panel's tallest size, matching the WebView's `max-h-[440px]`.
const PANEL_MAX_HEIGHT: f32 = 440.0;
/// The room the scrolling list gets under the header.
const LIST_MAX_HEIGHT: f32 = 388.0;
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

impl TransferManagerView {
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
        let viewport_width = f32::from(window.viewport_size().width);
        let panel_width = PANEL_WIDTH.min((viewport_width - PANEL_MARGIN * 2.0).max(280.0));
        let (left, top) = self.trigger_bounds.get().map_or(
            (viewport_width - PANEL_MARGIN - panel_width, PANEL_TOP),
            |trigger| panel_origin(trigger, viewport_width, panel_width),
        );
        // While an external drag (such as dropping another file onto the SFTP
        // drawer below) is active, let the transparent backdrop pass drop
        // events through instead of occluding the drawer underneath.
        let dragging = cx.has_active_drag();
        let mut backdrop = div()
            .id(TRANSFER_BACKDROP_ID)
            .debug_selector(|| TRANSFER_BACKDROP_ID.to_string())
            .absolute()
            .inset_0()
            .on_click(cx.listener(|this, _, window, cx| {
                this.close(window, cx);
            }));
        if !dragging {
            backdrop = backdrop.occlude();
        }
        let anchor = div()
            .absolute()
            .top(px(top))
            .left(px(left))
            .w(px(panel_width))
            .child(self.panel_card(cx));
        Some(
            div()
                .absolute()
                .inset_0()
                .child(backdrop)
                .child(anchor)
                .into_any_element(),
        )
    }

    /// The panel card: its header and the scrolling transfer list.
    fn panel_card(&self, cx: &mut Context<Self>) -> AnyElement {
        card(self.theme)
            .id(TRANSFER_PANEL_ID)
            .debug_selector(|| TRANSFER_PANEL_ID.to_string())
            .flex()
            .flex_col()
            .w_full()
            .max_h(px(PANEL_MAX_HEIGHT))
            .overflow_hidden()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(self.panel_header(cx))
            .child(self.panel_list(cx))
            .into_any_element()
    }

    /// The title, queue controls, Clear Completed and Close controls.
    fn panel_header(&self, cx: &mut Context<Self>) -> Div {
        let colors = self.theme.colors;
        let title = self.text(cx, keys::transfer::TITLE);
        let close_label = self.text(cx, keys::COMMON_CLOSE);
        let mut actions = div().flex().items_center().gap(px(4.0));
        if self.store.has_pausable() || self.store.has_paused() {
            actions = actions.child(self.direction_preference_button(cx));
        }
        if self.store.has_pausable() {
            actions = actions.child(self.pause_all_button(cx));
        }
        if self.store.has_paused() {
            actions = actions.child(self.resume_all_button(cx));
        }
        if self.store.has_completed() {
            actions = actions.child(self.clear_completed_button(cx));
        }
        actions = actions.child(
            div()
                .id(TRANSFER_CLOSE_ID)
                .debug_selector(|| TRANSFER_CLOSE_ID.to_string())
                .flex()
                .items_center()
                .justify_center()
                .size(px(24.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .role(Role::Button)
                .aria_label(close_label.clone())
                .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
                .tooltip(move |window, cx| Tooltip::new(close_label.clone()).build(window, cx))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.close(window, cx);
                }))
                .action_icon(X, hsla(colors.foreground, 1.0), 12.0),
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
                    .text_size(px(14.0))
                    .font_weight(FontWeight(600.0))
                    .text_color(hsla(colors.foreground, 1.0))
                    .child(title),
            )
            .child(actions)
    }

    /// Cycles queue direction preference between balanced, upload-first, and download-first.
    fn direction_preference_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let (glyph, key) = match self.direction_preference {
            TransferDirectionPreference::Balanced => (ARROW_DOWN_UP, keys::transfer::PREF_BALANCED),
            TransferDirectionPreference::UploadFirst => {
                (ARROW_UP_FROM_LINE, keys::transfer::PREF_UPLOAD_FIRST)
            }
            TransferDirectionPreference::DownloadFirst => {
                (ARROW_DOWN_TO_LINE, keys::transfer::PREF_DOWNLOAD_FIRST)
            }
        };
        let label = self.text(cx, key);
        let tint = if self.direction_preference == TransferDirectionPreference::Balanced {
            colors.muted_foreground
        } else {
            colors.primary
        };
        div()
            .id(TRANSFER_PREFERENCE_ID)
            .debug_selector(|| TRANSFER_PREFERENCE_ID.to_string())
            .flex()
            .items_center()
            .justify_center()
            .size(px(24.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label.clone())
            .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
            .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
            .on_click(cx.listener(|this, _, _, cx| {
                this.cycle_direction_preference(cx);
            }))
            .action_icon(glyph, hsla(tint, 1.0), 12.0)
    }

    /// Pauses all active SFTP transfers.
    fn pause_all_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let label = self.text(cx, keys::transfer::PAUSE_ALL);
        div()
            .id(TRANSFER_PAUSE_ALL_ID)
            .debug_selector(|| TRANSFER_PAUSE_ALL_ID.to_string())
            .flex()
            .items_center()
            .justify_center()
            .size(px(24.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label.clone())
            .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
            .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
            .on_click(cx.listener(|this, _, _, cx| {
                this.pause_all_transfers(cx);
            }))
            .action_icon(PAUSE, hsla(colors.foreground, 1.0), 12.0)
    }

    /// Resumes all paused SFTP transfers.
    fn resume_all_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let label = self.text(cx, keys::transfer::RESUME_ALL);
        div()
            .id(TRANSFER_RESUME_ALL_ID)
            .debug_selector(|| TRANSFER_RESUME_ALL_ID.to_string())
            .flex()
            .items_center()
            .justify_center()
            .size(px(24.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label.clone())
            .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
            .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
            .on_click(cx.listener(|this, _, _, cx| {
                this.resume_all_transfers(cx);
            }))
            .action_icon(PLAY, hsla(colors.primary, 1.0), 12.0)
    }

    /// The small ghost button that drops the finished rows.
    fn clear_completed_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let label = self.text(cx, keys::transfer::CLEAR_COMPLETED);
        div()
            .id(TRANSFER_CLEAR_COMPLETED_ID)
            .debug_selector(|| TRANSFER_CLEAR_COMPLETED_ID.to_string())
            .flex()
            .items_center()
            .h(px(24.0))
            .px(px(8.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label.clone())
            .text_size(px(12.0))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
            .on_click(cx.listener(|this, _, window, cx| {
                this.clear_completed_transfers(window, cx);
            }))
            .child(label)
    }

    /// The list body: section titles, cards and expanded batch files.
    fn panel_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = div()
            .id(TRANSFER_LIST_ID)
            .debug_selector(|| TRANSFER_LIST_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(12.0))
            .max_h(px(LIST_MAX_HEIGHT));
        let rows = self.store.flattened_rows();
        if rows.is_empty() {
            let empty = self.text(cx, keys::transfer::NO_TRANSFERS);
            let colors = self.theme.colors;
            list = list.child(
                div()
                    .py(px(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(13.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(empty),
            );
            return ScrollContainer::with_tracked_vertical_scrollbar(
                "transfer-manager-list-scroll",
                &self.scroll_handle,
                list,
            );
        }
        for row in rows {
            match row {
                PanelRow::Section { section, count } => {
                    list = list.child(self.section_header(section, count, cx));
                }
                PanelRow::Task { id, nested } => {
                    list = list.child(self.task_card(&id, nested, cx));
                }
            }
        }
        ScrollContainer::with_tracked_vertical_scrollbar(
            "transfer-manager-list-scroll",
            &self.scroll_handle,
            list,
        )
    }

    /// One `Active (N)` or `History (N)` title.
    fn section_header(&self, section: PanelSection, count: usize, cx: &Context<Self>) -> Div {
        let colors = self.theme.colors;
        let label = match section {
            PanelSection::Active => self.text(cx, keys::transfer::ACTIVE),
            PanelSection::History => self.text(cx, keys::transfer::HISTORY),
        };
        div()
            .px(px(4.0))
            .text_size(px(12.0))
            .line_height(px(16.0))
            .font_weight(FontWeight(600.0))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .child(format!("{} ({count})", label.to_uppercase()))
    }
}
