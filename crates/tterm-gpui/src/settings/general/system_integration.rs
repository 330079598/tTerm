//! The System integration section of the General settings page: the `tterm`
//! command and the file manager's "Open in tTerm" entry.
//!
//! The section is its own entity so the page renders and the route's
//! close/theme/search paths stay one line each. The OS is reached through
//! [`SystemIntegrationBackend`], so a test drives both switches against a fake
//! and never installs anything into the machine it runs on.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, Entity, FocusHandle, FontWeight, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::services::AppServices;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{FOLDER_OPEN, SQUARE_TERMINAL};
use tterm_ui::components::switch::{SwitchState, switch};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use crate::locale::Locale;

/// The section and its two switches and retry buttons.
pub(crate) const SECTION_ID: &str = "settings-general-system-integration";
pub(crate) const SHELL_COMMAND_SWITCH_ID: &str = "settings-general-system-integration-shell";
pub(crate) const SHELL_COMMAND_RETRY_ID: &str = "settings-general-system-integration-shell-retry";
pub(crate) const FOLDER_MENU_SWITCH_ID: &str = "settings-general-system-integration-folder";
pub(crate) const FOLDER_MENU_RETRY_ID: &str = "settings-general-system-integration-folder-retry";
pub(crate) const ERROR_ID: &str = "settings-general-system-integration-error";

const BACKEND_STOPPED: &str = "The system integration backend stopped before it reported a result.";

/// Whether one of tTerm's additions to the system is in place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct IntegrationState {
    /// Whether tTerm can add it on this system.
    pub(crate) supported: bool,
    /// Whether it is installed now.
    pub(crate) installed: bool,
}

impl From<tterm_platform::integration::IntegrationStatus> for IntegrationState {
    fn from(value: tterm_platform::integration::IntegrationStatus) -> Self {
        Self {
            supported: value.supported,
            installed: value.installed,
        }
    }
}

impl From<tterm_core::system_integration::IntegrationStatus> for IntegrationState {
    fn from(value: tterm_core::system_integration::IntegrationStatus) -> Self {
        Self {
            supported: value.supported,
            installed: value.installed,
        }
    }
}

/// Which of the two integrations a call is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IntegrationKind {
    /// The `tterm` command in `PATH`.
    ShellCommand,
    /// The file manager's "Open in tTerm" entry.
    FolderMenu,
}

/// A backend operation the section spawns on the shared runtime.
pub(crate) type IntegrationFuture<'a> =
    Pin<Box<dyn Future<Output = Result<IntegrationState, String>> + Send + 'a>>;

/// The OS side of the section.
pub(crate) trait SystemIntegrationBackend: Send + Sync + 'static {
    /// Whether one integration is supported and installed.
    fn load_status(&self, kind: IntegrationKind) -> IntegrationFuture<'_>;
    /// Installs or removes the `tterm` command.
    fn set_shell(&self, installed: bool, admin_prompt: String) -> IntegrationFuture<'_>;
    /// Installs or removes the folder entry.
    fn set_folder(&self, installed: bool) -> IntegrationFuture<'_>;
}

/// The production backend over the platform's integration capability.
pub(crate) struct LiveSystemIntegrationBackend {
    integration: Result<Arc<dyn tterm_platform::integration::SystemIntegration>, String>,
}

impl LiveSystemIntegrationBackend {
    /// Wraps the capability the application started with.
    pub(crate) fn new(services: &Arc<AppServices>) -> Self {
        Self {
            integration: services.shared.platform.integration.clone(),
        }
    }

    /// The capability, or the reason startup could not create one.
    fn integration(
        &self,
    ) -> Result<Arc<dyn tterm_platform::integration::SystemIntegration>, String> {
        self.integration.clone()
    }
}

