//! Backup, WebDAV, synchronization and import controls.
//!
//! The page is a native front end over the same core services the Tauri
//! command handlers use. Long-running work updates the entity only when the
//! settings route is still open and the operation belongs to its latest
//! generation, so a cancelled file dialog cannot overwrite a newer draft.

use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, FocusHandle, Subscription, Window};
use tterm_core::backup::AutomaticBackupSettings;
use tterm_core::backup::BackupExportResult;
use tterm_core::backup::BackupHistoryEntry;
use tterm_core::backup::BackupImportResult;
use tterm_core::backup::BackupInspectResult;
use tterm_core::backup::BackupSelection;
use tterm_core::backup::remote::RemoteBackupEntry;
use tterm_core::backup::remote::WebDavBackupStatus;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::services::AppServices;
#[cfg(test)]
use tterm_core::ssh::secret_store::types::SecretBackendStatus;
use tterm_core::ssh::secret_store::verification::VerificationPurpose;
use tterm_core::sync::SyncStatus;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use crate::locale::Locale;

use self::vault::VaultUiState;

mod actions;
mod remote_selection;
#[cfg(test)]
mod tests;
mod vault;
mod view;
mod webdav_form;

pub(crate) const PAGE_ID: &str = "settings-data-migration";
pub(crate) const BACKUP_VIEW_ID: &str = "settings-data-migration-backup-view";
pub(crate) const WEBDAV_VIEW_ID: &str = "settings-data-migration-webdav-view";
pub(crate) const IMPORT_VIEW_ID: &str = "settings-data-migration-import-view";
pub(crate) const HISTORY_VIEW_ID: &str = "settings-data-migration-history-view";
pub(crate) const NOTICE_ID: &str = "settings-data-migration-notice";
pub(crate) const ERROR_ID: &str = "settings-data-migration-error";
pub(crate) const CONFIRMATION_ID: &str = "settings-data-migration-confirmation";
pub(crate) const CONFIRMATION_CLOSE_ID: &str = "settings-data-migration-confirmation-close";
pub(crate) const CONFIRMATION_TRAP_ID: &str = "settings-data-migration-confirmation-trap";
pub(crate) const EXPORT_BUTTON_ID: &str = "settings-data-migration-export";
pub(crate) const AUTO_SAVE_BUTTON_ID: &str = "settings-data-migration-auto-save";
pub(crate) const BACKUP_NOW_BUTTON_ID: &str = "settings-data-migration-backup-now";
pub(crate) const IMPORT_BUTTON_ID: &str = "settings-data-migration-import";
pub(crate) const WEBDAV_SAVE_BUTTON_ID: &str = "settings-data-migration-webdav-save";
pub(crate) const WEBDAV_TEST_BUTTON_ID: &str = "settings-data-migration-webdav-test";
pub(crate) const WEBDAV_UPLOAD_BUTTON_ID: &str = "settings-data-migration-webdav-upload";
pub(crate) const WEBDAV_TOGGLE_PASSWORD_BUTTON_ID: &str =
    "settings-data-migration-webdav-toggle-password";
