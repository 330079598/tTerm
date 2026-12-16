//! The live mode's bottom hint and red start/stop action.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Stateful, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_ui::components::icons::{RADIO_TOWER, SQUARE};
use tterm_ui::tokens::gpui::hsla;

use super::super::{BroadcastConfirm, BroadcastManagerView};
use super::action::{ActionTone, panel_button};
use super::{BROADCAST_LIVE_MESSAGE_ID, BROADCAST_START_LIVE_ID, BROADCAST_STOP_LIVE_ID};

impl BroadcastManagerView {
    /// The idle description with Start, or the running source with Stop.
    pub(crate) fn live_controls(&self, cx: &Context<Self>) -> Div {
        let section = div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .pt(px(10.0));
        if self.store.is_live_running() {
            let source = self
                .store
                .source()
                .and_then(|source| self.store.tab(&source.tab_id))
                .map_or_else(|| "-".to_owned(), |tab| tab.title.clone());
            let arguments = [("name", ArgumentValue::Text(&source))];
            let request =
                TranslationRequest::new(keys::broadcast::LIVE_SOURCE).arguments(&arguments);
            let label = self.text_with(cx, request);
            let stop_label = self.text(cx, keys::broadcast::STOP_LIVE);
            let stop = panel_button(
                self.theme,
                BROADCAST_STOP_LIVE_ID,
                stop_label,
                SQUARE,
                13.0,
                ActionTone::Destructive,
                false,
            )
            .on_click(cx.listener(|this, _, _, cx| this.stop_live(cx)));
            return section.child(self.live_message(label)).child(stop);
        }
        let description = self.text(cx, keys::broadcast::LIVE_READY_DESCRIPTION);
        let preparing = self.store.is_preparing();
        let label = if preparing {
            self.text(cx, keys::broadcast::WAITING_FOR_CONNECTIONS)
        } else {
            self.text(cx, keys::broadcast::START_LIVE)
        };
        let disabled =
            !self.store.can_start_live() || self.store.live_target_count() == 0 || preparing;
        let start = panel_button(
            self.theme,
            BROADCAST_START_LIVE_ID,
            label,
            RADIO_TOWER,
            13.0,
            ActionTone::Destructive,
            disabled,
        );
        let start = if disabled {
            start
        } else {
            start.on_click(cx.listener(|this, _, _, cx| {
                this.confirm = Some(BroadcastConfirm::StartLive);
                cx.notify();
            }))
        };
        section.child(self.live_message(description)).child(start)
    }

    /// The bottom hint or source line, truncated before the action button.
    fn live_message(&self, label: String) -> Stateful<Div> {
        let colors = self.theme.colors;
        div()
            .id(BROADCAST_LIVE_MESSAGE_ID)
            .debug_selector(|| BROADCAST_LIVE_MESSAGE_ID.to_string())
            .flex_1()
            .min_w(px(0.0))
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(px(13.0))
            .line_height(px(18.0))
            .text_color(hsla(colors.foreground, 1.0))
            .child(label)
    }
}