impl SystemIntegrationBackend for LiveSystemIntegrationBackend {
    fn load_status(&self, kind: IntegrationKind) -> IntegrationFuture<'_> {
        let integration = match self.integration() {
            Ok(integration) => integration,
            Err(error) => return Box::pin(std::future::ready(Err(error))),
        };
        Box::pin(async move {
            let status = match kind {
                IntegrationKind::ShellCommand => integration.shell_status().await?,
                IntegrationKind::FolderMenu => integration.folder_status().await?,
            };
            Ok(IntegrationState::from(status))
        })
    }

    fn set_shell(&self, installed: bool, admin_prompt: String) -> IntegrationFuture<'_> {
        let integration = match self.integration() {
            Ok(integration) => integration,
            Err(error) => return Box::pin(std::future::ready(Err(error))),
        };
        Box::pin(async move {
            let status = integration.set_shell(installed, admin_prompt).await?;
            Ok(IntegrationState::from(status))
        })
    }

    fn set_folder(&self, installed: bool) -> IntegrationFuture<'_> {
        let integration = match self.integration() {
            Ok(integration) => integration,
            Err(error) => return Box::pin(std::future::ready(Err(error))),
        };
        Box::pin(async move {
            let status =
                tterm_core::system_integration::set_folder_menu_service(integration, installed)
                    .await?;
            Ok(IntegrationState::from(status))
        })
    }
}

/// The backend used where no platform services exist, such as a headless test
/// that only renders the page. Neither integration is offered, so the section
/// stays hidden.
pub(crate) struct OfflineSystemIntegrationBackend;

impl SystemIntegrationBackend for OfflineSystemIntegrationBackend {
    fn load_status(&self, _kind: IntegrationKind) -> IntegrationFuture<'_> {
        Box::pin(async {
            Ok(IntegrationState {
                supported: false,
                installed: false,
            })
        })
    }

    fn set_shell(&self, _installed: bool, _admin_prompt: String) -> IntegrationFuture<'_> {
        Box::pin(async { Err("System integration is unavailable in this preview.".to_string()) })
    }

    fn set_folder(&self, _installed: bool) -> IntegrationFuture<'_> {
        Box::pin(async { Err("System integration is unavailable in this preview.".to_string()) })
    }
}

/// What the section knows about one integration.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Load {
    /// Nothing has been read yet.
    Reading,
    Loaded(IntegrationState),
    Failed(String),
}

impl Load {
    fn state(&self) -> Option<IntegrationState> {
        match self {
            Self::Loaded(state) => Some(*state),
            Self::Reading | Self::Failed(_) => None,
        }
    }

    fn error(&self) -> Option<&str> {
        match self {
            Self::Failed(error) => Some(error),
            Self::Reading | Self::Loaded(_) => None,
        }
    }

    /// Whether the row is shown: where the backend supports it, while it is
    /// still reading on a platform that offers it, and whenever the read failed.
    fn shown(&self) -> bool {
        match self {
            Self::Reading => offered(),
            Self::Loaded(state) => state.supported,
            Self::Failed(_) => true,
        }
    }
}

/// Whether this platform offers either integration, so the section is not
/// missing until the status arrives.
fn offered() -> bool {
    cfg!(target_os = "macos") || cfg!(target_os = "windows")
}

/// The System integration rows on the General page.
pub(crate) struct SystemIntegration {
    backend: Arc<dyn SystemIntegrationBackend>,
    runtime: tokio::runtime::Handle,
    locale: Entity<Locale>,
    theme: Theme,
    shell: Load,
    folder: Load,
    busy: bool,
    error: Option<String>,
    open: bool,
    shell_focus: FocusHandle,
    folder_focus: FocusHandle,
}

