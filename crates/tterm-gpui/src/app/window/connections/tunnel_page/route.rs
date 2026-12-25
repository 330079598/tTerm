//! The Port Forwarding entry in the tab strip.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, MouseButton, MouseDownEvent, Stateful};
use tterm_core::i18n::keys;
use tterm_ui::components::icons::WAYPOINTS;

use super::{CLOSE_BUTTON_ID, TAB_ID};
use crate::app::window::Prototype;
use crate::app::window::remote::remote_editor_tabs::FrontTab;
use crate::app::window::tabs::tab_card::{self, CloseButtonSpec, PageTabSpec};
use crate::app::window::tabs::tab_context_menu::TabMenuTarget;

impl Prototype {
    /// Draws the singleton page as a tab beside the session tabs. Clicking it
    /// while it is already in front flashes it rather than reloading the
    /// route, and it never adds a second page. The tab stays while another
    /// tab is active, until it is closed.
    pub(in crate::app::window) fn tunnel_page_tab(
        &self,
        number: usize,
        width: Option<u16>,
        flash: Option<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let active = self.tunnel_page_is_open();
        let tab_alpha = self.tab_alpha(cx);
        let label = self.tunnel_page_title(cx);
        let close_label = self
            .ui
            .locale
            .read(cx)
            .text(keys::TAB_CLOSE)
            .unwrap_or_else(|_| keys::TAB_CLOSE.as_str().to_owned());
        let group = "tunnel-page-tab-group";
        let close_button = tab_card::tab_close_button(
            CloseButtonSpec {
                id: CLOSE_BUTTON_ID.into(),
                selector: CLOSE_BUTTON_ID.to_string(),
                active,
                group: group.to_string(),
                label: close_label,
            },
            self.ui.theme,
        )
        .on_click(cx.listener(|this, _, window, cx| {
            cx.stop_propagation();
            this.close_tunnel_page(window, cx);
        }));
        tab_card::page_tab_card(
            PageTabSpec {
                id: TAB_ID,
                group,
                number,
                active,
                show_active_indicator: self.factory.config.read(cx).config().tab_active_indicator,
                style: tab_card::TabCardStyle::from_config(
                    &self.factory.config.read(cx).config().tab_style,
                ),
                width,
                icon_data: WAYPOINTS,
                label,
                close_button,
                flash,
            },
            self.ui.theme,
            tab_alpha,
        )
        .on_click(cx.listener(|this, _, window, cx| {
            this.activate_front_tab(FrontTab::Tunnels, window, cx);
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                this.open_tab_context_menu(
                    TabMenuTarget::Tunnels,
                    (event.position.x.as_f32(), event.position.y.as_f32()),
                    window,
                    cx,
                );
            }),
        )
    }
}
