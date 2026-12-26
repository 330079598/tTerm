use gpui_kit::base::FocusTrapElement;
use gpui_kit::component::input::InputState;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Context, Div, Element, ElementId, Entity, FocusHandle, FontWeight,
    GlobalElementId, InspectorElementId, IntoElement, KeyDownEvent, LayoutId, MouseButton, Pixels,
    Role, Stateful, Window, accesskit, div, px,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{TRIANGLE_ALERT, X, icon};
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::components::surface::{
    modal_border, modal_close_hover, modal_destructive_badge_bg, modal_foreground, modal_scrim,
    modal_shadow, modal_surface, modal_viewport_frame,
};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::{
    AUTO_SAVE_BUTTON_ID, BACKUP_NOW_BUTTON_ID, BACKUP_VIEW_ID, BackupCategory,
    CONFIRMATION_CLOSE_ID, CONFIRMATION_ID, CONFIRMATION_TRAP_ID, DataMigrationSetting, ERROR_ID,
    EXPORT_BUTTON_ID, HISTORY_VIEW_ID, IMPORT_BUTTON_ID, IMPORT_VIEW_ID, MigrationView, NOTICE_ID,
    PAGE_ID, PendingConfirmation, SYNC_NOW_BUTTON_ID, SYNC_RESET_BUTTON_ID, SyncCategory,
    WEBDAV_SAVE_BUTTON_ID, WEBDAV_TEST_BUTTON_ID, WEBDAV_UPLOAD_BUTTON_ID, WEBDAV_VIEW_ID,
};

pub(super) fn render(
    page: &mut DataMigrationSetting,
    cx: &mut Context<DataMigrationSetting>,
) -> AnyElement {
    let colors = page.theme.colors;
    let title = page.text(cx, keys::DATA_MIGRATION_TITLE);
    let description = page.text(cx, keys::DATA_MIGRATION_DESCRIPTION);
    let verification = page.verification_card(cx);
    let body = match page.active_view {
        MigrationView::Backup => page.backup_view(cx).into_any_element(),
        MigrationView::WebDav => page.webdav_view(cx).into_any_element(),
        MigrationView::Import => page.import_view(cx).into_any_element(),
        MigrationView::History => page.history_view(cx).into_any_element(),
    };
    let content = div()
        .id(PAGE_ID)
        .debug_selector(|| PAGE_ID.to_string())
        .flex()
        .flex_col()
        .gap(px(16.0))
        .text_color(hsla(colors.foreground, 1.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .line_height(px(18.0))
                        .font_weight(FontWeight(600.0))
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(description),
                ),
        )
        .child(page.view_tabs(cx))
        .children(page.notice(cx))
        .children(verification)
        .child(body);
    content.into_any_element()
}

/// The confirmation modal the settings page mounts above its scroll view.
pub(super) fn dialog(
    page: &mut DataMigrationSetting,
    cx: &mut Context<DataMigrationSetting>,
) -> Option<AnyElement> {
    page.confirmation_modal(cx)
}

