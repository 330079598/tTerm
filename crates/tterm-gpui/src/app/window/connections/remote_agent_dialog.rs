//! The modal that installs tTerm's hooks for AI agents on an SSH host.
//!
//! Ported from `src/components/RemoteAgentIntegrationDialog/index.tsx`: the
//! dialog reads each agent's state on the server through the tab's SFTP
//! connection, shows one row per agent, and installs, updates or removes the
//! hooks from there. The rows are the Notifications page's own
//! [`AgentIntegrationRow`], mounted in its remote place, so both surfaces say
//! the same things about an agent.
//!
//! Reading and changing the server go through [`RemoteAgentBackend`], so a
//! test drives the loading, failure, retry and change states with a fake and
//! never opens a connection.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::FocusTrapElement as _;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Div, Entity, FocusHandle, FontWeight, KeyDownEvent, MouseButton, Role, Window,
    div, px,
};
use tterm_core::agents::custom::CustomAgent;
use tterm_core::agents::integration::AgentIntegrationStatus;
use tterm_core::agents::integration::remote::{remote_change, remote_status};
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::services::AppServices;
use tterm_core::sftp::internal::api::SftpHost;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::surface::{
    modal_border, modal_foreground, modal_scrim, modal_shadow, modal_surface, modal_viewport_frame,
};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

#[cfg(test)]
mod tests;

use crate::locale::Locale;
use crate::settings::notification::agent_row::{AgentIntegrationRow, AgentRowHost, AgentRowPlace};

use crate::app::window::Prototype;

/// The modal's root selector.
pub(in crate::app::window) const DIALOG_ID: &str = "remote-agent-dialog";
/// The overlay behind the card.
pub(in crate::app::window) const OVERLAY_ID: &str = "remote-agent-overlay";
/// The Close button's selector.
pub(in crate::app::window) const CLOSE_ID: &str = "remote-agent-close";
/// The Retry button's selector.
pub(in crate::app::window) const RETRY_ID: &str = "remote-agent-retry";
/// The loading line's selector.
pub(in crate::app::window) const LOADING_ID: &str = "remote-agent-loading";
/// The load failure's selector.
pub(in crate::app::window) const FAILED_ID: &str = "remote-agent-failed";
/// A change failure's selector.
pub(in crate::app::window) const CHANGE_FAILED_ID: &str = "remote-agent-change-failed";

const DIALOG_WIDTH: f32 = 640.0;
const DIALOG_PADDING: f32 = 24.0;
const DIALOG_RADIUS: f32 = 8.0;

/// A backend operation the dialog spawns on the shared runtime.
pub(in crate::app::window) type RemoteFuture<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, String>> + Send + 'a>>;

/// The SSH host's agent integrations, as the dialog reaches them.
pub(in crate::app::window) trait RemoteAgentBackend:
    Send + Sync + 'static
{
    /// Every agent's state on the host.
    fn load_statuses(&self) -> RemoteFuture<'_, Vec<AgentIntegrationStatus>>;
    /// Installs or removes one agent's hooks and returns its new state.
    fn change_agent(&self, key: String, install: bool) -> RemoteFuture<'_, AgentIntegrationStatus>;
}

/// The production backend over the tab's pooled SFTP connection.
pub(in crate::app::window) struct LiveRemoteAgentBackend {
    services: Arc<AppServices>,
    tab_id: String,
    connection: Option<PtyConnectionOptions>,
    custom_agents: BTreeMap<String, CustomAgent>,
}

impl LiveRemoteAgentBackend {
    /// Builds the backend for one tab's SSH connection and the custom agents
    /// configured when the dialog opened.
    pub(in crate::app::window) fn new(
        services: Arc<AppServices>,
        tab_id: String,
        connection: Option<PtyConnectionOptions>,
        custom_agents: BTreeMap<String, CustomAgent>,
    ) -> Self {
        Self {
            services,
            tab_id,
            connection,
            custom_agents,
        }
    }
}

