//! The compact split-pane grip and its hover action row.

use std::time::Duration;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, App, Context, CursorStyle, Div, MouseButton, Render,
    Role, SharedString, Stateful, Window, div, px,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::icons::{
    MAXIMIZE_2, MINIMIZE_2, PANELS_TOP_LEFT, SPLIT_DOWN, SPLIT_RIGHT, X,
};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::super::super::Prototype;
use super::super::split_state::Edge;
use crate::app::window::tabs::drag::{PaneDrag, cancel_stale_drag_start};
use crate::app::window::tabs::tab_close_guard::CloseKind;

/// The band a split card's grip reserves above the pane content.
pub(crate) const GRIP_BAND_HEIGHT: f32 = 10.0;
/// The idle bar width.
const BAR_WIDTH: f32 = 32.0;
/// The hovered bar width.
const BAR_WIDTH_HOVER: f32 = 46.0;
/// The bar thickness.
const BAR_HEIGHT: f32 = 3.0;
/// The grip's hit area width.
const HIT_WIDTH: f32 = 64.0;
/// The grip's hit area height.
const HIT_HEIGHT: f32 = 20.0;
/// One action button's square hit area.
const ACTION_SIZE: f32 = 22.0;
/// The icon size inside one action button.
const ACTION_ICON_SIZE: f32 = 13.0;
/// Five 22px buttons, four 2px gaps, 8px padding and a 1px border on each side.
const ACTION_ROW_MIN_WIDTH: f32 = 128.0;
/// How long the action row stays after the pointer leaves the grip chrome.
const HOVER_HIDE: Duration = Duration::from_millis(180);

/// Which piece of the grip chrome reported a hover change.
#[derive(Clone, Copy)]
enum GripHoverSource {
    Root,
    Actions,
}
/// The bar's alpha while the grip is idle.
const BAR_MUTED_ALPHA: f32 = 0.34;
/// The bar's alpha while the grip is hovered or pinned.
const BAR_HOVER_ALPHA: f32 = 0.82;

/// A small view that follows the pointer while a pane is being dragged.
struct GripDragPreview {
    theme: Theme,
    hidden: bool,
}

impl Render for GripDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        if self.hidden {
            return div();
        }
        div()
            .w(px(BAR_WIDTH))
            .h(px(BAR_HEIGHT))
            .rounded_full()
            .bg(hsla(self.theme.colors.foreground, 0.7))
    }
}

impl Prototype {
    /// Whether `tab_id` shows its grip band.
    pub(super) fn pane_grip_visible(&self, tab_id: usize, cx: &App) -> bool {
        self.factory.config.read(cx).config().panes.show_headers && self.splits.is_split(tab_id)
    }

    /// The band a pane's terminal reserves at its top: the grip band plus its
    /// connection header, whichever of those the pane draws.
    pub(crate) fn pane_top_inset(&self, tab_id: usize, cx: &App) -> f32 {
        let header = self.connection_header_inset(tab_id);
        if self.pane_grip_visible(tab_id, cx) {
            header + GRIP_BAND_HEIGHT
        } else {
            header
        }
    }

    /// Clears a hovered or pinned grip whose pane no longer shows one.
    pub(super) fn sync_pane_grip_state(&self, cx: &App) {
        if let Some(hovered) = self.drag_layout.grip_hover.get()
            && !self.pane_grip_visible(hovered, cx)
        {
            self.clear_pane_grip_hover();
        }
        if let Some(pinned) = self.drag_layout.grip_pinned.get()
            && !self.pane_grip_visible(pinned, cx)
        {
            self.drag_layout.grip_pinned.set(None);
        }
    }

    /// Drops hover immediately and cancels any pending hide.
    fn clear_pane_grip_hover(&self) {
        self.drag_layout.grip_hover.set(None);
        self.drag_layout.grip_hover_root.set(false);
        self.drag_layout.grip_hover_actions.set(false);
        self.drag_layout
            .grip_hover_token
            .set(self.drag_layout.grip_hover_token.get().wrapping_add(1));
    }

    /// Whether the pointer is still on this pane's grip chrome.
    fn pane_grip_chrome_hovered(&self) -> bool {
        self.drag_layout.grip_hover_root.get() || self.drag_layout.grip_hover_actions.get()
    }