impl DataMigrationSetting {
    fn view_tabs(&mut self, cx: &mut Context<Self>) -> Div {
        let colors = self.theme.colors;
        let mut tabs = div().flex().flex_wrap().gap(px(4.0));
        for view in MigrationView::ALL {
            let selected = self.active_view == view;
            let label = self.text(cx, view.label_key());
            let id = view.id();
            tabs = tabs.child(
                div()
                    .id(id)
                    .debug_selector(move || id.to_string())
                    .h(px(32.0))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .role(Role::Tab)
                    .aria_selected(selected)
                    .aria_label(label.clone())
                    .text_size(px(12.0))
                    .font_weight(FontWeight(if selected { 600.0 } else { 400.0 }))
                    .text_color(hsla(
                        if selected {
                            colors.foreground
                        } else {
                            colors.muted_foreground
                        },
                        1.0,
                    ))
                    .when(selected, |tab| tab.bg(hsla(colors.muted, 1.0)))
                    .when(!selected, |tab| {
                        tab.hover(|style| style.bg(hsla(colors.muted, 0.6)))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_view(view, window, cx);
                    }))
                    .child(label),
            );
        }
        tabs
    }

    fn notice(&mut self, _cx: &mut Context<Self>) -> Option<Div> {
        if self.error.is_none() && self.notice.is_none() {
            return None;
        }
        let colors = self.theme.colors;
        let mut messages = div().flex().flex_col().gap(px(8.0));
        if let Some(error) = &self.error {
            messages = messages.child(
                div()
                    .id(ERROR_ID)
                    .debug_selector(|| ERROR_ID.to_string())
                    .p(px(10.0))
                    .rounded(px(6.0))
                    .border(px(1.0))
                    .border_color(hsla(colors.destructive, 0.5))
                    .bg(hsla(colors.destructive, 0.1))
                    .text_size(px(12.0))
                    .text_color(hsla(colors.destructive, 1.0))
                    .child(error.clone()),
            );
        }
        if let Some(notice) = &self.notice {
            messages = messages.child(
                div()
                    .id(NOTICE_ID)
                    .debug_selector(|| NOTICE_ID.to_string())
                    .p(px(10.0))
                    .rounded(px(6.0))
                    .border(px(1.0))
                    .border_color(hsla(colors.success, 0.5))
                    .bg(hsla(colors.success, 0.1))
                    .text_size(px(12.0))
                    .text_color(tterm_ui::tinted_status_foreground(
                        self.theme,
                        colors.success,
                        colors.success_foreground,
                    ))
                    .child(notice.clone()),
            );
        }
        Some(messages)
    }

    fn verification_card(&mut self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let method = self.pending_verification.as_ref()?.method;
        if method != super::VerificationMethod::MasterPassword {
            return None;
        }
        let input = self
            .inputs
            .as_ref()
            .map(|inputs| inputs.verification_password.clone())?;
        let colors = self.theme.colors;
        Some(
            card(self.theme)
                .id("settings-data-migration-verification")
                .border_color(hsla(colors.warning, 0.6))
                .bg(hsla(colors.warning, 0.08))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(FontWeight(600.0))
                        .child(self.text(cx, keys::USER_VERIFICATION_TITLE)),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(self.text(cx, keys::USER_VERIFICATION_SENSITIVE_DESC)),
                )
                .child(field(
                    self.theme,
                    self.text(cx, keys::SECRET_STORAGE_MASTER_PASSWORD),
                    text_input(self.theme, &input, self.busy.is_some()),
                ))
                .child(
                    div()
                        .flex()
                        .gap(px(6.0))
                        .child(action_button(
                            self.theme,
                            "settings-data-migration-verification-cancel",
                            self.text(cx, keys::COMMON_CANCEL),
                            Variant::Outline,
                            self.busy.is_some(),
                            cx,
                            |this, window, cx| this.cancel_verification(window, cx),
                        ))
                        .child(action_button(
                            self.theme,
                            "settings-data-migration-verification-submit",
                            self.text(cx, keys::USER_VERIFICATION_VERIFY),
                            Variant::Default,
                            self.busy.is_some() || input.read(cx).value().is_empty(),
                            cx,
                            |this, window, cx| this.submit_verification(window, cx),
                        )),
                ),
        )
    }
}

mod backup;
mod common;
mod history;
mod import;
mod sync;
mod vault;
mod webdav;
mod webdav_remote;

use self::common::*;

