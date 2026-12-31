//! The Maintenance section of the General page and the Clear Session
//! confirmation it opens.
//!
//! Clearing deletes every saved session and the terminal content kept for it, and
//! the application restarts afterwards so no open tab keeps writing what was
//! just removed. Both the delete and the restart go through
//! [`MaintenanceBackend`], so a test drives the whole flow against a fake and
//! never deletes the data of the machine it runs on.
//!
//! The layout lives here rather than in `view.rs` because that file is at its
//! size limit; only the one call that mounts this section sits there.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use gpui_kit::base::FocusTrapElement as _;
use gpui_kit::{
    AnyElement, App, Context, FocusHandle, FontWeight, Hsla, KeyDownEvent, MouseButton, Role,
    TestSupportExt as _, Window, div, px,
};
use tterm_core::i18n::keys;
use tterm_core::services::AppServices;
use tterm_platform::process::ProcessControl;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::card::card_row_surface;
use tterm_ui::components::icons::{INFO, TRASH_2, TRIANGLE_ALERT, WRENCH, icon};
use tterm_ui::components::settings_layout::{SettingsSectionSpec, settings_section};
use tterm_ui::components::surface::{
    modal_border, modal_foreground, modal_scrim, modal_shadow, modal_surface, modal_viewport_frame,
};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::*;

/// The section, its two rows and its confirmation dialog.
pub(crate) const SECTION_ID: &str = "settings-general-maintenance";
pub(crate) const CLEAR_SESSION_ROW_ID: &str = "settings-general-maintenance-clear-session";
pub(crate) const ABOUT_ROW_ID: &str = "settings-general-maintenance-about";
pub(crate) const CONFIRM_DIALOG_ID: &str = "settings-general-clear-session-dialog";
pub(crate) const CONFIRM_TRAP_ID: &str = "settings-general-clear-session-trap";
pub(crate) const CONFIRM_CANCEL_ID: &str = "settings-general-clear-session-cancel";
pub(crate) const CONFIRM_ACCEPT_ID: &str = "settings-general-clear-session-accept";
pub(crate) const ERROR_ID: &str = "settings-general-maintenance-error";

/// The confirmation card's width, Tauri's `sm:max-w-lg` (32rem).
const CONFIRM_CARD_WIDTH: f32 = 512.0;
/// A failure that accompanies a stopped backend, rather than a message of its
/// own.
const BACKEND_STOPPED: &str = "The maintenance backend stopped before it reported a result.";

/// An asynchronous maintenance operation the section spawns on the shared
/// runtime.
pub(crate) type MaintenanceFuture<'a> =
    Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>>;

/// The storage and process side of the section.
pub(crate) trait MaintenanceBackend: Send + Sync + 'static {
    /// Deletes every saved session and the terminal content kept for it.
    fn clear_session(&self) -> MaintenanceFuture<'_>;
    /// Restarts the application so no open tab keeps the removed data.
    fn restart(&self) -> Result<(), String>;
}

/// The production backend over the database and the platform's process.
pub(crate) struct LiveMaintenanceBackend {
    runtime: tokio::runtime::Handle,
    process: Arc<dyn ProcessControl>,
}

impl LiveMaintenanceBackend {
    /// Wraps the services the application started with.
    pub(crate) fn new(services: &Arc<AppServices>) -> Self {
        Self {
            runtime: services.shared.runtime.clone(),
            process: Arc::clone(&services.shared.platform.process),
        }
    }
}

impl MaintenanceBackend for LiveMaintenanceBackend {
    fn clear_session(&self) -> MaintenanceFuture<'_> {
        let runtime = self.runtime.clone();
        Box::pin(async move {
            // The delete is blocking database and file work, so it runs on the
            // shared runtime's blocking pool instead of the UI thread.
            let (result_tx, result_rx) = tokio::sync::oneshot::channel();
            runtime.spawn(async move {
                let _ = result_tx.send(tterm_core::session_restore::clear_session_service().await);
            });
            result_rx
                .await
                .unwrap_or_else(|_| Err(BACKEND_STOPPED.to_string()))
        })
    }

    fn restart(&self) -> Result<(), String> {
        self.process.restart()
    }
}

/// The backend used where no platform services exist, such as a headless test
/// that only renders the page: clearing reports why it cannot run.
pub(crate) struct OfflineMaintenanceBackend;

impl MaintenanceBackend for OfflineMaintenanceBackend {
    fn clear_session(&self) -> MaintenanceFuture<'_> {
        Box::pin(async { Err("Clearing session data is unavailable in this preview.".to_string()) })
    }

    fn restart(&self) -> Result<(), String> {
        Err("Restarting is unavailable in this preview.".to_string())
    }
}