pub(crate) const WEBDAV_INSECURE_URL_ID: &str = "settings-data-migration-webdav-insecure-url";
pub(crate) const WEBDAV_LOCATION_ID: &str = "settings-data-migration-webdav-location";
pub(crate) const WEBDAV_RETENTION_HINT_ID: &str = "settings-data-migration-webdav-retention-hint";
pub(crate) const WEBDAV_LAST_FAILED_ID: &str = "settings-data-migration-webdav-last-failed";
pub(crate) const WEBDAV_LAST_BACKUP_ID: &str = "settings-data-migration-webdav-last-backup";
pub(crate) const WEBDAV_ENCRYPTION_ID: &str = "settings-data-migration-webdav-encryption";
pub(crate) const WEBDAV_FREQUENCY_ID: &str = "settings-data-migration-webdav-frequency";
pub(crate) const REMOTE_BACKUPS_CARD_ID: &str = "settings-data-migration-remote-card";
pub(crate) const REMOTE_REFRESH_ID: &str = "settings-data-migration-remote-refresh";
pub(crate) const REMOTE_UNCONFIGURED_ID: &str = "settings-data-migration-remote-unconfigured";
pub(crate) const REMOTE_LOCKED_ID: &str = "settings-data-migration-remote-locked";
pub(crate) const REMOTE_LIST_ERROR_ID: &str = "settings-data-migration-remote-list-error";
pub(crate) const REMOTE_LOADING_ID: &str = "settings-data-migration-remote-loading";
pub(crate) const REMOTE_EMPTY_ID: &str = "settings-data-migration-remote-empty";
pub(crate) const REMOTE_SELECT_ALL_ID: &str = "settings-data-migration-remote-select-all";
pub(crate) const REMOTE_LIST_ID: &str = "settings-data-migration-remote-list";
pub(crate) const REMOTE_DELETE_SELECTED_ID: &str = "settings-data-migration-remote-delete-selected";
pub(crate) const REMOTE_ROW_PREFIX: &str = "settings-data-migration-remote-row-";
pub(crate) const REMOTE_SELECT_PREFIX: &str = "settings-data-migration-remote-select-";
pub(crate) const REMOTE_DOWNLOAD_PREFIX: &str = "settings-data-migration-remote-download-";
pub(crate) const REMOTE_RESTORE_PREFIX: &str = "settings-data-migration-remote-restore-";
pub(crate) const REMOTE_DELETE_PREFIX: &str = "settings-data-migration-remote-delete-";
pub(crate) const SYNC_NOW_BUTTON_ID: &str = "settings-data-migration-sync-now";
pub(crate) const SYNC_RESET_BUTTON_ID: &str = "settings-data-migration-sync-reset";
pub(crate) const VAULT_BANNER_ID: &str = "settings-data-migration-vault-banner";
pub(crate) const VAULT_PASSWORD_INPUT_ID: &str = "settings-data-migration-vault-password";
pub(crate) const VAULT_UNLOCK_BUTTON_ID: &str = "settings-data-migration-vault-unlock";
pub(crate) const VAULT_CANCEL_BUTTON_ID: &str = "settings-data-migration-vault-cancel";
pub(crate) const VAULT_ERROR_ID: &str = "settings-data-migration-vault-error";

/// The four views inside the migration page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MigrationView {
    Backup,
    WebDav,
    Import,
    History,
}

impl MigrationView {
    const ALL: [Self; 4] = [Self::Backup, Self::WebDav, Self::Import, Self::History];

    fn label_key(self) -> TranslationKey {
        match self {
            Self::Backup => keys::DATA_MIGRATION_BACKUP_TAB,
            Self::WebDav => keys::DATA_MIGRATION_WEBDAV_TAB,
            Self::Import => keys::DATA_MIGRATION_IMPORT_TAB,
            Self::History => keys::DATA_MIGRATION_HISTORY_TAB,
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Backup => "settings-data-migration-view-backup",
            Self::WebDav => "settings-data-migration-view-webdav",
            Self::Import => "settings-data-migration-view-import",
            Self::History => "settings-data-migration-view-history",
        }
    }
}

/// The action currently holding the page busy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BusyAction {
    Export,
    Inspect,
    Verify,
    Import,
    SaveAutomatic,
    BackupNow,
    DeleteHistory,
    SaveWebDav,
    TestWebDav,
    UploadWebDav,
    ListWebDav,
    DownloadWebDav,
    DeleteWebDav,
    ClearWebDav,
    SaveSync,
    Sync,
    ResetSync,
}

/// A destructive action waiting for the user to confirm it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PendingConfirmation {
    Import,
    DeleteHistory { path: String, name: String },
    ClearWebDav,
    DeleteRemote { file_name: String },
    DeleteRemoteSelected { file_names: Vec<String> },
    ResetSync,
}

/// Whether a row operation is downloading a copy or restoring one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RemoteRowActionKind {
    Download,
    Restore,
}

/// The remote file whose row currently holds an operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RemoteRowAction {
    pub(crate) file_name: String,
    pub(crate) kind: RemoteRowActionKind,
}