    /// Tracks the pointer over the grip bar or its action row.
    ///
    /// The action row occludes the bar, so each piece reports hover on its own
    /// and the row stays open while the pointer is on either one.
    fn note_pane_grip_hover(
        &mut self,
        tab_id: usize,
        source: GripHoverSource,
        hovered: bool,
        cx: &mut Context<Self>,
    ) {
        if hovered && self.drag_layout.grip_hover.get() != Some(tab_id) {
            self.drag_layout.grip_hover_root.set(false);
            self.drag_layout.grip_hover_actions.set(false);
        }
        match source {
            GripHoverSource::Root => self.drag_layout.grip_hover_root.set(hovered),
            GripHoverSource::Actions => self.drag_layout.grip_hover_actions.set(hovered),
        }
        if self.pane_grip_chrome_hovered() {
            self.drag_layout
                .grip_hover_token
                .set(self.drag_layout.grip_hover_token.get().wrapping_add(1));
            if self.drag_layout.grip_hover.get() != Some(tab_id) {
                self.drag_layout.grip_hover.set(Some(tab_id));
                cx.notify();
            }
            return;
        }
        if self.drag_layout.grip_hover.get() != Some(tab_id) {
            return;
        }
        let token = self.drag_layout.grip_hover_token.get().wrapping_add(1);
        self.drag_layout.grip_hover_token.set(token);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HOVER_HIDE).await;
            let _ = this.update(cx, |this, cx| {
                if this.drag_layout.grip_hover_token.get() != token {
                    return;
                }
                if this.drag_layout.grip_hover.get() == Some(tab_id)
                    && !this.pane_grip_chrome_hovered()
                {
                    this.clear_pane_grip_hover();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Unpins the action row and reports whether anything changed.
    pub(crate) fn unpin_pane_grip(&mut self, cx: &mut Context<Self>) -> bool {
        if self.drag_layout.grip_pinned.get().is_none() {
            return false;
        }
        self.drag_layout.grip_pinned.set(None);
        cx.notify();
        true
    }

    /// Focuses a pane and gives its terminal the keyboard immediately.
    pub(crate) fn focus_pane_from_grip(
        &mut self,
        tab_id: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_pane(tab_id, window, cx);
        if self.tabs.active_id() == tab_id
            && let Some(tab) = self.tabs.get(tab_id)
        {
            let focus = tab.view.read(cx).focus_handle();
            focus.focus(window, cx);
        }
    }

    /// Paints the grip over the top of a pane's stage.
    pub(super) fn pane_grip_overlay(&self, tab_id: usize, cx: &mut Context<Self>) -> Div {
        let pinned = self.drag_layout.grip_pinned.get() == Some(tab_id);
        let hovered = self.drag_layout.grip_hover.get() == Some(tab_id);
        let active = pinned || hovered;
        let theme = self.ui.theme;
        let owner = cx.entity_id();
        let pane_gesture = self.drag_layout.pane_gesture.clone();
        let tab_gesture = self.drag_layout.gesture.clone();
        let left_pressed = self.drag_layout.left_button_pressed.clone();
        let press_generation = self.drag_layout.press_generation.clone();
        let armed_press = self.drag_layout.armed_press.clone();

        let mut root = div()
            .id(("workspace-pane-grip-root", tab_id))
            .flex()
            .flex_col()
            .items_center()
            .occlude()
            .when(active, |root| root.min_w(px(ACTION_ROW_MIN_WIDTH)))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                this.note_pane_grip_hover(tab_id, GripHoverSource::Root, *hovered, cx);
            }))
            .on_mouse_down_out(cx.listener(move |this, _, _, cx| {
                if this.drag_layout.grip_pinned.get() == Some(tab_id) {
                    this.drag_layout.grip_pinned.set(None);
                    cx.notify();
                }
            }));

        let band = div()
            .id(("workspace-pane-grip", tab_id))
            .debug_selector(move || format!("workspace-pane-grip-{tab_id}"))
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .w(px(HIT_WIDTH))
            .h(px(HIT_HEIGHT))
            .cursor(CursorStyle::OpenHand)
            .child(grip_bar(tab_id, active, theme))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.drag_layout.arm_current_press();
                    this.focus_pane_from_grip(tab_id, window, cx);
                }),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.drag_layout.grip_pinned.set(Some(tab_id));
                cx.notify();
            }))
            .on_drag(
                PaneDrag { owner, id: tab_id },
                move |drag, _, window, cx| {
                    if !left_pressed.get() || armed_press.get() != Some(press_generation.get()) {
                        cancel_stale_drag_start(window, cx);
                        return cx.new(|_| GripDragPreview {
                            theme,
                            hidden: true,
                        });
                    }
                    pane_gesture.set(Some(drag.id));
                    tab_gesture.set(None);
                    cx.notify(owner);
                    cx.new(|_| GripDragPreview {
                        theme,
                        hidden: false,
                    })
                },
            );
        root = root.child(band);
        if active {
            root = root.child(self.pane_grip_actions(tab_id, theme, cx));
        }
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(root)
    }

    /// The floating action row shown while the grip is hovered or pinned.
    fn pane_grip_actions(
        &self,
        tab_id: usize,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = theme.colors;
        let zoomed = self.splits.zoomed(tab_id).is_some();
        let split_right_label = self.grip_text(cx, keys::window::WORKSPACE_SPLIT_RIGHT);
        let split_down_label = self.grip_text(cx, keys::window::WORKSPACE_SPLIT_DOWN);
        let zoom_label = self.grip_text(
            cx,
            if zoomed {
                keys::window::WORKSPACE_UNZOOM_PANE
            } else {
                keys::window::WORKSPACE_ZOOM_PANE
            },
        );
        let unsplit_label = self.grip_text(cx, keys::window::WORKSPACE_UNSPLIT);
        let close_label = self.grip_text(cx, keys::window::WORKSPACE_CLOSE_PANE);

        let row = div()
            .id(("workspace-pane-grip-actions", tab_id))
            .debug_selector(move || format!("workspace-pane-grip-actions-{tab_id}"))
            .flex()
            .items_center()
            .gap(px(2.0))
            .h(px(24.0))
            .px(px(4.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 0.65))
            .bg(hsla(colors.tab_active, 0.96))
            .occlude()
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                this.note_pane_grip_hover(tab_id, GripHoverSource::Actions, *hovered, cx);
            }))
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            });

        row.child(
            action_button(
                format!("workspace-pane-grip-split-right-{tab_id}"),
                split_right_label,
                SPLIT_RIGHT,
                theme,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.focus_pane_from_grip(tab_id, window, cx);
                this.split_shell(Edge::Right, window, cx);
            })),
        )
        .child(
            action_button(
                format!("workspace-pane-grip-split-down-{tab_id}"),
                split_down_label,
                SPLIT_DOWN,
                theme,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.focus_pane_from_grip(tab_id, window, cx);
                this.split_shell(Edge::Bottom, window, cx);
            })),
        )
        .child(
            action_button(
                format!("workspace-pane-grip-zoom-{tab_id}"),
                zoom_label,
                if zoomed { MINIMIZE_2 } else { MAXIMIZE_2 },
                theme,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.focus_pane_from_grip(tab_id, window, cx);
                this.toggle_pane_zoom(window, cx);
            })),
        )
        .child(
            action_button(
                format!("workspace-pane-grip-unsplit-{tab_id}"),
                unsplit_label,
                PANELS_TOP_LEFT,
                theme,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.focus_pane_from_grip(tab_id, window, cx);
                this.restore_single_group(window, cx);
            })),
        )
        .child(
            action_button(
                format!("workspace-pane-grip-close-{tab_id}"),
                close_label,
                X,
                theme,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                if this.drag_layout.grip_pinned.get() == Some(tab_id) {
                    this.drag_layout.grip_pinned.set(None);
                }
                this.request_close_panes(CloseKind::SinglePane, vec![tab_id], window, cx);
            })),
        )
    }

    /// Translates one grip tooltip with the existing catalogue copy.
    fn grip_text(&self, cx: &App, key: TranslationKey) -> String {
        self.ui
            .locale
            .read(cx)
            .text(key)
            .unwrap_or_else(|_| key.as_str().to_string())
    }
}

