//! The window's updater: background checks, persistent toasts and the modal.
//!
//! The state machine, the channel, the retry and the coalescing live in
//! `tterm_core::updater::state`; this entity owns everything that depends on the
//! window: the platform backend, the last check time the database keeps, the
//! toast stack and the modal the user answers. Every state it receives is
//! forwarded to Settings > Updates as well, so the page and the background
//! checks never disagree about the release being downloaded.

mod backend;
mod modal;
mod toast;

#[cfg(test)]
mod tests;

use std::sync::Arc;

use gpui_kit::{App, Context, Entity, Task, WeakEntity};
use tokio::sync::mpsc;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::services::AppServices;
use tterm_core::updater::state::{
    UpdateChannel, UpdateCheckFrequency, UpdateState, UpdateStatus, UpdateSubscription, Updater,
};
use tterm_platform::native::run_blocking;
use tterm_ui::tokens::theme::Theme;

use self::backend::GpuiUpdateBackend;
use super::chrome::toast::ToastCenter;
use crate::app::window::settings::settings_page::SettingsPage;
use crate::config_state::updates::UpdatesChanged;
use crate::locale::Locale;

/// The toast key the updater owns, so progress replaces one card instead of
/// stacking. The double underscores keep it out of the tab-id namespace.
pub(super) const TOAST_KEY: &str = "__app_update__";

/// The window's updater entity.
pub(crate) struct UpdateManager {
    services: Arc<AppServices>,
    updater: Arc<Updater<GpuiUpdateBackend>>,
    settings_page: Entity<SettingsPage>,
    toasts: Entity<ToastCenter>,
    locale: Entity<Locale>,
    theme: Theme,
    /// What the updater last reported.
    state: UpdateState,
    /// The saved release channel the next check follows.
    channel: UpdateChannel,
    /// Whether a found update is downloaded without asking.
    auto_download: bool,
    /// How often the updater checks on its own.
    frequency: UpdateCheckFrequency,
    /// When the last check finished, in milliseconds since the epoch.
    last_check_at: Option<i64>,
    /// The status whose toast the user closed, so progress ticks keep it
    /// closed until the updater reports another status.
    dismissed_toast_status: Option<UpdateStatus>,
    /// The status of the toast the manager last showed.
    shown_toast_status: Option<UpdateStatus>,
    /// The `"{status}:{version}"` key the user closed the modal for.
    dismissed_modal_key: Option<String>,
    /// The pending background check, cleared when it fires or is replaced.
    scheduler: Option<Task<()>>,
    /// The entity, so a toast action can reach the manager without a context.
    this: WeakEntity<Self>,
    /// Opens a release-note link in the platform's handler.
    open_url: super::session::link_open::Opener,
    _subscription: UpdateSubscription,
    _state_events: Task<()>,
}