/// The verification the shared secret store asks for before a sensitive action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VerificationMethod {
    System,
    MasterPassword,
}

/// The action retried once the user has verified their identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum VerificationRetry {
    Export(PathBuf),
    Import,
    SaveWebDav,
    UploadWebDav,
}

/// A master-password prompt waiting for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PendingVerification {
    pub(crate) method: VerificationMethod,
    pub(crate) purpose: VerificationPurpose,
    pub(crate) retry: VerificationRetry,
}

/// One category in the backup and automatic-backup grids.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BackupCategory {
    Settings,
    Profiles,
    Session,
    KnownHosts,
    SftpDirectories,
    Commands,
    Themes,
    Logs,
    Secrets,
}

impl BackupCategory {
    pub(crate) const ALL: [Self; 9] = [
        Self::Settings,
        Self::Profiles,
        Self::Session,
        Self::KnownHosts,
        Self::SftpDirectories,
        Self::Commands,
        Self::Themes,
        Self::Logs,
        Self::Secrets,
    ];

    fn label_key(self) -> TranslationKey {
        match self {
            Self::Settings => keys::DATA_MIGRATION_CATEGORY_SETTINGS,
            Self::Profiles => keys::DATA_MIGRATION_CATEGORY_PROFILES,
            Self::Session => keys::DATA_MIGRATION_CATEGORY_SESSION,
            Self::KnownHosts => keys::DATA_MIGRATION_CATEGORY_KNOWN_HOSTS,
            Self::SftpDirectories => keys::DATA_MIGRATION_CATEGORY_SFTP_DIRECTORIES,
            Self::Commands => keys::DATA_MIGRATION_CATEGORY_COMMANDS,
            Self::Themes => keys::DATA_MIGRATION_CATEGORY_THEMES,
            Self::Logs => keys::DATA_MIGRATION_CATEGORY_LOGS,
            Self::Secrets => keys::DATA_MIGRATION_CATEGORY_SECRETS,
        }
    }

    pub(crate) fn value(self, selection: &BackupSelection) -> bool {
        match self {
            Self::Settings => selection.settings,
            Self::Profiles => selection.profiles,
            Self::Session => selection.session,
            Self::KnownHosts => selection.known_hosts,
            Self::SftpDirectories => selection.sftp_directories,
            Self::Commands => selection.command_library,
            Self::Themes => selection.themes,
            Self::Logs => selection.logs,
            Self::Secrets => selection.secrets,
        }
    }

    pub(crate) fn set(self, selection: &mut BackupSelection, checked: bool) {
        match self {
            Self::Settings => selection.settings = checked,
            Self::Profiles => selection.profiles = checked,
            Self::Session => selection.session = checked,
            Self::KnownHosts => selection.known_hosts = checked,
            Self::SftpDirectories => selection.sftp_directories = checked,
            Self::Commands => selection.command_library = checked,
            Self::Themes => selection.themes = checked,
            Self::Logs => selection.logs = checked,
            Self::Secrets => selection.secrets = checked,
        }
    }

    /// Applies the WebDAV selection rules: passwords need their profiles, and
    /// removing profiles removes the passwords with them.
    pub(crate) fn set_with_dependencies(self, selection: &mut BackupSelection, checked: bool) {
        self.set(selection, checked);
        if self == Self::Secrets && checked {
            selection.profiles = true;
        }
        if self == Self::Profiles && !checked {
            selection.secrets = false;
        }
    }
}

/// One category kept equal between devices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SyncCategory {
    Profiles,
    Secrets,
    Commands,
    KnownHosts,
    Settings,
    Themes,
    CollapsedTabs,
}

impl SyncCategory {
    pub(crate) const ALL: [Self; 7] = [
        Self::Profiles,
        Self::Secrets,
        Self::Commands,
        Self::KnownHosts,
        Self::Settings,
        Self::Themes,
        Self::CollapsedTabs,
    ];

