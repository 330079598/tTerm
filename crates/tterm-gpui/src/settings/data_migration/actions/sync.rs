use gpui_kit::{App, Context, Window};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey};
use tterm_core::sync::SyncSettings;
use tterm_core::sync::collapsed_tabs::CollapsedTabsSyncScope;
use tterm_core::sync::service as sync_service;

use super::super::vault::{VAULT_LOCKED, VaultRetry};
use super::super::{BusyAction, DataMigrationSetting, PendingConfirmation, SyncCategory};

/// Whether these settings keep the given category equal between devices.
pub(super) fn sync_category_checked(settings: &SyncSettings, category: SyncCategory) -> bool {
    let selection = &settings.selection;
    match category {
        SyncCategory::Profiles => selection.profiles,
        SyncCategory::Secrets => selection.secrets,
        SyncCategory::Commands => selection.commands,
        SyncCategory::KnownHosts => selection.known_hosts,
        SyncCategory::Settings => selection.settings,
        SyncCategory::Themes => selection.themes,
        SyncCategory::CollapsedTabs => selection.collapsed_tabs,
    }
}

/// The settings a category toggle produces. Passwords stay with their
/// connection profiles: enabling passwords enables profiles, and disabling
/// profiles disables passwords.
pub(super) fn toggled_sync_category_settings(
    settings: &SyncSettings,
    category: SyncCategory,
) -> SyncSettings {
    let mut next = settings.clone();
    let checked = !sync_category_checked(settings, category);
    let selection = &mut next.selection;
    match category {
        SyncCategory::Profiles => {
            selection.profiles = checked;
            if !checked {
                selection.secrets = false;
            }
        }
        SyncCategory::Secrets => {
            selection.secrets = checked;
            if checked {
                selection.profiles = true;
            }
        }
        SyncCategory::Commands => selection.commands = checked,
        SyncCategory::KnownHosts => selection.known_hosts = checked,
        SyncCategory::Settings => selection.settings = checked,
        SyncCategory::Themes => selection.themes = checked,
        SyncCategory::CollapsedTabs => selection.collapsed_tabs = checked,
    }
    next
}

/// The settings a collapsed-tabs scope choice produces.
pub(super) fn with_collapsed_scope(
    settings: &SyncSettings,
    scope: CollapsedTabsSyncScope,
) -> SyncSettings {
    let mut next = settings.clone();
    next.selection.collapsed_tabs_scope = scope;
    next
}

/// The settings the enable switch produces, and whether a sync follows the
/// save. Turning sync on saves first and then syncs; turning it off only
/// saves, so a disable never talks to the server.
pub(super) fn toggled_enabled_settings(settings: &SyncSettings) -> (SyncSettings, bool) {
    let mut next = settings.clone();
    next.enabled = !next.enabled;
    let sync_after_save = next.enabled;
    (next, sync_after_save)
}

fn with_push_interval(settings: &SyncSettings, seconds: u32) -> SyncSettings {
    let mut next = settings.clone();
    next.push_interval_secs = seconds;
    next
}

fn with_pull_interval(settings: &SyncSettings, minutes: u32) -> SyncSettings {
    let mut next = settings.clone();
    next.pull_interval_mins = minutes;
    next
}

/// The catalogue key naming one name in a sync outcome's `changed` list.
///
/// These names come from the backend and are narrower than the card's category
/// labels: `profiles` covers groups, tunnels and proxies.
fn sync_category_name_key(category: &str) -> Option<TranslationKey> {
    match category {
        "profiles" => Some(keys::DATA_MIGRATION_SYNC_CATEGORY_NAME_PROFILES),
        "profileGroups" => Some(keys::DATA_MIGRATION_SYNC_CATEGORY_NAME_PROFILE_GROUPS),
        "tunnels" => Some(keys::DATA_MIGRATION_SYNC_CATEGORY_NAME_TUNNELS),
        "proxies" => Some(keys::DATA_MIGRATION_SYNC_CATEGORY_NAME_PROXIES),
        "secrets" => Some(keys::DATA_MIGRATION_SYNC_CATEGORY_NAME_SECRETS),
        "commands" => Some(keys::DATA_MIGRATION_SYNC_CATEGORY_NAME_COMMANDS),
        "knownHosts" => Some(keys::DATA_MIGRATION_SYNC_CATEGORY_NAME_KNOWN_HOSTS),
        "settings" => Some(keys::DATA_MIGRATION_SYNC_CATEGORY_NAME_SETTINGS),
        "monitorRecording" => Some(keys::DATA_MIGRATION_SYNC_CATEGORY_NAME_MONITOR_RECORDING),
        "themes" => Some(keys::DATA_MIGRATION_SYNC_CATEGORY_NAME_THEMES),
        "serialSends" => Some(keys::DATA_MIGRATION_SYNC_CATEGORY_NAME_SERIAL_SENDS),
        "collapsedTabsPinned" => {
            Some(keys::DATA_MIGRATION_SYNC_CATEGORY_NAME_COLLAPSED_TABS_PINNED)
        }
        "collapsedTabsRecent" => {
            Some(keys::DATA_MIGRATION_SYNC_CATEGORY_NAME_COLLAPSED_TABS_RECENT)
        }
        _ => None,
    }
}

