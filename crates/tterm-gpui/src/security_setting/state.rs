//! The security settings page's state, without any GPUI handles.
//!
//! The view, the confirmation dialogs and the service calls all read and
//! change this model. Keeping it free of handles lets the pure rules be
//! compared in tests and keeps a service result the only way to publish a
//! change that the core accepted.

use tterm_core::ssh::key_vault::{VaultKeySummary, short_fingerprint};
use tterm_core::ssh::secret_store::saved::SavedSecretEntry;
use tterm_core::ssh::secret_store::types::SecretBackendStatus;
use tterm_core::ssh::secret_store::verification::VerificationPurpose;
use tterm_core::ssh::store::KnownHostEntry;

/// A saved-password operation in progress, shown as a spinner on its button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VaultAction {
    Idle,
    ModeChange,
    Unlock,
    Lock,
    RetrySystemUnlock,
    ResetSavedPasswords,
    ChangePassword,
    SetRecovery,
    RemoveRecovery,
    StartupPrompt,
    RevealSecret,
    DeleteSecret,
    DeleteKey,
    VerifyUser,
}

impl VaultAction {
    /// Whether this action should block another one.
    pub fn is_busy(self) -> bool {
        self != Self::Idle
    }
}

/// What the master password box above the saved-password list is for, when
/// it is shown at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnlockPurpose {
    /// Move the old app vault's passwords into the database.
    Migrate,
    /// Set the first master password of password mode.
    SetPassword,
    /// Unlock saved passwords with the master password.
    Unlock,
    /// Restore the credential store key with the recovery password.
    Recover,
}

/// A destructive change waiting for the user to confirm it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecurityConfirmKind {
    ResetSavedPasswords,
    RemoveRecoveryPassword,
    DeleteSavedSecret {
        key: String,
        label: String,
    },
    DeleteSavedSecrets {
        keys: Vec<String>,
    },
    /// `used_by` names the connections that sign in with the key, so the
    /// question can warn before their ability to connect disappears.
    DeleteVaultKey {
        id: String,
        name: String,
        used_by: Vec<String>,
    },
    DeleteVaultKeys {
        ids: Vec<String>,
        used_by: Vec<String>,
    },
    DeleteKnownHosts {
        ids: Vec<i64>,
        count: usize,
    },
}

/// Where an imported private key comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImportKeySource {
    #[default]
    File,
    Paste,
}

impl ImportKeySource {
    /// The label the import dialog shows for this source.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Paste => "paste",
        }
    }
}

/// The import-key dialog's fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportKeyDraft {
    pub name: String,
    pub source: ImportKeySource,
    pub private_key_path: String,
    pub private_key_pem: String,
    pub passphrase: String,
    pub remember_passphrase: bool,
    pub certificate_path: String,
    pub error: Option<String>,
    pub submitting: bool,
}

impl Default for ImportKeyDraft {
    fn default() -> Self {
        Self {
            name: String::new(),
            source: ImportKeySource::File,
            private_key_path: String::new(),
            private_key_pem: String::new(),
            passphrase: String::new(),
            remember_passphrase: false,
            certificate_path: String::new(),
            error: None,
            submitting: false,
        }
    }
}

/// The rename-key dialog's fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameKeyDraft {
    pub id: String,
    pub original_name: String,
    pub new_name: String,
    pub error: Option<String>,
    pub submitting: bool,
}

impl RenameKeyDraft {
    /// Starts a rename with the key's current name already filled in.
    pub fn for_key(id: String, name: String) -> Self {
        Self {
            id,
            original_name: name.clone(),
            new_name: name,
            error: None,
            submitting: false,
        }
    }

    /// Whether the typed name differs from the key's current one.
    pub fn changed(&self) -> bool {
        self.new_name.trim() != self.original_name
    }
}