    fn label_key(self) -> TranslationKey {
        match self {
            Self::Profiles => keys::DATA_MIGRATION_SYNC_CATEGORY_PROFILES,
            Self::Secrets => keys::DATA_MIGRATION_SYNC_CATEGORY_SECRETS,
            Self::Commands => keys::DATA_MIGRATION_SYNC_CATEGORY_COMMANDS,
            Self::KnownHosts => keys::DATA_MIGRATION_SYNC_CATEGORY_KNOWN_HOSTS,
            Self::Settings => keys::DATA_MIGRATION_SYNC_CATEGORY_SETTINGS,
            Self::Themes => keys::DATA_MIGRATION_SYNC_CATEGORY_THEMES,
            Self::CollapsedTabs => keys::DATA_MIGRATION_SYNC_CATEGORY_COLLAPSED_TABS,
        }
    }
}

/// All editable controls, created with the settings window.
pub(crate) struct MigrationInputs {
    pub export_password: Entity<InputState>,
    pub confirm_password: Entity<InputState>,
    pub import_password: Entity<InputState>,
    pub automatic_retention: Entity<InputState>,
    pub webdav_url: Entity<InputState>,
    pub webdav_username: Entity<InputState>,
    pub webdav_password: Entity<InputState>,
    pub webdav_backup_password: Entity<InputState>,
    pub webdav_confirm_password: Entity<InputState>,
    pub webdav_remote_directory: Entity<InputState>,
    pub webdav_retention: Entity<InputState>,
    pub verification_password: Entity<InputState>,
    /// The master password for an explicit vault unlock on this page.
    pub vault_password: Entity<InputState>,
    /// Redraws the card while the URL, folder or backup password changes, so
    /// the HTTP warning, location preview and confirmation state stay live.
    _live_subscriptions: Vec<Subscription>,
}

impl MigrationInputs {
    fn new(window: &mut Window, cx: &mut Context<DataMigrationSetting>) -> Self {
        let webdav_password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let webdav_backup_password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let webdav_confirm_password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let vault_password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let mut input =
            |cx: &mut Context<DataMigrationSetting>| cx.new(|cx| InputState::new(window, cx));
        let mut inputs = Self {
            export_password: input(cx),
            confirm_password: input(cx),
            import_password: input(cx),
            automatic_retention: input(cx),
            webdav_url: input(cx),
            webdav_username: input(cx),
            webdav_password,
            webdav_backup_password,
            webdav_confirm_password,
            webdav_remote_directory: input(cx),
            webdav_retention: input(cx),
            verification_password: input(cx),
            vault_password,
            _live_subscriptions: Vec::new(),
        };
        for state in [
            &inputs.webdav_url,
            &inputs.webdav_remote_directory,
            &inputs.webdav_backup_password,
        ] {
            inputs
                ._live_subscriptions
                .push(cx.subscribe(state, |_, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                }));
        }
        inputs
    }

    fn reset_passwords(&self, window: &mut Window, cx: &mut App) {
        for input in [
            &self.export_password,
            &self.confirm_password,
            &self.import_password,
            &self.webdav_password,
            &self.webdav_backup_password,
            &self.webdav_confirm_password,
            &self.verification_password,
            &self.vault_password,
        ] {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
    }
}

/// The window's callback after a sync writes local categories.
pub(crate) type SyncAppliedHook = Rc<dyn Fn(Vec<String>, &mut Window, &mut App) + 'static>;

type RestartHook = Rc<dyn Fn(&mut App)>;

