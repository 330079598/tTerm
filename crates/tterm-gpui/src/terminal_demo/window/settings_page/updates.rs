//! Lifecycle hooks for the Updates page.
//!
//! The page saves one edit at a time and renders its own cards, so the route
//! only forwards the visits, the palette, the Escape key, the search focus and
//! the updater state the window owns.

use gpui_kit::{AnyElement, App, Context, IntoElement as _, Window};
use tterm_core::update_state::UpdateState;
use tterm_ui::tokens::theme::Theme;

use super::tabs::SettingsTab;
use super::{SettingsPage, SettingsPageEvent};
use crate::updates_setting::UpdatesSettingEvent;

impl SettingsPage {
    /// Shows the Updates page for this settings visit.
    pub(super) fn open_updates(&mut self, cx: &mut Context<Self>) {
        self.updates.update(cx, |setting, cx| setting.open_page(cx));
    }

    /// Whether the route may close without dropping a pending write.
    pub(super) fn updates_can_close(&self, cx: &App) -> bool {
        self.updates.read(cx).can_close()
    }

    /// Hides the page, unless a write in flight keeps the route open.
    pub(super) fn close_updates(&self, cx: &mut Context<Self>) -> bool {
        self.updates
            .update(cx, |setting, cx| setting.close_page(cx))
    }

    /// Replaces the page's palette without touching a write in flight.
    pub(super) fn set_updates_theme(&self, theme: Theme, cx: &mut Context<Self>) {
        self.updates
            .update(cx, |setting, cx| setting.set_theme(theme, cx));
    }

    /// Renders the four cards.
    pub(super) fn updates_section(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.updates
            .update(cx, |setting, cx| setting.section(cx).into_any_element())
    }

    /// Focuses the control a settings search result names.
    pub(super) fn focus_updates_search_result(
        &self,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.updates.update(cx, |setting, cx| {
            setting.focus_search_result(title, window, cx)
        })
    }

    /// Opens the page on one tab for the window that mounts it.
    ///
    /// The window opens Settings from a background event and needs the page to
    /// land on a specific tab, which the sidebar's private selection helper
    /// does once the page is mounted.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the updater subtask opens this tab directly")
    )]
    pub(in super::super) fn open_tab(
        &mut self,
        tab: SettingsTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_tab(tab, window, cx);
    }

    /// Hands the window the updater state it last read.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the updater subtask forwards its state here")
    )]
    pub(in super::super) fn set_update_state(&self, state: UpdateState, cx: &mut Context<Self>) {
        self.updates
            .update(cx, |setting, cx| setting.set_update_state(state, cx));
    }

    /// Records when the last check finished, in milliseconds since the epoch.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the updater subtask forwards its last check here")
    )]
    pub(in super::super) fn set_last_update_check_at(
        &self,
        at: Option<i64>,
        cx: &mut Context<Self>,
    ) {
        self.updates
            .update(cx, |setting, cx| setting.set_last_update_check_at(at, cx));
    }

    /// Subscribes the page to the requests its Updates card raises.
    ///
    /// The events are re-emitted with the page as their source, so the window
    /// has one place to answer them and the card stays unaware of it.
    pub(super) fn ensure_updates_events(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self._updates_events.is_some() {
            return;
        }
        let updates = self.updates.clone();
        self._updates_events = Some(cx.subscribe_in(
            &updates,
            window,
            |_page, _, event: &UpdatesSettingEvent, _window, cx| {
                let forwarded = match event {
                    UpdatesSettingEvent::CheckNow => SettingsPageEvent::CheckForUpdates,
                    UpdatesSettingEvent::DownloadAndInstall => {
                        SettingsPageEvent::DownloadAndInstallUpdate
                    }
                    UpdatesSettingEvent::InstallDownloaded(channel) => {
                        SettingsPageEvent::InstallDownloadedUpdate(*channel)
                    }
                    UpdatesSettingEvent::Retry => SettingsPageEvent::RetryUpdate,
                    UpdatesSettingEvent::RequestRestart => SettingsPageEvent::RequestAppRestart,
                    UpdatesSettingEvent::OpenUrl(url) => SettingsPageEvent::OpenUrl(url.clone()),
                    // The channel change reaches the window through the
                    // configuration state's own event, which also carries the
                    // schedule the updater has to follow.
                    UpdatesSettingEvent::ChannelChanged(_) => return,
                };
                cx.emit(forwarded);
            },
        ));
    }
}
