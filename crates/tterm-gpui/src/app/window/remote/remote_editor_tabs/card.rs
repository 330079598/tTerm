//! One remote editor's card in the tab strip.
//!
//! The card is drawn with the session cards' chrome, so an editor sits in the
//! strip as if it were a tab with a session behind it.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, FontWeight, Stateful, div, px};
use tterm_core::i18n::keys;
use tterm_ui::components::icons::{FILE_PEN, icon};
use tterm_ui::tokens::gpui::hsla;

use super::FrontTab;
use crate::app::window::Prototype;
use crate::app::window::chrome::nudge::TabFlash;
use crate::app::window::tabs::tab_card;

impl Prototype {
    /// Appends one card per remote editor after the session cards.
    pub(in crate::app::window) fn remote_editor_cards(
        &self,
        mut strip: Div,
        sessions: usize,
        width: Option<u16>,
        flash: &mut Option<TabFlash>,
        cx: &mut Context<Self>,
    ) -> Div {
        let editor_ids = self.remote_editors.ids().collect::<Vec<_>>();
        for (offset, id) in editor_ids.iter().copied().enumerate() {
            let card_flash = flash
                .as_mut()
                .and_then(|flash| flash.take_for(FrontTab::RemoteEditor(id)));
            if let Some(card) =
                self.remote_editor_card(id, sessions + offset, width, card_flash, cx)
            {
                strip = strip.child(card);
            }
        }
        strip
    }

    /// One editor's card in the tab strip, drawn with the session cards'
    /// chrome.
    fn remote_editor_card(
        &self,
        id: usize,
        position: usize,
        width: Option<u16>,
        flash: Option<Div>,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let entry = self.remote_editors.get(id)?;
        let page_open = self.settings_is_open() || self.tunnel_page_is_open();
        let active = !page_open && self.remote_editors.active_id() == Some(id);
        let colors = self.ui.theme.colors;
        let config = self.factory.config.read(cx).config();
        let show_active_indicator = config.tab_active_indicator;
        let tab_style = tab_card::TabCardStyle::from_config(&config.tab_style);
        let tab_alpha = self.tab_alpha(cx);
        let chrome = tab_card::tab_card_chrome(self.ui.theme, tab_style, active, tab_alpha);
        let title = entry.view.read(cx).file_name().to_owned();
        let path = entry.path(cx);
        let dirty = entry.view.read(cx).is_dirty();
        let number = position + 1;
        let title_selector = format!("tab-card-title-remote-editor-{id}-{title}");
        let number_selector = format!("tab-card-number-{number}-remote-editor-{id}");
        let foreground = chrome.foreground;
        let close_label = self
            .ui
            .locale
            .read(cx)
            .text(keys::TAB_CLOSE)
            .unwrap_or_else(|_| "×".into());
        let group = format!("remote-editor-group-{id}");
        let close = tab_card::tab_close_button(
            tab_card::CloseButtonSpec {
                id: ("close-remote-editor-tab", id).into(),
                selector: format!("close-remote-editor-tab-{id}"),
                active,
                group,
                label: close_label,
            },
            self.ui.theme,
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.close_remote_editor(id, window, cx);
        }));
        let card = div()
            .id(("remote-editor-tab", id))
            .debug_selector(move || format!("remote-editor-tab-{id}"))
            .group(format!("remote-editor-group-{id}"))
            .relative()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(6.))
            .h(px(30.))
            .pl(px(9.))
            .pr(px(7.))
            .rounded(px(5.))
            .border(px(1.))
            .border_color(gpui_kit::transparent_black())
            .min_w(px(96.))
            .max_w(px(220.))
            .text_color(foreground)
            .cursor_pointer()
            .bg(chrome.background)
            .when(!active, |card| {
                card.hover(move |style| {
                    style
                        .bg(chrome.hover_background)
                        .text_color(chrome.hover_foreground)
                })
            })
            .when_some(width, |card, width| {
                let width = px(f32::from(width));
                card.w(width).min_w(width).max_w(width)
            })
            .when(active, |card| {
                card.children(flash).when(show_active_indicator, |card| {
                    card.child(tab_card::tab_active_indicator(
                        format!("remote-editor-tab-active-indicator-{id}"),
                        self.ui.theme,
                    ))
                })
            })
            .child(
                div()
                    .debug_selector(move || number_selector.clone())
                    .min_w(px(12.))
                    .text_size(px(11.))
                    .opacity(chrome.number_opacity)
                    .child(number.to_string()),
            )
            .child(icon(FILE_PEN, foreground, 13.))
            .child(
                div()
                    .debug_selector(move || title_selector.clone())
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_size(px(13.))
                    .when(active, |label| label.font_weight(FontWeight(500.)))
                    .child(title.clone()),
            )
            .when(dirty, |card| {
                card.child(
                    div()
                        .debug_selector(move || format!("remote-editor-dirty-{id}"))
                        .size(px(6.))
                        .flex_shrink_0()
                        .rounded(px(3.))
                        .bg(hsla(colors.warning, 1.)),
                )
            })
            .child(close)
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(path.clone()).build(window, cx)
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.activate_front_tab(FrontTab::RemoteEditor(id), window, cx);
            }))
            .aria_label(title);
        Some(card)
    }
}