impl DataMigrationSetting {
    fn confirmation_modal(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pending = self.confirmation.as_ref()?;
        let theme = self.theme.with_card_alpha(1.0);
        let colors = theme.colors;
        let title = self.text(cx, confirmation_title_key(pending));
        let description = self.confirmation_text(cx)?;
        let confirm_label = self.text(cx, confirmation_confirm_key(pending));
        let cancel_label = self.text(cx, keys::COMMON_CANCEL);
        let close_label = self.text(cx, keys::COMMON_CLOSE);
        let busy = self.busy.is_some();
        let header = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .pr(px(20.0))
            .text_size(px(18.0))
            .line_height(px(22.0))
            .font_weight(FontWeight(600.0))
            .child(
                div()
                    .size(px(24.0))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.0))
                    .bg(modal_destructive_badge_bg(theme))
                    .child(icon(TRIANGLE_ALERT, hsla(colors.destructive, 1.0), 14.0)),
            )
            .child(title.clone());
        let footer = confirmation_footer(theme, cancel_label, confirm_label, busy, cx);
        let close = confirmation_close_button(theme, close_label, busy, cx);
        let card = div()
            .id(CONFIRMATION_ID)
            .debug_selector(|| CONFIRMATION_ID.to_string())
            .relative()
            .role(Role::AlertDialog)
            .aria_label(title)
            .aria_description(description.clone())
            .w(px(448.0))
            .max_w_full()
            .max_h_full()
            .min_w_0()
            .min_h_0()
            .p(px(24.0))
            .flex()
            .flex_col()
            .gap(px(16.0))
            .rounded(px(8.0))
            .border(px(1.0))
            .border_color(modal_border(theme, true))
            .bg(modal_surface(theme))
            .text_color(modal_foreground(theme))
            .shadow(modal_shadow(theme))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(header)
            .child(confirmation_description(theme, description))
            .child(footer)
            .child(close);
        let focus = self.confirmation_focus.clone();
        let trapped = card.focus_trap(CONFIRMATION_TRAP_ID, &focus);
        let focused = FocusOnMount::new(trapped, focus);
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .bg(modal_scrim(theme))
                .capture_key_down(cx.listener(Self::confirmation_key))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        if this.busy.is_none() {
                            this.cancel_confirmation(cx);
                        }
                    }),
                )
                .child(modal_viewport_frame(
                    div()
                        .max_w_full()
                        .max_h_full()
                        .min_w_0()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .child(focused),
                ))
                .into_any_element(),
        )
    }

    /// Escape keeps the data unchanged, Enter runs the confirmed action.
    fn confirmation_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.confirmation.is_none() {
            return;
        }
        match event.keystroke.key.as_str() {
            "escape" => {
                window.prevent_default();
                cx.stop_propagation();
                if self.busy.is_none() {
                    self.cancel_confirmation(cx);
                }
            }
            "enter" => {
                window.prevent_default();
                cx.stop_propagation();
                if self.busy.is_none() {
                    self.confirm_pending(window, cx);
                }
            }
            _ => {}
        }
    }

    fn confirmation_text(&self, cx: &App) -> Option<String> {
        self.import_confirmation_text(cx)
            .or_else(|| self.history_confirmation_text(cx))
            .or_else(|| self.remote_confirmation_text(cx))
            .or_else(|| self.sync_confirmation_text(cx))
    }
}

fn confirmation_title_key(pending: &PendingConfirmation) -> TranslationKey {
    match pending {
        PendingConfirmation::DeleteHistory { .. }
        | PendingConfirmation::DeleteRemote { .. }
        | PendingConfirmation::DeleteRemoteSelected { .. } => keys::COMMON_DELETE,
        PendingConfirmation::ClearWebDav => keys::DATA_MIGRATION_WEBDAV_CLEAR,
        PendingConfirmation::ResetSync => keys::DATA_MIGRATION_SYNC_RESET,
        PendingConfirmation::Import => keys::DATA_MIGRATION_IMPORT_ACTION,
    }
}

fn confirmation_confirm_key(pending: &PendingConfirmation) -> TranslationKey {
    match pending {
        PendingConfirmation::DeleteHistory { .. }
        | PendingConfirmation::DeleteRemote { .. }
        | PendingConfirmation::DeleteRemoteSelected { .. } => keys::COMMON_DELETE,
        PendingConfirmation::ClearWebDav
        | PendingConfirmation::ResetSync
        | PendingConfirmation::Import => keys::COMMON_OK,
    }
}

