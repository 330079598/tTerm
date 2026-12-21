//! Custom themes and preset overrides on the live configuration state.
//!
//! The theme editor edits a saved list, not the strict config, so the state
//! keeps that list beside its snapshot and publishes it only after the
//! database accepted the write. Every committed edit emits [`ThemeChanged`]
//! so every window repaints the active theme and its per-tab palettes at
//! once. A test or a capture builds the state with an in-memory store, so no
//! theme edit reads or writes the user's database.

use std::sync::Arc;

use gpui_kit::{Context, Task};
use tterm_core::config::theme_file::ThemeSettings;
use tterm_core::core::blocking::run_blocking;
use tterm_core::theme::custom::is_preset_theme_id;
use tterm_core::theme::types::{CustomTheme, NewCustomTheme};
use tterm_core::themes::service::{self, CustomThemeUpdates, DeletedCustomTheme};

use super::errors::pending_save_error;
use super::{ConfigState, ThemeChanged};

const CUSTOM_THEME_STORE_STOPPED: &str =
    "The custom theme store stopped before it reported a result.";
const FAVORITE_THEMES_STOPPED: &str =
    "The favorite theme saver stopped before it reported a result.";

type CustomThemeLoader = Arc<dyn Fn() -> Result<Vec<CustomTheme>, String> + Send + Sync>;
type CustomThemeSaver = Arc<dyn Fn(Vec<CustomTheme>) -> Result<(), String> + Send + Sync>;

/// Writes the starred theme ids through the shared core path.
pub(crate) type FavoriteThemesWriter =
    Arc<dyn Fn(Vec<String>) -> Result<Vec<String>, String> + Send + Sync>;

/// Loads and saves the custom theme list away from the UI thread.
#[derive(Clone)]
pub(crate) struct CustomThemeStore {
    load: CustomThemeLoader,
    save: CustomThemeSaver,
}

impl CustomThemeStore {
    /// A store backed by `load` and `save`.
    pub(crate) fn new(load: CustomThemeLoader, save: CustomThemeSaver) -> Self {
        Self { load, save }
    }

    /// The database both clients share.
    pub(crate) fn persisted() -> Self {
        Self::new(
            Arc::new(|| -> Result<Vec<CustomTheme>, String> {
                tterm_core::themes::service::load_custom_themes_blocking(None)
            }),
            Arc::new(|themes: Vec<CustomTheme>| {
                tterm_core::themes::service::save_custom_themes_blocking(&themes)
            }),
        )
    }

    /// A store that keeps the list in memory, for tests and captures.
    pub(crate) fn isolated() -> Self {
        let saved = Arc::new(std::sync::Mutex::new(Vec::<CustomTheme>::new()));
        let loader = Arc::clone(&saved);
        let saver = Arc::clone(&saved);
        Self::new(
            Arc::new(move || -> Result<Vec<CustomTheme>, String> {
                loader
                    .lock()
                    .map(|themes| themes.clone())
                    .map_err(|_| poisoned_store())
            }),
            Arc::new(move |themes: Vec<CustomTheme>| -> Result<(), String> {
                let mut saved = saver.lock().map_err(|_| poisoned_store())?;
                *saved = themes;
                Ok(())
            }),
        )
    }

    fn load(&self) -> Result<Vec<CustomTheme>, String> {
        (self.load)()
    }

    fn save(&self, themes: Vec<CustomTheme>) -> Result<(), String> {
        (self.save)(themes)
    }
}

/// An in-memory favorite writer for tests and captures.
pub(super) fn isolated_favorite_themes_writer() -> FavoriteThemesWriter {
    Arc::new(Ok)
}

/// One accepted edit: the new list and the config fields it also moved.
#[derive(Clone)]
struct CustomThemesChanged {
    themes: Vec<CustomTheme>,
    settings: Option<ThemeSettings>,
    favorite_themes: Option<Vec<String>>,
}

impl ConfigState {
    /// The saved custom themes and preset overrides, in display order.
    pub fn custom_themes(&self) -> &[CustomTheme] {
        &self.custom_themes
    }

    /// The saved objects that replace a built-in theme, in display order.
    pub fn preset_overrides(&self) -> Vec<CustomTheme> {
        self.custom_themes
            .iter()
            .filter(|theme| is_preset_theme_id(&theme.id))
            .cloned()
            .collect()
    }