/// What the page knows about the maintenance rows between frames.
pub(super) struct Maintenance {
    backend: Arc<dyn MaintenanceBackend>,
    /// The focus stops the settings search hands a result to.
    pub(super) clear_focus: FocusHandle,
    pub(super) about_focus: FocusHandle,
    /// The confirmation card, which holds the keyboard while it is open.
    confirm_focus: FocusHandle,
    confirm_open: bool,
    /// Whether the delete is in flight, which keeps a second confirm from
    /// starting another one.
    clearing: bool,
    error: Option<String>,
}

impl Maintenance {
    /// Creates the rows over a backend a caller supplies.
    pub(super) fn new(
        backend: Arc<dyn MaintenanceBackend>,
        cx: &mut Context<GeneralSetting>,
    ) -> Self {
        Self {
            backend,
            clear_focus: cx.focus_handle(),
            about_focus: cx.focus_handle(),
            confirm_focus: cx.focus_handle().tab_stop(false),
            confirm_open: false,
            clearing: false,
            error: None,
        }
    }

    /// Creates the rows over the application's own session store.
    pub(super) fn live(services: &Arc<AppServices>, cx: &mut Context<GeneralSetting>) -> Self {
        Self::new(Arc::new(LiveMaintenanceBackend::new(services)), cx)
    }

    /// Whether the route may close: a delete in flight keeps it open so its
    /// answer is never hidden.
    pub(super) fn can_close(&self) -> bool {
        !self.clearing
    }

    /// Restarts the application through the backend this page already drives.
    ///
    /// The background throttling row asks for this, and the Clear Session
    /// confirmation restarts the same way after it removed the saved data.
    pub(super) fn restart(&self) -> Result<(), String> {
        self.backend.restart()
    }

    /// Hides the confirmation and forgets a failure left over from a previous
    /// visit.
    pub(super) fn close_page(&mut self) {
        self.confirm_open = false;
        self.clearing = false;
        self.error = None;
    }

    /// Whether the confirmation is on screen.
    #[cfg(test)]
    pub(super) fn confirm_open(&self) -> bool {
        self.confirm_open
    }

    /// Whether the delete is in flight.
    #[cfg(test)]
    pub(super) fn is_clearing(&self) -> bool {
        self.clearing
    }

    /// The message a failed delete or restart reported.
    #[cfg(test)]
    pub(super) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
}

/// One maintenance row: its icon, its title and its description.
struct MaintenanceRow {
    id: &'static str,
    glyph: &'static [u8],
    glyph_color: Hsla,
    title: String,
    description: String,
    theme: Theme,
    typography: UiTypography,
}

