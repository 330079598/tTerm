//! The drawer's header: its name, the close button and the view controls.
//!
//! Every action here is a statement about the directory on screen, so a
//! disabled button is simply one the drawer could not act on: there is no
//! history to step through or no parent folder to open.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, FontWeight, Role, Stateful, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_ui::components::icons::{
    ARROW_LEFT, ARROW_RIGHT, ARROW_UP, EYE, EYE_OFF, ROTATE_CCW, X, icon,
};
use tterm_ui::tokens::gpui::hsla;

use super::panel::{DrawerSnapshot, HEADER_HEIGHT, SftpDrawerView};

/// The drawer's own name, which also names the title-bar toggle.
pub const TITLE_ID: &str = "sftp-drawer-title";
/// The close button that also returns focus to the terminal.
pub const CLOSE_ID: &str = "sftp-drawer-close";
/// Back through the drawer's history.
pub const BACK_ID: &str = "sftp-nav-back";
/// Forward through the drawer's history.
pub const FORWARD_ID: &str = "sftp-nav-forward";
/// Up to the folder holding the current one.
pub const UP_ID: &str = "sftp-nav-up";
/// Fetches the current directory again.
pub const REFRESH_ID: &str = "sftp-nav-refresh";
/// Shows or hides dotfiles without fetching anything.
pub const HIDDEN_ID: &str = "sftp-toggle-hidden";

const BUTTON_SIZE: f32 = 22.0;
const BUTTON_ICON: f32 = 14.0;

impl SftpDrawerView {
    /// Builds the header for one snapshot of the active tab's drawer.
    pub(super) fn header(
        &self,
        snapshot: &DrawerSnapshot,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let title = self.text(cx, keys::sftp::TITLE);
        let busy = snapshot.loading;
        let hidden = if snapshot.preferences.show_hidden {
            keys::sftp::HIDE_HIDDEN
        } else {
            keys::sftp::SHOW_HIDDEN
        };
        let mut nav = div().flex().items_center().gap(px(2.0));

        let back_enabled = snapshot.can_go_back && !busy;
        let back = self.header_button(
            BACK_ID,
            keys::sftp::BACK,
            ARROW_LEFT,
            back_enabled,
            false,
            cx,
        );
        nav = nav.child(if back_enabled {
            back.on_click(cx.listener(|this, _, _, cx| {
                this.go_back(cx);
            }))
        } else {
            back
        });

        let forward_enabled = snapshot.can_go_forward && !busy;
        let forward = self.header_button(
            FORWARD_ID,
            keys::sftp::FORWARD,
            ARROW_RIGHT,
            forward_enabled,
            false,
            cx,
        );
        nav = nav.child(if forward_enabled {
            forward.on_click(cx.listener(|this, _, _, cx| {
                this.go_forward(cx);
            }))
        } else {
            forward
        });

        let up_enabled = snapshot.can_go_up && !busy;
        let up = self.header_button(UP_ID, keys::sftp::UP, ARROW_UP, up_enabled, false, cx);
        nav = nav.child(if up_enabled {
            up.on_click(cx.listener(|this, _, _, cx| {
                this.go_up(cx);
            }))
        } else {
            up
        });

        let refresh = self.header_button(
            REFRESH_ID,
            keys::sftp::REFRESH,
            ROTATE_CCW,
            !busy,
            false,
            cx,
        );
        let refresh = if busy {
            refresh
        } else {
            refresh.on_click(cx.listener(|this, _, _, cx| this.refresh(cx)))
        };
        let hidden_button = self
            .header_button(
                HIDDEN_ID,
                hidden,
                if snapshot.preferences.show_hidden {
                    EYE
                } else {
                    EYE_OFF
                },
                true,
                snapshot.preferences.show_hidden,
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| this.toggle_show_hidden(cx)));
        let close = self
            .header_button(CLOSE_ID, keys::sftp::CLOSE, X, true, false, cx)
            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));

        div()
            .id("sftp-drawer-header")
            .h(px(HEADER_HEIGHT))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(4.0))
            .px(px(8.0))
            .bg(hsla(colors.background, 1.0))
            .border_b(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .child(
                div()
                    .id(TITLE_ID)
                    .debug_selector(|| TITLE_ID.to_string())
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(11.0))
                    .line_height(px(14.0))
                    .font_weight(FontWeight(700.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(title),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .child(nav)
                    .child(refresh)
                    .child(hidden_button)
                    .child(close),
            )
    }

    /// One icon button: a fixed hit area, a muted icon, and a fill under the
    /// pointer. A disabled button carries no click handler at all.
    fn header_button(
        &self,
        id: &'static str,
        label: TranslationKey,
        data: &'static [u8],
        enabled: bool,
        active: bool,
        cx: &App,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let text = self.text(cx, label);
        let foreground = if active {
            hsla(colors.foreground, 1.0)
        } else {
            hsla(colors.muted_foreground, 1.0)
        };
        let button = div()
            .id(id)
            .debug_selector(move || id.to_string())
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(px(BUTTON_SIZE))
            .rounded(px(4.0))
            .role(Role::Button)
            .aria_label(text)
            .opacity(if enabled { 1.0 } else { 0.4 })
            .when(enabled, |button| {
                button.cursor_pointer().hover(move |style| {
                    style.bg(hsla(if active { colors.accent } else { colors.muted }, 1.0))
                })
            })
            .child(icon(data, foreground, BUTTON_ICON));
        if active {
            button.bg(hsla(colors.muted, 1.0))
        } else {
            button
        }
    }
}
