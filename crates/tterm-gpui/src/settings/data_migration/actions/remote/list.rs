//! Listing remote WebDAV backups and the actions on their rows.
//!
//! The list keeps its own error and locked state, like the Tauri panel: a
//! failed refresh leaves the previous rows and their checked names alone, and
//! a delete removes only the files the server reports as deleted.

use std::path::PathBuf;

use gpui_kit::{App, Context, Window};
use tterm_core::backup::remote::service as remote_service;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;

use crate::settings::data_migration::remote_selection;
use crate::settings::data_migration::vault::VaultRetry;
use crate::settings::data_migration::{
    BusyAction, DataMigrationSetting, MigrationView, PendingConfirmation, RemoteRowAction,
    RemoteRowActionKind,
};

impl DataMigrationSetting {
    /// Reloads the server list, pruning checked names that are gone.
    pub(crate) fn load_remote_backups(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(BusyAction::ListWebDav);
        cx.notify();
        let app_version = self.app_version();
        let secrets = self.services.shared.secrets.clone();
        let generation = self.generation;
        let is_open = self.open;
        let task = self.run_service(async move {
            remote_service::list_webdav_backups(app_version, &secrets).await
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;

            let _ = cx.update(|_, app| {
                let _ = this.update(app, |this, cx| {
                    if !is_open || !this.open || this.generation != generation {
                        return;
                    }
                    this.busy = None;
                    match result {
                        Ok(backups) => {
                            remote_selection::retain_available(
                                &mut this.remote_selection,
                                backups.iter().map(|entry| entry.file_name.as_str()),
                            );
                            this.remote_backups = Some(backups);
                            this.remote_list_error = None;
                            this.remote_vault_locked = false;
                        }
                        Err(error) => {
                            // A passive list never opens the prompt or reruns
                            // itself. It only records the retry an explicit
                            // unlock may run and shows the card's locked state.
                            if this.observe_vault_locked_error(
                                &error,
                                Some(VaultRetry::ListRemoteBackups),
                                cx,
                            ) {
                                this.remote_vault_locked = true;
                            } else {
                                this.remote_list_error = Some(error);
                                this.remote_vault_locked = false;
                            }
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    /// Adds or removes one remote file from the checked set.
    pub(crate) fn toggle_remote_selection(
        &mut self,
        file_name: &str,
        checked: bool,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        remote_selection::toggle(&mut self.remote_selection, file_name, checked);
        cx.notify();
    }

    /// Checks every listed file, or clears the checked set.
    pub(crate) fn toggle_all_remote_selection(&mut self, checked: bool, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let Some(entries) = &self.remote_backups else {
            return;
        };
        let names: Vec<String> = entries
            .iter()
            .map(|entry| entry.file_name.clone())
            .collect();
        remote_selection::set_all(&mut self.remote_selection, names, checked);
        cx.notify();
    }

    /// Whether every listed file is checked. The visible names decide, not
    /// just the number of checked entries, so a stale checked set can never
    /// report select-all for rows the user has not checked.
    pub(crate) fn all_remote_selected(&self) -> bool {
        self.remote_backups.as_ref().is_some_and(|entries| {
            remote_selection::all_selected(
                &self.remote_selection,
                entries.iter().map(|entry| entry.file_name.as_str()),
            )
        })
    }

    /// Saves a downloaded backup to a path the user picks.
    pub(crate) fn choose_remote_download(
        &mut self,
        file_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        let receiver = cx.prompt_for_new_path(&self.downloads_directory(), Some(&file_name));
        let generation = self.generation;
        let is_open = self.open;
        cx.spawn_in(window, async move |this, cx| {
            let selected = match receiver.await {
                Ok(Ok(Some(path))) => Some(path),
                _ => None,
            };
            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| {
                    if !is_open || !this.open || this.generation != generation {
                        return;
                    }
                    let Some(path) = selected else {
                        return;
                    };
                    this.save_remote_download(file_name.clone(), path, window, cx);
                });
            });
        })
        .detach();
    }

    /// Saves a downloaded backup to the chosen output path without reopening
    /// the path picker, so callers that already resolved a destination can
    /// start the download directly.
    pub(crate) fn save_remote_download(
        &mut self,
        file_name: String,
        output_path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(BusyAction::DownloadWebDav);
        self.remote_row_action = Some(RemoteRowAction {
            file_name: file_name.clone(),
            kind: RemoteRowActionKind::Download,
        });
        self.error = None;
        self.notice = None;
        cx.notify();
        let app_version = self.app_version();
        let secrets = self.services.shared.secrets.clone();
        // Keep the destination the user already chose, so a locked download
        // retries the same save instead of reopening the picker.
        let retry_file_name = file_name.clone();
        let retry_output_path = output_path.clone();
        let output_path = output_path.to_string_lossy().into_owned();
        let generation = self.generation;
        let is_open = self.open;
        let task = self.run_service(async move {
            remote_service::save_webdav_backup(app_version, file_name, output_path, &secrets).await
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;

            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| {
                    if !is_open || !this.open || this.generation != generation {
                        return;
                    }
                    this.busy = None;
                    this.remote_row_action = None;
                    match result {
                        Ok(path) => {
                            let title = this.text(cx, keys::DATA_MIGRATION_WEBDAV_DOWNLOAD_SUCCESS);
                            this.set_notice(format!("{title}: {path}"), cx);
                        }
                        Err(error) => {
                            if !this.handle_vault_locked_error(
                                &error,
                                VaultRetry::SaveRemoteBackup {
                                    file_name: retry_file_name,
                                    output_path: retry_output_path,
                                },
                                window,
                                cx,
                            ) {
                                this.set_error(error, cx);
                            }
                        }
                    }
                });
            });
        })
        .detach();
    }

    /// Downloads a remote backup and opens it in the import view for inspection.
    pub(crate) fn restore_remote_backup(
        &mut self,
        file_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(BusyAction::DownloadWebDav);
        self.remote_row_action = Some(RemoteRowAction {
            file_name: file_name.clone(),
            kind: RemoteRowActionKind::Restore,
        });
        self.error = None;
        self.notice = None;
        cx.notify();
        let app_version = self.app_version();
        let secrets = self.services.shared.secrets.clone();
        let generation = self.generation;
        let is_open = self.open;
        let download_name = file_name.clone();
        let task = self.run_service(async move {
            remote_service::download_webdav_backup(app_version, download_name, &secrets).await
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;

            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| {
                    if !is_open || !this.open || this.generation != generation {
                        return;
                    }
                    this.busy = None;
                    this.remote_row_action = None;
                    match result {
                        Ok(path) => {
                            this.active_view = MigrationView::Import;
                            this.confirmation = None;
                            this.import_path = path.clone();
                            this.import_source = this
                                .remote_backups
                                .as_ref()
                                .and_then(|entries| {
                                    entries.iter().find(|entry| entry.file_name == file_name)
                                })
                                .map(|entry| tterm_core::backup::remote::RemoteBackupEntry {
                                    file_name: entry.file_name.clone(),
                                    size_bytes: entry.size_bytes,
                                    created_at: entry.created_at,
                                    device: entry.device.clone(),
                                    current_device: entry.current_device,
                                });
                            this.inspect(path, String::new(), true, Some(file_name), window, cx);
                        }
                        Err(error) => {
                            if !this.handle_vault_locked_error(
                                &error,
                                VaultRetry::RestoreRemoteBackup { file_name },
                                window,
                                cx,
                            ) {
                                this.set_error(error, cx);
                            }
                        }
                    }
                });
            });
        })
        .detach();
    }

