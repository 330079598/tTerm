//! The General settings page: the interface language, the SFTP drawer's
//! defaults and external editor, the ZMODEM transfer rows, what a restart
//! restores and what closing or hiding the window does.
//!
//! Every control saves as soon as it changes, the way the reference page does,
//! so the page has no Save button and keeps no draft. A write in flight keeps
//! the route open ([`GeneralSetting::can_close`]) and disables the switches
//! until it reports back. A failed write shows the writer's message and leaves
//! the saved values alone, because the configuration snapshot only changes
//! after the strict config file accepted the edit.

use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, EventEmitter, FocusHandle, Task, Window};
use tterm_core::background::CloseBehavior;
use tterm_core::config::AppConfig;
use tterm_core::config::general_file::GeneralSettingsEdit;
use tterm_core::config::sftp_start_directory::SftpStartDirectory;
use tterm_core::i18n::keys;
use tterm_core::i18n::language::Language;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::services::AppServices;
use tterm_ui::tokens::theme::Theme;

mod background_throttling;
mod choice_row;
// The settings page mounts its confirmation and the window test looks its
// rows up by selector, so the section is one level above `view`.
pub(crate) mod maintenance;
mod path_rows;
mod system_integration;
mod transfer_limits;
mod view;
mod zmodem;

#[cfg(test)]
mod tests;

use crate::config_state::ConfigState;
use crate::locale::Locale;
#[cfg(test)]
use maintenance::MaintenanceBackend;
use maintenance::{Maintenance, OfflineMaintenanceBackend};
#[cfg(test)]
use system_integration::SystemIntegrationBackend;
use system_integration::{OfflineSystemIntegrationBackend, SystemIntegration};
use transfer_limits::TransferLimits;

/// The page, its sections and the controls the route tests look up.
pub(crate) const SECTION_ID: &str = "settings-general";
pub(crate) const ERROR_ID: &str = "settings-general-error";
pub(crate) const LANGUAGE_SECTION_ID: &str = "settings-general-language";
pub(crate) const LANGUAGE_EN_ID: &str = "settings-general-language-en";
pub(crate) const LANGUAGE_ZH_ID: &str = "settings-general-language-zh";
pub(crate) const SFTP_SECTION_ID: &str = "settings-general-sftp";
pub(crate) const SFTP_START_HOME_ID: &str = "settings-general-sftp-start-home";
pub(crate) const SFTP_START_LAST_ID: &str = "settings-general-sftp-start-last";
pub(crate) const SFTP_START_TERMINAL_ID: &str = "settings-general-sftp-start-terminal";
pub(crate) const SFTP_PASTE_UPLOAD_SWITCH_ID: &str = "settings-general-sftp-paste-upload-switch";
pub(crate) const SFTP_EXTERNAL_ASK_ID: &str = "settings-general-sftp-external-ask";
pub(crate) const SFTP_EXTERNAL_AUTO_ID: &str = "settings-general-sftp-external-auto";
pub(crate) const STARTUP_SECTION_ID: &str = "settings-general-startup";
pub(crate) const RESTORE_ALL_SWITCH_ID: &str = "settings-general-restore-all-switch";
pub(crate) const RESTORE_CONTENT_SWITCH_ID: &str = "settings-general-restore-content-switch";
pub(crate) const RESUME_AGENTS_SWITCH_ID: &str = "settings-general-resume-agents-switch";
pub(crate) const BACKGROUND_SECTION_ID: &str = "settings-general-background";
pub(crate) const TRAY_ANIMATION_SWITCH_ID: &str = "settings-general-tray-animation-switch";
pub(crate) const CLOSE_ASK_ID: &str = "settings-general-close-ask";
pub(crate) const CLOSE_TRAY_ID: &str = "settings-general-close-tray";
pub(crate) const CLOSE_QUIT_ID: &str = "settings-general-close-quit";
pub(crate) const GENERAL_CLEAR_SESSION_BUTTON_ID: &str = "settings-general-clear-session";
pub(crate) const GENERAL_ABOUT_BUTTON_ID: &str = "settings-general-about";

/// An event the page raises for the window that mounts it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GeneralSettingEvent {
    /// The Maintenance row asks for the window's About dialog.
    OpenAbout,
}

impl EventEmitter<GeneralSettingEvent> for GeneralSetting {}