impl GeneralSetting {
    /// The Maintenance section at the bottom of the page.
    pub(super) fn maintenance_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = vec![
            self.clear_session_row(cx).into_any_element(),
            self.about_row(cx).into_any_element(),
        ];
        let mut section = settings_section(
            SettingsSectionSpec {
                id: SECTION_ID,
                icon: Some(WRENCH),
                title: self.text(cx, keys::about::SETTINGS_MAINTENANCE),
                description: None,
                theme: self.theme,
                typography: self.maintenance_typography(cx),
            },
            rows,
        );
        if !self.maintenance.confirm_open
            && let Some(error) = self.maintenance.error.as_deref()
        {
            section = section.child(error_banner(self.theme, error));
        }
        section
    }

    /// The Clear Session confirmation, when the page has one open.
    ///
    /// The settings page mounts it above its scroll view, so Escape reaches
    /// the dialog before the route handles it.
    pub(crate) fn maintenance_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.maintenance.confirm_open {
            return None;
        }
        Some(self.clear_session_confirm(cx))
    }

    /// Dismisses the confirmation. Returns whether it was open, so the caller
    /// knows whether the key was consumed.
    pub(crate) fn dismiss_maintenance_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.maintenance.confirm_open {
            return false;
        }
        if self.maintenance.clearing {
            return true;
        }
        self.maintenance.confirm_open = false;
        self.maintenance.clear_focus.focus(window, cx);
        cx.notify();
        true
    }

    /// The interface scale the rows follow, from the saved configuration.
    pub(super) fn maintenance_typography(&self, cx: &App) -> UiTypography {
        UiTypography::for_scale(self.config.read(cx).config().ui_scale_percent)
    }

    fn clear_session_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let typography = self.maintenance_typography(cx);
        let label = self.text(cx, keys::about::SETTINGS_CLEAR_SESSION);
        let action = button(
            GENERAL_CLEAR_SESSION_BUTTON_ID,
            label.clone(),
            Variant::Destructive,
            ButtonSize::Sm,
            ButtonState {
                disabled: self.maintenance.clearing,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(|| GENERAL_CLEAR_SESSION_BUTTON_ID.to_string())
        .role(Role::Button)
        .aria_label(label)
        .on_click(cx.listener(|this, _, window, cx| this.open_clear_session_confirm(window, cx)))
        .test_support()
        .track_focus(&self.maintenance.clear_focus)
        .into_any_element();
        row(
            MaintenanceRow {
                id: CLEAR_SESSION_ROW_ID,
                glyph: TRASH_2,
                glyph_color: hsla(self.theme.colors.destructive, 1.0),
                title: self.text(cx, keys::about::SETTINGS_CLEAR_SESSION),
                description: self.text(cx, keys::about::SETTINGS_CLEAR_SESSION_DESC),
                theme: self.theme,
                typography,
            },
            action,
        )
    }

    fn about_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let typography = self.maintenance_typography(cx);
        let label = self.text(cx, keys::about::COMMON_OPEN);
        let action = button(
            GENERAL_ABOUT_BUTTON_ID,
            label.clone(),
            Variant::Outline,
            ButtonSize::Sm,
            ButtonState::default(),
            self.theme,
        )
        .debug_selector(|| GENERAL_ABOUT_BUTTON_ID.to_string())
        .role(Role::Button)
        .aria_label(label)
        .on_click(cx.listener(|this, _, _, cx| this.request_about(cx)))
        .test_support()
        .track_focus(&self.maintenance.about_focus)
        .into_any_element();
        row(
            MaintenanceRow {
                id: ABOUT_ROW_ID,
                glyph: INFO,
                glyph_color: hsla(self.theme.colors.muted_foreground, 1.0),
                title: self.text(cx, keys::about::SETTINGS_ABOUT),
                description: self.text(cx, keys::APP_SUBTITLE),
                theme: self.theme,
                typography,
            },
            action,
        )
    }

    /// Opens the destructive confirmation and focuses it.
    fn open_clear_session_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.maintenance.confirm_open {
            return;
        }
        self.maintenance.confirm_open = true;
        self.maintenance.error = None;
        self.maintenance.confirm_focus.focus(window, cx);
        cx.notify();
    }

    /// Deletes the saved session and restarts the application.
    fn confirm_clear_session(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.maintenance.confirm_open || self.maintenance.clearing {
            return;
        }
        self.maintenance.clearing = true;
        self.maintenance.error = None;
        cx.notify();
        let backend = Arc::clone(&self.maintenance.backend);
        cx.spawn(async move |page, cx| {
            let result = backend.clear_session().await;
            let _ = page.update(cx, |page, cx| page.finish_clear_session(result, cx));
        })
        .detach();
    }

    /// Records what the delete and the restart reported.
    fn finish_clear_session(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        self.maintenance.clearing = false;
        match result {
            Ok(()) => {
                self.maintenance.confirm_open = false;
                if let Err(error) = self.maintenance.backend.restart() {
                    self.maintenance.error = Some(error);
                }
            }
            Err(error) => self.maintenance.error = Some(error),
        }
        cx.notify();
    }

    /// Asks the window that mounts the page for the About dialog.
    fn request_about(&mut self, cx: &mut Context<Self>) {
        cx.emit(GeneralSettingEvent::OpenAbout);
    }

    /// Escape dismisses the confirmation; Enter runs its destructive button.
    fn clear_session_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event.keystroke.key.as_str() {
            "escape" => {
                if self.dismiss_maintenance_dialog(window, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }
            "enter" if self.maintenance.confirm_open && !self.maintenance.clearing => {
                window.prevent_default();
                cx.stop_propagation();
                self.confirm_clear_session(window, cx);
            }
            _ => {}
        }
    }

    /// The scrim, the card and its two buttons.
    fn clear_session_confirm(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme.with_card_alpha(1.0);
        let colors = theme.colors;
        let title = self.text(cx, keys::about::SETTINGS_CLEAR_SESSION);
        let description = self.text(cx, keys::about::SETTINGS_CLEAR_SESSION_CONFIRM);
        let cancel_label = self.text(cx, keys::COMMON_CANCEL);
        let cancel = button(
            CONFIRM_CANCEL_ID,
            cancel_label.clone(),
            Variant::Outline,
            ButtonSize::Sm,
            ButtonState::default(),
            theme,
        )
        .debug_selector(|| CONFIRM_CANCEL_ID.to_string())
        .role(Role::Button)
        .aria_label(cancel_label)
        .on_click(cx.listener(|this, _, window, cx| {
            this.dismiss_maintenance_dialog(window, cx);
        }))
        .test_support();
        let accept = button(
            CONFIRM_ACCEPT_ID,
            title.clone(),
            Variant::Destructive,
            ButtonSize::Sm,
            ButtonState {
                disabled: self.maintenance.clearing,
                ..ButtonState::default()
            },
            theme,
        )
        .debug_selector(|| CONFIRM_ACCEPT_ID.to_string())
        .role(Role::Button)
        .aria_label(title.clone())
        .on_click(cx.listener(|this, _, window, cx| this.confirm_clear_session(window, cx)))
        .test_support();
        let mut card = div()
            .id(CONFIRM_DIALOG_ID)
            .debug_selector(|| CONFIRM_DIALOG_ID.to_string())
            .role(Role::Dialog)
            .flex()
            .flex_col()
            .w(px(CONFIRM_CARD_WIDTH))
            .max_w_full()
            .max_h_full()
            .min_w_0()
            .min_h_0()
            .rounded(px(8.0))
            .border(px(1.0))
            .border_color(modal_border(theme, true))
            .bg(modal_surface(theme))
            .text_color(modal_foreground(theme))
            .shadow(modal_shadow(theme))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .px(px(20.0))
                    .py(px(16.0))
                    .border_b(px(1.0))
                    .border_color(hsla(colors.border, 1.0))
                    .child(
                        div()
                            .text_size(px(16.0))
                            .line_height(px(20.0))
                            .font_weight(FontWeight(600.0))
                            .child(title),
                    )
                    .child(
                        div()
                            .whitespace_normal()
                            .text_size(px(12.0))
                            .line_height(px(18.0))
                            .text_color(hsla(colors.muted_foreground, 1.0))
                            .child(description),
                    ),
            );
        if let Some(error) = self.maintenance.error.as_deref() {
            card = card.child(
                div()
                    .px(px(20.0))
                    .pt(px(16.0))
                    .child(error_banner(self.theme, error)),
            );
        }
        let card = card
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.0))
                    .px(px(20.0))
                    .py(px(12.0))
                    .border_t(px(1.0))
                    .border_color(hsla(colors.border, 1.0))
                    .child(cancel)
                    .child(accept),
            )
            .focus_trap(CONFIRM_TRAP_ID, &self.maintenance.confirm_focus);
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(modal_scrim(theme))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.clear_session_key(event, window, cx);
            }))
            .child(modal_viewport_frame(card))
            .into_any_element()
    }
}