/// A native migration editor sharing the production backup and sync services.
pub(crate) struct DataMigrationSetting {
    pub(crate) workspace_imported: Arc<tokio::sync::Mutex<bool>>,
    pub(crate) request_restart: Option<RestartHook>,
    pub(crate) services: Arc<AppServices>,
    pub(crate) locale: Entity<Locale>,
    pub(crate) theme: Theme,
    pub(crate) inputs: Option<MigrationInputs>,
    pub(crate) active_view: MigrationView,
    pub(crate) selection: BackupSelection,
    pub(crate) automatic: Option<AutomaticBackupSettings>,
    pub(crate) history: Vec<BackupHistoryEntry>,
    pub(crate) webdav: Option<WebDavBackupStatus>,
    pub(crate) webdav_passwords_visible: bool,
    pub(crate) remote_backups: Option<Vec<RemoteBackupEntry>>,
    pub(crate) remote_selection: HashSet<String>,
    pub(crate) remote_list_error: Option<String>,
    pub(crate) remote_vault_locked: bool,
    pub(crate) remote_row_action: Option<RemoteRowAction>,
    pub(crate) sync: Option<SyncStatus>,
    /// Runs on the UI thread after a sync wrote local categories.
    pub(crate) on_sync_applied: Option<SyncAppliedHook>,
    pub(crate) export_result: Option<BackupExportResult>,
    pub(crate) import_path: String,
    pub(crate) import_source: Option<RemoteBackupEntry>,
    pub(crate) inspect_result: Option<BackupInspectResult>,
    pub(crate) import_result: Option<BackupImportResult>,
    pub(crate) conflict_strategy: String,
    pub(crate) busy: Option<BusyAction>,
    pub(crate) notice: Option<String>,
    pub(crate) error: Option<String>,
    pub(crate) confirmation: Option<PendingConfirmation>,
    pub(crate) confirmation_focus: FocusHandle,
    pub(crate) pending_verification: Option<PendingVerification>,
    /// The locked-vault state behind the WebDAV card's banner and prompt.
    pub(crate) vault: VaultUiState,
    open: bool,
    generation: u64,
    /// A status that replaces the credential-store probe in tests, so a page
    /// load never depends on the machine's keychain.
    #[cfg(test)]
    vault_status_for_test: Option<SecretBackendStatus>,
    _locale_observer: Option<Subscription>,
}

impl DataMigrationSetting {
    /// GPUI polls window tasks on its own executor. Core services need the
    /// application runtime for blocking workers, networking and timers.
    fn run_service<T, F>(&self, work: F) -> impl Future<Output = Result<T, String>> + use<T, F>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, String>> + Send + 'static,
    {
        let task = self.services.shared.runtime.spawn(work);
        async move {
            task.await
                .map_err(|error| format!("Migration task failed: {error}"))?
        }
    }

    pub(crate) fn new(
        services: Arc<AppServices>,
        locale: Entity<Locale>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        let observer = cx.observe(&locale, |_, _, cx| cx.notify());
        Self {
            services,
            locale,
            theme,
            inputs: None,
            active_view: MigrationView::Backup,
            selection: BackupSelection {
                settings: true,
                profiles: true,
                session: true,
                known_hosts: true,
                sftp_directories: true,
                command_library: true,
                themes: true,
                logs: false,
                secrets: false,
            },
            automatic: None,
            history: Vec::new(),
            webdav: None,
            webdav_passwords_visible: false,
            remote_backups: None,
            remote_selection: HashSet::new(),
            remote_list_error: None,
            remote_vault_locked: false,
            remote_row_action: None,
            sync: None,
            on_sync_applied: None,
            workspace_imported: Default::default(),
            request_restart: None,
            export_result: None,
            import_path: String::new(),
            import_source: None,
            inspect_result: None,
            import_result: None,
            conflict_strategy: "merge".to_string(),
            busy: None,
            notice: None,
            error: None,
            confirmation: None,
            confirmation_focus: cx.focus_handle(),
            pending_verification: None,
            vault: VaultUiState::default(),
            open: false,
            generation: 0,
            #[cfg(test)]
            vault_status_for_test: None,
            _locale_observer: Some(observer),
        }
    }