/// The saved choices the page renders, read once per frame.
///
/// A stored value this version does not know falls back to the choice the
/// configuration defaults to, so the page always shows one active option.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GeneralValues {
    /// The language the interface and the catalogue run in.
    pub(crate) language: Language,
    /// Where a tab's SFTP drawer first opens.
    pub(crate) sftp_start_directory: SftpStartDirectory,
    /// Whether pasting copied files into the drawer uploads them.
    pub(crate) sftp_paste_upload: bool,
    /// Whether saving a file opened in another program uploads it at once.
    pub(crate) sftp_external_upload_auto: bool,
    /// The per-tab SFTP channel budget shared across active transfers.
    pub(crate) sftp_transfer_parallelism: u16,
    /// Maximum concurrent SFTP file transfers per tab.
    pub(crate) sftp_max_concurrent_transfers: u16,
    /// The combined upload cap in KiB/s; 0 is unlimited.
    pub(crate) sftp_upload_limit_kib: u32,
    /// The combined download cap in KiB/s; 0 is unlimited.
    pub(crate) sftp_download_limit_kib: u32,
    /// How many queued deletes an SFTP delete sends as one recursive server
    /// command instead of deleting each entry itself.
    pub(crate) sftp_delete_command_threshold: u32,
    /// The program that opens an SFTP file for external editing; empty means
    /// the operating system's default.
    pub(crate) sftp_external_editor: String,
    /// Whether terminal output is scanned for `rz`/`sz` triggers.
    pub(crate) zmodem_auto_detect_enabled: bool,
    /// Where auto-detected ZMODEM downloads are saved; empty means the
    /// platform's Downloads folder.
    pub(crate) zmodem_download_directory: String,
    /// What a hidden window does: `"throttle"`, `"disabled"` or `"suspend"`.
    pub(crate) background_throttling: String,
    /// Whether a restart reopens every saved connection or only active tabs.
    pub(crate) restore_all_connections: bool,
    /// Whether a restart shows each terminal tab's content from before.
    pub(crate) restore_terminal_content: bool,
    /// Whether a restart continues the AI agent sessions a tab was running.
    pub(crate) resume_agent_sessions: bool,
    /// What closing the main window does.
    pub(crate) close_behavior: CloseBehavior,
    /// Whether the tray icon animates while an agent works or waits.
    pub(crate) tray_agent_animation: bool,
}

impl From<&AppConfig> for GeneralValues {
    fn from(config: &AppConfig) -> Self {
        Self {
            language: Language::from_locale(&config.language),
            sftp_start_directory: SftpStartDirectory::parse(&config.sftp_start_directory)
                .unwrap_or(SftpStartDirectory::Last),
            sftp_paste_upload: config.sftp_paste_upload_enabled,
            sftp_external_upload_auto: config.sftp_external_upload == "auto",
            sftp_transfer_parallelism: config.sftp_transfer_parallelism,
            sftp_max_concurrent_transfers: config.sftp_max_concurrent_transfers,
            sftp_upload_limit_kib: config.sftp_upload_limit_kib,
            sftp_download_limit_kib: config.sftp_download_limit_kib,
            sftp_delete_command_threshold: config.sftp_delete_command_threshold,
            sftp_external_editor: config.sftp_external_editor.clone(),
            zmodem_auto_detect_enabled: config.zmodem_auto_detect_enabled,
            zmodem_download_directory: config.zmodem_download_directory.clone(),
            background_throttling: background_throttling::normalize_background_throttling(
                &config.background_throttling,
            )
            .to_string(),
            restore_all_connections: config.startup_session_restore_mode == "all",
            restore_terminal_content: config.restore_terminal_content,
            resume_agent_sessions: config.resume_agent_sessions,
            close_behavior: CloseBehavior::parse(&config.close_behavior),
            tray_agent_animation: config.tray_agent_animation,
        }
    }
}

/// The General preferences, saved one change at a time.
pub(crate) struct GeneralSetting {
    config: Entity<ConfigState>,
    locale: Entity<Locale>,
    theme: Theme,
    saving: bool,
    error: Option<String>,
    open: bool,
    language_focus: FocusHandle,
    sftp_start_focus: FocusHandle,
    sftp_paste_focus: FocusHandle,
    sftp_external_focus: FocusHandle,
    sftp_external_editor_focus: FocusHandle,
    zmodem_auto_detect_focus: FocusHandle,
    zmodem_download_focus: FocusHandle,
    restore_all_focus: FocusHandle,
    restore_content_focus: FocusHandle,
    resume_agents_focus: FocusHandle,
    close_behavior_focus: FocusHandle,
    background_throttling_focus: FocusHandle,
    tray_animation_focus: FocusHandle,
    /// The background throttling the page opened with. The window applies the
    /// saved policy only when it is built, so a saved value that differs asks
    /// for a restart.
    initial_background_throttling: String,
    /// The message a failed restart reported, shown beside the restart row.
    background_restart_error: Option<String>,
    /// The one path dialog the external editor and ZMODEM rows share.
    picker: path_rows::PathPicker,
    /// The SFTP transfer-limit fields, created on the first render because a
    /// text field needs a window.
    transfer: Option<TransferLimits>,
    /// The `tterm` command and folder-menu rows, which reach the platform
    /// asynchronously.
    system_integration: Entity<SystemIntegration>,
    /// The Clear Session and About rows, and their confirmation.
    maintenance: Maintenance,
}

