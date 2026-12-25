//! The Updates settings page: the release channel, the background download
//! switch, the automatic check frequency and the manual check with its release
//! notes.
//!
//! Every control saves as soon as it changes, the way the reference page does,
//! so the page has no Save button. A write in flight keeps the route open
//! ([`UpdatesSetting::can_close`]) and disables the controls until it reports
//! back. The updater's own state arrives through [`UpdatesSetting::set_update_state`],
//! because the window owns the updater and this page only renders it.

pub(crate) mod release_notes;
mod view;

#[cfg(test)]
mod tests;

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Entity, EventEmitter, FocusHandle, SharedString, Subscription, Task, Window,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::updater::state::{UpdateChannel, UpdateErrorCode, UpdateState, UpdateStatus};
use tterm_ui::components::select::{Select, SelectChanged};
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use crate::config_state::ConfigState;
use crate::locale::Locale;

use self::release_notes::OpenUrl;

/// The page, its cards and the controls the route tests look up.
pub(crate) const SECTION_ID: &str = "settings-updates";
pub(crate) const ERROR_ID: &str = "settings-updates-error";
pub(crate) const CHANNEL_CARD_ID: &str = "settings-updates-channel";
pub(crate) const CHANNEL_BADGE_ID: &str = "settings-updates-channel-badge";
pub(crate) const CHANNEL_STABLE_ID: &str = "settings-updates-channel-stable";
pub(crate) const CHANNEL_BETA_ID: &str = "settings-updates-channel-beta";
pub(crate) const AUTO_DOWNLOAD_CARD_ID: &str = "settings-updates-auto-download";
pub(crate) const AUTO_DOWNLOAD_SWITCH_ID: &str = "settings-updates-auto-download-switch";
pub(crate) const FREQUENCY_CARD_ID: &str = "settings-updates-frequency";
pub(crate) const FREQUENCY_SELECT_ID: &str = "settings-updates-frequency-select";
pub(crate) const LAST_CHECKED_ID: &str = "settings-updates-last-checked";
pub(crate) const MANUAL_CARD_ID: &str = "settings-updates-manual";
pub(crate) const CURRENT_VERSION_ID: &str = "settings-updates-current-version";
pub(crate) const STATUS_ID: &str = "settings-updates-status";
pub(crate) const RELEASE_NOTES_ID: &str = "settings-updates-release-notes";
pub(crate) const RELEASE_NOTES_BODY_ID: &str = "settings-updates-release-notes-body";
pub(crate) const PROGRESS_ID: &str = "settings-updates-progress";
pub(crate) const PROGRESS_TEXT_ID: &str = "settings-updates-progress-text";
pub(crate) const CHECK_NOW_ID: &str = "settings-updates-check-now";
pub(crate) const DOWNLOAD_INSTALL_ID: &str = "settings-updates-download-install";
pub(crate) const INSTALL_ID: &str = "settings-updates-install";
pub(crate) const INSTALLING_ID: &str = "settings-updates-installing";
pub(crate) const RESTART_ID: &str = "settings-updates-restart";
pub(crate) const RETRY_ID: &str = "settings-updates-retry";
pub(crate) const LATEST_ID: &str = "settings-updates-latest";
pub(crate) const BETA_HINT_ID: &str = "settings-updates-beta-hint";

/// The release channels the page offers, in the reference order.
pub(crate) const CHANNELS: [(&str, TranslationKey); 2] = [
    ("stable", keys::updates::STABLE),
    ("beta-dev", keys::updates::BETA_DEV),
];

/// The automatic check intervals the page offers, in the reference order.
pub(crate) const FREQUENCIES: [(&str, TranslationKey); 4] = [
    ("daily", keys::updates::FREQUENCY_DAILY),
    ("every-3-days", keys::updates::FREQUENCY_EVERY_3_DAYS),
    ("weekly", keys::updates::FREQUENCY_WEEKLY),
    ("never", keys::updates::FREQUENCY_NEVER),
];

/// One request the page raises for the window that mounts it.
///
/// The page owns the buttons but not the updater, the relaunch or the system
/// browser, so those requests leave as events and the window answers them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum UpdatesSettingEvent {
    /// The channel the user chose, once the config file accepted it.
    ChannelChanged(String),
    /// The manual check button asked for a check.
    CheckNow,
    /// The download button asked for the release a check found.
    DownloadAndInstall,
    /// The install button asked for the downloaded release of a channel.
    InstallDownloaded(UpdateChannel),
    /// Retry asked for the operation that failed.
    Retry,
    /// Restart asked for the relaunch that applies the installed release.
    RequestRestart,
    /// A release-note link asked the system browser to open a safe URL.
    OpenUrl(String),
}

