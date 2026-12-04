//! The rules the security settings apply before a service runs.
//!
//! The web client disables a button while a required field is empty and
//! checks that a new password is typed twice. Checking the same rules here
//! keeps an empty or mismatched password from reaching the core, where it
//! would be rejected only after derivation or a database write.

use tterm_core::ssh::key_vault::{ImportVaultKeyInput, ImportVaultKeyTextInput};

use super::state::{ImportKeyDraft, ImportKeySource, RenameKeyDraft};

/// The longest name a key in the vault may have, matching the core.
pub const MAX_KEY_NAME_CHARS: usize = 100;

/// The password field that cannot be used, or the mismatch between two.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordValidationError {
    /// The master password is needed but was not typed.
    PasswordRequired,
    CurrentRequired,
    NewRequired,
    ConfirmRequired,
    /// The two new passwords differ.
    Mismatch,
}

impl PasswordValidationError {
    /// A message the view shows when the rule is broken before a translation
    /// is chosen.
    pub fn message(self) -> &'static str {
        match self {
            Self::PasswordRequired => "Enter the master password.",
            Self::CurrentRequired => "Enter the current master password.",
            Self::NewRequired => "Enter a new master password.",
            Self::ConfirmRequired => "Confirm the new master password.",
            Self::Mismatch => "The new passwords do not match.",
        }
    }
}

/// The import-key field that cannot be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportKeyValidationError {
    /// File mode needs a private key file.
    KeyFileRequired,
    /// Paste mode needs the private key text.
    PrivateKeyRequired,
    /// A pasted key has no file name to fall back on.
    NameRequired,
    NameTooLong,
}

impl ImportKeyValidationError {
    /// A message the import dialog shows when the draft cannot be saved.
    pub fn message(self) -> &'static str {
        match self {
            Self::KeyFileRequired => "Choose a private key file.",
            Self::PrivateKeyRequired => "Paste a private key.",
            Self::NameRequired => "Enter a name for the pasted key.",
            Self::NameTooLong => "The key name is too long.",
        }
    }
}

/// The rename-key field that cannot be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenameKeyValidationError {
    NameRequired,
    NameTooLong,
}

impl RenameKeyValidationError {
    /// A message the rename dialog shows when the name cannot be saved.
    pub fn message(self) -> &'static str {
        match self {
            Self::NameRequired => "Enter a name for the key.",
            Self::NameTooLong => "The key name is too long.",
        }
    }
}

/// Checks the single password an unlock, migration or recovery needs.
pub fn validate_unlock_password(password: &str) -> Result<(), PasswordValidationError> {
    if password.is_empty() {
        Err(PasswordValidationError::PasswordRequired)
    } else {
        Ok(())
    }
}

/// Checks a new password and its confirmation, for setting the first master
/// password.
pub fn validate_new_password(new: &str, confirm: &str) -> Result<(), PasswordValidationError> {
    if new.is_empty() {
        return Err(PasswordValidationError::NewRequired);
    }
    if confirm.is_empty() {
        return Err(PasswordValidationError::ConfirmRequired);
    }
    if new != confirm {
        return Err(PasswordValidationError::Mismatch);
    }
    Ok(())
}

/// Checks a password change: the current password, then the new one and its
/// confirmation.
pub fn validate_password_change(
    current: &str,
    new: &str,
    confirm: &str,
) -> Result<(), PasswordValidationError> {
    if current.is_empty() {
        return Err(PasswordValidationError::CurrentRequired);
    }
    validate_new_password(new, confirm)
}

/// Whether two new passwords can be saved.
pub fn passwords_match(new: &str, confirm: &str) -> bool {
    new == confirm
}

/// The input the key vault's import service receives once a draft is valid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportKeySubmission {
    File(ImportVaultKeyInput),
    Text(ImportVaultKeyTextInput),
}

impl ImportKeyDraft {
    /// The first draft field that cannot be imported.
    pub fn validate(&self) -> Result<(), ImportKeyValidationError> {
        match self.source {
            ImportKeySource::File if self.private_key_path.trim().is_empty() => {
                return Err(ImportKeyValidationError::KeyFileRequired);
            }
            ImportKeySource::Paste if self.private_key_pem.trim().is_empty() => {
                return Err(ImportKeyValidationError::PrivateKeyRequired);
            }
            ImportKeySource::Paste if self.name.trim().is_empty() => {
                return Err(ImportKeyValidationError::NameRequired);
            }
            _ => {}
        }
        // A file import may leave the name empty: the file name is used.
        let names_a_key = self.source == ImportKeySource::Paste || !self.name.trim().is_empty();
        if names_a_key && self.name.trim().chars().count() > MAX_KEY_NAME_CHARS {
            return Err(ImportKeyValidationError::NameTooLong);
        }
        Ok(())
    }

    /// Builds the service input, refusing an invalid draft first.
    pub fn build_submission(&self) -> Result<ImportKeySubmission, ImportKeyValidationError> {
        self.validate()?;
        let passphrase = (!self.passphrase.is_empty()).then(|| self.passphrase.clone());
        let remember_passphrase = self.remember_passphrase && passphrase.is_some();
        let certificate_path =
            Some(self.certificate_path.trim().to_string()).filter(|path| !path.is_empty());
        let name = self.name.trim().to_string();
        match self.source {
            ImportKeySource::File => Ok(ImportKeySubmission::File(ImportVaultKeyInput {
                path: self.private_key_path.trim().to_string(),
                name: (!name.is_empty()).then_some(name),
                passphrase,
                remember_passphrase,
                certificate_path,
            })),
            ImportKeySource::Paste => Ok(ImportKeySubmission::Text(ImportVaultKeyTextInput {
                name,
                private_key: self.private_key_pem.trim().to_string(),
                passphrase,
                remember_passphrase,
                certificate_path,
            })),
        }
    }
}

impl RenameKeyDraft {
    /// The trimmed name to save, or the rule it breaks.
    pub fn checked_name(&self) -> Result<String, RenameKeyValidationError> {
        let name = self.new_name.trim();
        if name.is_empty() {
            return Err(RenameKeyValidationError::NameRequired);
        }
        if name.chars().count() > MAX_KEY_NAME_CHARS {
            return Err(RenameKeyValidationError::NameTooLong);
        }
        Ok(name.to_string())
    }
}