impl GeneralSetting {
    /// Creates the page over the shared configuration and locale.
    ///
    /// Both entities are observed, so a change another surface wrote — a
    /// language switch, a new close behavior, an external config edit — repaints
    /// every control without the page keeping a copy.
    pub(crate) fn new(
        config: Entity<ConfigState>,
        locale: Entity<Locale>,
        theme: Theme,
        services: Option<Arc<AppServices>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let runtime = config.read(cx).runtime().clone();
        let maintenance = match &services {
            Some(services) => Maintenance::live(services, cx),
            None => Maintenance::new(Arc::new(OfflineMaintenanceBackend), cx),
        };
        let system_integration = cx.new(|cx| match services {
            Some(services) => {
                SystemIntegration::live(&services, runtime, locale.clone(), theme, cx)
            }
            None => SystemIntegration::new(
                Arc::new(OfflineSystemIntegrationBackend),
                runtime,
                locale.clone(),
                theme,
                cx,
            ),
        });
        Self::with_system_integration(config, locale, theme, system_integration, maintenance, cx)
    }

    /// Creates the page with a System integration backend a test supplies, so
    /// the toggles never reach the machine's own shell command or folder menu.
    #[cfg(test)]
    pub(crate) fn with_system_integration_backend(
        config: Entity<ConfigState>,
        locale: Entity<Locale>,
        theme: Theme,
        backend: Arc<dyn SystemIntegrationBackend>,
        cx: &mut Context<Self>,
    ) -> Self {
        let runtime = config.read(cx).runtime().clone();
        let system_integration =
            cx.new(|cx| SystemIntegration::new(backend, runtime, locale.clone(), theme, cx));
        let maintenance = Maintenance::new(Arc::new(OfflineMaintenanceBackend), cx);
        Self::with_system_integration(config, locale, theme, system_integration, maintenance, cx)
    }

    /// Creates the page with a Maintenance backend a test supplies, so clearing
    /// the session never reaches the database of the machine running the test.
    #[cfg(test)]
    pub(crate) fn with_maintenance_backend(
        config: Entity<ConfigState>,
        locale: Entity<Locale>,
        theme: Theme,
        backend: Arc<dyn MaintenanceBackend>,
        cx: &mut Context<Self>,
    ) -> Self {
        let runtime = config.read(cx).runtime().clone();
        let system_integration = cx.new(|cx| {
            SystemIntegration::new(
                Arc::new(OfflineSystemIntegrationBackend),
                runtime,
                locale.clone(),
                theme,
                cx,
            )
        });
        let maintenance = Maintenance::new(backend, cx);
        Self::with_system_integration(config, locale, theme, system_integration, maintenance, cx)
    }

