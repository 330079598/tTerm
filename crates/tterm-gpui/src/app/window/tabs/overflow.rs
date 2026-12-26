//! Horizontal navigation uses the laid-out tab widths, not estimated title lengths.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Entity, MouseButton, Pixels, ScrollHandle, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_ui::components::icons::{CHEVRON_DOWN, CHEVRON_LEFT, CHEVRON_RIGHT, icon};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use crate::app::window::{Locale, Prototype};

const ARROW_WIDTH: f32 = 26.;

fn localized_label(
    key: TranslationKey,
    locale: &Entity<Locale>,
    cx: &mut Context<Prototype>,
) -> String {
    locale
        .read(cx)
        .text(key)
        .unwrap_or_else(|_| key.as_str().to_owned())
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Edges {
    overflow: bool,
    left: bool,
    right: bool,
}

impl Edges {
    fn measured(max: Pixels, offset: Pixels, showing: bool, show_all: bool) -> Self {
        let arrows = if show_all { 3. } else { 2. };
        let reserved = if showing { arrows * ARROW_WIDTH } else { 0. };
        Self {
            overflow: max > px(reserved + 0.5),
            left: offset < px(-0.5),
            right: max + offset > px(0.5),
        }
    }
}

#[derive(Default)]
pub(in crate::app::window) struct TabViewport {
    pub(in crate::app::window) handle: ScrollHandle,
    edges: Rc<Cell<Edges>>,
    last: Rc<Cell<Option<(usize, usize, Pixels)>>>,
}

/// The palette, language and overflow controls one tab viewport draws with.
pub(in crate::app::window) struct ViewportOptions<'a> {
    /// The palette the arrows draw with.
    pub(in crate::app::window) theme: Theme,
    /// The language every arrow label is read in.
    pub(in crate::app::window) locale: &'a Entity<Locale>,
    /// Whether the overflow row shows the Show all picker button.
    pub(in crate::app::window) show_all_button: bool,
}

impl TabViewport {
    pub(in crate::app::window) fn wrap(
        &self,
        strip: Div,
        active: usize,
        index: usize,
        options: ViewportOptions<'_>,
        cx: &mut Context<Prototype>,
    ) -> Div {
        let ViewportOptions {
            theme,
            locale,
            show_all_button,
        } = options;
        let showing = self.edges.get();
        let handle = self.handle.clone();
        let edges = self.edges.clone();
        let last = self.last.clone();
        let list = strip
            .min_w_0()
            .on_children_prepainted(move |_, window, _| {
                let width = handle.bounds().size.width;
                let geometry = (active, index, width);
                let changed = last.replace(Some(geometry)) != Some(geometry);
                if changed {
                    handle.scroll_to_item(index);
                }
                let next = Edges::measured(
                    handle.max_offset().x,
                    handle.offset().x,
                    showing.overflow,
                    show_all_button,
                );
                if edges.replace(next) != next || changed {
                    window.request_animation_frame();
                }
            })
            .id("workspace-tab-viewport")
            .overflow_x_scroll()
            .track_scroll(&self.handle);
        let mut bar = div().flex().min_w_0().items_center();
        if showing.overflow {
            bar = bar.child(self.arrow(false, showing.left, theme, locale, cx));
        }
        bar = bar.child(list);
        if showing.overflow {
            bar = bar.child(self.arrow(true, showing.right, theme, locale, cx));
            if show_all_button {
                let label = localized_label(keys::TAB_SHOW_ALL, locale, cx);
                let tooltip_label = label.clone();
                bar = bar.child(
                    div()
                        .id("tabs-show-all")
                        .debug_selector(|| "tabs-show-all".to_string())
                        .aria_label(label)
                        .w(px(ARROW_WIDTH))
                        .h(px(28.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .cursor_pointer()
                        .hover(move |style| style.bg(hsla(theme.colors.muted, 1.)))
                        .tooltip(move |window, cx| {
                            Tooltip::new(tooltip_label.clone()).build(window, cx)
                        })
                        .child(icon(
                            CHEVRON_DOWN,
                            hsla(theme.colors.muted_foreground, 1.),
                            15.0,
                        ))
                        .on_click(cx.listener(|this, _, window, cx| this.open_picker(window, cx))),
                );
            }
        }
        bar
    }

    fn arrow(
        &self,
        right: bool,
        enabled: bool,
        theme: Theme,
        locale: &Entity<Locale>,
        cx: &mut Context<Prototype>,
    ) -> impl IntoElement + use<> {
        let (id, key, icon_data) = if right {
            ("tabs-scroll-right", keys::TAB_SCROLL_RIGHT, CHEVRON_RIGHT)
        } else {
            ("tabs-scroll-left", keys::TAB_SCROLL_LEFT, CHEVRON_LEFT)
        };
        let handle = self.handle.clone();
        let label = localized_label(key, locale, cx);
        let tooltip_label = label.clone();
        div()
            .id(id)
            .aria_label(label)
            .w(px(ARROW_WIDTH))
            .h(px(28.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .opacity(if enabled { 1. } else { 0.35 })
            .when(enabled, |button| {
                button
                    .cursor_pointer()
                    .hover(move |style| style.bg(hsla(theme.colors.muted, 1.)))
                    .tooltip(move |window, cx| {
                        Tooltip::new(tooltip_label.clone()).build(window, cx)
                    })
                    .on_click(cx.listener(move |_, _, _, cx| {
                        let distance = px((f32::from(handle.bounds().size.width) * 0.72)
                            .floor()
                            .max(140.));
                        let mut offset = handle.offset();
                        offset.x = (offset.x + if right { -distance } else { distance })
                            .clamp(-handle.max_offset().x, px(0.));
                        handle.set_offset(offset);
                        cx.notify();
                    }))
            })
            .child(icon(
                icon_data,
                hsla(theme.colors.muted_foreground, 1.),
                15.0,
            ))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
    }

    pub(in crate::app::window) fn trigger_right(&self) -> Pixels {
        self.handle.bounds().right() + px(2. * ARROW_WIDTH)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_do_not_create_their_own_overflow() {
        assert!(!Edges::measured(px(78.), px(-20.), true, true).overflow);
        assert!(Edges::measured(px(80.), px(-20.), true, true).overflow);
        assert!(!Edges::measured(px(52.), px(-20.), true, false).overflow);
        assert!(Edges::measured(px(54.), px(-20.), true, false).overflow);
        assert!(!Edges::measured(px(0.), px(0.), false, true).overflow);
    }

    #[test]
    fn arrows_follow_both_scroll_limits() {
        let edges = |position| Edges::measured(px(320.), px(position), true, true);
        assert!(!edges(0.).left && edges(0.).right);
        assert!(edges(-160.).left && edges(-160.).right);
        assert!(edges(-320.).left && !edges(-320.).right);
    }
}
