//! The Port Forwarding page.
//!
//! The data entity owns loading, polling and the last live status; this view
//! renders one snapshot and the dialogs and card actions that change it. The
//! interactive state lives in sibling modules so this shell stays a layout.

mod card;
mod card_actions;
mod format;
mod route;
#[cfg(test)]
mod test_access;
#[cfg(test)]
mod visual_tests;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, FocusHandle, FontWeight, Role, Stateful, Window, div, px,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{PLUS, WAYPOINTS, icon};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::toast::ToastVariant;
use tterm_ui::tokens::color::Hsl;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use self::format::now_unix_ms;
use crate::locale::Locale;

use super::confirm::TunnelConfirmState;
use super::credentials::TunnelCredentialsModalState;
use super::data::{TunnelPageModel, TunnelPageState};
use super::editor::TunnelEditorState;
use super::operations::PageActions;
use super::{confirm_dialog, credentials_dialog, editor_dialog};
use crate::app::window::chrome::toast::ToastCenter;

/// The page root, usable by the route tests.
pub const TUNNEL_PAGE_ID: &str = "tunnel-page";
/// The bordered heading above the card list.
pub const TUNNEL_PAGE_HEADER_ID: &str = "tunnel-page-header";
/// The page title.
pub const TUNNEL_PAGE_TITLE_ID: &str = "tunnel-page-title";
/// The explanatory line under the title.
pub const TUNNEL_PAGE_DESCRIPTION_ID: &str = "tunnel-page-description";
/// The green count shown after the description while tunnels are running.
pub const TUNNEL_PAGE_RUNNING_COUNT_ID: &str = "tunnel-page-running-count";
/// The scrollable page body.
pub const TUNNEL_PAGE_CONTENT_ID: &str = "tunnel-page-content";
/// The card grid.
pub const TUNNEL_PAGE_LIST_ID: &str = "tunnel-page-list";
/// The visible loading state.
pub const TUNNEL_PAGE_LOADING_ID: &str = "tunnel-page-loading";
/// The visible load-failure state.
pub const TUNNEL_PAGE_ERROR_ID: &str = "tunnel-page-error";
/// The empty-state panel.
pub const TUNNEL_PAGE_EMPTY_ID: &str = "tunnel-page-empty";
/// The header's new-tunnel button.
pub const TUNNEL_PAGE_ADD_ID: &str = "tunnel-page-add";
/// The empty state's new-tunnel button, a second entry point for the editor.
pub const TUNNEL_PAGE_EMPTY_ADD_ID: &str = "tunnel-page-empty-add";

const HEADER_PADDING_X: f32 = 24.0;
const HEADER_PADDING_Y: f32 = 15.0;
const CONTENT_PADDING: f32 = 24.0;
const EMPTY_MAX_WIDTH: f32 = 448.0;
const EMPTY_PADDING_Y: f32 = 64.0;

/// The entity the route log lists and the window renders.
pub struct TunnelPageView {
    locale: Entity<Locale>,
    pub(super) theme: Theme,
    pub(super) focus: FocusHandle,
    pub(super) actions: Option<PageActions>,
    pub(super) editor: Option<TunnelEditorState>,
    pub(super) credentials: Option<TunnelCredentialsModalState>,
    pub(super) confirm: Option<TunnelConfirmState>,
    pub(super) busy_rule_id: Option<String>,
    /// The window's toast stack, where a failed action and a copied address
    /// are announced. A snapshot-only page has none and stays silent.
    toast_center: Option<Entity<ToastCenter>>,
    /// Whether the page is rendered; a result that lands after it closes is
    /// dropped instead of reopening a dialog nobody asked for.
    pub(super) visible: bool,
    /// Whether the window blurs behind it, which makes the page ground clear.
    pub(super) window_blur: bool,
    /// The saved content opacity, used by page cards over the blur.
    pub(super) window_opacity_percent: u8,
}

