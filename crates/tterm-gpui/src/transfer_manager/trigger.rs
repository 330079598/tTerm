//! The title-bar button that opens the transfer panel.
//!
//! The button draws a ring around the direction of what is moving, filled to
//! the share active byte transfers have moved when their size is known and
//! turning while it is not. The badge counts active transfers, failures in the
//! destructive variant, or every finished transfer in the secondary badge.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, Bounds, Context, Hsla, PathBuilder, Pixels, Point,
    Role, StatefulInteractiveElement, Window, canvas, div, point, px,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationRequest;
use tterm_core::sftp::view::transfer::{TransferKind, TransferSummary};
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::badge::{BadgeVariant, badge};
use tterm_ui::components::icons::{
    ARROW_DOWN_TO_LINE, ARROW_DOWN_UP, ARROW_UP_FROM_LINE, CHEVRON_DOWN, CHEVRON_UP, FILE_ARCHIVE,
    PACKAGE_OPEN, PAUSE, TRASH_2, icon,
};
use tterm_ui::tokens::color::Hsl;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::ui_scale::UiTypography;

/// Tailwind's `amber-600` and `amber-400`, used to distinguish paused
/// transfers from completed ones in the title bar.
const AMBER_600: Hsl = Hsl::new(32.0, 95.0, 44.0);
const AMBER_400: Hsl = Hsl::new(43.0, 96.0, 56.0);

use super::TransferManagerView;
use super::percent_argument;
use super::progress_percent;

/// The title-bar transfer button.
pub const TRANSFER_TRIGGER_ID: &str = "transfer-manager-trigger";
/// The badge inside the trigger.
pub const TRANSFER_TRIGGER_BADGE_ID: &str = "transfer-manager-trigger-badge";
/// The ring around the active transfer's direction icon.
pub const TRANSFER_TRIGGER_RING_ID: &str = "transfer-manager-trigger-ring";

/// The ring matches the WebView's 22px ProgressRing.
const RING_SIZE: f32 = 22.0;
const RING_RADIUS: f32 = 9.5;
const RING_WIDTH: f32 = 2.0;
/// The id the indeterminate ring animates under.
const RING_ANIMATION_ID: &str = "transfer-trigger-ring-spin";

impl TransferManagerView {
    /// The title-bar button, or `None` while the window has no transfers.
    pub fn trigger_element(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.store.visible_top_level().is_empty() {
            self.trigger_bounds.set(None);
            return None;
        }
        let summary: TransferSummary = self.store.summary();
        let active = summary.active_count > 0;
        let paused = !active && summary.paused_count > 0;
        let percent = progress_percent(summary.progress);
        let total = self.store.visible_top_level().len();
        let label = self.trigger_label(cx, summary, active, percent, total);
        let (badge_count, badge_variant) = if active {
            (summary.active_count, BadgeVariant::Default)
        } else if paused {
            (summary.paused_count, BadgeVariant::Secondary)
        } else if summary.failed_count > 0 {
            (summary.failed_count, BadgeVariant::Destructive)
        } else {
            (total, BadgeVariant::Secondary)
        };
        let colors = self.theme.colors;
        let amber = if self.theme.uses_dark_variant() {
            AMBER_400
        } else {
            AMBER_600
        };
        let tint = if active {
            colors.primary
        } else if paused {
            amber
        } else {
            colors.foreground
        };
        // The direction icon sits inside the ring, which stays visible for
        // every active transfer; a paused trigger shows an amber pause glyph.
        let glyph = if active {
            div()
                .debug_selector(|| TRANSFER_TRIGGER_RING_ID.to_string())
                .relative()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .w(px(RING_SIZE))
                .h(px(RING_SIZE))
                .child(progress_ring(
                    summary.progress,
                    hsla(colors.muted, 1.0),
                    hsla(colors.primary, 1.0),
                ))
                .child(icon(kind_icon(summary.kind), hsla(tint, 1.0), 12.0))
                .into_any_element()
        } else if paused {
            icon(PAUSE, hsla(amber, 1.0), 15.0).into_any_element()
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
        let mut count_badge = badge(
            badge_count.to_string(),
            badge_variant,
            self.theme,
            UiTypography::default(),
        )
        .debug_selector(|| TRANSFER_TRIGGER_BADGE_ID.to_string())
        .h(px(20.0))
        .min_w(px(20.0))
        .px(px(6.0));
        if paused {
            count_badge = count_badge
                .bg(hsla(amber, 0.18))
                .border_color(hsla(amber, 0.45))
                .text_color(hsla(amber, 1.0));
        }
        trigger = trigger.child(count_badge);
        // Keep the progress ring and its status glyph steady.
        let chevron = if self.open { CHEVRON_UP } else { CHEVRON_DOWN };
        trigger = trigger.action_icon(chevron, hsla(colors.muted_foreground, 1.0), 12.0);
        let view = cx.entity().downgrade();
        let measured = Rc::clone(&self.trigger_bounds);
        Some(
            div()
                .on_children_prepainted(move |children, _, cx| {
                    let next = children.first().copied();
                    if measured.replace(next) != next {
                        let _ = view.update(cx, |view, cx| {
                            if view.open {
                                cx.notify();
                            }
                        });
                    }
                })
                .child(trigger)
                .into_any_element(),
        )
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
        if summary.paused_count > 0 {
            return self.text_count(cx, keys::transfer::TRIGGER_PAUSED, summary.paused_count);
        }
        if summary.failed_count > 0 {
            return self.text_count(cx, keys::transfer::TRIGGER_FAILED, summary.failed_count);
        }
        self.text_count(cx, keys::transfer::TRIGGER_IDLE, total)
    }
}

/// The ring behind the direction icon: a faint track and one lit arc.
///
/// A known total fills the arc to its share. An unknown total keeps a quarter
/// lit and turns it once a second, matching the WebView's spinning ring.
fn progress_ring(progress: Option<f64>, track: Hsla, fill: Hsla) -> AnyElement {
    let paint = move |bounds: Bounds<Pixels>, motion: f32, window: &mut Window| {
        let centre = point(
            bounds.origin.x + bounds.size.width / 2.0,
            bounds.origin.y + bounds.size.height / 2.0,
        );
        let radius = px(RING_RADIUS);
        let width = px(RING_WIDTH);
        paint_ring(window, centre, radius, width, track);
        match progress {
            Some(fraction) => {
                let sweep = fraction.clamp(0.0, 1.0) as f32 * 360.0;
                if sweep > 0.0 {
                    paint_arc(window, centre, radius, 0.0, sweep, width, fill);
                }
            }
            None => paint_arc(window, centre, radius, motion * 360.0, 90.0, width, fill),
        }
    };
    let ring = if progress.is_some() {
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| paint(bounds, 0.0, window),
        )
        .w_full()
        .h_full()
        .into_any_element()
    } else {
        let motion = Rc::new(Cell::new(0.0_f32));
        let shown = Rc::clone(&motion);
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| paint(bounds, shown.get(), window),
        )
        .w_full()
        .h_full()
        .with_animation(
            RING_ANIMATION_ID,
            Animation::new(Duration::from_secs(1)).repeat_synced(),
            move |element, progress| {
                motion.set(progress);
                element
            },
        )
        .into_any_element()
    };
    div().absolute().inset_0().child(ring).into_any_element()
}

