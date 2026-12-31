//! The tab's chrome: the header and its buttons, the code area, and the bands
//! that report a failed load or a pending close.
//!
//! Nothing here changes the file. Every button calls a method that lives with
//! the tab's state in the parent module, so this module only turns that state
//! into elements.

use gpui_kit::component::input::Editor;
use gpui_kit::component::select::Select;
use gpui_kit::component::{Sizable, Size};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, FontWeight, Role, Stateful, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{ROTATE_CCW, SAVE};
use tterm_ui::components::spinner::spinner;
use tterm_ui::tokens::gpui::hsla;

use super::language;
use super::{
    REMOTE_EDITOR_EDITOR_ID, REMOTE_EDITOR_LANGUAGE_ID, REMOTE_EDITOR_RELOAD_ID,
    REMOTE_EDITOR_SAVE_ID, RemoteFileEditorView,
};
use crate::sftp_drawer::edit_state::RemoteFileEditStatus;

/// The size of the icons in the header's buttons.
const ICON_SIZE: f32 = 14.0;
/// The size of the code and of the line that stands in for it while loading.
const CODE_TEXT_SIZE: f32 = 13.0;
/// The size of the root badge beside the file's name.
const BADGE_TEXT: f32 = 11.0;

impl RemoteFileEditorView {
    /// Translates one label in the window's current language.
    pub(super) fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale
            .read(cx)
            .text(key)
            .unwrap_or_else(|_| key.as_str().to_owned())
    }

    /// Whether the save button may write the file: it needs changes the
    /// server does not have and a version to write over.
    fn can_save(&self) -> bool {
        self.state.is_dirty()
            && !self.state.loading
            && !self.state.saving
            && self.state.baseline.is_some()
    }

    /// The header's buttons, which start a request on the tab's own file.
    fn tools(&self, cx: &mut Context<Self>) -> Div {
        let colors = self.theme.colors;
        let reload_label = self.text(cx, keys::sftp::REMOTE_EDITOR_RELOAD);
        let save_label = self.text(cx, keys::sftp::REMOTE_EDITOR_SAVE);
        let save_allowed = self.can_save();
        // A reload would race the save under way, so the button waits for it
        // just as it waits for the load it would replace.
        let reload_disabled = self.state.loading || self.state.saving;
        let mut reload = self
            .header_button(
                REMOTE_EDITOR_RELOAD_ID,
                &reload_label,
                Variant::Outline,
                reload_disabled,
            )
            .role(Role::Button)
            .aria_label(reload_label)
            .action_icon_if(
                !reload_disabled,
                ROTATE_CCW,
                hsla(colors.foreground, 1.0),
                ICON_SIZE,
            );
        if !reload_disabled {
            reload = reload
                .cursor_pointer()
                .on_click(cx.listener(|this, _, window, cx| this.reload(window, cx)));
        }
        let save_tooltip = self.save_tooltip(cx);
        let mut save = self
            .header_button(
                REMOTE_EDITOR_SAVE_ID,
                &save_label,
                Variant::Default,
                !save_allowed,
            )
            .role(Role::Button)
            .aria_label(save_label)
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(save_tooltip.clone()).build(window, cx)
            });
        if self.state.saving {
            save = save.child(spinner(
                "remote-editor-save-spinner",
                self.working_style,
                ICON_SIZE,
                hsla(colors.primary_foreground, 1.0),
            ));
        } else {
            save = save.action_icon_if(
                save_allowed,
                SAVE,
                hsla(colors.primary_foreground, 1.0),
                ICON_SIZE,
            );
        }
        if save_allowed {
            save = save
                .cursor_pointer()
                .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        }
        div()
            .flex()
            .flex_shrink(1.0)
            .min_w(px(0.0))
            .items_center()
            .gap(px(8.0))
            .child(self.status_pill(cx))
            .child(self.language_menu(cx))
            .child(reload)
            .child(save)
    }

    /// The searchable language menu beside the status pill. Its trigger and
    /// search field share the 32 px height and 14 px type of the reload and
    /// save buttons. It gives up width before those buttons on a narrow window.
    fn language_menu(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let locale = self.locale.read(cx);
        let label = language::language_label(locale);
        let search = language::language_search_placeholder(locale);
        div()
            .id(REMOTE_EDITOR_LANGUAGE_ID)
            .debug_selector(|| REMOTE_EDITOR_LANGUAGE_ID.to_owned())
            .w(px(148.0))
            .min_w(px(72.0))
            .h(px(32.0))
            .flex_shrink(1.0)
            .child(
                Select::new(&self.language_select)
                    .with_size(Size::Medium)
                    .h(px(32.0))
                    .text_size(px(14.0))
                    .rounded(px(6.0))
                    .accessibility_label(label)
                    .search_placeholder(search)
                    .menu_max_h(px(260.0)),
            )
    }

    /// One header button, faded while it does nothing.
    fn header_button(
        &self,
        id: &'static str,
        label: &str,
        variant: Variant,
        disabled: bool,
    ) -> Stateful<Div> {
        button(
            id,
            label.to_owned(),
            variant,
            ButtonSize::Sm,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(move || id.to_string())
        .flex_none()
        .opacity(if disabled { 0.5 } else { 1.0 })
    }

    /// The line that says whether the server has what the tab holds.
    fn status_pill(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let (text, color) = match self.state.status() {
            RemoteFileEditStatus::Saving => (
                self.text(cx, keys::sftp::REMOTE_EDITOR_SAVING),
                colors.primary,
            ),
            RemoteFileEditStatus::Loading => (
                self.text(cx, keys::sftp::REMOTE_EDITOR_LOADING_SHORT),
                colors.muted_foreground,
            ),
            RemoteFileEditStatus::Dirty => (
                self.text(cx, keys::sftp::REMOTE_EDITOR_UNSAVED),
                colors.warning,
            ),
            RemoteFileEditStatus::Saved => (
                self.text(cx, keys::sftp::REMOTE_EDITOR_SAVED),
                colors.success,
            ),
        };
        div()
            .id("remote-editor-status")
            .debug_selector(|| "remote-editor-status".to_owned())
            .flex_none()
            .min_w(px(84.0))
            .flex()
            .justify_end()
            .text_size(px(12.0))
            .text_color(hsla(color, 1.0))
            .child(text)
    }

    /// The file's name and path, the root badge and the tab's tools.
    pub(super) fn header(&self, cx: &mut Context<Self>) -> Div {
        let colors = self.theme.colors;
        let title = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .flex_1()
            .min_w(px(0.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .debug_selector(|| "remote-editor-title".to_owned())
                            .truncate()
                            .text_size(px(13.0))
                            .line_height(px(18.0))
                            .font_weight(FontWeight(600.0))
                            .child(self.header_title()),
                    )
                    .children(self.state.as_root.then(|| {
                        let label = self.text(cx, keys::sftp::SUDO_ROOT);
                        let tooltip = self.text(cx, keys::sftp::REMOTE_EDITOR_AS_ROOT);
                        div()
                            .id("remote-editor-root-badge")
                            .debug_selector(|| "remote-editor-root-badge".to_owned())
                            .flex_none()
                            .px(px(6.0))
                            .rounded(px(4.0))
                            .bg(hsla(colors.destructive, 0.15))
                            .text_size(px(BADGE_TEXT))
                            .font_weight(FontWeight(600.0))
                            .text_color(hsla(colors.destructive, 1.0))
                            .child(label)
                            .tooltip(move |window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(tooltip.clone())
                                    .build(window, cx)
                            })
                    })),
            )
            .child({
                let subtitle = self.subtitle();
                let tooltip = subtitle.clone();
                div()
                    .id("remote-editor-path")
                    .debug_selector(|| "remote-editor-path".to_owned())
                    .truncate()
                    .text_size(px(11.0))
                    .line_height(px(15.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(subtitle)
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(tooltip.clone())
                            .build(window, cx)
                    })
            });
        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .px(px(16.0))
            .py(px(10.0))
            .border_b(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .child(title)
            .child(self.tools(cx))
    }

    /// The loading line, or the code itself.
    pub(super) fn body(&self, cx: &mut Context<Self>) -> Div {
        let colors = self.theme.colors;
        let body = div().min_h(px(0.0)).flex_1().flex().flex_col();
        if self.state.loading {
            return body.items_center().justify_center().child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(spinner(
                        "remote-editor-loading-spinner",
                        self.working_style,
                        ICON_SIZE,
                        hsla(colors.muted_foreground, 1.0),
                    ))
                    .child(
                        div()
                            .text_size(px(CODE_TEXT_SIZE))
                            .text_color(hsla(colors.muted_foreground, 1.0))
                            .child(self.text(cx, keys::sftp::REMOTE_EDITOR_LOADING)),
                    ),
            );
        }
        body.child(
            div()
                .id(REMOTE_EDITOR_EDITOR_ID)
                .debug_selector(|| REMOTE_EDITOR_EDITOR_ID.to_owned())
                .flex_1()
                .min_h(px(0.0))
                .child(
                    Editor::new(&self.editor)
                        .size_full()
                        .appearance(false)
                        .text_size(px(CODE_TEXT_SIZE)),
                ),
        )
    }

    /// The Keep/Discard question a close with unsaved changes shows below
    /// the text, or `None` when no close waits for an answer.
    pub(super) fn close_guard(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if !self.state.confirm_close {
            return None;
        }
        let colors = self.theme.colors;
        let title = self.text(cx, keys::sftp::REMOTE_EDITOR_CLOSE_UNSAVED_TITLE);
        let description = self.text(cx, keys::sftp::REMOTE_EDITOR_CLOSE_UNSAVED_DESCRIPTION);
        let keep_label = self.text(cx, keys::sftp::REMOTE_EDITOR_CLOSE_UNSAVED_KEEP);
        let discard_label = self.text(cx, keys::sftp::REMOTE_EDITOR_CLOSE_UNSAVED_CONFIRM);
        let keep = button(
            "remote-editor-close-keep",
            keep_label.clone(),
            Variant::Outline,
            ButtonSize::Sm,
            ButtonState::default(),
            self.theme,
        )
        .debug_selector(|| "remote-editor-close-keep".to_owned())
        .role(Role::Button)
        .aria_label(keep_label)
        .cursor_pointer()
        .on_click(cx.listener(|this, _, _, cx| this.cancel_close(cx)));
        let close = self.close.clone();
        let discard = button(
            "remote-editor-close-discard",
            discard_label.clone(),
            Variant::Destructive,
            ButtonSize::Sm,
            ButtonState::default(),
            self.theme,
        )
        .debug_selector(|| "remote-editor-close-discard".to_owned())
        .role(Role::Button)
        .aria_label(discard_label)
        .cursor_pointer()
        .on_click(cx.listener(move |_, _, window, cx| (close)(window, cx)));
        Some(
            div()
                .id("remote-editor-close-guard")
                .debug_selector(|| "remote-editor-close-guard".to_owned())
                .flex_none()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .px(px(16.0))
                .py(px(10.0))
                .border_t(px(1.0))
                .border_color(hsla(colors.border, 1.0))
                .bg(hsla(colors.warning, 0.12))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .flex_1()
                        .min_w(px(0.0))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(FontWeight(600.0))
                                .text_color(tterm_ui::tinted_status_foreground(
                                    self.theme,
                                    colors.warning,
                                    colors.warning_foreground,
                                ))
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .line_height(px(16.0))
                                .text_color(hsla(colors.muted_foreground, 1.0))
                                .child(description),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(8.0))
                        .child(keep)
                        .child(discard),
                ),
        )
    }

    /// The band that shows why the last load or save failed.
    pub(super) fn error_strip(&self) -> Option<Stateful<Div>> {
        let message = self.state.error.clone()?;
        let colors = self.theme.colors;
        Some(
            div()
                .id("remote-editor-error")
                .debug_selector(|| "remote-editor-error".to_owned())
                .flex_none()
                .role(Role::Alert)
                .px(px(16.0))
                .py(px(8.0))
                .border_b(px(1.0))
                .border_color(hsla(colors.border, 1.0))
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(hsla(colors.destructive, 1.0))
                .child(message),
        )
    }
}
