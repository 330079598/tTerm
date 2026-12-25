//! The native file pickers the security page opens: choosing where to export a
//! vault key, choosing a private key or certificate to import, and the small
//! helpers the key row uses to name the file and shorten the fingerprint.

use gpui_kit::{Context, PathPromptOptions, Window};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;

use super::SecuritySetting;

impl SecuritySetting {
    /// Asks where to write the key, then exports it there.
    pub fn export_key_dialog(
        &mut self,
        id: String,
        name: String,
        has_certificate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let directory = self
            .services
            .shared
            .paths
            .download_dir
            .clone()
            .unwrap_or_else(|| self.services.shared.paths.data_dir.clone());
        let suggested = export_file_name(&name);
        let receiver = cx.prompt_for_new_path(&directory, Some(&suggested));
        let generation = self.generation;
        let open = self.open;
        cx.spawn_in(window, async move |this, cx| {
            let selected = match receiver.await {
                Ok(Ok(Some(path))) => Some(path),
                _ => None,
            };
            let _ = cx.update(|_, app| {
                let _ = this.update(app, |this, cx| {
                    if !open || !this.open || this.generation != generation {
                        return;
                    }
                    let Some(path) = selected else {
                        return;
                    };
                    this.export_key(
                        id.clone(),
                        path.to_string_lossy().into_owned(),
                        has_certificate,
                        cx,
                    );
                    cx.notify();
                });
            });
        })
        .detach();
    }

    /// Asks for the certificate file that belongs to one vault key, then
    /// stores it with the key.
    pub fn choose_certificate_dialog(
        &mut self,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prompt = self.text(cx, keys::security::IMPORT_KEY_CERTIFICATE);
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        let generation = self.generation;
        let open = self.open;
        cx.spawn_in(window, async move |this, cx| {
            let selected = match receiver.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                _ => None,
            };
            let _ = cx.update(|_, app| {
                let _ = this.update(app, |this, cx| {
                    if !open || !this.open || this.generation != generation {
                        return;
                    }
                    let Some(path) = selected else {
                        return;
                    };
                    this.set_key_certificate(
                        id.clone(),
                        Some(path.to_string_lossy().into_owned()),
                        cx,
                    );
                    cx.notify();
                });
            });
        })
        .detach();
    }
}

/// A file name for an exported key: its name, without characters paths forbid.
fn export_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|character| {
            if matches!(
                character,
                '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
            ) || character.is_whitespace()
            {
                '_'
            } else {
                character
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('_');
    if trimmed.is_empty() {
        "id_key".to_string()
    } else {
        trimmed.to_string()
    }
}

/// `SHA256:abc…xyz`, as the web client shows it.
pub(super) fn short_fingerprint(fingerprint: &str) -> String {
    let Some(index) = fingerprint.find(':') else {
        return fingerprint.to_string();
    };
    let (hash, digest) = fingerprint.split_at(index + 1);
    let characters: Vec<char> = digest.chars().collect();
    if characters.len() <= 12 {
        return fingerprint.to_string();
    }
    let head: String = characters[..6].iter().collect();
    let tail: String = characters[characters.len() - 6..].iter().collect();
    format!("{hash}{head}…{tail}")
}

impl SecuritySetting {
    /// Asks for a private key file, or a certificate file, to import.
    pub fn browse_import_file(
        &mut self,
        certificate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .state
            .import_key
            .as_ref()
            .is_some_and(|draft| draft.submitting)
        {
            return;
        }
        let key: TranslationKey = if certificate {
            keys::security::IMPORT_KEY_CERTIFICATE
        } else {
            keys::security::IMPORT_KEY_FILE
        };
        let prompt = self.text(cx, key);
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        let generation = self.generation;
        let open = self.open;
        cx.spawn_in(window, async move |this, cx| {
            let selected = match receiver.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                _ => None,
            };
            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| {
                    if !open || !this.open || this.generation != generation {
                        return;
                    }
                    let Some(path) = selected else {
                        return;
                    };
                    let value = path.to_string_lossy().into_owned();
                    if certificate {
                        this.set_input(|inputs| &inputs.import_certificate, value, window, cx);
                    } else {
                        this.set_input(|inputs| &inputs.import_path, value, window, cx);
                    }
                    this.fill_import_draft(cx);
                    cx.notify();
                });
            });
        })
        .detach();
    }
}