/// Joins the categories a sync changed into the list the changed message
/// shows. A name this client does not know stays verbatim, so a newer backend
/// still tells the user what changed instead of hiding it.
fn changed_categories_text(
    changed: &[String],
    separator: &str,
    translate: impl Fn(TranslationKey) -> String,
) -> String {
    changed
        .iter()
        .map(|category| match sync_category_name_key(category) {
            Some(key) => translate(key),
            None => category.clone(),
        })
        .collect::<Vec<_>>()
        .join(separator)
}

/// The retry a locked sync outcome requires.
///
/// The backend reports a lock as `SyncOutcome.state` instead of an error, so
/// it must enter the same explicit unlock path as a locked error string.
pub(super) fn sync_locked_retry(state: &str) -> Option<VaultRetry> {
    (state == "locked").then_some(VaultRetry::Sync)
}

impl DataMigrationSetting {
    /// Saves `settings` and, when `sync_after_save` is set, runs a sync only
    /// after the save succeeded. The stored status changes only to the one the
    /// service returned, so a failed save leaves the card as it was.
    pub(super) fn save_sync(
        &mut self,
        settings: SyncSettings,
        sync_after_save: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(BusyAction::SaveSync);
        self.error = None;
        self.notice = None;
        cx.notify();
        let generation = self.generation;
        let is_open = self.open;

        let task =
            self.run_service(async move { sync_service::save_sync_settings(settings).await });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;

            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| {
                    if !is_open || !this.open || this.generation != generation {
                        return;
                    }
                    this.busy = None;
                    match result {
                        Ok(status) => {
                            this.sync = Some(status);
                            if sync_after_save {
                                this.sync_now_or_unlock(window, cx);
                            }
                        }
                        Err(error) => {
                            let title = this.text(cx, keys::DATA_MIGRATION_SYNC_SAVE_FAILED);
                            this.set_error(format!("{title}: {error}"), cx);
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    pub(crate) fn sync_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(BusyAction::Sync);
        self.error = None;
        self.notice = None;
        cx.notify();
        let app_version = self.app_version();
        let services = self.services.clone();

        let generation = self.generation;
        let is_open = self.open;
        let applied_hook = self.on_sync_applied.clone();
        let task = self.run_service(async move {
            let result = sync_service::run_sync(
                app_version,
                true,
                &services.shared.secrets,
                &services.app.tunnels,
            )
            .await;
            let status = sync_service::get_sync_status().await;
            Ok((result, status))
        });
        cx.spawn_in(window, async move |this, cx| {
            let (result, status) = task
                .await
                .unwrap_or_else(|error| (Err(error.clone()), Err(error)));

            let _ = cx.update(|window, app| {
                if let Ok(outcome) = &result {
                    deliver_sync_applied(&this, applied_hook, &outcome.changed, window, app);
                }
                let _ = this.update(app, |this, cx| {
                    if !is_open || !this.open || this.generation != generation {
                        return;
                    }
                    this.busy = None;
                    if let Ok(status) = status {
                        this.sync = Some(status);
                    }
                    match result {
                        Ok(outcome) => {
                            if let Some(retry) = sync_locked_retry(outcome.state) {
                                // A locked outcome is an explicit unlock
                                // request, not an ordinary status notice.
                                this.handle_vault_locked_error(VAULT_LOCKED, retry, window, cx);
                                // Without an unlock path here, the locked
                                // notice still explains why nothing synced.
                                if !this.vault.prompt_visible() && !this.vault.can_unlock() {
                                    let notice = this.text(cx, keys::DATA_MIGRATION_SYNC_LOCKED);
                                    this.set_notice(notice, cx);
                                }
                            } else {
                                let notice = match outcome.state {
                                    "busy" => Some(this.text(cx, keys::DATA_MIGRATION_SYNC_BUSY)),
                                    "unchanged" => {
                                        Some(this.text(cx, keys::DATA_MIGRATION_SYNC_UP_TO_DATE))
                                    }
                                    "synced" if outcome.changed.is_empty() => {
                                        Some(this.text(cx, keys::DATA_MIGRATION_SYNC_UP_TO_DATE))
                                    }
                                    "synced" => {
                                        let categories =
                                            this.changed_categories(&outcome.changed, cx);
                                        let arguments =
                                            [("categories", ArgumentValue::Text(&categories))];
                                        Some(this.translated(
                                            cx,
                                            keys::DATA_MIGRATION_SYNC_CHANGED,
                                            &arguments,
                                        ))
                                    }
                                    _ => None,
                                };
                                if let Some(notice) = notice {
                                    this.set_notice(notice, cx);
                                }
                            }
                        }
                        Err(error) => {
                            if !this.handle_vault_locked_error(&error, VaultRetry::Sync, window, cx)
                            {
                                this.set_error(error, cx);
                            }
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }
}

/// Tells the views that a sync wrote `changed` locally.
///
/// The backend has already written the merge, so this runs even when the
/// settings page was closed or reopened while the sync was in flight.
pub(crate) fn deliver_sync_applied(
    setting: &gpui_kit::WeakEntity<DataMigrationSetting>,
    captured: Option<super::super::SyncAppliedHook>,
    changed: &[String],
    window: &mut Window,
    app: &mut App,
) {
    if changed.is_empty() {
        return;
    }
    let hook = setting
        .read_with(app, |setting, _| setting.on_sync_applied.clone())
        .ok()
        .flatten()
        .or(captured);
    if let Some(hook) = hook {
        hook(changed.to_vec(), window, app);
    }
}

impl DataMigrationSetting {
    /// The categories a sync changed, named in the user's language.
    fn changed_categories(&self, changed: &[String], cx: &App) -> String {
        let separator = self.text(cx, keys::DATA_MIGRATION_SYNC_LIST_SEPARATOR);
        changed_categories_text(changed, &separator, |key| self.text(cx, key))
    }

    pub(crate) fn request_reset_sync(&mut self, cx: &mut Context<Self>) {
        self.request_confirmation(PendingConfirmation::ResetSync, cx);
    }

    pub(crate) fn reset_sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(BusyAction::ResetSync);
        self.confirmation = None;
        self.error = None;
        self.notice = None;
        cx.notify();
        let generation = self.generation;
        let is_open = self.open;

        let task = self.run_service(async move { sync_service::reset_sync().await });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;

            let _ = cx.update(|_, app| {
                let _ = this.update(app, |this, cx| {
                    if !is_open || !this.open || this.generation != generation {
                        return;
                    }
                    this.busy = None;
                    match result {
                        Ok(status) => {
                            this.sync = Some(status);
                            let notice = this.text(cx, keys::DATA_MIGRATION_SYNC_RESET_DONE);
                            this.set_notice(notice, cx);
                        }
                        Err(error) => this.set_error(error, cx),
                    }
                });
            });
        })
        .detach();
    }

    pub(crate) fn set_sync_push_interval(
        &mut self,
        seconds: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(sync) = &self.sync else {
            return;
        };
        let next = with_push_interval(&sync.settings, seconds);
        self.save_sync(next, false, window, cx);
    }

    pub(crate) fn set_sync_pull_interval(
        &mut self,
        minutes: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(sync) = &self.sync else {
            return;
        };
        let next = with_pull_interval(&sync.settings, minutes);
        self.save_sync(next, false, window, cx);
    }

    pub(crate) fn set_sync_collapsed_scope(
        &mut self,
        scope: CollapsedTabsSyncScope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(sync) = &self.sync else {
            return;
        };
        let next = with_collapsed_scope(&sync.settings, scope);
        self.save_sync(next, false, window, cx);
    }

    pub(crate) fn sync_confirmation_text(&self, cx: &App) -> Option<String> {
        matches!(
            self.confirmation.as_ref(),
            Some(PendingConfirmation::ResetSync)
        )
        .then(|| self.text(cx, keys::DATA_MIGRATION_SYNC_RESET_CONFIRM))
    }
}

#[cfg(test)]
mod tests;