/// The tab's SFTP handles, which the host commands work through.
///
/// The fields are owned so the work can run in a spawned, `'static` future on
/// the application runtime.
async fn handles(
    services: Arc<AppServices>,
    tab_id: String,
    connection: Option<PtyConnectionOptions>,
) -> Result<tterm_core::sftp::internal::types::SftpHandles, String> {
    let app = tterm_core::connection_context::sftp(&services);
    SftpHost {
        app: &app,
        tab_id: &tab_id,
        connection,
        prompts: services.shared.prompts.clone(),
        secret_state: &services.shared.secrets,
        pool: &services.sftp.pool,
    }
    .handles()
    .await
}

impl RemoteAgentBackend for LiveRemoteAgentBackend {
    fn load_statuses(&self) -> RemoteFuture<'_, Vec<AgentIntegrationStatus>> {
        let runtime = self.services.shared.runtime.clone();
        let services = Arc::clone(&self.services);
        let tab_id = self.tab_id.clone();
        let connection = self.connection.clone();
        let custom_agents = self.custom_agents.clone();
        Box::pin(async move {
            // GPUI polls its own executor, which has no Tokio reactor, so the
            // SFTP dial has to run on the application runtime.
            runtime
                .spawn(async move {
                    remote_status(handles(services, tab_id, connection).await?, &custom_agents)
                        .await
                })
                .await
                .map_err(|error| format!("Remote agent task failed: {error}"))?
        })
    }

    fn change_agent(&self, key: String, install: bool) -> RemoteFuture<'_, AgentIntegrationStatus> {
        let runtime = self.services.shared.runtime.clone();
        let services = Arc::clone(&self.services);
        let tab_id = self.tab_id.clone();
        let connection = self.connection.clone();
        let custom_agents = self.custom_agents.clone();
        Box::pin(async move {
            runtime
                .spawn(async move {
                    remote_change(
                        handles(services, tab_id, connection).await?,
                        &key,
                        install,
                        &custom_agents,
                    )
                    .await
                })
                .await
                .map_err(|error| format!("Remote agent task failed: {error}"))?
        })
    }
}

/// Closes the dialog and gives the keyboard back to the terminal.
pub(in crate::app::window) type CloseCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// What the dialog has read from the host.
enum LoadState {
    Loading,
    Failed(String),
    Loaded(Vec<AgentIntegrationStatus>),
}

/// The remote agent integration modal.
pub(in crate::app::window) struct RemoteAgentIntegrationDialog {
    theme: Theme,
    locale: Entity<Locale>,
    host: String,
    backend: Arc<dyn RemoteAgentBackend>,
    state: LoadState,
    /// The agent key whose install or removal is in flight.
    busy: Option<String>,
    /// The agent key whose "what is added" panel is open.
    expanded: Option<String>,
    /// The agent key whose protocol snippet was just copied.
    copied_agent: Option<String>,
    /// Why the last change failed, when it did.
    change_error: Option<String>,
    /// Bumped per read, so an older answer cannot replace a newer one.
    generation: u64,
    focus: FocusHandle,
    close: CloseCallback,
}

impl RemoteAgentIntegrationDialog {
    /// Creates the dialog and starts reading the host.
    pub(in crate::app::window) fn new(
        theme: Theme,
        locale: Entity<Locale>,
        host: String,
        backend: Arc<dyn RemoteAgentBackend>,
        close: CloseCallback,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut dialog = Self {
            theme,
            locale,
            host,
            backend,
            state: LoadState::Loading,
            busy: None,
            expanded: None,
            copied_agent: None,
            change_error: None,
            generation: 0,
            focus: cx.focus_handle().tab_stop(false),
            close,
        };
        dialog.load(cx);
        dialog
    }