    /// The themes the editor created, without the preset overrides.
    pub fn standalone_custom_themes(&self) -> Vec<CustomTheme> {
        self.custom_themes
            .iter()
            .filter(|theme| !is_preset_theme_id(&theme.id))
            .cloned()
            .collect()
    }

    /// Loads the saved themes again, for startup and after a restore.
    ///
    /// The list is replaced and [`ThemeChanged`] is emitted only after the
    /// store returned it. A second theme edit is refused while one is
    /// pending. Dropping the returned task still lets the load finish.
    pub fn reload_custom_themes(&mut self, cx: &mut Context<Self>) -> Task<Result<(), String>> {
        if self.custom_themes_pending {
            return Task::ready(Err(custom_theme_pending_error()));
        }
        self.custom_themes_pending = true;

        let store = self.custom_theme_store.clone();
        let runtime = self.runtime.clone();
        let (result_tx, result_rx) = tokio::sync::oneshot::channel();
        let _load = runtime.spawn(async move {
            let result = run_blocking(move || store.load()).await;
            let _ = result_tx.send(result);
        });

        let (waiter_tx, waiter_rx) = tokio::sync::oneshot::channel();
        cx.spawn(async move |this, cx| {
            let result = result_rx
                .await
                .unwrap_or_else(|_| Err(CUSTOM_THEME_STORE_STOPPED.to_string()));
            let outcome = match result {
                Ok(themes) => {
                    let _ = this.update(cx, |state, cx| {
                        state.custom_themes_pending = false;
                        state.custom_themes = themes;
                        state.emit_theme_changed(cx);
                    });
                    Ok(())
                }
                Err(error) => {
                    let _ = this.update(cx, |state, _| state.custom_themes_pending = false);
                    Err(error)
                }
            };
            let _ = waiter_tx.send(outcome);
        })
        .detach();

        cx.spawn(async move |_, _| {
            waiter_rx
                .await
                .unwrap_or_else(|_| Err(CUSTOM_THEME_STORE_STOPPED.to_string()))
        })
    }

    /// Saves the starred theme ids.
    ///
    /// The writer applies the shared normalization to the latest config file,
    /// so an empty or repeated id never reaches it. The snapshot is updated
    /// and the window repaints only after the write succeeds. A second config
    /// save is refused while one is pending.
    pub fn save_favorite_themes(
        &mut self,
        favorites: Vec<String>,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        if self.pending {
            return Task::ready(Err(pending_save_error()));
        }
        if favorites == self.config.favorite_themes {
            return Task::ready(Ok(()));
        }
        self.pending = true;

        let writer = Arc::clone(&self.favorite_themes_writer);
        let runtime = self.runtime.clone();
        let (result_tx, result_rx) = tokio::sync::oneshot::channel();
        let _save = runtime.spawn(async move {
            let result = run_blocking(move || writer(favorites)).await;
            let _ = result_tx.send(result);
        });

        let (waiter_tx, waiter_rx) = tokio::sync::oneshot::channel();
        cx.spawn(async move |this, cx| {
            let result = result_rx
                .await
                .unwrap_or_else(|_| Err(FAVORITE_THEMES_STOPPED.to_string()));
            let outcome = match result {
                Ok(saved) => {
                    let _ = this.update(cx, |state, cx| {
                        state.pending = false;
                        state.config.favorite_themes = saved;
                        cx.notify();
                    });
                    Ok(())
                }
                Err(error) => {
                    let _ = this.update(cx, |state, _| state.pending = false);
                    Err(error)
                }
            };
            let _ = waiter_tx.send(outcome);
        })
        .detach();

        cx.spawn(async move |_, _| {
            waiter_rx
                .await
                .unwrap_or_else(|_| Err(FAVORITE_THEMES_STOPPED.to_string()))
        })
    }

    /// Adds or removes one id in the starred list.
    pub fn toggle_favorite_theme(
        &mut self,
        theme_id: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        let mut favorites = self.config.favorite_themes.clone();
        match favorites.iter().position(|id| id == &theme_id) {
            Some(index) => {
                favorites.remove(index);
            }
            None => favorites.push(theme_id),
        }
        self.save_favorite_themes(favorites, cx)
    }

