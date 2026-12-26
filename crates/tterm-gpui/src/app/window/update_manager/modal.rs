//! The update available / downloaded modal.
//!
//! It is the window-level dialog `AppUpdateManager.tsx` mounts: the update is
//! announced above every page, the release notes scroll inside the card, and
//! the footer either downloads the release or installs the one already on
//! disk. Closing it only remembers the `status:version` the user answered, so
//! the same release does not ask again while a new one still does.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, FontWeight, InteractiveElement, KeyDownEvent, MouseButton, ParentElement,
    Role, Stateful, StatefulInteractiveElement, Styled, div, px,
};
use tterm_core::i18n::keys;
use tterm_core::updater::state::UpdateStatus;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::surface::{
    modal_border, modal_foreground, modal_recessed_surface, modal_scrim, modal_shadow,
    modal_surface, modal_viewport_frame,
};
use tterm_ui::tokens::gpui::hsla;

use super::UpdateManager;
use crate::settings::updates::release_notes::{OpenUrl, render_release_notes};

/// The scrim, the card and the controls a window test looks up.
pub(super) const OVERLAY_ID: &str = "update-manager-overlay";
pub(super) const DIALOG_ID: &str = "update-manager-dialog";
pub(super) const TITLE_ID: &str = "update-manager-title";
pub(super) const DESCRIPTION_ID: &str = "update-manager-description";
pub(super) const RELEASE_NOTES_ID: &str = "update-manager-release-notes";
pub(super) const CLOSE_ID: &str = "update-manager-close";
pub(super) const DOWNLOAD_ID: &str = "update-manager-download";
pub(super) const INSTALL_ID: &str = "update-manager-install";

/// The card's `sm:max-w-[620px]`.
const CARD_WIDTH: f32 = 620.0;
const CARD_PADDING: f32 = 24.0;
const CARD_RADIUS: f32 = 8.0;
/// `max-h-72` of the reference notes box.
const NOTES_MAX_HEIGHT: f32 = 288.0;

impl UpdateManager {
    /// The centred scrim and card, or nothing while the modal is closed.
    pub(crate) fn modal_element(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.modal_visible() {
            return None;
        }
        Some(
            div()
                .id(OVERLAY_ID)
                .debug_selector(|| OVERLAY_ID.to_string())
                .absolute()
                .inset_0()
                .occlude()
                .bg(modal_scrim(self.theme))
                .child(modal_viewport_frame(self.card(cx)))
                .into_any_element(),
        )
    }

    /// Whether the modal names the current release and still waits for an
    /// answer, exactly like `shouldShowUpdateDialog` in `AppUpdateManager.tsx`.
    pub(crate) fn modal_visible(&self) -> bool {
        let status = self.state.status;
        let announces = (status == UpdateStatus::Available && !self.auto_download)
            || status == UpdateStatus::Downloaded;
        announces && self.dismissed_modal_key.as_deref() != Some(self.status_key().as_str())
    }

    /// Forgets the dismissal of the current release and reopens the modal when
    /// the updater still waits for an answer. Returns whether it is now shown.
    pub(in crate::app::window) fn reopen_modal(&mut self, cx: &mut Context<Self>) -> bool {
        self.dismissed_modal_key = None;
        if !self.modal_visible() {
            return false;
        }
        cx.notify();
        true
    }

    /// Handles one key while the modal is open.
    ///
    /// Escape closes it; every other key stays with whatever the window shows
    /// behind it. Returns whether the modal owned the key.
    pub(crate) fn handle_modal_key(
        &mut self,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.modal_visible() {
            return false;
        }
        if event.keystroke.key.as_str() == "escape" {
            self.close_modal(cx);
        }
        true
    }

    /// Closes the modal for the release it names.
    fn close_modal(&mut self, cx: &mut Context<Self>) {
        self.dismissed_modal_key = Some(self.status_key());
        cx.notify();
    }

    /// The status and version the dismissal remembers.
    fn status_key(&self) -> String {
        format!(
            "{:?}:{}",
            self.state.status,
            self.state.latest_version.as_deref().unwrap_or_default()
        )
    }