/// Paints the faint circle the progress arc rides on.
fn paint_ring(
    window: &mut Window,
    centre: Point<Pixels>,
    radius: Pixels,
    width: Pixels,
    color: Hsla,
) {
    let (cx, cy, r) = (f32::from(centre.x), f32::from(centre.y), f32::from(radius));
    let handle = r * 0.552_284_8;
    let mut builder = PathBuilder::stroke(width);
    builder.move_to(point(px(cx + r), px(cy)));
    builder.cubic_bezier_to(
        point(px(cx), px(cy + r)),
        point(px(cx + r), px(cy + handle)),
        point(px(cx + handle), px(cy + r)),
    );
    builder.cubic_bezier_to(
        point(px(cx - r), px(cy)),
        point(px(cx - handle), px(cy + r)),
        point(px(cx - r), px(cy + handle)),
    );
    builder.cubic_bezier_to(
        point(px(cx), px(cy - r)),
        point(px(cx - r), px(cy - handle)),
        point(px(cx - handle), px(cy - r)),
    );
    builder.cubic_bezier_to(
        point(px(cx + r), px(cy)),
        point(px(cx + handle), px(cy - r)),
        point(px(cx + r), px(cy - handle)),
    );
    builder.close();
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

/// Paints a stroked arc, `sweep` degrees clockwise from twelve o'clock.
fn paint_arc(
    window: &mut Window,
    centre: Point<Pixels>,
    radius: Pixels,
    start: f32,
    sweep: f32,
    width: Pixels,
    color: Hsla,
) {
    let mut builder = PathBuilder::stroke(width);
    builder.move_to(on_circle(centre, radius, start));
    let steps = ((sweep.abs() / 180.0).ceil() as usize).max(1);
    let step = sweep / steps as f32;
    for index in 1..=steps {
        builder.arc_to(
            point(radius, radius),
            px(0.0),
            false,
            step > 0.0,
            on_circle(centre, radius, start + step * index as f32),
        );
    }
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

/// A point on the circle, `degrees` clockwise from twelve o'clock.
fn on_circle(centre: Point<Pixels>, radius: Pixels, degrees: f32) -> Point<Pixels> {
    let radians = degrees.to_radians();
    point(
        px(f32::from(centre.x) + f32::from(radius) * radians.sin()),
        px(f32::from(centre.y) - f32::from(radius) * radians.cos()),
    )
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