/// Draws one row and the button that was built for it.
fn row(spec: MaintenanceRow, action: AnyElement) -> impl IntoElement {
    let MaintenanceRow {
        id,
        glyph,
        glyph_color,
        title,
        description,
        theme,
        typography,
    } = spec;
    let colors = theme.colors;
    let (title_size, title_line) = typography.sm();
    let (body_size, _) = typography.xs();
    card_row_surface(theme)
        .id(id)
        .debug_selector(move || id.to_string())
        .flex()
        .items_center()
        .justify_between()
        .gap(px(16.0))
        .child(
            div()
                .flex()
                .min_w_0()
                .items_start()
                .gap(px(12.0))
                .child(
                    div()
                        .flex_none()
                        .mt(px(2.0))
                        .id("settings-icon")
                        .action_icon(glyph, glyph_color, 16.0),
                )
                .child(
                    div()
                        .flex()
                        .min_w_0()
                        .flex_col()
                        .child(
                            div()
                                .text_size(title_size)
                                .line_height(title_line)
                                .font_weight(FontWeight(500.0))
                                .text_color(hsla(colors.foreground, 1.0))
                                .child(title),
                        )
                        .child(
                            div()
                                .mt(px(4.0))
                                .whitespace_normal()
                                .text_size(body_size)
                                .line_height(typography.px(20.0))
                                .text_color(hsla(colors.muted_foreground, 1.0))
                                .child(description),
                        ),
                ),
        )
        .child(div().flex_none().child(action))
        .test_support()
}

/// The destructive message a failed delete or restart reported.
fn error_banner(theme: Theme, message: &str) -> impl IntoElement {
    let colors = theme.colors;
    div()
        .id(ERROR_ID)
        .debug_selector(|| ERROR_ID.to_string())
        .role(Role::Alert)
        .aria_label(message.to_string())
        .flex()
        .items_start()
        .gap(px(8.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.destructive, 0.4))
        .bg(hsla(colors.destructive, 0.1))
        .px(px(12.0))
        .py(px(8.0))
        .child(
            div()
                .flex_none()
                .child(icon(TRIANGLE_ALERT, hsla(colors.destructive, 1.0), 14.0)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .whitespace_normal()
                .text_size(px(12.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.destructive, 1.0))
                .child(message.to_string()),
        )
        .test_support()
}