    /// Creates the themes the editor built from presets and saves the list.
    ///
    /// Each theme gets a fresh id and the ids are unique against the saved
    /// list and each other. The returned themes and [`ThemeChanged`] are
    /// published only after the store accepted the write.
    pub fn create_custom_themes(
        &mut self,
        themes: Vec<NewCustomTheme>,
        cx: &mut Context<Self>,
    ) -> Task<Result<Vec<CustomTheme>, String>> {
        if themes.is_empty() {
            return Task::ready(Ok(Vec::new()));
        }
        let created = service::create_custom_themes(&self.custom_themes, themes, now_millis());
        let mut next = self.custom_themes.clone();
        next.extend(created.iter().cloned());
        self.commit_custom_themes(next, created, cx)
    }

    /// Applies an edit to a custom theme or creates a preset override.
    ///
    /// The identity, creation time and the untouched fields are kept, and the
    /// edit time moves to now. An id that is neither saved nor a preset is an
    /// error, so a stale editor cannot create an orphan.
    pub fn update_custom_theme(
        &mut self,
        theme_id: String,
        updates: CustomThemeUpdates,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        let Some(next) = service::upsert_custom_or_preset_override(
            &self.custom_themes,
            &theme_id,
            updates,
            now_millis(),
        ) else {
            return Task::ready(Err(unknown_custom_theme_error(&theme_id)));
        };
        self.commit_custom_themes(next, (), cx)
    }

    /// Deletes a theme, falling back every setting that named it.
    ///
    /// The single theme slot falls back to `default`, the light slot to
    /// `light` and the dark slot to `default`; the starred list drops the id.
    /// The list and config fields are published together after both writes
    /// succeed, so a window never shows a slot that names a deleted theme.
    pub fn delete_custom_theme(
        &mut self,
        theme_id: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        if self.custom_themes_pending || self.pending {
            return Task::ready(Err(custom_theme_pending_error()));
        }
        let settings = ThemeSettings::from(&self.config);
        let deleted: DeletedCustomTheme = service::delete_custom_theme_and_fallback_config(
            &self.custom_themes,
            &theme_id,
            &settings,
            &self.config.favorite_themes,
        );
        if deleted.themes == self.custom_themes
            && deleted.settings == settings
            && deleted.favorite_themes == self.config.favorite_themes
        {
            return Task::ready(Ok(()));
        }
        self.custom_themes_pending = true;

        let store = self.custom_theme_store.clone();
        let saver = Arc::clone(&self.theme_saver);
        let favorite_writer = Arc::clone(&self.favorite_themes_writer);
        let settings_changed = deleted.settings != settings;
        let favorites_changed = deleted.favorite_themes != self.config.favorite_themes;
        let previous = self.config.clone();
        let runtime = self.runtime.clone();
        let (result_tx, result_rx) = tokio::sync::oneshot::channel();
        let _save = runtime.spawn(async move {
            let result = run_blocking(move || {
                store.save(deleted.themes.clone())?;
                let mut changed = CustomThemesChanged {
                    themes: deleted.themes,
                    settings: None,
                    favorite_themes: None,
                };
                if settings_changed {
                    let saved = saver(previous, deleted.settings)?;
                    changed.settings = Some(saved);
                }
                if favorites_changed {
                    let saved = favorite_writer(deleted.favorite_themes)?;
                    changed.favorite_themes = Some(saved);
                }
                Ok(changed)
            })
            .await;
            let _ = result_tx.send(result);
        });

        self.finish_custom_theme_edit(result_rx, (), cx)
    }

    /// Removes a preset override so the built-in theme shows again.
    pub fn reset_preset_theme(
        &mut self,
        theme_id: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        let next = service::reset_preset_theme(&self.custom_themes, &theme_id);
        if next.len() == self.custom_themes.len() {
            return Task::ready(Ok(()));
        }
        self.commit_custom_themes(next, (), cx)
    }