/// The vault operation whose `VERIFICATION_REQUIRED` error started the
/// prompt, so a successful verification can run it once more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingVerifiedAction {
    /// Shows this saved password.
    RevealSecret(String),
    /// Removes the recovery password in automatic mode.
    RemoveRecoveryPassword,
    /// Writes this vault key to `path`, with its certificate beside it when
    /// `has_certificate` is set.
    ExportVaultKey {
        id: String,
        path: String,
        has_certificate: bool,
    },
}

impl PendingVerifiedAction {
    /// The grant the core operation needs before it runs again.
    pub fn purpose(&self) -> VerificationPurpose {
        match self {
            Self::RevealSecret(_) => VerificationPurpose::Reveal,
            Self::RemoveRecoveryPassword | Self::ExportVaultKey { .. } => {
                VerificationPurpose::Sensitive
            }
        }
    }
}

/// The prompt that confirms the person at the keyboard before a saved
/// password is shown or leaves the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerificationPromptState {
    pub purpose: VerificationPurpose,
    /// The operation a successful verification runs again.
    pub pending_action: PendingVerifiedAction,
    pub password: String,
    pub error: Option<String>,
    pub submitting: bool,
}

/// The green feedback banner for the last action that succeeded.
///
/// The text is translated when the action finishes rather than when the
/// banner is drawn, because some messages carry the file path or the name the
/// action worked on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecurityNotice {
    pub title: String,
    pub description: Option<String>,
}

/// The status shown before the first read completes: locked, in the mode a
/// fresh config starts in.
fn unloaded_status() -> SecretBackendStatus {
    SecretBackendStatus {
        storage_mode: "system".to_string(),
        keyring_available: false,
        unlocked: false,
        has_master_password: false,
        persistence_available: false,
        migration_pending: false,
        verification_method: "none".to_string(),
        message: None,
    }
}

/// Everything the security settings page shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecuritySettingState {
    pub status: SecretBackendStatus,
    /// Whether the status has been read at least once.
    pub status_loaded: bool,
    /// Password mode chosen but waiting for its first master password.
    pub choosing_password_mode: bool,
    /// Whether this device asks for the master password on startup.
    pub prompt_unlock_on_startup: bool,
    pub busy_action: Option<VaultAction>,
    pub error: Option<String>,
    pub saved_secrets: Vec<SavedSecretEntry>,
    pub saved_secrets_query: String,
    pub selected_saved_secret_keys: Vec<String>,
    pub revealed_secret_key: Option<String>,
    pub revealed_password: Option<String>,
    pub reveal_error: Option<String>,
    pub vault_keys: Vec<VaultKeySummary>,
    pub vault_keys_query: String,
    pub selected_vault_key_ids: Vec<String>,
    pub vault_keys_error: Option<String>,
    pub known_hosts: Vec<KnownHostEntry>,
    pub known_hosts_query: String,
    pub selected_known_host_ids: Vec<i64>,
    pub known_hosts_error: Option<String>,
    /// The last action's success message, until the next action or dismissal.
    pub notice: Option<SecurityNotice>,
    pub confirm: Option<SecurityConfirmKind>,
    pub import_key: Option<ImportKeyDraft>,
    pub rename_key: Option<RenameKeyDraft>,
    pub verification: Option<VerificationPromptState>,
}

impl Default for SecuritySettingState {
    fn default() -> Self {
        Self {
            status: unloaded_status(),
            status_loaded: false,
            choosing_password_mode: false,
            prompt_unlock_on_startup: false,
            busy_action: None,
            error: None,
            saved_secrets: Vec::new(),
            saved_secrets_query: String::new(),
            selected_saved_secret_keys: Vec::new(),
            revealed_secret_key: None,
            revealed_password: None,
            reveal_error: None,
            vault_keys: Vec::new(),
            vault_keys_query: String::new(),
            selected_vault_key_ids: Vec::new(),
            vault_keys_error: None,
            known_hosts: Vec::new(),
            known_hosts_query: String::new(),
            selected_known_host_ids: Vec::new(),
            known_hosts_error: None,
            notice: None,
            confirm: None,
            import_key: None,
            rename_key: None,
            verification: None,
        }
    }
}