impl UpdateManager {
    /// Builds the updater over the window's services and starts listening.
    ///
    /// The initial state and the saved check time are delivered
    /// asynchronously, so constructing the window never waits on the database.
    pub(super) fn new(
        services: Arc<AppServices>,
        settings_page: Entity<SettingsPage>,
        toasts: Entity<ToastCenter>,
        locale: Entity<Locale>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        let backend = GpuiUpdateBackend::new(Arc::clone(&services));
        let updater = Arc::new(Updater::new(backend, &services.shared.identity.version));
        let state = updater.state();
        let (sender, mut states) = mpsc::unbounded_channel();
        let subscription = updater.subscribe(Arc::new(move |state: &UpdateState| {
            let _ = sender.send(state.clone());
        }));
        let state_events = cx.spawn(async move |manager, cx| {
            while let Some(state) = states.recv().await {
                if manager
                    .update(cx, |manager, cx| manager.apply_state(state, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        let this = cx.entity().downgrade();
        let open_url = super::session::link_open::opener(
            Arc::clone(&services),
            toasts.clone(),
            locale.clone(),
        );
        let manager = Self {
            services,
            updater,
            settings_page,
            toasts,
            locale,
            theme,
            state,
            channel: UpdateChannel::Stable,
            auto_download: false,
            frequency: UpdateCheckFrequency::Daily,
            last_check_at: None,
            dismissed_toast_status: None,
            shown_toast_status: None,
            dismissed_modal_key: None,
            scheduler: None,
            this,
            open_url,
            _subscription: subscription,
            _state_events: state_events,
        };
        manager.load_last_check_at(cx);
        manager
    }

    /// The state the updater last reported.
    #[cfg(test)]
    pub(super) fn state(&self) -> &UpdateState {
        &self.state
    }

    /// Applies the saved release channel, download switch and schedule.
    ///
    /// The window calls this once its configuration state is available and
    /// again after every accepted `UpdatesChanged`; a schedule change
    /// replaces the pending background timer.
    pub(super) fn adopt_config(
        &mut self,
        config: &tterm_core::config::AppConfig,
        cx: &mut Context<Self>,
    ) {
        self.set_preferences(
            UpdateChannel::parse(&config.update_channel).unwrap_or(UpdateChannel::Stable),
            config.auto_download_updates,
            parse_frequency(&config.update_check_frequency),
            cx,
        );
    }

    /// Applies one preference snapshot, arming the timer when it changed.
    pub(super) fn set_preferences(
        &mut self,
        channel: UpdateChannel,
        auto_download: bool,
        frequency: UpdateCheckFrequency,
        cx: &mut Context<Self>,
    ) {
        let frequency_changed = frequency != self.frequency;
        self.channel = channel;
        self.auto_download = auto_download;
        self.frequency = frequency;
        if frequency_changed {
            self.schedule_next_check(cx);
        }
        cx.notify();
    }

    /// Follows an accepted Updates configuration write.
    ///
    /// A channel switch starts a silent check on the new channel at once,
    /// because a check of the old one cannot report the new channel's
    /// release. Every other change only replaces the background timer.
    pub(super) fn on_updates_config_changed(
        &mut self,
        event: &UpdatesChanged,
        cx: &mut Context<Self>,
    ) {
        let channel = UpdateChannel::parse(&event.update_channel).unwrap_or(self.channel);
        let frequency = parse_frequency(&event.update_check_frequency);
        let channel_changed = channel != self.channel;
        let frequency_changed = frequency != self.frequency;
        self.channel = channel;
        self.auto_download = event.auto_download_updates;
        self.frequency = frequency;
        if channel_changed {
            self.spawn_check(channel, true, self.auto_download, cx);
        } else if frequency_changed {
            self.schedule_next_check(cx);
        }
        cx.notify();
    }

    /// Runs a manual check on the saved channel and records when it finished.
    pub(super) fn check_now(&mut self, cx: &mut Context<Self>) {
        self.spawn_check(self.channel, false, self.auto_download, cx);
    }

    /// Downloads the release a check found and installs it without pausing.
    pub(super) fn download_and_install(&mut self, cx: &mut Context<Self>) {
        let updater = Arc::clone(&self.updater);
        let channel = self.channel;
        self.services
            .shared
            .runtime
            .spawn(async move { updater.download_and_install(channel).await });
        cx.notify();
    }

    /// Installs a release that is already downloaded.
    pub(super) fn install_downloaded(&mut self, channel: UpdateChannel, cx: &mut Context<Self>) {
        let updater = Arc::clone(&self.updater);
        self.services
            .shared
            .runtime
            .spawn(async move { updater.install(channel).await });
        cx.notify();
    }

    /// Repeats the operation that failed last.
    pub(super) fn retry(&mut self, cx: &mut Context<Self>) {
        let updater = Arc::clone(&self.updater);
        self.services
            .shared
            .runtime
            .spawn(async move { updater.retry().await });
        cx.notify();
    }

    /// Asks the platform to relaunch into the installed release.
    pub(super) fn request_restart(&mut self, cx: &mut Context<Self>) {
        let Err(error) = self.services.shared.platform.process.restart() else {
            return;
        };
        let title = self.text(cx, keys::updates::FAILED_TITLE);
        self.toasts.update(cx, |center, cx| {
            center.push(
                tterm_ui::components::toast::ToastVariant::Destructive,
                title,
                Some(error),
                cx,
            );
        });
        cx.notify();
    }

    /// Replaces the palette the modal paints with.
    pub(super) fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        cx.notify();
    }

    /// Records one state change and forwards it to every window surface.
    fn apply_state(&mut self, state: UpdateState, cx: &mut Context<Self>) {
        let previous = self.state.status;
        let status = state.status;
        self.state = state;
        if previous != status {
            // Another status is news again, even when its toast was closed.
            self.dismissed_toast_status = None;
        } else if self.shown_toast_status == Some(status)
            && !self.toasts.read(cx).has_persistent(TOAST_KEY)
        {
            // The user closed the toast for this status; do not reopen it
            // until the updater reports something else.
            self.dismissed_toast_status = Some(status);
            self.shown_toast_status = None;
        }
        let state = self.state.clone();
        self.settings_page
            .update(cx, |page, cx| page.set_update_state(state, cx));
        self.sync_toast(cx);
        cx.notify();
    }

    /// Loads the last check time the database keeps, then arms the timer.
    ///
    /// A test runtime has no database, so a failed read only means the first
    /// background check counts as due.
    fn load_last_check_at(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |manager, cx| {
            let loaded = run_blocking(|| tterm_core::db::read(tterm_core::app_state::load)).await;
            let at = loaded.ok().and_then(|state| state.last_update_check_at);
            let _ = manager.update(cx, |manager, cx| manager.adopt_last_check_at(at, cx));
        })
        .detach();
    }

    /// Applies the saved check time and starts the background timer.
    fn adopt_last_check_at(&mut self, at: Option<i64>, cx: &mut Context<Self>) {
        self.last_check_at = at;
        self.settings_page
            .update(cx, |page, cx| page.set_last_update_check_at(at, cx));
        self.schedule_next_check(cx);
    }

    /// Arms the next background check, replacing any pending one.
    fn schedule_next_check(&mut self, cx: &mut Context<Self>) {
        self.scheduler = None;
        let Some(delay) = tterm_core::updater::state::next_check_delay(
            now_ms(),
            self.last_check_at,
            self.frequency,
        ) else {
            return;
        };
        self.scheduler = Some(cx.spawn(async move |manager, cx| {
            cx.background_executor().timer(delay).await;
            let _ = manager.update(cx, |manager, cx| manager.run_background_check(cx));
        }));
    }

    /// The work the background timer runs: a silent check, the automatic
    /// download when the configuration asks for one, and the check time.
    fn run_background_check(&mut self, cx: &mut Context<Self>) {
        self.spawn_check(self.channel, true, self.auto_download, cx);
    }

    /// Runs one check on the shared runtime and records its completion.
    fn spawn_check(
        &self,
        channel: UpdateChannel,
        silent: bool,
        auto_download: bool,
        cx: &mut Context<Self>,
    ) {
        let updater = Arc::clone(&self.updater);
        let runtime = self.services.shared.runtime.clone();
        let (sender, receiver) = tokio::sync::oneshot::channel();
        runtime.spawn(async move {
            let found = updater.check(channel, silent).await.is_some();
            if found && auto_download {
                updater.download(channel).await;
            }
            let _ = sender.send(());
        });
        cx.spawn(async move |manager, cx| {
            let _ = receiver.await;
            let _ = manager.update(cx, |manager, cx| manager.record_check_completed(cx));
        })
        .detach();
    }

    /// Stores when the last check finished and arms the next one.
    fn record_check_completed(&mut self, cx: &mut Context<Self>) {
        let at = now_ms();
        self.last_check_at = Some(at);
        self.settings_page
            .update(cx, |page, cx| page.set_last_update_check_at(Some(at), cx));
        // Replacing the whole `AppState` would drop the collapsed profile
        // groups another surface keeps, so only this field is written.
        cx.spawn(async move |_, _| {
            let _ = run_blocking(move || persist_last_check_at(at)).await;
        })
        .detach();
        self.schedule_next_check(cx);
    }

    /// One catalogue label in the window's language.
    fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate an update notice: {error}");
            key.as_str().to_string()
        })
    }

