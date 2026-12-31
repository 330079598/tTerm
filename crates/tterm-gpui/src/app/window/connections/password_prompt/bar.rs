//! The saved-password offer bar and the tab's waiting-for-password badge.
//!
//! Ported from `SavedPasswordPromptBar.tsx`. The bar lives outside the term
//! canvas on purpose: remote output can imitate anything drawn in the term, but
//! not this bar, and filling needs its button or a dedicated shortcut.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Div, FontWeight, InteractiveElement, MouseButton, Role, Stateful, div, px,
};
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_core::keymap::actions::KeymapActionId;
use tterm_core::keymap::chord::format_chord;
use tterm_core::saved_password_prompts::{SavedPasswordPromptState, SudoPasswordSource};
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::icons::{KEY_ROUND, TRIANGLE_ALERT, X, icon};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::Prototype;
use super::layout::{PROMPT_BAR_INSET, PromptBarPlacement, prompt_bar_placement, prompt_bar_size};
use crate::app::window::connections::connection_progress::connection_display;

/// The bar's root, which the tests read back.
pub(super) const BAR_ID: &str = "saved-password-prompt";
/// The button that sends the saved password.
pub(super) const FILL_ID: &str = "saved-password-prompt-fill";
/// The button that closes the offer.
pub(super) const DISMISS_ID: &str = "saved-password-prompt-dismiss";

impl Prototype {
    /// The saved-password bar, when a prompt offers or refused a password.
    ///
    /// A manual prompt draws only the cursor overlay: the bar would cover more
    /// of the term than it needs to while the user types.
    pub(in crate::app::window) fn saved_password_prompt_bar(
        &self,
        tab_id: usize,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let tab = self.tabs.get(tab_id)?;
        let state = tab.password_prompt.shown()?.clone();
        let rejected = matches!(state, SavedPasswordPromptState::Rejected { .. });
        let connection = tab
            .binding
            .as_ref()
            .and_then(|binding| binding.sftp_connection());
        let cursor = tab.view.read(cx).cursor_cell_box();
        let size = prompt_bar_size(cursor.map_or(320.0, |cell| cell.content_width), rejected);
        let placement = cursor.map_or(PromptBarPlacement::BottomRight, |cursor| {
            prompt_bar_placement(
                cursor,
                tab.password_prompt.typed_marks().unwrap_or(0),
                &size,
            )
        });
        let (title, description) = bar_text(self, cx, &state, connection.as_ref())?;
        let details = format!("{title}\n{description}");
        let dismiss_label = self.saved_password_text(cx, keys::connection::SUDO_AUTOFILL_DISMISS);
        let theme = self.ui.theme;
        // The rejected offer hides the fill button, so its label and shortcut
        // would otherwise be looked up and formatted every frame for nothing.
        let fill = if rejected {
            None
        } else {
            let shortcut = self.fill_shortcut().filter(|_| size.width >= 254.0);
            let fill_label = self.saved_password_text(cx, keys::connection::SUDO_AUTOFILL_FILL);
            Some(fill_button(&fill_label, shortcut.as_deref(), theme))
        };
        let border = if rejected {
            theme.colors.warning
        } else {
            theme.colors.primary
        };
        Some(
            div()
                .id(("saved-password-bar", tab_id))
                .debug_selector(|| BAR_ID.to_string())
                .occlude()
                .absolute()
                .right(px(PROMPT_BAR_INSET))
                .when(placement == PromptBarPlacement::TopRight, |bar| {
                    bar.top(px(PROMPT_BAR_INSET))
                })
                .when(placement == PromptBarPlacement::BottomRight, |bar| {
                    bar.bottom(px(PROMPT_BAR_INSET))
                })
                .w(px(size.width))
                .h(px(size.height))
                .flex()
                .when(size.stacked, |bar| bar.flex_col())
                .when(!size.stacked, |bar| bar.items_center())
                .gap(px(8.0))
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(8.0))
                .shadow_md()
                .border(px(1.0))
                .border_color(hsla(border, 0.45))
                .bg(hsla(theme.colors.card, 1.0))
                .text_color(hsla(theme.colors.foreground, 1.0))
                .role(if rejected { Role::Alert } else { Role::Status })
                // The bar is not a text field: a press on it must leave the
                // keyboard with the term behind it.
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .child(
                    div()
                        .id(("saved-password-details", tab_id))
                        .aria_label(details.clone())
                        .tooltip(move |window, cx| Tooltip::new(details.clone()).build(window, cx))
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(icon(
                            if rejected { TRIANGLE_ALERT } else { KEY_ROUND },
                            hsla(border, 1.0),
                            16.0,
                        ))
                        .child(
                            div()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight(600.0))
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(11.0))
                                        .text_color(hsla(theme.colors.muted_foreground, 1.0))
                                        .child(description),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .when(size.stacked, |row| row.justify_end())
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .when_some(fill, |actions, button| {
                            actions.child(button.on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.fill_saved_password(tab_id, cx);
                            })))
                        })
                        .child(dismiss_button(&dismiss_label, theme).on_click(cx.listener(
                            move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.dismiss_saved_password_prompt(tab_id, cx);
                            },
                        ))),
                ),
        )
    }

    /// The key/attention indicator of a tab that waits for a password.
    ///
    /// `pane_ids` covers every pane of the card, because a split tab can wait
    /// at a prompt in a pane that does not hold its focus.
    pub(in crate::app::window) fn password_prompt_badge(
        &self,
        card: usize,
        pane_ids: &[usize],
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let (pane, caps_lock) = self.waiting_password_pane(pane_ids)?;
        let key = if caps_lock {
            keys::connection::SUDO_AUTOFILL_TAB_WAITING_CAPS_LOCK
        } else {
            keys::connection::SUDO_AUTOFILL_TAB_WAITING
        };
        let label = self.saved_password_text(cx, key);
        let colors = self.ui.theme.colors;
        // `TabAttentionDot.tsx` draws the key in the accent colour and turns
        // it warning-coloured only to report that Caps Lock is on.
        let color = hsla(
            if caps_lock {
                colors.warning
            } else {
                colors.primary
            },
            1.0,
        );
        let session_tab_id = self.tabs.get(pane)?.binding.as_ref()?.tab_id().to_string();
        let tooltip = label.clone();
        Some(
            div()
                .id(("tab-password-prompt-badge", card))
                .debug_selector(move || format!("tab-password-prompt-badge-{session_tab_id}"))
                .flex_none()
                .flex()
                .items_center()
                .aria_label(label)
                .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                .child(icon(KEY_ROUND, color, 12.0)),
        )
    }

    /// Whether any pane of the card waits at a password prompt.
    pub(in crate::app::window) fn password_prompt_waiting(&self, pane_ids: &[usize]) -> bool {
        self.waiting_password_pane(pane_ids).is_some()
    }

    /// The first pane of the card waiting at a prompt, and whether Caps Lock
    /// is on for it. `pane_ids` lists the card's panes, its focused one first.
    fn waiting_password_pane(&self, pane_ids: &[usize]) -> Option<(usize, bool)> {
        pane_ids.iter().copied().find_map(|pane| {
            let tab = self.tabs.get(pane)?;
            let binding = tab.binding.as_ref()?;
            (binding.is_ssh() && binding.password_prompt())
                .then(|| (pane, tab.password_prompt.caps_lock()))
        })
    }

    /// The serialized chord the fill action is bound to, formatted for the platform.
    fn fill_shortcut(&self) -> Option<String> {
        let chord = self
            .factory
            .keymap
            .chord_for(KeymapActionId::TerminalFillSavedPassword)?;
        Some(format_chord(&chord, cfg!(target_os = "macos")))
    }
}