    /// The dialog card: the header, the notes box and the footer actions.
    fn card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.theme.colors;
        let downloaded = self.state.status == UpdateStatus::Downloaded;
        let version = self.state.latest_version.as_deref();
        let title = self.text(
            cx,
            if downloaded {
                keys::updates::DOWNLOADED_TITLE
            } else {
                keys::updates::AVAILABLE_TITLE
            },
        );
        let description = self.version_text(
            cx,
            if downloaded {
                keys::updates::DOWNLOADED_DESC
            } else {
                keys::updates::AVAILABLE_DESC
            },
            version,
        );
        let notes = self
            .state
            .notes
            .as_deref()
            .map(str::trim)
            .filter(|notes| !notes.is_empty());
        let close = self.footer_button(
            CLOSE_ID,
            self.text(cx, keys::COMMON_CLOSE),
            Variant::Outline,
            |manager, cx| manager.close_modal(cx),
            cx,
        );
        let primary = if downloaded {
            self.footer_button(
                INSTALL_ID,
                self.text(cx, keys::updates::INSTALL),
                Variant::Default,
                |manager, cx| {
                    manager.close_modal(cx);
                    manager.install_downloaded(manager.state.channel, cx);
                },
                cx,
            )
        } else {
            self.footer_button(
                DOWNLOAD_ID,
                self.text(cx, keys::updates::DOWNLOAD_INSTALL),
                Variant::Default,
                |manager, cx| {
                    manager.close_modal(cx);
                    manager.download_and_install(cx);
                },
                cx,
            )
        };
        div()
            .id(DIALOG_ID)
            .debug_selector(|| DIALOG_ID.to_string())
            .role(Role::Dialog)
            .flex()
            .flex_col()
            .w(px(CARD_WIDTH))
            .max_w_full()
            .min_w_0()
            .max_h_full()
            .min_h_0()
            .gap(px(16.0))
            .p(px(CARD_PADDING))
            .rounded(px(CARD_RADIUS))
            .border(px(1.0))
            .border_color(modal_border(self.theme, false))
            .bg(modal_surface(self.theme))
            .text_color(modal_foreground(self.theme))
            .shadow(modal_shadow(self.theme))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .id(TITLE_ID)
                            .debug_selector(|| TITLE_ID.to_string())
                            .text_size(px(16.0))
                            .line_height(px(20.0))
                            .font_weight(FontWeight(600.0))
                            .aria_label(title.clone())
                            .child(title),
                    )
                    .child(
                        div()
                            .id(DESCRIPTION_ID)
                            .debug_selector(|| DESCRIPTION_ID.to_string())
                            .whitespace_normal()
                            .text_size(px(12.0))
                            .line_height(px(18.0))
                            .text_color(hsla(colors.muted_foreground, 1.0))
                            .aria_label(description.clone())
                            .child(description),
                    ),
            )
            .children(notes.map(|notes| self.release_notes(notes, cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(close)
                    .child(primary),
            )
    }

    /// The bordered box around the scrollable release notes.
    fn release_notes(&self, notes: &str, cx: &mut Context<Self>) -> AnyElement {
        let colors = self.theme.colors;
        let heading = self.text(cx, keys::updates::RELEASE_NOTES);
        let open = Rc::clone(&self.open_url);
        let on_open_url: OpenUrl = Rc::new(move |url, _window, cx| open(url.to_string(), cx));
        let typography = tterm_ui::tokens::ui_scale::UiTypography::default();
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(12.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .bg(modal_recessed_surface(self.theme))
            .child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .font_weight(FontWeight(500.0))
                    .child(heading),
            )
            .child(ScrollContainer::with_vertical_scrollbar(
                "update-manager-release-notes-scroll",
                div()
                    .id("update-manager-release-notes-scroll")
                    .max_h(px(NOTES_MAX_HEIGHT))
                    .child(render_release_notes(
                        notes,
                        RELEASE_NOTES_ID,
                        self.theme,
                        typography,
                        on_open_url,
                    )),
            ))
            .into_any_element()
    }

    /// One footer button wired to an action on this entity.
    fn footer_button(
        &self,
        id: &'static str,
        label: String,
        variant: Variant,
        action: impl Fn(&mut UpdateManager, &mut Context<UpdateManager>) + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui_kit::Div> {
        button(
            id,
            "",
            variant,
            ButtonSize::Sm,
            ButtonState::default(),
            self.theme,
        )
        .debug_selector(move || id.to_string())
        .role(Role::Button)
        .aria_label(label.clone())
        .on_click(cx.listener(move |manager, _event, _window, cx| {
            action(manager, cx);
        }))
        .child(label)
    }
}