impl EventEmitter<UpdatesSettingEvent> for UpdatesSetting {}

/// The frequency dropdown and the state it was built for.
///
/// `Select` keeps its choice list private, so a change to the labels, the
/// chosen interval, the palette or the disabled state rebuilds the entity
/// instead of editing it in place.
struct FrequencySelect {
    entity: Entity<Select>,
    labels: Vec<SharedString>,
    selected: usize,
    theme: Theme,
    disabled: bool,
    _changes: Subscription,
}

impl FrequencySelect {
    fn matches(
        &self,
        labels: &[SharedString],
        selected: usize,
        theme: Theme,
        disabled: bool,
    ) -> bool {
        self.labels == labels
            && self.selected == selected
            && self.theme == theme
            && self.disabled == disabled
    }
}

/// The Updates preferences, saved one change at a time.
pub(crate) struct UpdatesSetting {
    config: Entity<ConfigState>,
    locale: Entity<Locale>,
    theme: Theme,
    /// What the updater last reported; `None` before the window connects one.
    update_state: Option<UpdateState>,
    /// When the last check finished, in milliseconds since the Unix epoch.
    last_update_check_at: Option<i64>,
    saving: bool,
    error: Option<String>,
    open: bool,
    frequency_select: Option<FrequencySelect>,
    channel_stable_focus: FocusHandle,
    channel_beta_focus: FocusHandle,
    auto_download_focus: FocusHandle,
    frequency_focus: FocusHandle,
    check_now_focus: FocusHandle,
    install_focus: FocusHandle,
    restart_focus: FocusHandle,
    retry_focus: FocusHandle,
}