impl SystemIntegration {
    /// Creates the section over the backend a caller supplies.
    pub(crate) fn new(
        backend: Arc<dyn SystemIntegrationBackend>,
        runtime: tokio::runtime::Handle,
        locale: Entity<Locale>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&locale, |_, _, cx| cx.notify()).detach();
        Self {
            backend,
            runtime,
            locale,
            theme,
            shell: Load::Reading,
            folder: Load::Reading,
            busy: false,
            error: None,
            open: false,
            shell_focus: cx.focus_handle(),
            folder_focus: cx.focus_handle(),
        }
    }

    /// Creates the section over the platform's integration capability.
    pub(crate) fn live(
        services: &Arc<AppServices>,
        runtime: tokio::runtime::Handle,
        locale: Entity<Locale>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new(
            Arc::new(LiveSystemIntegrationBackend::new(services)),
            runtime,
            locale,
            theme,
            cx,
        )
    }

    /// Replaces the interface palette without touching a change in flight.
    pub(crate) fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        cx.notify();
    }

    /// Reads both statuses for this settings visit.
    pub(crate) fn open_page(&mut self, cx: &mut Context<Self>) {
        if self.open {
            return;
        }
        self.open = true;
        self.error = None;
        self.shell = Load::Reading;
        self.folder = Load::Reading;
        self.refresh(IntegrationKind::ShellCommand, cx);
        self.refresh(IntegrationKind::FolderMenu, cx);
        cx.notify();
    }

    /// Hides the section. A change in flight keeps the route open instead.
    pub(crate) fn close_page(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.open {
            return true;
        }
        if self.busy {
            return false;
        }
        self.open = false;
        self.error = None;
        self.shell = Load::Reading;
        self.folder = Load::Reading;
        cx.notify();
        true
    }

    /// Whether the route may close without dropping a pending change.
    pub(crate) fn can_close(&self) -> bool {
        !self.busy
    }

    /// Whether a change is still in flight.
    #[cfg(test)]
    pub(crate) fn is_busy(&self) -> bool {
        self.busy
    }

    /// One integration's state, once it has been read.
    #[cfg(test)]
    pub(crate) fn state(&self, kind: IntegrationKind) -> Option<IntegrationState> {
        match kind {
            IntegrationKind::ShellCommand => self.shell.state(),
            IntegrationKind::FolderMenu => self.folder.state(),
        }
    }

    /// The focus stop of one integration's switch.
    #[cfg(test)]
    pub(crate) fn focus_handle(&self, kind: IntegrationKind) -> FocusHandle {
        self.focus(kind).clone()
    }

    /// One integration's read error, when reading failed.
    #[cfg(test)]
    pub(crate) fn load_error(&self, kind: IntegrationKind) -> Option<&str> {
        match kind {
            IntegrationKind::ShellCommand => self.shell.error(),
            IntegrationKind::FolderMenu => self.folder.error(),
        }
    }

    /// The message a failed change reported.
    #[cfg(test)]
    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The debug selector of one row's switch.
    fn switch_id(kind: IntegrationKind) -> &'static str {
        match kind {
            IntegrationKind::ShellCommand => SHELL_COMMAND_SWITCH_ID,
            IntegrationKind::FolderMenu => FOLDER_MENU_SWITCH_ID,
        }
    }

    fn retry_id(kind: IntegrationKind) -> &'static str {
        match kind {
            IntegrationKind::ShellCommand => SHELL_COMMAND_RETRY_ID,
            IntegrationKind::FolderMenu => FOLDER_MENU_RETRY_ID,
        }
    }

    fn focus(&self, kind: IntegrationKind) -> &FocusHandle {
        match kind {
            IntegrationKind::ShellCommand => &self.shell_focus,
            IntegrationKind::FolderMenu => &self.folder_focus,
        }
    }

    fn load_mut(&mut self, kind: IntegrationKind) -> &mut Load {
        match kind {
            IntegrationKind::ShellCommand => &mut self.shell,
            IntegrationKind::FolderMenu => &mut self.folder,
        }
    }

    /// Reads one status again.
    fn refresh(&mut self, kind: IntegrationKind, cx: &mut Context<Self>) {
        let backend = Arc::clone(&self.backend);
        self.run(
            cx,
            async move { backend.load_status(kind).await },
            move |this, result, cx| {
                *this.load_mut(kind) = match result {
                    Ok(state) => Load::Loaded(state),
                    Err(error) => Load::Failed(error),
                };
                cx.notify();
            },
        );
    }

    /// Reads one status again after a failed read.
    pub(crate) fn retry(&mut self, kind: IntegrationKind, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        *self.load_mut(kind) = Load::Reading;
        self.error = None;
        cx.notify();
        let backend = Arc::clone(&self.backend);
        self.run(
            cx,
            async move { backend.load_status(kind).await },
            move |this, result, cx| {
                this.busy = false;
                *this.load_mut(kind) = match result {
                    Ok(state) => Load::Loaded(state),
                    Err(error) => Load::Failed(error),
                };
                cx.notify();
            },
        );
    }

    /// Installs or removes one integration, reporting a failure beside it.
    pub(crate) fn change(
        &mut self,
        kind: IntegrationKind,
        installed: bool,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();
        let backend = Arc::clone(&self.backend);
        let admin_prompt = self.text(cx, keys::system_integration::ADMIN_PROMPT);
        let failed = self.text(
            cx,
            match kind {
                IntegrationKind::ShellCommand => keys::system_integration::SHELL_COMMAND_FAILED,
                IntegrationKind::FolderMenu => keys::system_integration::FOLDER_MENU_FAILED,
            },
        );
        self.run(
            cx,
            async move {
                match kind {
                    IntegrationKind::ShellCommand => {
                        backend.set_shell(installed, admin_prompt).await
                    }
                    IntegrationKind::FolderMenu => backend.set_folder(installed).await,
                }
            },
            move |this, result, cx| {
                this.busy = false;
                match result {
                    Ok(state) => *this.load_mut(kind) = Load::Loaded(state),
                    Err(message) => this.error = Some(format!("{failed}: {message}")),
                }
                cx.notify();
            },
        );
    }

    /// Runs a backend future on the shared runtime and hands its result back on
    /// the UI thread.
    fn run<T, F>(
        &self,
        cx: &mut Context<Self>,
        work: F,
        done: impl FnOnce(&mut Self, Result<T, String>, &mut Context<Self>) + 'static,
    ) where
        T: Send + 'static,
        F: Future<Output = Result<T, String>> + Send + 'static,
    {
        let runtime = self.runtime.clone();
        let (result_tx, result_rx) = tokio::sync::oneshot::channel();
        runtime.spawn(async move {
            let _ = result_tx.send(work.await);
        });
        cx.spawn(async move |this, cx| {
            let result = result_rx
                .await
                .unwrap_or_else(|_| Err(BACKEND_STOPPED.to_string()));
            let _ = this.update(cx, |this, cx| done(this, result, cx));
        })
        .detach();
    }

    /// Focuses the switch a settings search result names.
    pub(crate) fn focus_search_result(
        &self,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        for (key, kind) in [
            (
                keys::system_integration::SHELL_COMMAND,
                IntegrationKind::ShellCommand,
            ),
            (
                keys::system_integration::FOLDER_MENU,
                IntegrationKind::FolderMenu,
            ),
        ] {
            if self.text(cx, key) == title {
                self.focus(kind).focus(window, cx);
                return true;
            }
        }
        false
    }

    /// Renders the section, or nothing where the platform supports neither
    /// integration and reading them reported no error.
    pub(crate) fn section(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if !self.open || (!self.shell.shown() && !self.folder.shown()) {
            return div().into_any_element();
        }
        let colors = self.theme.colors;
        let mut section = div()
            .id(SECTION_ID)
            .debug_selector(|| SECTION_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(10.0))
            .border_t(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .pt(px(12.0))
            .child(self.header(cx));
        if let Some(error) = self.error.clone() {
            section = section.child(
                div()
                    .id(ERROR_ID)
                    .debug_selector(|| ERROR_ID.to_string())
                    .whitespace_normal()
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(hsla(colors.destructive, 1.0))
                    .child(error),
            );
        }
        for kind in [IntegrationKind::ShellCommand, IntegrationKind::FolderMenu] {
            section = section.child(self.integration_row(kind, cx));
        }
        section.test_support().into_any_element()
    }

    /// The section heading.
    fn header(&self, cx: &mut Context<Self>) -> Div {
        let colors = self.theme.colors;
        div()
            .flex()
            .items_start()
            .gap(px(8.0))
            .child(
                div()
                    .flex_shrink_0()
                    .mt(px(1.0))
                    .id("settings-icon")
                    .action_icon(SQUARE_TERMINAL, hsla(colors.muted_foreground, 1.0), 16.0),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(14.0))
                            .line_height(px(18.0))
                            .font_weight(FontWeight(500.0))
                            .text_color(hsla(colors.foreground, 1.0))
                            .child(self.text(cx, keys::system_integration::TITLE)),
                    )
                    .child(self.description(self.text(cx, keys::system_integration::DESCRIPTION))),
            )
    }

    /// One integration's row: its switch, or the retry button after a failed
    /// read.
    fn integration_row(&self, kind: IntegrationKind, cx: &mut Context<Self>) -> Div {
        let colors = self.theme.colors;
        let glyph = match kind {
            IntegrationKind::ShellCommand => SQUARE_TERMINAL,
            IntegrationKind::FolderMenu => FOLDER_OPEN,
        };
        let (title_key, description_key) = match kind {
            IntegrationKind::ShellCommand => (
                keys::system_integration::SHELL_COMMAND,
                if cfg!(target_os = "macos") {
                    keys::system_integration::SHELL_COMMAND_DESC_MACOS
                } else {
                    keys::system_integration::SHELL_COMMAND_DESC
                },
            ),
            IntegrationKind::FolderMenu => (
                keys::system_integration::FOLDER_MENU,
                if cfg!(target_os = "macos") {
                    keys::system_integration::FOLDER_MENU_DESC_MACOS
                } else {
                    keys::system_integration::FOLDER_MENU_DESC
                },
            ),
        };
        let label = self.text(cx, title_key);
        let mut description = self.description(self.text(cx, description_key));
        let load = match kind {
            IntegrationKind::ShellCommand => &self.shell,
            IntegrationKind::FolderMenu => &self.folder,
        };
        if let Some(error) = load.error() {
            description = description.child(
                div()
                    .mt(px(4.0))
                    .whitespace_normal()
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(hsla(colors.destructive, 1.0))
                    .child(self.text_with(cx, keys::system_integration::LOAD_FAILED, error)),
            );
        }
        let checked = load.state().is_some_and(|state| state.installed);
        let enabled = load.state().is_some();
        let entity = cx.entity().downgrade();
        let aria = label.clone();
        let control: AnyElement = if load.error().is_some() {
            let retry = self.text(cx, keys::system_integration::RETRY);
            button(
                Self::retry_id(kind),
                retry.clone(),
                Variant::Outline,
                ButtonSize::Sm,
                ButtonState {
                    disabled: self.busy,
                    ..ButtonState::default()
                },
                self.theme,
            )
            .debug_selector({
                let id = Self::retry_id(kind);
                move || id.to_string()
            })
            .aria_label(retry)
            .on_click(cx.listener(move |this, _, _, cx| this.retry(kind, cx)))
            .test_support()
            .into_any_element()
        } else {
            switch(
                Self::switch_id(kind),
                SwitchState {
                    checked,
                    disabled: self.busy || !enabled,
                    ..SwitchState::default()
                },
                self.theme,
                move |next, _, _, app| {
                    let _ = entity.update(app, |this, cx| this.change(kind, next, cx));
                },
            )
            .track_focus(self.focus(kind))
            .flex_shrink_0()
            .debug_selector({
                let id = Self::switch_id(kind);
                move || id.to_string()
            })
            .accessibility_label(aria)
            .into_any_element()
        };
        div()
            .flex()
            .items_start()
            .justify_between()
            .gap(px(16.0))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.0))
                    .min_w_0()
                    .child(
                        div()
                            .flex_shrink_0()
                            .mt(px(1.0))
                            .id(("integration-icon", kind as usize))
                            .action_icon(glyph, hsla(colors.muted_foreground, 1.0), 16.0),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .line_height(px(18.0))
                                    .font_weight(FontWeight(500.0))
                                    .text_color(hsla(colors.foreground, 1.0))
                                    .child(label),
                            )
                            .child(description),
                    ),
            )
            .child(div().flex_shrink_0().child(control))
    }

    fn description(&self, text: String) -> Div {
        let colors = self.theme.colors;
        div()
            .mt(px(2.0))
            .whitespace_normal()
            .text_size(px(12.0))
            .line_height(px(16.0))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .child(text)
    }

    fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a system integration label: {error}");
            key.as_str().to_string()
        })
    }

    /// A label whose catalogue text fills in the `error` argument.
    fn text_with(&self, cx: &App, key: TranslationKey, error: &str) -> String {
        use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
        let arguments = [("error", ArgumentValue::Text(error))];
        let request = TranslationRequest::new(key).arguments(&arguments);
        self.locale
            .read(cx)
            .translate(request)
            .unwrap_or_else(|failure| {
                eprintln!("tterm-gpui: failed to translate a system integration label: {failure}");
                key.as_str().to_string()
            })
    }
}
