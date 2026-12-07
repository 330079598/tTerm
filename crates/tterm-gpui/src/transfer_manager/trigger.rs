//! The title-bar button that opens the transfer panel.
//!
//! The button shows the direction of what is moving, the active count and how
//! far active byte transfers have got when their size is known. Once nothing
//! is active it counts failures in the destructive badge, or every finished
//! transfer in the secondary badge.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, FontWeight, Role, StatefulInteractiveElement, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationRequest;
use tterm_core::sftp::view::transfer::{TransferKind, TransferSummary};
use tterm_ui::components::badge::{BadgeVariant, badge};
use tterm_ui::components::icons::{
    ARROW_DOWN_TO_LINE, ARROW_DOWN_UP, ARROW_UP_FROM_LINE, CHEVRON_DOWN, CHEVRON_UP, FILE_ARCHIVE,
    PACKAGE_OPEN, TRASH_2, icon,
};
use tterm_ui::components::spinner::{WorkingStyle, spinner};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::TransferManagerView;
use super::percent_argument;
use super::progress_percent;

/// The title-bar transfer button.
pub const TRANSFER_TRIGGER_ID: &str = "transfer-manager-trigger";
/// The badge inside the trigger.
pub const TRANSFER_TRIGGER_BADGE_ID: &str = "transfer-manager-trigger-badge";
/// The percentage the trigger shows while a byte transfer is running.
pub const TRANSFER_TRIGGER_PERCENT_ID: &str = "transfer-manager-trigger-percent";

impl TransferManagerView {
    /// The title-bar button, or `None` while the window has no transfers.
    pub fn trigger_element(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.store.visible_top_level().is_empty() {
            return None;
        }
        let summary: TransferSummary = self.store.summary();
        let active = summary.active_count > 0;
        let percent = progress_percent(summary.progress);
        let total = self.store.visible_top_level().len();
        let label = self.trigger_label(cx, summary, active, percent, total);
        let (badge_count, badge_variant) = if active {
            (summary.active_count, BadgeVariant::Default)
        } else if summary.failed_count > 0 {
            (summary.failed_count, BadgeVariant::Destructive)
        } else {
            (total, BadgeVariant::Secondary)
        };
        let colors = self.theme.colors;
        let tint = if active {
            colors.primary
        } else {
            colors.foreground
        };
        // An indeterminate transfer still needs to look alive, so its
        // direction icon becomes the turning ring the reference draws.
        let glyph = if active && percent.is_none() {
            spinner(
                "transfer-trigger-spinner",
                WorkingStyle::Ring,
                16.0,
                hsla(colors.primary, 1.0),
            )
        } else {
            icon(kind_icon(summary.kind), hsla(tint, 1.0), 16.0).into_any_element()
        };
        let tooltip = label.clone();
        let mut trigger = div()
            .id(TRANSFER_TRIGGER_ID)
            .debug_selector(|| TRANSFER_TRIGGER_ID.to_string())
            .flex()
            .items_center()
            .gap(px(6.0))
            .h(px(32.0))
            .px(px(8.0))
            .rounded(px(6.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label)
            .aria_expanded(self.open)
            .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .on_click(cx.listener(|this, _, window, cx| this.toggle(window, cx)))
            .child(glyph);
        if active && let Some(percent) = percent {
            trigger = trigger.child(
                div()
                    .debug_selector(|| TRANSFER_TRIGGER_PERCENT_ID.to_string())
                    .text_size(px(10.0))
                    .font_weight(FontWeight(600.0))
                    .text_color(hsla(colors.primary, 1.0))
                    .child(format!("{percent:.0}%")),
            );
        }
        trigger = trigger.child(
            badge(
                badge_count.to_string(),
                badge_variant,
                self.theme,
                UiTypography::default(),
            )
            .debug_selector(|| TRANSFER_TRIGGER_BADGE_ID.to_string())
            .h(px(20.0))
            .min_w(px(20.0))
            .px(px(6.0)),
        );
        trigger = trigger.child(icon(
            if self.open { CHEVRON_UP } else { CHEVRON_DOWN },
            hsla(colors.muted_foreground, 1.0),
            12.0,
        ));
        Some(trigger.into_any_element())
    }

    /// The trigger's localized tooltip and accessible name.
    fn trigger_label(
        &self,
        cx: &Context<Self>,
        summary: TransferSummary,
        active: bool,
        percent: Option<f64>,
        total: usize,
    ) -> String {
        if active {
            if let Some(percent) = percent {
                let arguments = [percent_argument(percent)];
                let request = TranslationRequest::new(keys::transfer::TRIGGER_ACTIVE_WITH_PROGRESS)
                    .count(summary.active_count as f64)
                    .arguments(&arguments);
                return self.text_with(cx, request);
            }
            return self.text_count(cx, keys::transfer::TRIGGER_ACTIVE, summary.active_count);
        }
        if summary.failed_count > 0 {
            return self.text_count(cx, keys::transfer::TRIGGER_FAILED, summary.failed_count);
        }
        self.text_count(cx, keys::transfer::TRIGGER_IDLE, total)
    }
}

/// The icon for the direction the summary's transfers share.
fn kind_icon(kind: TransferKind) -> &'static [u8] {
    match kind {
        TransferKind::Upload => ARROW_UP_FROM_LINE,
        TransferKind::Download => ARROW_DOWN_TO_LINE,
        TransferKind::Delete => TRASH_2,
        TransferKind::Compress => FILE_ARCHIVE,
        TransferKind::Extract => PACKAGE_OPEN,
        TransferKind::Mixed => ARROW_DOWN_UP,
    }
}