    /// One catalogue label with its `version` interpolation filled in.
    fn version_text(&self, cx: &App, key: TranslationKey, version: Option<&str>) -> String {
        let arguments = [("version", ArgumentValue::Text(version.unwrap_or_default()))];
        self.translated(cx, TranslationRequest::new(key).arguments(&arguments), key)
    }

    /// One catalogue label with its `version` and `progress` arguments filled in.
    fn progress_text(&self, cx: &App, version: Option<&str>, progress: usize) -> String {
        let arguments = [
            ("version", ArgumentValue::Text(version.unwrap_or_default())),
            ("progress", ArgumentValue::Number(progress as f64)),
        ];
        self.translated(
            cx,
            TranslationRequest::new(keys::updates::DOWNLOADING_PROGRESS).arguments(&arguments),
            keys::updates::DOWNLOADING_PROGRESS,
        )
    }

    /// Looks one request up and falls back to its key when it cannot resolve.
    fn translated(&self, cx: &App, request: TranslationRequest<'_>, key: TranslationKey) -> String {
        self.locale
            .read(cx)
            .translate(request)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate an update notice: {error}");
                key.as_str().to_string()
            })
    }
}

/// Writes only the last check time, keeping the rest of the saved state.
fn persist_last_check_at(at: i64) -> Result<(), String> {
    tterm_core::db::write(|connection| {
        let mut state = tterm_core::app_state::load(connection)?;
        state.last_update_check_at = Some(at);
        tterm_core::app_state::save(connection, &state)
    })
}

/// The stored frequency name, falling back to the reference default.
fn parse_frequency(value: &str) -> UpdateCheckFrequency {
    match value {
        "every-3-days" => UpdateCheckFrequency::Every3Days,
        "weekly" => UpdateCheckFrequency::Weekly,
        "never" => UpdateCheckFrequency::Never,
        _ => UpdateCheckFrequency::Daily,
    }
}

/// The current time in milliseconds since the Unix epoch.
fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[cfg(test)]
impl UpdateManager {
    /// Runs the work the background timer runs, without waiting it out.
    pub(super) fn trigger_background_check(&mut self, cx: &mut Context<Self>) {
        self.run_background_check(cx);
    }

    /// Whether an automatic check downloads the release it finds.
    pub(super) fn auto_download(&self) -> bool {
        self.auto_download
    }
}