fn confirmation_description(theme: Theme, description: String) -> Div {
    let mut block = div()
        .flex()
        .flex_col()
        .w_full()
        .text_size(px(14.0))
        .line_height(px(20.0))
        .text_color(hsla(theme.colors.muted_foreground, 1.0));
    for line in description.split('\n') {
        block = block.child(
            div()
                .min_h(px(20.0))
                .whitespace_normal()
                .child(line.to_owned()),
        );
    }
    block
}

fn confirmation_footer(
    theme: Theme,
    cancel_label: String,
    confirm_label: String,
    busy: bool,
    cx: &mut Context<DataMigrationSetting>,
) -> Div {
    let state = ButtonState {
        disabled: busy,
        ..ButtonState::default()
    };
    let mut cancel = button(
        "settings-data-migration-confirm-cancel",
        cancel_label.clone(),
        Variant::Outline,
        ButtonSize::Default,
        state,
        theme,
    )
    .debug_selector(|| "settings-data-migration-confirm-cancel".to_string())
    .role(Role::Button)
    .aria_label(cancel_label);
    if !busy {
        cancel = cancel.on_click(cx.listener(|this, _, _, cx| this.cancel_confirmation(cx)));
    }
    let mut confirm = button(
        "settings-data-migration-confirm-ok",
        confirm_label.clone(),
        Variant::Destructive,
        ButtonSize::Default,
        state,
        theme,
    )
    .debug_selector(|| "settings-data-migration-confirm-ok".to_string())
    .role(Role::Button)
    .aria_label(confirm_label);
    if !busy {
        confirm =
            confirm.on_click(cx.listener(|this, _, window, cx| this.confirm_pending(window, cx)));
    }
    div()
        .flex()
        .justify_end()
        .gap(px(8.0))
        .child(cancel)
        .child(confirm)
}

fn confirmation_close_button(
    theme: Theme,
    label: String,
    busy: bool,
    cx: &mut Context<DataMigrationSetting>,
) -> Stateful<Div> {
    let colors = theme.colors;
    let hover_background = modal_close_hover(theme);
    let tooltip_label = label.clone();
    div()
        .id(CONFIRMATION_CLOSE_ID)
        .debug_selector(|| CONFIRMATION_CLOSE_ID.to_string())
        .absolute()
        .top(px(16.0))
        .right(px(16.0))
        .p(px(4.0))
        .rounded(px(4.0))
        .opacity(0.7)
        .cursor_pointer()
        .role(Role::Button)
        .aria_label(label)
        .hover(move |style| style.opacity(1.0).bg(hover_background))
        .tooltip(move |window, cx| Tooltip::new(tooltip_label.clone()).build(window, cx))
        .on_click(cx.listener(move |this, _, _, cx| {
            if !busy {
                this.cancel_confirmation(cx);
            }
        }))
        .child(icon(X, hsla(colors.foreground, 1.0), 16.0))
}

/// Focuses the confirmation card when it mounts so Escape and Enter reach the
/// modal even when the page's action button was not focusable.
struct FocusOnMount<E> {
    inner: E,
    focus: FocusHandle,
}

impl<E> FocusOnMount<E> {
    fn new(inner: E, focus: FocusHandle) -> Self {
        Self { inner, focus }
    }
}

impl<E: Element> Element for FocusOnMount<E> {
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = E::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        self.inner.id()
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.inner.source_location()
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.inner.request_layout(id, inspector, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        if !self.focus.contains_focused(window, cx) && !self.focus.is_focused(window) {
            let focus = self.focus.clone();
            window.defer(cx, move |window, cx| focus.focus(window, cx));
        }
        self.inner
            .prepaint(id, inspector, bounds, layout, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.inner
            .paint(id, inspector, bounds, layout, prepaint, window, cx);
    }

    fn a11y_role(&self) -> Option<Role> {
        self.inner.a11y_role()
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        self.inner.write_a11y_info(node);
    }

    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut gpui_kit::A11ySubtreeBuilder,
    ) {
        self.inner.a11y_synthetic_children(prepaint, builder);
    }
}