    /// The dialog's own focus handle, which the window focuses when it opens.
    pub(in crate::app::window) fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// Replaces the dialog's palette while it is open.
    pub(in crate::app::window) fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        cx.notify();
    }

    /// The palette the dialog currently paints with.
    #[cfg(test)]
    pub(in crate::app::window) fn theme(&self) -> Theme {
        self.theme
    }

    /// Whether the dialog is still reading the host.
    #[cfg(test)]
    pub(in crate::app::window) fn is_loading(&self) -> bool {
        matches!(self.state, LoadState::Loading)
    }

    /// The failure the last read reported, when it failed.
    #[cfg(test)]
    pub(in crate::app::window) fn load_error(&self) -> Option<&str> {
        match &self.state {
            LoadState::Failed(error) => Some(error),
            _ => None,
        }
    }

    /// The statuses the dialog shows.
    #[cfg(test)]
    pub(in crate::app::window) fn statuses(&self) -> &[AgentIntegrationStatus] {
        match &self.state {
            LoadState::Loaded(statuses) => statuses,
            _ => &[],
        }
    }

    /// Reads every agent's state again, dropping an older answer.
    pub(in crate::app::window) fn load(&mut self, cx: &mut Context<Self>) {
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.state = LoadState::Loading;
        self.busy = None;
        self.change_error = None;
        let backend = Arc::clone(&self.backend);
        cx.spawn(async move |dialog, cx| {
            let result = backend.load_statuses().await;
            let _ = dialog.update(cx, |dialog, cx| {
                if dialog.generation != generation {
                    return;
                }
                dialog.state = match result {
                    Ok(statuses) => LoadState::Loaded(statuses),
                    Err(error) => LoadState::Failed(error),
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Installs or removes one agent's hooks.
    pub(in crate::app::window) fn change(
        &mut self,
        key: String,
        install: bool,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(key.clone());
        self.change_error = None;
        let generation = self.generation;
        let backend = Arc::clone(&self.backend);
        cx.spawn(async move |dialog, cx| {
            let result = backend.change_agent(key, install).await;
            let _ = dialog.update(cx, |dialog, cx| {
                if dialog.generation != generation {
                    return;
                }
                dialog.busy = None;
                match result {
                    Ok(status) => {
                        if let LoadState::Loaded(statuses) = &mut dialog.state {
                            match statuses.iter_mut().find(|item| item.key == status.key) {
                                Some(existing) => *existing = status,
                                None => statuses.push(status),
                            }
                        }
                    }
                    Err(error) => dialog.change_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Opens or closes one agent's "what is added" panel.
    pub(in crate::app::window) fn toggle_preview(&mut self, key: &str, cx: &mut Context<Self>) {
        self.expanded = if self.expanded.as_deref() == Some(key) {
            None
        } else {
            Some(key.to_string())
        };
        cx.notify();
    }

    /// Handles one key: Escape dismisses the dialog.
    ///
    /// Returns whether the key was consumed.
    pub(in crate::app::window) fn handle_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match event.keystroke.key.as_str() {
            "escape" => {
                (self.close)(window, cx);
                true
            }
            _ => false,
        }
    }

    /// One catalogue label in the window's language.
    fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a remote agent label: {error}");
            key.as_str().to_string()
        })
    }

    /// One catalogue label with interpolation arguments.
    fn text_args(
        &self,
        cx: &App,
        key: TranslationKey,
        arguments: &[(&str, ArgumentValue<'_>)],
    ) -> String {
        self.locale
            .read(cx)
            .translate(TranslationRequest::new(key).arguments(arguments))
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate a remote agent label: {error}");
                key.as_str().to_string()
            })
    }

    /// The list of rows, the loading line or the failure with its Retry.
    fn content(&self, cx: &mut Context<Self>) -> Vec<gpui_kit::AnyElement> {
        let colors = self.theme.colors;
        let retry_label = self.text(cx, keys::system_integration::REMOTE_AGENTS_RETRY);
        match &self.state {
            LoadState::Loading => vec![
                div()
                    .debug_selector(|| LOADING_ID.to_string())
                    .text_size(px(13.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(self.text(cx, keys::system_integration::REMOTE_AGENTS_LOADING))
                    .into_any_element(),
            ],
            LoadState::Failed(error) => vec![
                div()
                    .id(FAILED_ID)
                    .debug_selector(|| FAILED_ID.to_string())
                    .role(Role::Alert)
                    .text_size(px(13.0))
                    .text_color(hsla(colors.destructive, 1.0))
                    .child(self.text_args(
                        cx,
                        keys::system_integration::REMOTE_AGENTS_LOAD_FAILED,
                        &[("error", ArgumentValue::Text(error))],
                    ))
                    .into_any_element(),
                button(
                    RETRY_ID,
                    retry_label.clone(),
                    Variant::Outline,
                    ButtonSize::Sm,
                    ButtonState::default(),
                    self.theme,
                )
                .debug_selector(|| RETRY_ID.to_string())
                .role(Role::Button)
                .aria_label(retry_label)
                .on_click(cx.listener(|dialog, _, _, cx| dialog.load(cx)))
                .into_any_element(),
            ],
            LoadState::Loaded(statuses) => {
                let mut content = Vec::new();
                if let Some(error) = self.change_error.as_deref() {
                    content.push(
                        div()
                            .id(CHANGE_FAILED_ID)
                            .debug_selector(|| CHANGE_FAILED_ID.to_string())
                            .role(Role::Alert)
                            .text_size(px(13.0))
                            .text_color(hsla(colors.destructive, 1.0))
                            .child(error.to_string())
                            .into_any_element(),
                    );
                }
                for status in statuses {
                    content.push(AgentIntegrationRow::render(self, status, cx).into_any_element());
                }
                content
            }
        }
    }

    /// The dialog's card, with its title, description, rows and Close button.
    fn card(&self, cx: &mut Context<Self>) -> gpui_kit::Stateful<Div> {
        let colors = self.theme.colors;
        let title = self.text_args(
            cx,
            keys::system_integration::REMOTE_AGENTS_TITLE,
            &[("host", ArgumentValue::Text(&self.host))],
        );
        let close_label = self.text(cx, keys::COMMON_CLOSE);
        let close = button(
            CLOSE_ID,
            close_label.clone(),
            Variant::Outline,
            ButtonSize::Sm,
            ButtonState::default(),
            self.theme,
        )
        .debug_selector(|| CLOSE_ID.to_string())
        .role(Role::Button)
        .aria_label(close_label)
        .on_click(cx.listener(|dialog, _, window, cx| {
            (dialog.close.clone())(window, cx);
        }));
        div()
            .id(DIALOG_ID)
            .debug_selector(|| DIALOG_ID.to_string())
            .role(Role::Dialog)
            .aria_label(title.clone())
            .w(px(DIALOG_WIDTH))
            .max_w_full()
            .min_w_0()
            .max_h(px(640.0))
            .min_h_0()
            .p(px(DIALOG_PADDING))
            .flex()
            .flex_col()
            .gap(px(16.0))
            .rounded(px(DIALOG_RADIUS))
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
                    .items_start()
                    .justify_between()
                    .gap(px(16.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(18.0))
                                    .line_height(px(24.0))
                                    .font_weight(FontWeight(600.0))
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .line_height(px(18.0))
                                    .text_color(hsla(colors.muted_foreground, 1.0))
                                    .child(self.text(
                                        cx,
                                        keys::system_integration::REMOTE_AGENTS_DESCRIPTION,
                                    )),
                            ),
                    )
                    .child(close),
            )
            .child(ScrollContainer::with_vertical_scrollbar(
                "remote-agent-rows",
                div()
                    .id("remote-agent-rows")
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .max_h(px(480.0))
                    .children(self.content(cx)),
            ))
    }
}

impl AgentRowHost for RemoteAgentIntegrationDialog {
    fn row_theme(&self) -> Theme {
        self.theme
    }

    fn row_place(&self) -> AgentRowPlace {
        AgentRowPlace::Remote
    }

    fn row_text(&self, cx: &App, key: TranslationKey) -> String {
        self.text(cx, key)
    }

    fn row_text_args(
        &self,
        cx: &App,
        key: TranslationKey,
        arguments: &[(&str, ArgumentValue<'_>)],
    ) -> String {
        self.text_args(cx, key, arguments)
    }

    fn row_field_description(&self, description: String) -> Div {
        let colors = self.theme.colors;
        div()
            .mt(px(2.0))
            .whitespace_normal()
            .text_size(px(12.0))
            .line_height(px(16.0))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .child(description)
    }

    fn row_busy_agent(&self) -> Option<&str> {
        self.busy.as_deref()
    }

    fn row_expanded_agent(&self) -> Option<&str> {
        self.expanded.as_deref()
    }

    fn row_copied_agent(&self) -> Option<&str> {
        self.copied_agent.as_deref()
    }

    fn row_change_agent(&mut self, key: &str, install: bool, cx: &mut Context<Self>) {
        self.change(key.to_string(), install, cx);
    }

    fn row_toggle_preview(&mut self, key: &str, cx: &mut Context<Self>) {
        self.toggle_preview(key, cx);
    }

    fn row_copy_preview(&mut self, key: &str, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text));
        self.copied_agent = Some(key.to_string());
        cx.notify();
    }

    fn row_choose_dir(&mut self, _key: &str, _window: &mut Window, _cx: &mut Context<Self>) {
        // A remote agent's config directory comes from the server.
    }

    fn row_reset_dir(&mut self, _key: &str, _cx: &mut Context<Self>) {
        // A remote agent's config directory comes from the server.
    }
}

impl Render for RemoteAgentIntegrationDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let card = self
            .card(cx)
            .focus_trap("remote-agent-dialog-focus-trap", &self.focus);
        div()
            .debug_selector(|| OVERLAY_ID.to_string())
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(modal_scrim(self.theme))
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(|dialog, event, window, cx| {
                if dialog.handle_key(event, window, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .child(modal_viewport_frame(card))
    }
}

impl Prototype {
    /// Opens the modal for the agents on `tab`'s SSH host.
    pub(in crate::app::window) fn open_remote_agent_dialog(
        &mut self,
        tab: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((tab_id, host, connection)) = self.tabs.get(tab).and_then(|tab| {
            let binding = tab.binding.as_ref()?;
            let connection = binding.sftp_connection()?;
            let host = connection.host.clone().unwrap_or_default();
            Some((binding.tab_id().to_string(), host, connection))
        }) else {
            return;
        };
        let custom_agents = self.factory.config.read(cx).config().custom_agents.clone();
        let backend: Arc<dyn RemoteAgentBackend> = Arc::new(LiveRemoteAgentBackend::new(
            self.factory.sessions.services(),
            tab_id,
            Some(connection),
            custom_agents,
        ));
        let root = cx.weak_entity();
        let close: CloseCallback = Rc::new(move |window, cx| {
            let Some(root) = root.upgrade() else {
                return;
            };
            root.update(cx, |prototype, cx| {
                prototype.close_remote_agent_dialog(window, cx);
            });
        });
        let dialog = cx.new(|cx| {
            RemoteAgentIntegrationDialog::new(
                self.ui.theme,
                self.ui.locale.clone(),
                host,
                backend,
                close,
                cx,
            )
        });
        window.focus(&dialog.read(cx).focus_handle(), cx);
        self.remote_agent_dialog = Some(dialog);
        cx.notify();
    }

    /// Consumes every key while the agents dialog is open.
    ///
    /// Escape closes it; no other key reaches the terminal behind it or a
    /// workspace chord, so typing in the dialog can never leak into a shell.
    pub(in crate::app::window) fn remote_agent_modal_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(dialog) = self.remote_agent_dialog.clone() else {
            return false;
        };
        dialog.update(cx, |dialog, cx| {
            dialog.handle_key(event, window, cx);
        });
        window.prevent_default();
        cx.stop_propagation();
        true
    }

    /// Dismisses the modal and gives the keyboard back to the terminal.
    pub(in crate::app::window) fn close_remote_agent_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.remote_agent_dialog = None;
        self.tabs
            .active()
            .view
            .read(cx)
            .focus_handle()
            .focus(window, cx);
        cx.notify();
    }
}