    pub(crate) fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        cx.notify();
    }

    pub(crate) fn set_on_sync_applied(&mut self, hook: SyncAppliedHook) {
        self.on_sync_applied = Some(hook);
    }

    pub(crate) fn open_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            return;
        }
        self.open = true;
        self.generation = self.generation.wrapping_add(1);
        self.active_view = MigrationView::Backup;
        self.selection = BackupSelection {
            settings: true,
            profiles: true,
            session: true,
            known_hosts: true,
            sftp_directories: true,
            command_library: true,
            themes: true,
            logs: false,
            secrets: false,
        };
        self.export_result = None;
        self.import_path.clear();
        self.import_source = None;
        self.inspect_result = None;
        self.import_result = None;
        self.conflict_strategy = "merge".to_string();
        self.busy = None;
        self.notice = None;
        self.error = None;
        self.confirmation = None;
        self.pending_verification = None;
        self.vault = VaultUiState::default();
        self.automatic = None;
        self.history.clear();
        self.webdav = None;
        self.webdav_passwords_visible = false;
        self.remote_backups = None;
        self.remote_selection.clear();
        self.remote_list_error = None;
        self.remote_vault_locked = false;
        self.remote_row_action = None;
        self.sync = None;
        self.inputs = Some(MigrationInputs::new(window, cx));
        self.load_backup_management(window, cx);
        // The status is read once to show a locked banner, never to prompt.
        self.load_vault_status(window, cx);
        cx.notify();
    }

    pub(crate) fn close_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.open {
            return true;
        }
        self.generation = self.generation.wrapping_add(1);
        if let Some(inputs) = self.inputs.take() {
            inputs.reset_passwords(window, cx);
        }
        self.open = false;
        self.busy = None;
        self.notice = None;
        self.error = None;
        self.confirmation = None;
        self.pending_verification = None;
        self.vault = VaultUiState::default();
        self.webdav_passwords_visible = false;
        self.remote_row_action = None;
        cx.notify();
        true
    }

    pub(crate) fn can_close(&self) -> bool {
        true
    }

    pub(crate) fn focus_page_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(inputs) = &self.inputs {
            if self.pending_verification.is_some() {
                inputs
                    .verification_password
                    .update(cx, |input, cx| input.focus(window, cx));
                return;
            }
            if self.vault.prompt_visible() {
                inputs
                    .vault_password
                    .update(cx, |input, cx| input.focus(window, cx));
                return;
            }
            let input = match self.active_view {
                MigrationView::Backup => &inputs.automatic_retention,
                MigrationView::WebDav => &inputs.webdav_url,
                MigrationView::Import => &inputs.import_password,
                MigrationView::History => return,
            };
            input.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    pub(crate) fn render(
        &mut self,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        view::render(self, typography, cx)
    }

    /// The confirmation modal the settings page mounts above its content.
    pub(crate) fn dialog(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        view::dialog(self, cx)
    }

    /// Closes the pending confirmation when idle and still consumes Escape
    /// while busy, so Settings stays open. Returns whether a confirmation was pending.
    pub(crate) fn dismiss_dialog(&mut self, cx: &mut Context<Self>) -> bool {
        if self.confirmation.is_none() {
            return false;
        }
        if self.busy.is_none() {
            self.cancel_confirmation(cx);
        }
        true
    }

    pub(crate) fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a data migration label: {error}");
            key.as_str().to_string()
        })
    }

    pub(crate) fn translated(
        &self,
        cx: &App,
        key: TranslationKey,
        arguments: &[(&str, ArgumentValue<'_>)],
    ) -> String {
        let request = TranslationRequest::new(key).arguments(arguments);
        self.locale
            .read(cx)
            .translate(request)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate a data migration message: {error}");
                key.as_str().to_string()
            })
    }

    pub(crate) fn set_notice(&mut self, notice: impl Into<String>, cx: &mut Context<Self>) {
        self.notice = Some(notice.into());
        self.error = None;
        cx.notify();
    }

    pub(crate) fn set_error(&mut self, error: impl Into<String>, cx: &mut Context<Self>) {
        self.error = Some(error.into());
        self.notice = None;
        cx.notify();
    }

    pub(crate) fn selection_any(&self) -> bool {
        let s = &self.selection;
        s.settings
            || s.profiles
            || s.session
            || s.known_hosts
            || s.sftp_directories
            || s.command_library
            || s.themes
            || s.logs
            || s.secrets
    }

    pub(crate) fn downloads_directory(&self) -> PathBuf {
        self.services
            .shared
            .paths
            .download_dir
            .clone()
            .unwrap_or_else(|| self.services.shared.paths.data_dir.clone())
    }

    pub(crate) fn app_version(&self) -> String {
        self.services.shared.identity.version.clone()
    }
}