impl TunnelPageView {
    /// Creates a view that reads translated labels from `locale`.
    ///
    /// The snapshot-only form leaves the card actions disabled; the window
    /// calls [`Self::with_actions`] so production can start and edit tunnels.
    pub fn new(locale: Entity<Locale>, theme: Theme, cx: &mut Context<Self>) -> Self {
        Self {
            locale,
            theme,
            focus: cx.focus_handle(),
            actions: None,
            editor: None,
            credentials: None,
            confirm: None,
            busy_rule_id: None,
            toast_center: None,
            visible: false,
            window_blur: false,
            window_opacity_percent: 100,
        }
    }

    /// Wires the page to the services and data its actions use.
    pub(super) fn with_actions(mut self, actions: PageActions) -> Self {
        self.actions = Some(actions);
        self
    }

    /// Whether the page can write; false only for a read-only snapshot.
    pub(super) fn is_interactive(&self) -> bool {
        self.actions.is_some()
    }

    /// Gives the page the keyboard so page and workspace shortcuts work.
    pub(super) fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
    }

    /// Marks the page shown or hidden; hiding drops every dialog so a typed
    /// secret never outlives the visit.
    pub(super) fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.visible = visible;
        if visible {
            return;
        }
        let had_state = self.editor.take().is_some();
        let had_state = self.credentials.take().is_some() || had_state;
        let had_state = self.confirm.take().is_some() || had_state;
        if had_state {
            cx.notify();
        }
    }

    /// Applies a theme without rebuilding the page entity.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        cx.notify();
    }

    /// Applies the window's saved blur and opacity to the page surfaces.
    pub fn set_window_appearance(
        &mut self,
        window_blur: bool,
        opacity_percent: u8,
        cx: &mut Context<Self>,
    ) {
        if self.window_blur == window_blur && self.window_opacity_percent == opacity_percent {
            return;
        }
        self.window_blur = window_blur;
        self.window_opacity_percent = opacity_percent;
        cx.notify();
    }

    /// Points the page at the window's toast stack.
    pub fn set_toast_center(&mut self, toast_center: Entity<ToastCenter>) {
        self.toast_center = Some(toast_center);
    }

    /// Pushes one toast to the window's stack, when the page has one.
    pub(super) fn push_toast(
        &self,
        variant: ToastVariant,
        title: String,
        description: Option<String>,
        cx: &mut App,
    ) {
        let Some(toast_center) = self.toast_center.as_ref() else {
            return;
        };
        toast_center.update(cx, |center, cx| {
            center.push(variant, title, description, cx);
        });
    }

    /// Reports a failed action as `useTunnelActions.ts` does: a destructive
    /// toast naming the action, with the service's message as its body.
    pub(super) fn report_action_error(&self, title_key: TranslationKey, error: &str, cx: &mut App) {
        let title = self.text(cx, title_key);
        self.push_toast(ToastVariant::Destructive, title, Some(error.to_owned()), cx);
    }

    /// Renders one loading, failure, empty or tunnel-list snapshot, with the
    /// open dialog above it.
    pub fn render_page(
        &self,
        model: &TunnelPageModel,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.theme.colors;
        let now = now_unix_ms();
        div()
            .id(TUNNEL_PAGE_ID)
            .track_focus(&self.focus)
            .debug_selector(|| TUNNEL_PAGE_ID.to_string())
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .when(!self.window_blur, |page| {
                page.bg(hsla(colors.background, 1.0))
            })
            .text_color(hsla(colors.foreground, 1.0))
            .child(self.header(model, cx))
            .child(ScrollContainer::with_vertical_scrollbar(
                TUNNEL_PAGE_CONTENT_ID,
                div()
                    .id(TUNNEL_PAGE_CONTENT_ID)
                    .debug_selector(|| TUNNEL_PAGE_CONTENT_ID.to_string())
                    .min_h(px(0.0))
                    .flex_1()
                    .p(px(CONTENT_PADDING))
                    .child(self.body(model, now, cx)),
            ))
            .children(self.dialog_layer(model, window, cx))
            .into_any_element()
    }

    /// The topmost open dialog, drawn over the page.
    fn dialog_layer(
        &self,
        model: &TunnelPageModel,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.credentials.is_some() {
            return Some(credentials_dialog::render(self, window, cx));
        }
        if self.confirm.is_some() {
            return Some(confirm_dialog::render(self, cx));
        }
        if self.editor.is_some() {
            return Some(editor_dialog::render(self, model, cx));
        }
        None
    }

    fn header(&self, model: &TunnelPageModel, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let title = self.text(cx, keys::tunnels::TITLE);
        let description = self.text(cx, keys::tunnels::DESCRIPTION);
        let mut summary = div()
            .flex()
            .flex_wrap()
            .items_baseline()
            .gap(px(8.0))
            .mt(px(2.0))
            .text_size(px(14.0))
            .line_height(px(19.0))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .child(description);
        if model.running_count > 0 {
            summary = summary.child(
                div()
                    .id(TUNNEL_PAGE_RUNNING_COUNT_ID)
                    .debug_selector(|| TUNNEL_PAGE_RUNNING_COUNT_ID.to_string())
                    .font_weight(FontWeight(500.0))
                    .text_color(hsla(colors.success, 1.0))
                    .child(self.text_count(
                        cx,
                        keys::tunnels::RUNNING_COUNT,
                        model.running_count as u64,
                    )),
            );
        }
        div()
            .id(TUNNEL_PAGE_HEADER_ID)
            .debug_selector(|| TUNNEL_PAGE_HEADER_ID.to_string())
            .flex()
            .items_start()
            .justify_between()
            .gap(px(16.0))
            .border_b(px(1.0))
            .border_color(hsla(colors.border, 0.8))
            .px(px(HEADER_PADDING_X))
            .py(px(HEADER_PADDING_Y))
            .child(
                div()
                    .min_w(px(0.0))
                    .child(
                        div()
                            .id(TUNNEL_PAGE_TITLE_ID)
                            .debug_selector(|| TUNNEL_PAGE_TITLE_ID.to_string())
                            .text_size(px(16.0))
                            .line_height(px(21.0))
                            .font_weight(FontWeight(600.0))
                            .child(title),
                    )
                    .child(
                        div()
                            .id(TUNNEL_PAGE_DESCRIPTION_ID)
                            .debug_selector(|| TUNNEL_PAGE_DESCRIPTION_ID.to_string())
                            .child(summary),
                    ),
            )
            .child(self.add_button(TUNNEL_PAGE_ADD_ID, cx))
    }

    /// A primary New tunnel button with its plus before the label, the way the
    /// reference header and empty state draw it.
    fn add_button(&self, id: &'static str, cx: &mut Context<Self>) -> Stateful<Div> {
        let label = self.text(cx, keys::tunnels::NEW);
        let enabled = self.is_interactive();
        let mut add = button(
            id,
            "",
            Variant::Default,
            ButtonSize::Sm,
            ButtonState {
                disabled: !enabled,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(move || id.to_string())
        .role(Role::Button)
        .aria_label(label.clone())
        .action_icon_if(
            enabled,
            PLUS,
            hsla(self.theme.colors.primary_foreground, 1.0),
            16.0,
        )
        .child(label);
        if enabled {
            add = add.on_click(cx.listener(|this, _, window, cx| {
                this.open_editor(None, window, cx);
            }));
        }
        add
    }

    fn body(&self, model: &TunnelPageModel, now: u64, cx: &mut Context<Self>) -> AnyElement {
        match &model.state {
            TunnelPageState::Loading => self.loading(cx).into_any_element(),
            TunnelPageState::Error(message) => self.error(message, cx).into_any_element(),
            TunnelPageState::Ready if model.rules.is_empty() => self.empty(cx).into_any_element(),
            TunnelPageState::Ready => self.list(&model.rules, now, cx).into_any_element(),
        }
    }

    fn loading(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let label = self.text(cx, keys::COMMON_LOADING);
        div()
            .id(TUNNEL_PAGE_LOADING_ID)
            .debug_selector(|| TUNNEL_PAGE_LOADING_ID.to_string())
            .role(Role::Status)
            .aria_label(label.clone())
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .py(px(EMPTY_PADDING_Y))
            .text_size(px(14.0))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .child(label)
    }

    fn error(&self, message: &str, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let title = self.text(cx, keys::tunnels::LOAD_FAILED);
        let mut details = div()
            .text_size(px(14.0))
            .line_height(px(20.0))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .text_center();
        if !message.is_empty() {
            details = details.child(message.to_string());
        }
        centered_message(TUNNEL_PAGE_ERROR_ID, title, colors.destructive, details).role(Role::Alert)
    }

    fn empty(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let title = self.text(cx, keys::tunnels::EMPTY_TITLE);
        let description = self.text(
            cx,
            if self.is_interactive() {
                keys::tunnels::EMPTY_DESCRIPTION
            } else {
                keys::tunnels::EMPTY_DESCRIPTION_READ_ONLY
            },
        );
        div()
            .id(TUNNEL_PAGE_EMPTY_ID)
            .debug_selector(|| TUNNEL_PAGE_EMPTY_ID.to_string())
            .w_full()
            .max_w(px(EMPTY_MAX_WIDTH))
            .mx_auto()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(12.0))
            .py(px(EMPTY_PADDING_Y))
            .text_center()
            .child(
                div()
                    .size(px(48.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(12.0))
                    .border(px(1.0))
                    .border_color(hsla(colors.border, 1.0))
                    .bg(hsla(colors.muted, 1.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(icon(WAYPOINTS, hsla(colors.muted_foreground, 1.0), 24.0)),
            )
            .child(
                div()
                    .text_size(px(16.0))
                    .line_height(px(22.0))
                    .font_weight(FontWeight(600.0))
                    .child(title),
            )
            .child(
                div()
                    .text_size(px(14.0))
                    .line_height(px(20.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(description),
            )
            .child(self.add_button(TUNNEL_PAGE_EMPTY_ADD_ID, cx))
    }

    pub(super) fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale
            .read(cx)
            .text(key)
            .unwrap_or_else(|error| fallback_text(key, error))
    }

    pub(super) fn text_count(&self, cx: &App, key: TranslationKey, count: u64) -> String {
        self.locale
            .read(cx)
            .translate(TranslationRequest::new(key).count(count as f64))
            .unwrap_or_else(|error| fallback_text(key, error))
    }

    pub(super) fn text_arg(
        &self,
        cx: &App,
        key: TranslationKey,
        name: &'static str,
        value: &str,
    ) -> String {
        let arguments = [(name, ArgumentValue::Text(value))];
        self.locale
            .read(cx)
            .translate(TranslationRequest::new(key).arguments(&arguments))
            .unwrap_or_else(|error| fallback_text(key, error))
    }
}

fn fallback_text(key: TranslationKey, error: impl std::fmt::Display) -> String {
    eprintln!("tterm-gpui: failed to translate a tunnel page label: {error}");
    key.as_str().to_string()
}

fn centered_message(
    id: &'static str,
    title: String,
    title_color: Hsl,
    details: Div,
) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .w_full()
        .max_w(px(EMPTY_MAX_WIDTH))
        .mx_auto()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(8.0))
        .py(px(EMPTY_PADDING_Y))
        .text_center()
        .child(
            div()
                .text_size(px(16.0))
                .line_height(px(22.0))
                .font_weight(FontWeight(600.0))
                .text_color(hsla(title_color, 1.0))
                .child(title),
        )
        .child(details)
}