/// The thin bar at the centre of the grip, widening and brightening on hover.
fn grip_bar(tab_id: usize, active: bool, theme: Theme) -> AnyElement {
    let foreground = hsla(theme.colors.foreground, 1.0);
    let from_alpha = BAR_MUTED_ALPHA;
    let base = div()
        .h(px(BAR_HEIGHT))
        .rounded_full()
        .w(px(BAR_WIDTH))
        .bg(foreground.alpha(from_alpha));
    if !active {
        return base.into_any_element();
    }
    let animation = Animation::new(Duration::from_millis(120))
        .with_easing(|progress| 1.0 - (1.0 - progress).powi(3));
    base.with_animation(
        ("pane-grip-bar", tab_id),
        animation,
        move |bar, progress| {
            let progress = progress.clamp(0.0, 1.0);
            let width = BAR_WIDTH + (BAR_WIDTH_HOVER - BAR_WIDTH) * progress;
            let alpha = from_alpha + (BAR_HOVER_ALPHA - from_alpha) * progress;
            bar.w(px(width)).bg(foreground.alpha(alpha))
        },
    )
    .into_any_element()
}

/// One icon button of the floating action row.
fn action_button(
    selector: String,
    label: String,
    glyph: &'static [u8],
    theme: Theme,
) -> Stateful<Div> {
    let colors = theme.colors;
    let tooltip = label.clone();
    let aria: SharedString = label.into();
    div()
        .id(selector.clone())
        .debug_selector(move || selector)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(ACTION_SIZE))
        .rounded(px(4.0))
        .cursor(CursorStyle::PointingHand)
        .role(Role::Button)
        .aria_label(aria)
        .hover(move |style| style.bg(hsla(colors.foreground, 0.12)))
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .action_icon(glyph, hsla(theme.colors.foreground, 0.82), ACTION_ICON_SIZE)
}