/// The line under a known host's endpoint: the connection that trusted it,
/// if any, then the algorithm and when it was trusted.
///
/// Jump hosts are trusted per endpoint and have no connection name, which
/// must not leave an empty part that prints a leading separator.
pub fn known_host_details(profile_name: Option<&str>, algorithm: &str, trusted: &str) -> String {
    [profile_name, Some(algorithm), Some(trusted)]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Whether the timer that started when a saved password was revealed still
/// owns the page.
///
/// A newer reveal, a lock, a reset, a delete or closing the page bumps one of
/// the two counters, so the old timer must not hide the password that is
/// shown now.
pub fn reveal_timer_is_current(
    open: bool,
    generation: u64,
    timer_generation: u64,
    reveal_generation: u64,
    timer_reveal_generation: u64,
) -> bool {
    open && generation == timer_generation && reveal_generation == timer_reveal_generation
}

impl SecuritySettingState {
    /// The storage mode the last status reported.
    pub fn storage_mode(&self) -> &str {
        &self.status.storage_mode
    }

    /// Whether a write is running, so every button is disabled.
    pub fn busy(&self) -> bool {
        self.busy_action.is_some_and(|action| action.is_busy())
    }

    /// Whether any dialog write is running, so closing would lose it.
    pub fn submitting(&self) -> bool {
        self.busy()
            || self
                .import_key
                .as_ref()
                .is_some_and(|draft| draft.submitting)
            || self
                .rename_key
                .as_ref()
                .is_some_and(|draft| draft.submitting)
            || self
                .verification
                .as_ref()
                .is_some_and(|prompt| prompt.submitting)
    }

    /// What the password box above the list is for, if it is shown at all.
    ///
    /// This follows the web client's order exactly: a pending migration wins,
    /// then the first password of password mode, then unlocking it, then a
    /// recovery in automatic mode.
    pub fn unlock_purpose(&self) -> Option<UnlockPurpose> {
        let status = &self.status;
        if status.migration_pending {
            Some(UnlockPurpose::Migrate)
        } else if status.storage_mode == "password"
            && !status.has_master_password
            && !self.choosing_password_mode
        {
            Some(UnlockPurpose::SetPassword)
        } else if status.storage_mode == "password" && !status.unlocked {
            Some(UnlockPurpose::Unlock)
        } else if status.storage_mode == "system" && !status.unlocked && status.has_master_password
        {
            Some(UnlockPurpose::Recover)
        } else {
            None
        }
    }

    /// Whether automatic mode is locked and the credential store key is gone,
    /// so only a retry or starting over can unlock saved passwords.
    pub fn system_unlock_failed(&self) -> bool {
        !self.status.migration_pending
            && self.status.storage_mode == "system"
            && !self.status.unlocked
    }

    /// Whether the master-password card is shown.
    pub fn show_master_password_card(&self) -> bool {
        !self.status.migration_pending
            && !self.choosing_password_mode
            && self.status.unlocked
            && self.status.storage_mode != "memory"
    }

    /// The known hosts matching the search, in the order the list loaded.
    pub fn filtered_known_hosts(&self) -> Vec<&KnownHostEntry> {
        let query = self.known_hosts_query.trim().to_lowercase();
        if query.is_empty() {
            return self.known_hosts.iter().collect();
        }
        self.known_hosts
            .iter()
            .filter(|entry| {
                let profile = entry.profile_name.as_deref().unwrap_or_default();
                format!(
                    "{}:{}\n{}\n{}\n{}",
                    entry.host, entry.port, profile, entry.algorithm, entry.fingerprint
                )
                .to_lowercase()
                .contains(&query)
            })
            .collect()
    }

    /// The saved passwords matching the search, in the order the list loaded.
    pub fn filtered_saved_secrets(&self) -> Vec<&SavedSecretEntry> {
        self.filtered_saved_secrets_matching(|kind| kind.to_string())
    }

    /// The saved passwords matching the search when `kind_label` names each
    /// entry's kind in the user's language, so searching by type finds the
    /// rows the list shows.
    pub fn filtered_saved_secrets_matching(
        &self,
        kind_label: impl Fn(&str) -> String,
    ) -> Vec<&SavedSecretEntry> {
        let query = self.saved_secrets_query.trim().to_lowercase();
        if query.is_empty() {
            return self.saved_secrets.iter().collect();
        }
        self.saved_secrets
            .iter()
            .filter(|entry| {
                let kind = kind_label(&entry.kind);
                format!(
                    "{}\n{}\n{}\n{}\n{}",
                    entry.label, entry.profile_name, entry.kind, entry.key, kind
                )
                .to_lowercase()
                .contains(&query)
            })
            .collect()
    }

    /// Whether every saved password the search shows is already selected.
    pub fn all_filtered_saved_secrets_selected(&self) -> bool {
        self.all_filtered_saved_secrets_selected_matching(|kind| kind.to_string())
    }

    /// Whether every saved password the localized search shows is selected.
    pub fn all_filtered_saved_secrets_selected_matching(
        &self,
        kind_label: impl Fn(&str) -> String,
    ) -> bool {
        let filtered = self.filtered_saved_secrets_matching(kind_label);
        !filtered.is_empty()
            && filtered
                .iter()
                .all(|entry| self.selected_saved_secret_keys.contains(&entry.key))
    }

    /// Adds the saved password to the selection, or removes it when selected.
    pub fn toggle_saved_secret_selection(&mut self, key: &str) {
        match self
            .selected_saved_secret_keys
            .iter()
            .position(|selected| selected == key)
        {
            Some(index) => {
                self.selected_saved_secret_keys.remove(index);
            }
            None => self.selected_saved_secret_keys.push(key.to_string()),
        }
    }

    /// Selects every saved password the search shows, or clears them when all
    /// of them are already selected.
    pub fn select_all_filtered_saved_secrets(&mut self) {
        let filtered: Vec<String> = self
            .filtered_saved_secrets()
            .into_iter()
            .map(|entry| entry.key.clone())
            .collect();
        self.select_all_saved_secret_keys(&filtered);
    }

    /// Selects the saved-password keys a filter showed, or deselects them when
    /// every one of them is already selected.
    pub fn select_all_saved_secret_keys(&mut self, filtered: &[String]) {
        if filtered.is_empty() {
            return;
        }
        let all_selected = filtered
            .iter()
            .all(|key| self.selected_saved_secret_keys.contains(key));
        if all_selected {
            self.selected_saved_secret_keys
                .retain(|key| !filtered.contains(key));
        } else {
            for key in filtered {
                if !self.selected_saved_secret_keys.contains(key) {
                    self.selected_saved_secret_keys.push(key.clone());
                }
            }
        }
    }

    /// Drops selected keys the list no longer holds, so a delete cannot name a
    /// password that was removed elsewhere.
    pub fn prune_saved_secret_selection(&mut self) {
        self.selected_saved_secret_keys
            .retain(|key| self.saved_secrets.iter().any(|entry| entry.key == *key));
    }

    /// The SSH keys matching the search, in the order the list loaded.
    pub fn filtered_vault_keys(&self) -> Vec<&VaultKeySummary> {
        let query = self.vault_keys_query.trim().to_lowercase();
        if query.is_empty() {
            return self.vault_keys.iter().collect();
        }
        self.vault_keys
            .iter()
            .filter(|key| {
                let used_by = key.used_by.join("\n");
                format!(
                    "{}\n{}\n{}\n{}\n{}",
                    key.name,
                    key.algorithm,
                    key.fingerprint,
                    short_fingerprint(&key.fingerprint),
                    used_by
                )
                .to_lowercase()
                .contains(&query)
            })
            .collect()
    }

    /// Whether every SSH key the search shows is already selected.
    pub fn all_filtered_vault_keys_selected(&self) -> bool {
        let filtered = self.filtered_vault_keys();
        !filtered.is_empty()
            && filtered
                .iter()
                .all(|key| self.selected_vault_key_ids.contains(&key.id))
    }

    /// Adds the SSH key to the selection, or removes it when selected.
    pub fn toggle_vault_key_selection(&mut self, id: &str) {
        match self
            .selected_vault_key_ids
            .iter()
            .position(|selected| selected == id)
        {
            Some(index) => {
                self.selected_vault_key_ids.remove(index);
            }
            None => self.selected_vault_key_ids.push(id.to_string()),
        }
    }

    /// Selects every SSH key the search shows, or clears them when all of them
    /// are already selected.
    pub fn select_all_filtered_vault_keys(&mut self) {
        let filtered: Vec<String> = self
            .filtered_vault_keys()
            .into_iter()
            .map(|key| key.id.clone())
            .collect();
        if filtered.is_empty() {
            return;
        }
        let all_selected = filtered
            .iter()
            .all(|id| self.selected_vault_key_ids.contains(id));
        if all_selected {
            self.selected_vault_key_ids
                .retain(|id| !filtered.contains(id));
        } else {
            for id in filtered {
                if !self.selected_vault_key_ids.contains(&id) {
                    self.selected_vault_key_ids.push(id);
                }
            }
        }
    }

    /// Drops selected ids the list no longer holds, so a delete cannot name a
    /// key that was removed elsewhere.
    pub fn prune_vault_key_selection(&mut self) {
        self.selected_vault_key_ids
            .retain(|id| self.vault_keys.iter().any(|key| key.id == *id));
    }

    /// Whether every trusted host key the search shows is already selected.
    pub fn all_filtered_known_hosts_selected(&self) -> bool {
        let filtered = self.filtered_known_hosts();
        !filtered.is_empty()
            && filtered
                .iter()
                .all(|entry| self.selected_known_host_ids.contains(&entry.id))
    }

    /// Adds the host to the selection, or removes it when it is already in it.
    pub fn toggle_known_host_selection(&mut self, id: i64) {
        match self
            .selected_known_host_ids
            .iter()
            .position(|selected| *selected == id)
        {
            Some(index) => {
                self.selected_known_host_ids.remove(index);
            }
            None => self.selected_known_host_ids.push(id),
        }
    }

    /// Selects every host the search shows, or clears them when all of them
    /// are already selected.
    pub fn select_all_filtered_known_hosts(&mut self) {
        let filtered: Vec<i64> = self
            .filtered_known_hosts()
            .into_iter()
            .map(|entry| entry.id)
            .collect();
        if filtered.is_empty() {
            return;
        }
        let all_selected = filtered
            .iter()
            .all(|id| self.selected_known_host_ids.contains(id));
        if all_selected {
            self.selected_known_host_ids
                .retain(|id| !filtered.contains(id));
        } else {
            for id in filtered {
                if !self.selected_known_host_ids.contains(&id) {
                    self.selected_known_host_ids.push(id);
                }
            }
        }
    }

    /// Drops selected ids the list no longer holds, so a delete cannot name a
    /// host that was removed elsewhere.
    pub fn prune_known_host_selection(&mut self) {
        self.selected_known_host_ids
            .retain(|id| self.known_hosts.iter().any(|entry| entry.id == *id));
    }

    /// Forgets every secret the user typed or revealed.
    ///
    /// Closing the page, locking the vault and finishing a sensitive action
    /// all call this, so a revealed password never outlives the action that
    /// showed it.
    pub fn clear_sensitive_fields(&mut self) {
        self.revealed_secret_key = None;
        self.revealed_password = None;
        self.reveal_error = None;
        self.import_key = None;
        self.rename_key = None;
        self.verification = None;
    }
}
