//! The centered broadcast modal.
//!
//! The panel is a modal centered over a full-window scrim that closes it on an
//! outside click. Its size follows the WebView's 70vw/70vh rule, minimum sizes,
//! small-window breakpoint and padding. It lists every
//! terminal with its last write, picks the targets and the live primary input,
//! and hands the bottom of the card to the mode's controls in
//! [`super::controls`]. The target list takes the remaining height and scrolls.
//! Its confirmations are drawn by [`super`], above the whole window, so they
//! are never clipped by the card.
//!
//! The header, action bar, primary-input chooser and target list live in their
//! own child modules so each piece of the WebView layout stays small enough to
//! read beside its stylesheet rules.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, BoxShadow, Context, MouseButton, Window, div, px};
use tterm_ui::components::dialog::presentation::OVERLAY_OPACITY;
use tterm_ui::tokens::gpui::hsla;

use super::BroadcastManagerView;
use super::layout::{
    PANEL_BORDER_WIDTH, PANEL_RADIUS, PANEL_SHADOW_ALPHA, PANEL_SHADOW_BLUR, PANEL_SHADOW_Y,
    PanelLayout, panel_layout,
};
use super::store::BroadcastMode;

mod header;
mod primary;
mod targets;

/// The centered modal panel.
pub const BROADCAST_PANEL_ID: &str = "broadcast-panel";
/// The full-window layer the panel and its backdrop live in.
pub const BROADCAST_OVERLAY_ID: &str = "broadcast-overlay";
/// The dimmed backdrop a click outside the panel closes it through.
pub const BROADCAST_BACKDROP_ID: &str = "broadcast-backdrop";
/// The panel's header row.
pub const BROADCAST_HEADER_ID: &str = "broadcast-header";
/// The panel's title inside the header.
pub const BROADCAST_HEADER_TITLE_ID: &str = "broadcast-header-title";
/// The selected target count beside the title.
pub const BROADCAST_HEADER_COUNT_ID: &str = "broadcast-header-count";
/// The LIVE label in the header while a broadcast runs.
pub const BROADCAST_LIVE_LABEL_ID: &str = "broadcast-live-label";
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
/// The highlighted live primary-input section.
pub const BROADCAST_PRIMARY_INPUT_ID: &str = "broadcast-primary-input";
/// The scrolling target list.
pub const BROADCAST_TARGET_LIST_ID: &str = "broadcast-target-list";
/// The empty-state message inside the target list.
pub const BROADCAST_EMPTY_ID: &str = "broadcast-empty";
/// One target row's id prefix, followed by the tab id.
pub const BROADCAST_TARGET_PREFIX: &str = "broadcast-target-";
/// The button that expands the primary-input chooser.
pub const BROADCAST_PRIMARY_SELECT_ID: &str = "broadcast-primary-select";
/// The scrolling list of primary-input choices while it is expanded.
pub const BROADCAST_PRIMARY_OPTIONS_ID: &str = "broadcast-primary-options";
/// One primary-input option's id prefix, followed by the tab id.
pub const BROADCAST_PRIMARY_OPTION_PREFIX: &str = "broadcast-primary-option-";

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
        let viewport = window.viewport_size();
        let layout = panel_layout(f32::from(viewport.width), f32::from(viewport.height));
        let mut overlay = div()
            .id(BROADCAST_OVERLAY_ID)
            .debug_selector(|| BROADCAST_OVERLAY_ID.to_string())
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center();
        if self.open {
            let colors = self.theme.colors;
            let backdrop = div()
                .id(BROADCAST_BACKDROP_ID)
                .debug_selector(|| BROADCAST_BACKDROP_ID.to_string())
                .absolute()
                .inset_0()
                .occlude()
                .bg(hsla(colors.background, 1.0).opacity(OVERLAY_OPACITY))
                .on_click(cx.listener(|this, _, window, cx| this.close_panel(window, cx)));
            overlay = overlay
                .child(backdrop)
                .child(self.panel_card(layout, window, cx));
        }
        if let Some(dialog) = self.dialog_element(cx) {
            overlay = overlay.child(dialog);
        }
        Some(overlay.into_any_element())
    }

    /// The panel card: header, modes, targets and the mode's own controls.
    fn panel_card(
        &mut self,
        layout: PanelLayout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.theme.colors;
        let live = self.store.mode() == BroadcastMode::Live;
        let shadow = BoxShadow::new(
            px(0.0),
            px(PANEL_SHADOW_Y),
            gpui_kit::black().opacity(PANEL_SHADOW_ALPHA),
        )
        .blur_radius(px(PANEL_SHADOW_BLUR));
        let mut card = div()
            .id(BROADCAST_PANEL_ID)
            .debug_selector(|| BROADCAST_PANEL_ID.to_string())
            .flex_none()
            .flex()
            .flex_col()
            .w(px(layout.width))
            .h(px(layout.height))
            .min_w(px(0.0))
            .min_h(px(0.0))
            .p(px(layout.padding))
            .rounded(px(PANEL_RADIUS))
            .border(px(PANEL_BORDER_WIDTH))
            .border_color(hsla(colors.border, 1.0))
            .bg(hsla(colors.popover, 1.0))
            .text_color(hsla(colors.foreground, 1.0))
            .shadow(vec![shadow])
            .overflow_hidden()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(self.panel_header(cx))
            .child(self.mode_tabs(cx))
            .child(self.target_actions(cx));
        if live {
            card = card.child(self.primary_input_picker(layout, cx));
        }
        card = card.child(self.target_list(cx));
        if live {
            card = card.child(self.live_controls(cx));
        } else {
            card = card.child(self.command_editor(window, cx));
        }
        card.into_any_element()
    }
}