    fn with_system_integration(
        config: Entity<ConfigState>,
        locale: Entity<Locale>,
        theme: Theme,
        system_integration: Entity<SystemIntegration>,
        maintenance: Maintenance,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&config, |_, _, cx| cx.notify()).detach();
        cx.observe(&locale, |_, _, cx| cx.notify()).detach();
        cx.observe(&system_integration, |_, _, cx| cx.notify())
            .detach();
        let initial_background_throttling = background_throttling::normalize_background_throttling(
            &config.read(cx).config().background_throttling,
        )
        .to_string();
        Self {
            config,
            locale,
            theme,
            saving: false,
            error: None,
            open: false,
            language_focus: cx.focus_handle(),
            sftp_start_focus: cx.focus_handle(),
            sftp_paste_focus: cx.focus_handle(),
            sftp_external_focus: cx.focus_handle(),
            sftp_external_editor_focus: cx.focus_handle(),
            zmodem_auto_detect_focus: cx.focus_handle(),
            zmodem_download_focus: cx.focus_handle(),
            restore_all_focus: cx.focus_handle(),
            restore_content_focus: cx.focus_handle(),
            resume_agents_focus: cx.focus_handle(),
            close_behavior_focus: cx.focus_handle(),
            background_throttling_focus: cx.focus_handle(),
            tray_animation_focus: cx.focus_handle(),
            initial_background_throttling,
            background_restart_error: None,
            picker: path_rows::PathPicker::default(),
            transfer: None,
            system_integration,
            maintenance,
        }
    }

    /// Replaces the interface palette without touching a write in flight.
    pub(crate) fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        self.system_integration
            .update(cx, |section, cx| section.set_theme(theme, cx));
        cx.notify();
    }

    /// Shows the page for this settings visit with the saved values.
    pub(crate) fn open_page(&mut self, cx: &mut Context<Self>) {
        if self.open {
            return;
        }
        self.open = true;
        self.error = None;
        self.system_integration
            .update(cx, |section, cx| section.open_page(cx));
        cx.notify();
    }

    /// Hides the page. A write in flight keeps the route open instead, because
    /// closing it would hide the writer's answer from the user.
    pub(crate) fn close_page(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.is_open() {
            return true;
        }
        if self.saving || !self.system_integration.read(cx).can_close() {
            return false;
        }
        self.open = false;
        self.error = None;
        self.transfer = None;
        self.background_restart_error = None;
        self.picker.reset();
        self.maintenance.close_page();
        self.system_integration
            .update(cx, |section, cx| section.close_page(cx));
        cx.notify();
        true
    }

    /// Whether the route may close without dropping a pending write.
    pub(crate) fn can_close(&self, cx: &App) -> bool {
        !self.saving && self.maintenance.can_close() && self.system_integration.read(cx).can_close()
    }

    /// Whether the page was opened for this settings visit.
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    /// Saves the interface language through the shared General settings write.
    ///
    /// The catalogue and every open surface switch only after the strict config
    /// file accepted the edit, so a failed write keeps the current language.
    pub(crate) fn save_language(&mut self, language: Language, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.begin_save();
        cx.notify();
        let task = self
            .config
            .update(cx, |config, cx| config.save_language(language, cx));
        self.await_save(task, cx);
    }

    /// Saves one field the SFTP drawer or the startup restore reads.
    pub(crate) fn save_edit(&mut self, edit: GeneralSettingsEdit, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.begin_save();
        cx.notify();
        let task = self
            .config
            .update(cx, |config, cx| config.save_general_settings(edit, cx));
        self.await_save(task, cx);
    }

    /// Saves the behavior closing the window applies the next time.
    pub(crate) fn save_close_behavior(&mut self, behavior: CloseBehavior, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.begin_save();
        cx.notify();
        let task = self
            .config
            .update(cx, |config, cx| config.save_close_behavior(behavior, cx));
        self.await_save(task, cx);
    }

    /// Focuses the control a settings search result names.
    ///
    /// A section title lands on that section's first control, so the result
    /// always opens where the user can act on it. Returns whether the title
    /// named a control on this page.
    pub(crate) fn focus_search_result(
        &mut self,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let targets = [
            (keys::general::LANGUAGE_TITLE, &self.language_focus),
            (keys::general::SFTP_TITLE, &self.sftp_start_focus),
            (keys::general::SFTP_START_DIRECTORY, &self.sftp_start_focus),
            (keys::general::SFTP_PASTE_UPLOAD, &self.sftp_paste_focus),
            (
                keys::general::SFTP_EXTERNAL_EDITOR,
                &self.sftp_external_editor_focus,
            ),
            (
                keys::general::SFTP_EXTERNAL_UPLOAD,
                &self.sftp_external_focus,
            ),
            (keys::general::ZMODEM_TITLE, &self.zmodem_auto_detect_focus),
            (
                keys::general::ZMODEM_AUTO_DETECT,
                &self.zmodem_auto_detect_focus,
            ),
            (
                keys::general::ZMODEM_DOWNLOAD_DIRECTORY,
                &self.zmodem_download_focus,
            ),
            (keys::general::STARTUP_TITLE, &self.restore_all_focus),
            (
                keys::general::RESTORE_ALL_CONNECTIONS,
                &self.restore_all_focus,
            ),
            (
                keys::general::RESTORE_TERMINAL_CONTENT,
                &self.restore_content_focus,
            ),
            (
                keys::general::RESUME_AGENT_SESSIONS,
                &self.resume_agents_focus,
            ),
            (keys::general::BACKGROUND_TITLE, &self.close_behavior_focus),
            (keys::general::CLOSE_BEHAVIOR, &self.close_behavior_focus),
            (
                keys::general::BACKGROUND_THROTTLING,
                &self.background_throttling_focus,
            ),
            (
                keys::general::TRAY_AGENT_ANIMATION,
                &self.tray_animation_focus,
            ),
            (
                keys::about::SETTINGS_MAINTENANCE,
                &self.maintenance.clear_focus,
            ),
            (
                keys::about::SETTINGS_CLEAR_SESSION,
                &self.maintenance.clear_focus,
            ),
            (keys::about::SETTINGS_ABOUT, &self.maintenance.about_focus),
        ];
        for (key, focus) in targets {
            if self.text(cx, key) == title {
                focus.focus(window, cx);
                return true;
            }
        }
        if self.focus_transfer_limit(title, window, cx) {
            return true;
        }
        self.system_integration.update(cx, |section, cx| {
            section.focus_search_result(title, window, cx)
        })
    }

    fn begin_save(&mut self) {
        self.saving = true;
        self.error = None;
    }

    /// Waits for the shared save so the page can show its result and enable the
    /// controls again; [`ConfigState`] publishes the accepted snapshot itself.
    fn await_save(&mut self, task: Task<Result<(), String>>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| this.finish_save(result, cx));
        })
        .detach();
    }

    fn finish_save(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        self.saving = false;
        match result {
            Ok(()) => self.error = None,
            Err(message) => self.error = Some(message),
        }
        cx.notify();
    }

    fn values(&self, cx: &App) -> GeneralValues {
        GeneralValues::from(self.config.read(cx).config())
    }

    fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a general setting label: {error}");
            key.as_str().to_string()
        })
    }
}