impl UpdatesSetting {
    /// Creates the page over the shared configuration and locale.
    pub fn new(
        config: Entity<ConfigState>,
        locale: Entity<Locale>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&config, |_, _, cx| cx.notify()).detach();
        cx.observe(&locale, |_, _, cx| cx.notify()).detach();
        Self {
            config,
            locale,
            theme,
            update_state: None,
            last_update_check_at: None,
            saving: false,
            error: None,
            open: false,
            frequency_select: None,
            channel_stable_focus: cx.focus_handle(),
            channel_beta_focus: cx.focus_handle(),
            auto_download_focus: cx.focus_handle(),
            frequency_focus: cx.focus_handle(),
            check_now_focus: cx.focus_handle(),
            install_focus: cx.focus_handle(),
            restart_focus: cx.focus_handle(),
            retry_focus: cx.focus_handle(),
        }
    }

    /// Replaces the updater state the window last read.
    pub fn set_update_state(&mut self, state: UpdateState, cx: &mut Context<Self>) {
        self.update_state = Some(state);
        cx.notify();
    }

    /// Records when the last check finished, or clears it.
    pub fn set_last_update_check_at(&mut self, at: Option<i64>, cx: &mut Context<Self>) {
        self.last_update_check_at = at;
        cx.notify();
    }

    /// Replaces the interface palette without touching a write in flight.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        cx.notify();
    }

    /// Shows the page for this settings visit.
    pub fn open_page(&mut self, cx: &mut Context<Self>) {
        if self.open {
            return;
        }
        self.open = true;
        self.error = None;
        cx.notify();
    }

    /// Hides the page. A write in flight keeps the route open instead, because
    /// closing it would hide the writer's answer from the user.
    pub fn close_page(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.open {
            return true;
        }
        if self.saving {
            return false;
        }
        self.open = false;
        self.error = None;
        cx.notify();
        true
    }

    /// Whether the route may close without dropping a pending write.
    pub fn can_close(&self) -> bool {
        !self.saving
    }

    /// Whether a check, download or install owns the controls.
    ///
    /// The reference page disables the settings while the updater works, so a
    /// channel change cannot race the release being downloaded.
    pub fn busy(&self) -> bool {
        self.saving
            || self.update_state.as_ref().is_some_and(|state| {
                matches!(
                    state.status,
                    UpdateStatus::Checking | UpdateStatus::Downloading | UpdateStatus::Installing
                )
            })
    }

    /// Focuses the control a settings search result names.
    ///
    /// A section title lands on that section's first control, so the result
    /// always opens where the user can act on it. Returns whether the title
    /// named a control on this page.
    pub fn focus_search_result(
        &mut self,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let targets = [
            (keys::updates::CHANNEL, &self.channel_stable_focus),
            (keys::updates::STABLE, &self.channel_stable_focus),
            (keys::updates::BETA_DEV, &self.channel_beta_focus),
            (keys::updates::AUTO_DOWNLOAD, &self.auto_download_focus),
            (keys::updates::CHECK_FREQUENCY, &self.frequency_focus),
            (keys::updates::MANUAL_CHECK, &self.check_now_focus),
            (keys::updates::CHECK_NOW, &self.check_now_focus),
        ];
        for (key, focus) in targets {
            if self.text(cx, key) == title {
                focus.focus(window, cx);
                return true;
            }
        }
        false
    }

    /// Saves the release channel through the shared Updates settings write.
    ///
    /// The channel event leaves only after the strict config file accepted the
    /// edit, so a failed write leaves the updater on the current channel.
    pub fn save_channel(&mut self, channel: String, cx: &mut Context<Self>) {
        let saved = channel.clone();
        let task = self
            .config
            .update(cx, |config, cx| config.save_update_channel(saved, cx));
        self.await_save(task, Some(UpdatesSettingEvent::ChannelChanged(channel)), cx);
    }

    /// Saves whether a found update is downloaded in the background.
    pub fn save_auto_download(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let task = self.config.update(cx, |config, cx| {
            config.save_auto_download_updates(enabled, cx)
        });
        self.await_save(task, None, cx);
    }

    /// Saves how often the client checks for an update on its own.
    pub fn save_frequency(&mut self, frequency: String, cx: &mut Context<Self>) {
        let task = self.config.update(cx, |config, cx| {
            config.save_update_check_frequency(frequency, cx)
        });
        self.await_save(task, None, cx);
    }

    /// The channel the saved configuration holds.
    pub(crate) fn channel(&self, cx: &App) -> String {
        self.config.read(cx).config().update_channel.clone()
    }

    /// The updater state the window last read.
    pub(crate) fn update_state(&self) -> Option<&UpdateState> {
        self.update_state.as_ref()
    }

    /// When the last check finished, in milliseconds since the Unix epoch.
    pub(crate) fn last_update_check_at(&self) -> Option<i64> {
        self.last_update_check_at
    }

    /// The running version the card names.
    pub(crate) fn current_version(&self) -> String {
        match &self.update_state {
            Some(state) => state.current_version.clone(),
            None => tterm_core::identity::app_version()
                .unwrap_or("0.0.0")
                .to_string(),
        }
    }

    /// The status line the manual card shows for the updater's state.
    pub(crate) fn status_text(&self, cx: &App) -> String {
        let Some(state) = &self.update_state else {
            return self.text(cx, keys::updates::MANUAL_CHECK_DESC);
        };
        match state.status {
            UpdateStatus::NotAvailable => self.text(cx, keys::updates::NO_UPDATE),
            UpdateStatus::Error => match state.error_code {
                Some(UpdateErrorCode::DownloadedUpdateUnavailable) => {
                    self.text(cx, keys::updates::DOWNLOADED_UNAVAILABLE)
                }
                None => state.error.clone().unwrap_or_default(),
            },
            UpdateStatus::Installing => self.version_text(
                cx,
                keys::updates::INSTALLING_DESC,
                state.latest_version.as_deref(),
            ),
            UpdateStatus::Ready => self.version_text(
                cx,
                keys::updates::READY_DESC,
                state.latest_version.as_deref(),
            ),
            UpdateStatus::Downloaded => self.version_text(
                cx,
                keys::updates::DOWNLOADED_DESC,
                state.latest_version.as_deref(),
            ),
            UpdateStatus::Available => self.version_text(
                cx,
                keys::updates::AVAILABLE_DESC,
                state.latest_version.as_deref(),
            ),
            UpdateStatus::Idle | UpdateStatus::Checking | UpdateStatus::Downloading => {
                self.text(cx, keys::updates::MANUAL_CHECK_DESC)
            }
        }
    }

    /// The release notes the card shows, once they have content.
    pub(crate) fn release_notes(&self) -> Option<&str> {
        let state = self.update_state.as_ref()?;
        if !matches!(
            state.status,
            UpdateStatus::Available
                | UpdateStatus::Downloaded
                | UpdateStatus::Ready
                | UpdateStatus::Downloading
                | UpdateStatus::Installing
        ) {
            return None;
        }
        state
            .notes
            .as_deref()
            .map(str::trim)
            .filter(|notes| !notes.is_empty())
    }

    pub(crate) fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate an update setting label: {error}");
            key.as_str().to_string()
        })
    }

    /// A label whose catalogue text fills in one `version` argument.
    pub(crate) fn version_text(
        &self,
        cx: &App,
        key: TranslationKey,
        version: Option<&str>,
    ) -> String {
        let version = version.unwrap_or_default();
        let arguments = [("version", ArgumentValue::Text(version))];
        let request = TranslationRequest::new(key).arguments(&arguments);
        self.locale
            .read(cx)
            .translate(request)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate an update label: {error}");
                key.as_str().to_string()
            })
    }

    /// A label whose catalogue text fills in one `time` argument.
    pub(crate) fn time_text(&self, cx: &App, key: TranslationKey, time: &str) -> String {
        let arguments = [("time", ArgumentValue::Text(time))];
        let request = TranslationRequest::new(key).arguments(&arguments);
        self.locale
            .read(cx)
            .translate(request)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate an update label: {error}");
                key.as_str().to_string()
            })
    }

    /// The type metrics of the interface scale the config holds.
    pub(crate) fn typography(&self, cx: &App) -> UiTypography {
        UiTypography::for_scale(self.config.read(cx).config().ui_scale_percent)
    }

    /// Waits for one configuration save and reports its result on the page.
    fn await_save(
        &mut self,
        task: Task<Result<(), String>>,
        event: Option<UpdatesSettingEvent>,
        cx: &mut Context<Self>,
    ) {
        if self.saving {
            return;
        }
        self.saving = true;
        self.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                match result {
                    Ok(()) => {
                        if let Some(event) = event {
                            cx.emit(event);
                        }
                    }
                    Err(message) => this.error = Some(message),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Creates or refreshes the frequency dropdown for this frame.
    fn ensure_frequency_select(&mut self, cx: &mut Context<Self>) -> Entity<Select> {
        let frequency = self.config.read(cx).config().update_check_frequency.clone();
        let selected = FREQUENCIES
            .iter()
            .position(|(value, _)| *value == frequency)
            .unwrap_or(0);
        let labels: Vec<SharedString> = FREQUENCIES
            .iter()
            .map(|(_, key)| SharedString::from(self.text(cx, *key)))
            .collect();
        let theme = self.theme;
        let disabled = self.busy();
        if let Some(select) = &self.frequency_select
            && select.matches(&labels, selected, theme, disabled)
        {
            return select.entity.clone();
        }
        let select = cx.new(|cx| {
            Select::new(FREQUENCY_SELECT_ID, labels.clone(), selected, theme, cx).disabled(disabled)
        });
        let changes = cx.subscribe(&select, |this, _, event: &SelectChanged, cx| {
            this.choose_frequency(event.0, cx);
        });
        self.frequency_select = Some(FrequencySelect {
            entity: select.clone(),
            labels,
            selected,
            theme,
            disabled,
            _changes: changes,
        });
        select
    }

    /// Applies the interval the dropdown reports.
    fn choose_frequency(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some((value, _)) = FREQUENCIES.get(index) else {
            return;
        };
        self.save_frequency((*value).to_string(), cx);
    }
}

/// The percentage of `total` that `downloaded` covers, clamped to 100.
pub(crate) fn progress_percent(downloaded: u64, total: Option<u64>) -> usize {
    let Some(total) = total.filter(|total| *total > 0) else {
        return 0;
    };
    ((downloaded as f64 / total as f64) * 100.0)
        .round()
        .min(100.0) as usize
}

/// The bytes line under the progress bar.
pub(crate) fn progress_text(downloaded: u64, total: Option<u64>) -> String {
    match total.filter(|total| *total > 0) {
        Some(total) => format!(
            "{} / {} ({}%)",
            format_bytes(downloaded),
            format_bytes(total),
            progress_percent(downloaded, Some(total))
        ),
        None => format_bytes(downloaded),
    }
}

/// The byte count in the reference page's units.
pub(crate) fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    if bytes == 0 {
        return "0 B".to_string();
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// A millisecond timestamp as the local date and time the page shows.
pub(crate) fn format_timestamp(milliseconds: i64) -> String {
    chrono::DateTime::from_timestamp_millis(milliseconds)
        .map(|moment| {
            moment
                .with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

/// The release-note renderer's URL callback for this page.
pub(crate) fn open_url_callback(page: gpui_kit::WeakEntity<UpdatesSetting>) -> OpenUrl {
    Rc::new(move |url, _, cx| {
        let _ = page.update(cx, |_this, cx| {
            cx.emit(UpdatesSettingEvent::OpenUrl(url.to_string()));
        });
    })
}

#[cfg(test)]
impl UpdatesSetting {
    pub(crate) fn is_saving(&self) -> bool {
        self.saving
    }

    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub(crate) fn frequency_select(&self) -> Option<&Entity<Select>> {
        self.frequency_select.as_ref().map(|select| &select.entity)
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open
    }
}