    /// Asks before deleting one listed file.
    pub(crate) fn request_delete_remote(&mut self, file_name: String, cx: &mut Context<Self>) {
        self.request_confirmation(PendingConfirmation::DeleteRemote { file_name }, cx);
    }

    /// Asks before deleting every checked file that is still listed.
    pub(crate) fn request_delete_selected_remote(&mut self, cx: &mut Context<Self>) {
        let file_names: Vec<String> = self
            .remote_backups
            .as_ref()
            .map(|entries| {
                entries
                    .iter()
                    .filter(|entry| self.remote_selection.contains(&entry.file_name))
                    .map(|entry| entry.file_name.clone())
                    .collect()
            })
            .unwrap_or_default();
        if file_names.is_empty() {
            return;
        }
        self.request_confirmation(PendingConfirmation::DeleteRemoteSelected { file_names }, cx);
    }

    /// Deletes one listed file through the batch path used by selected rows.
    pub(crate) fn delete_remote_backup(
        &mut self,
        file_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.delete_remote_backups(vec![file_name], window, cx);
    }

    /// Deletes several files, carrying on when one fails.
    pub(crate) fn delete_remote_backups(
        &mut self,
        file_names: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() || file_names.is_empty() {
            return;
        }
        self.busy = Some(BusyAction::DeleteWebDav);
        self.confirmation = None;
        self.error = None;
        self.notice = None;
        cx.notify();
        let app_version = self.app_version();
        let secrets = self.services.shared.secrets.clone();
        // The retry carries the whole batch in the same order: unlocking must
        // not turn a selected delete into a single-file delete.
        let retry_file_names = file_names.clone();
        let generation = self.generation;
        let is_open = self.open;
        let task = self.run_service(async move {
            remote_service::delete_webdav_backups(app_version, file_names, &secrets).await
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;

            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| {
                    if !is_open || !this.open || this.generation != generation {
                        return;
                    }
                    this.busy = None;
                    match result {
                        Ok(result) => {
                            let partial = match this.remote_backups.as_mut() {
                                Some(entries) => remote_selection::apply_delete_result(
                                    entries,
                                    &mut this.remote_selection,
                                    result,
                                ),
                                None => {
                                    remote_selection::remove_deleted(
                                        &mut this.remote_selection,
                                        &result.deleted,
                                    );
                                    result.error
                                }
                            };
                            match partial {
                                Some(error) => {
                                    let title =
                                        this.text(cx, keys::DATA_MIGRATION_DELETE_BACKUP_FAILED);
                                    this.set_error(format!("{title}: {error}"), cx);
                                }
                                None => {
                                    this.error = None;
                                    this.notice = None;
                                    cx.notify();
                                }
                            }
                        }
                        Err(error) => {
                            if !this.handle_vault_locked_error(
                                &error,
                                VaultRetry::DeleteRemoteBackups {
                                    file_names: retry_file_names,
                                },
                                window,
                                cx,
                            ) {
                                this.set_error(error, cx);
                            }
                        }
                    }
                });
            });
        })
        .detach();
    }

    /// The confirmation shown for remote deletes and the clear-server action.
    pub(crate) fn remote_confirmation_text(&self, cx: &App) -> Option<String> {
        match self.confirmation.as_ref()? {
            PendingConfirmation::ClearWebDav => {
                Some(self.text(cx, keys::DATA_MIGRATION_WEBDAV_CLEAR_CONFIRM))
            }
            PendingConfirmation::DeleteRemote { file_name } => Some(self.translated(
                cx,
                keys::DATA_MIGRATION_DELETE_BACKUP_CONFIRM,
                &[("name", ArgumentValue::Text(file_name))],
            )),
            PendingConfirmation::DeleteRemoteSelected { file_names } => {
                let count = file_names.len();
                Some(self.translated(
                    cx,
                    keys::DATA_MIGRATION_WEBDAV_DELETE_SELECTED_CONFIRM,
                    &[("count", ArgumentValue::Number(count as f64))],
                ))
            }
            _ => None,
        }
    }
}