    /// Appends a copy of a theme under a new name and returns the copy.
    pub fn duplicate_theme(
        &mut self,
        theme_id: String,
        new_name: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<CustomTheme, String>> {
        let next =
            service::duplicate_theme(&self.custom_themes, &theme_id, &new_name, now_millis());
        let Some(copy) = next.last().cloned() else {
            return Task::ready(Err(unknown_custom_theme_error(&theme_id)));
        };
        self.commit_custom_themes(next, copy, cx)
    }

    /// Creates the state with a store controlled by a test.
    #[cfg(test)]
    pub(crate) fn with_custom_theme_store(
        config: tterm_core::config::AppConfig,
        runtime: &tokio::runtime::Handle,
        store: CustomThemeStore,
    ) -> Self {
        let mut state = Self::with_writer(config, runtime, Arc::new(|_| Ok(())));
        state.custom_theme_store = store;
        state
    }

    /// Creates the state with the themes the launcher loaded before the first
    /// window, so a saved custom theme paints from the first frame.
    pub(crate) fn with_custom_themes(
        config: tterm_core::config::AppConfig,
        runtime: &tokio::runtime::Handle,
        custom_themes: Vec<CustomTheme>,
    ) -> Self {
        let mut state = Self::new(config, runtime);
        state.custom_themes = custom_themes;
        state
    }

    /// Replaces the in-memory list without a write, for a test that needs a
    /// saved theme to resolve before it exercises an edit.
    #[cfg(test)]
    pub(crate) fn set_custom_themes_for_test(&mut self, themes: Vec<CustomTheme>) {
        self.custom_themes = themes;
    }

    /// Whether a theme edit is still queued or waiting to apply its result.
    #[cfg(test)]
    pub(crate) fn is_custom_themes_pending(&self) -> bool {
        self.custom_themes_pending
    }

    fn commit_custom_themes<T: Send + 'static>(
        &mut self,
        next: Vec<CustomTheme>,
        value: T,
        cx: &mut Context<Self>,
    ) -> Task<Result<T, String>> {
        if self.custom_themes_pending {
            return Task::ready(Err(custom_theme_pending_error()));
        }
        self.custom_themes_pending = true;

        let store = self.custom_theme_store.clone();
        let runtime = self.runtime.clone();
        let pending = CustomThemesChanged {
            themes: next,
            settings: None,
            favorite_themes: None,
        };
        let (result_tx, result_rx) = tokio::sync::oneshot::channel();
        let _save = runtime.spawn(async move {
            let result = run_blocking(move || {
                store.save(pending.themes.clone())?;
                Ok(pending)
            })
            .await;
            let _ = result_tx.send(result);
        });

        self.finish_custom_theme_edit(result_rx, value, cx)
    }

    fn finish_custom_theme_edit<T: Send + 'static>(
        &mut self,
        result_rx: tokio::sync::oneshot::Receiver<Result<CustomThemesChanged, String>>,
        value: T,
        cx: &mut Context<Self>,
    ) -> Task<Result<T, String>> {
        let (waiter_tx, waiter_rx) = tokio::sync::oneshot::channel();
        cx.spawn(async move |this, cx| {
            let result = result_rx
                .await
                .unwrap_or_else(|_| Err(CUSTOM_THEME_STORE_STOPPED.to_string()));
            let outcome = match result {
                Ok(changed) => {
                    let _ = this.update(cx, |state, cx| {
                        state.custom_themes_pending = false;
                        state.apply_custom_themes(&changed);
                        state.emit_theme_changed(cx);
                    });
                    Ok(value)
                }
                Err(error) => {
                    let _ = this.update(cx, |state, _| state.custom_themes_pending = false);
                    Err(error)
                }
            };
            let _ = waiter_tx.send(outcome);
        })
        .detach();

        cx.spawn(async move |_, _| {
            waiter_rx
                .await
                .unwrap_or_else(|_| Err(CUSTOM_THEME_STORE_STOPPED.to_string()))
        })
    }

    fn apply_custom_themes(&mut self, changed: &CustomThemesChanged) {
        self.custom_themes = changed.themes.clone();
        if let Some(settings) = &changed.settings {
            self.apply_theme_settings(settings);
        }
        if let Some(favorites) = &changed.favorite_themes {
            self.config.favorite_themes = favorites.clone();
        }
    }

    fn emit_theme_changed(&self, cx: &mut Context<Self>) {
        cx.emit(ThemeChanged {
            settings: ThemeSettings::from(&self.config),
        });
        cx.notify();
    }
}

fn poisoned_store() -> String {
    "The isolated custom theme store was poisoned".to_string()
}

fn custom_theme_pending_error() -> String {
    "A theme edit is already in progress. Wait for it to finish before changing a theme again."
        .to_string()
}

fn unknown_custom_theme_error(theme_id: &str) -> String {
    format!("The theme '{theme_id}' no longer exists.")
}

fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests;