/// The title and source line the bar shows for one offer.
fn bar_text(
    prototype: &Prototype,
    cx: &App,
    state: &SavedPasswordPromptState,
    connection: Option<&PtyConnectionOptions>,
) -> Option<(String, String)> {
    match state {
        SavedPasswordPromptState::Rejected { .. } => Some((
            prototype.saved_password_text(cx, keys::connection::SUDO_AUTOFILL_REJECTED_TITLE),
            prototype.saved_password_text(cx, keys::connection::SUDO_AUTOFILL_REJECTED_DESCRIPTION),
        )),
        SavedPasswordPromptState::Available { user, source, .. } => {
            let title = match user.as_deref().filter(|user| !user.is_empty()) {
                Some(user) => {
                    let arguments = [("user", ArgumentValue::Text(user))];
                    prototype.saved_password_text_with(
                        cx,
                        TranslationRequest::new(keys::connection::SUDO_AUTOFILL_PROMPT_FOR_USER)
                            .arguments(&arguments),
                    )
                }
                None => prototype
                    .saved_password_text(cx, keys::connection::SUDO_AUTOFILL_PROMPT_GENERIC),
            };
            let profile = connection
                .and_then(|connection| connection.profile_name.clone())
                .unwrap_or_default();
            let target = connection.map_or_else(String::new, |connection| {
                connection_display(prototype.ui.locale.read(cx), connection)
            });
            let key = match source {
                SudoPasswordSource::Sudo => keys::connection::SUDO_AUTOFILL_SOURCE_SUDO,
                SudoPasswordSource::Login => keys::connection::SUDO_AUTOFILL_SOURCE_LOGIN,
            };
            let arguments = [
                ("profile", ArgumentValue::Text(&profile)),
                ("target", ArgumentValue::Text(&target)),
            ];
            let description = prototype
                .saved_password_text_with(cx, TranslationRequest::new(key).arguments(&arguments));
            Some((title, description))
        }
        SavedPasswordPromptState::Manual { .. } => None,
    }
}

/// The primary button that sends the saved password.
fn fill_button(label: &str, shortcut: Option<&str>, theme: Theme) -> Stateful<Div> {
    let mut button = div()
        .id(FILL_ID)
        .debug_selector(|| FILL_ID.to_string())
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .h(px(30.0))
        .px(px(8.0))
        .rounded(px(4.0))
        .bg(hsla(theme.colors.primary, 1.0))
        .text_color(hsla(theme.colors.primary_foreground, 1.0))
        .text_size(px(12.0))
        .font_weight(FontWeight(600.0))
        .cursor_pointer()
        .role(Role::Button)
        .aria_label(label.to_string())
        .hover(move |style| style.bg(hsla(theme.colors.primary, 0.9)))
        .active(move |style| style.bg(hsla(theme.colors.primary, 0.76)))
        .child(label.to_string());
    if let Some(shortcut) = shortcut {
        button = button.child(
            div()
                .px(px(4.0))
                .rounded(px(3.0))
                .bg(hsla(theme.colors.primary_foreground, 0.16))
                .text_size(px(10.0))
                .child(shortcut.to_string()),
        );
    }
    button
}

/// The icon button that closes the offer.
fn dismiss_button(label: &str, theme: Theme) -> Stateful<Div> {
    let tooltip = label.to_string();
    div()
        .id(DISMISS_ID)
        .debug_selector(|| DISMISS_ID.to_string())
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .w(px(30.0))
        .h(px(30.0))
        .rounded(px(4.0))
        .cursor_pointer()
        .role(Role::Button)
        .aria_label(label.to_string())
        .hover(move |style| style.bg(hsla(theme.colors.muted, 1.0)))
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
        .action_icon(X, hsla(theme.colors.muted_foreground, 1.0), 14.0)
}