/// Test access to the page's pending write and its error.
#[cfg(test)]
impl GeneralSetting {
    pub(crate) fn is_saving(&self) -> bool {
        self.saving
    }

    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// One System integration row's state, once it has been read.
    pub(crate) fn system_integration_state(
        &self,
        kind: system_integration::IntegrationKind,
        cx: &App,
    ) -> Option<system_integration::IntegrationState> {
        self.system_integration.read(cx).state(kind)
    }

    /// One System integration row's read error.
    pub(crate) fn system_integration_load_error(
        &self,
        kind: system_integration::IntegrationKind,
        cx: &App,
    ) -> Option<String> {
        self.system_integration
            .read(cx)
            .load_error(kind)
            .map(str::to_string)
    }

    /// The message a failed System integration change reported.
    pub(crate) fn system_integration_error(&self, cx: &App) -> Option<String> {
        self.system_integration.read(cx).error().map(str::to_string)
    }

    /// Whether a System integration read or change is in flight.
    pub(crate) fn is_system_integration_busy(&self, cx: &App) -> bool {
        self.system_integration.read(cx).is_busy()
    }

    /// The focus stop of one System integration switch.
    pub(crate) fn system_integration_focus(
        &self,
        kind: system_integration::IntegrationKind,
        cx: &App,
    ) -> gpui_kit::FocusHandle {
        self.system_integration.read(cx).focus_handle(kind)
    }

    /// The focus stop of the Clear Session button.
    pub(crate) fn clear_session_focus(&self) -> &gpui_kit::FocusHandle {
        &self.maintenance.clear_focus
    }

    /// The focus stop of the SFTP external editor row.
    pub(crate) fn external_editor_focus(&self) -> &gpui_kit::FocusHandle {
        &self.sftp_external_editor_focus
    }

    /// The focus stop of the ZMODEM auto-detect switch.
    pub(crate) fn zmodem_auto_detect_focus(&self) -> &gpui_kit::FocusHandle {
        &self.zmodem_auto_detect_focus
    }

    /// The focus stop of the ZMODEM download directory row.
    pub(crate) fn zmodem_download_focus(&self) -> &gpui_kit::FocusHandle {
        &self.zmodem_download_focus
    }

    /// The focus stop of the macOS background throttling row.
    pub(crate) fn background_throttling_focus(&self) -> &gpui_kit::FocusHandle {
        &self.background_throttling_focus
    }

    /// The focus stop of the About button.
    pub(crate) fn about_focus(&self) -> &gpui_kit::FocusHandle {
        &self.maintenance.about_focus
    }

    /// Whether the Clear Session confirmation is on screen.
    pub(crate) fn confirm_open(&self) -> bool {
        self.maintenance.confirm_open()
    }

    /// Whether the session delete is in flight.
    pub(crate) fn is_clearing(&self) -> bool {
        self.maintenance.is_clearing()
    }

    /// The message a failed delete or restart reported.
    pub(crate) fn maintenance_error(&self) -> Option<&str> {
        self.maintenance.error()
    }
}
