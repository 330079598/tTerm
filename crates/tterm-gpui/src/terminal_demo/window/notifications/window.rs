//! The window's side of the announcements: hooks, report and input routing,
//! the live preferences and the visible-tab rules.
//!
//! Everything the controller decides is applied here through
//! [`WindowNotificationHooks`], so the controller stays free of a window and a
//! test can record the same decisions. The session report and typed-input
//! tasks only hand their input to the controller; they never touch the store
//! from the parser thread.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, WeakEntity, Window, div};
use tokio::sync::broadcast::error::RecvError;
use tterm_core::custom_agents::CustomAgent;
use tterm_core::i18n::keys;
use tterm_core::notification::{self, NotificationRequest, badge};
use tterm_core::services::AppServices;
use tterm_terminal::command_marks::ShellPromptState;
use tterm_terminal::session_reports::SessionReport;
use tterm_ui::components::toast::{ToastAction, ToastVariant};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::super::Prototype;
use super::super::toast::ToastCenter;
use super::hint::TabInput;
use super::text::{DEFAULT_TITLE, describe};
use super::{
    BELL_FLASH_MS, NotificationHooks, NotificationPreferences, NotificationSoundPlan, now_ms,
};
use crate::locale::Locale;
use crate::terminal_demo::binding::TabBinding;

/// Applies one controller decision to the window's own surfaces.
struct WindowNotificationHooks<'a> {
    app: &'a mut App,
    root: WeakEntity<Prototype>,
    toast_center: Entity<ToastCenter>,
    services: Arc<AppServices>,
    locale: Entity<Locale>,
    /// The label of the tab the current announcement belongs to.
    tab_title: String,
    /// The user-defined agents whose display names replace their ids.
    custom_agents: BTreeMap<String, CustomAgent>,
}

impl NotificationHooks for WindowNotificationHooks<'_> {
    fn show_system(&mut self, announcement: super::Announcement) {
        let text = describe(
            self.locale.read(self.app),
            &self.tab_title,
            &announcement.body,
            &self.custom_agents,
        );
        let services = Arc::clone(&self.services);
        let runtime = services.shared.runtime.clone();
        let plan = announcement.sound;
        let tab_id = announcement.tab_id;
        runtime.spawn(async move {
            let sound = system_sound(plan).await;
            let request = NotificationRequest {
                title: text.title,
                subtitle: text.subtitle,
                body: text.body,
                tab_id: Some(tab_id),
                sound,
            };
            if let Err(error) =
                notification::show(services.shared.platform.notifications.as_ref(), request).await
            {
                eprintln!("tterm-gpui: failed to show a system notification: {error}");
            }
        });
    }

    fn show_toast(&mut self, announcement: super::Announcement, variant: ToastVariant) {
        let text = describe(
            self.locale.read(self.app),
            &self.tab_title,
            &announcement.body,
            &self.custom_agents,
        );
        let show_tab = self
            .locale
            .read(self.app)
            .text(keys::notifications::SHOW_TAB)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate the toast action: {error}");
                keys::notifications::SHOW_TAB.as_str().to_string()
            });
        let root = self.root.clone();
        let tab_id = announcement.tab_id.clone();
        let action = ToastAction {
            label: show_tab.into(),
            on_click: Rc::new(move |window, cx| {
                let Some(root) = root.upgrade() else {
                    return;
                };
                root.update(cx, |prototype, cx| {
                    prototype.show_notified_tab(&tab_id, window, cx);
                });
            }),
        };
        let tab_id = announcement.tab_id;
        let title = text.toast_title();
        let body = text.body;
        self.toast_center.update(self.app, |center, cx| {
            center.push_for_tab(tab_id, variant, title, Some(body), Some(action), cx);
        });
    }

    fn dismiss_toast(&mut self, tab_id: &str) {
        let tab_id = tab_id.to_owned();
        self.toast_center
            .update(self.app, |center, cx| center.dismiss_for_tab(&tab_id, cx));
    }

    fn set_badge(&mut self, count: u32) {
        let services = Arc::clone(&self.services);
        let runtime = services.shared.runtime.clone();
        runtime.spawn(async move {
            let overlay = badge::render_badge_overlay(count);
            if let Err(error) = badge::set_unseen(
                services.shared.platform.main_window.as_ref(),
                services.shared.platform.badge.as_ref(),
                count,
                overlay,
            )
            .await
            {
                eprintln!("tterm-gpui: failed to update the notification badge: {error}");
            }
        });
    }

    fn flash_bell(&mut self, tab_id: String) {
        let root = self.root.clone();
        self.app
            .spawn(async move |cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(BELL_FLASH_MS))
                    .await;
                let _ = root.update(cx, |prototype, cx| {
                    prototype.clear_bell_flash(&tab_id);
                    cx.notify();
                });
            })
            .detach();
    }

    fn play_bell(&mut self) {
        let _ = tterm_platform::native::sound::play_bell_sound();
    }

    fn schedule_poll(&mut self, tab_id: String, at_ms: u64) {
        let root = self.root.clone();
        let delay = Duration::from_millis(at_ms.saturating_sub(now_ms()).max(1));
        self.app
            .spawn(async move |cx| {
                cx.background_executor().timer(delay).await;
                let _ = root.update(cx, |prototype, cx| {
                    prototype.poll_tab_notifications(&tab_id, cx);
                });
            })
            .detach();
    }

    fn request_repaint(&mut self) {
        // The controller also runs inside a window update, where updating the
        // window again would re-enter it. Deferring paints once the effect
        // that changed the strip is done.
        let root = self.root.clone();
        self.app.defer(move |cx| {
            let _ = root.update(cx, |_, cx| cx.notify());
        });
    }
}

/// Plays the picked tone or file, telling the OS whether to sound its own.
async fn system_sound(plan: NotificationSoundPlan) -> bool {
    match plan {
        NotificationSoundPlan::None => false,
        NotificationSoundPlan::System => true,
        NotificationSoundPlan::Builtin(name) => !play_builtin(name).await,
        NotificationSoundPlan::Custom => !play_custom().await,
    }
}

async fn play_builtin(name: String) -> bool {
    tterm_core::core::blocking::run_blocking(move || {
        Ok(tterm_platform::native::sound::play_builtin_sound(&name))
    })
    .await
    .unwrap_or(false)
}

async fn play_custom() -> bool {
    tterm_core::core::blocking::run_blocking(|| {
        let path = tterm_core::config::paths::get_config_path()?
            .join(tterm_core::notification::sound::SOUND_FILE);
        Ok(tterm_platform::native::sound::play_custom_sound_file(&path))
    })
    .await
    .unwrap_or(false)
}

/// Subscribes `binding`'s generation to the announcement controller.
///
/// The report subscription is non-destructive, so AgentResume keeps its own
/// receiver, and the input observer registers beside the password prompt's
/// rather than replacing it. Both tasks end with the session or the window.
pub(crate) fn attach_tab_notifications(binding: &Rc<TabBinding>, cx: &mut Context<Prototype>) {
    let Some(session) = binding.session() else {
        return;
    };
    let tab_id = binding.tab_id().to_string();
    let mut reports = session.reports().subscribe_attention();
    let report_tab = tab_id.clone();
    cx.spawn(async move |prototype, cx| {
        loop {
            let report = match reports.recv().await {
                Ok(report) => report,
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            };
            let updated = prototype.update(cx, |prototype, cx| {
                prototype.notify_session_report(&report_tab, report, cx);
            });
            if updated.is_err() {
                break;
            }
        }
    })
    .detach();

    // The observer reads the prompt state where it runs: input the parser saw
    // the shell run a command for belongs to that command, not to the prompt.
    let prompt_reports = session.reports();
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel::<(Vec<u8>, bool)>();
    let observer = Arc::new(move |bytes: &[u8]| {
        if !bytes.is_empty() {
            let in_program = prompt_reports.prompt_state() == ShellPromptState::Busy;
            let _ = sender.send((bytes.to_vec(), in_program));
        }
    });
    session.add_input_observer(observer);
    cx.spawn(async move |prototype, cx| {
        while let Some((bytes, in_program)) = receiver.recv().await {
            let updated = prototype.update(cx, |prototype, cx| {
                prototype.notify_input(&tab_id, &bytes, in_program, cx);
            });
            if updated.is_err() {
                break;
            }
        }
    })
    .detach();
}

/// The brief flash a visual bell draws inside a pane.
pub(crate) fn bell_flash_overlay(tab_id: usize, theme: Theme) -> impl IntoElement {
    div()
        .debug_selector(move || format!("workspace-pane-bell-flash-{tab_id}"))
        .absolute()
        .inset_0()
        .bg(hsla(theme.colors.foreground, 0.12))
}

impl Prototype {
    /// Builds the hooks one controller call applies its side effects through.
    fn notification_hooks<'a>(
        &self,
        tab_title: String,
        cx: &'a mut Context<Self>,
    ) -> WindowNotificationHooks<'a> {
        let custom_agents = self.factory.config.read(cx).config().custom_agents.clone();
        let root = cx.weak_entity();
        WindowNotificationHooks {
            app: cx,
            root,
            toast_center: self.ui.toast_center.clone(),
            services: self.factory.sessions.services(),
            locale: self.ui.locale.clone(),
            tab_title,
            custom_agents,
        }
    }

    /// Adopts the saved notification preferences and the toast limit.
    pub(crate) fn sync_notification_preferences(&mut self, cx: &mut Context<Self>) {
        let preferences =
            NotificationPreferences::from_config(self.factory.config.read(cx).config());
        let max_visible = preferences.toast_max_visible;
        self.notifications.set_preferences(preferences);
        self.ui
            .toast_center
            .update(cx, |center, cx| center.set_max_visible(max_visible, cx));
    }

    /// Reads whether the window is in front once, then follows activation.
    pub(crate) fn install_notification_window(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.notifications.has_activation() {
            return;
        }
        let focused = window.is_window_active();
        let subscription = cx.observe_window_activation(window, |prototype, window, cx| {
            let focused = window.is_window_active();
            prototype.apply_notification_window_focus(focused, cx);
        });
        self.notifications.set_activation(subscription);
        self.apply_notification_window_focus(focused, cx);
    }

    /// Applies the window's active state and answers the panes in sight.
    pub(crate) fn apply_notification_window_focus(
        &mut self,
        focused: bool,
        cx: &mut Context<Self>,
    ) {
        let visible = self.notification_visible_tab_ids();
        let mut hooks = self.notification_hooks(String::new(), cx);
        self.notifications
            .set_window_focused(focused, &visible, &mut hooks);
    }

    /// Sets the window's active state in a test, where the platform cannot
    /// emit the activation callback.
    #[cfg(test)]
    pub(super) fn set_notification_window_focused(
        &mut self,
        focused: bool,
        cx: &mut Context<Self>,
    ) {
        self.apply_notification_window_focus(focused, cx);
    }

    /// The session tab ids the window currently shows.
    fn notification_visible_tab_ids(&self) -> Vec<String> {
        self.visible_ids()
            .into_iter()
            .filter_map(|id| {
                self.tabs
                    .get(id)?
                    .binding
                    .as_ref()
                    .map(|binding| binding.tab_id().to_string())
            })
            .collect()
    }

    /// Whether a tab is in sight and whether it owns the keyboard.
    fn notification_tab_state(&self, tab_id: &str) -> (bool, bool) {
        let visible = self.notification_visible_tab_ids();
        let in_sight = visible.iter().any(|id| id == tab_id);
        let page_open = self.settings_is_open() || self.tunnel_page_is_open();
        let focused = !page_open
            && self
                .tabs
                .active()
                .binding
                .as_ref()
                .is_some_and(|binding| binding.tab_id() == tab_id);
        (in_sight, focused)
    }

    /// The label a notification about `tab_id` shows.
    fn notification_tab_title(&self, tab_id: &str, cx: &App) -> String {
        self.tab_index_for(tab_id)
            .and_then(|id| self.tabs.get(id))
            .map(|tab| tab.display_title(self.ui.locale.read(cx)))
            .unwrap_or_else(|| DEFAULT_TITLE.to_string())
    }

    /// Applies one report from a tab's session.
    pub(crate) fn notify_session_report(
        &mut self,
        tab_id: &str,
        report: SessionReport,
        cx: &mut Context<Self>,
    ) {
        // An operating-system report names the shell's own distribution
        // rather than announcing anything, so the window applies it to the
        // tab instead.
        if let SessionReport::OsReport(data) = &report {
            self.apply_session_os_report(tab_id, data, cx);
        }
        // The directory a shell reports and the command it runs name its tab,
        // so they are applied before the announcement reads the label.
        if self.apply_tab_title_report(tab_id, &report, cx) {
            cx.notify();
        }
        let (visible, focused) = self.notification_tab_state(tab_id);
        let title = self.notification_tab_title(tab_id, cx);
        let mut hooks = self.notification_hooks(title, cx);
        self.notifications
            .session_report(tab_id, report, now_ms(), visible, focused, &mut hooks);
    }

    /// Applies bytes the user typed or pasted into a tab.
    ///
    /// `in_program` says the shell is running a command, so the keys belong to
    /// that program rather than to the prompt.
    pub(crate) fn notify_input(
        &mut self,
        tab_id: &str,
        bytes: &[u8],
        in_program: bool,
        cx: &mut Context<Self>,
    ) {
        let (visible, focused) = self.notification_tab_state(tab_id);
        let title = self.notification_tab_title(tab_id, cx);
        let mut hooks = self.notification_hooks(title, cx);
        let input = TabInput {
            tab_id,
            bytes,
            in_program,
            now_ms: now_ms(),
            tab_visible: visible,
            tab_focused: focused,
        };
        self.notifications.input(input, &mut hooks);
    }

    /// Applies one bell a tab's session rang.
    pub(crate) fn record_bell(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        let (visible, focused) = self.notification_tab_state(tab_id);
        let title = self.notification_tab_title(tab_id, cx);
        let mut hooks = self.notification_hooks(title, cx);
        self.notifications
            .bell(tab_id, now_ms(), visible, focused, &mut hooks);
    }

    /// Fires a tab's waiting announcement once its deadline passed.
    pub(crate) fn poll_tab_notifications(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        let (visible, focused) = self.notification_tab_state(tab_id);
        let title = self.notification_tab_title(tab_id, cx);
        let mut hooks = self.notification_hooks(title, cx);
        self.notifications
            .poll(tab_id, now_ms(), visible, focused, &mut hooks);
    }

    /// Ends a tab's visual bell flash and repaints.
    pub(crate) fn clear_bell_flash(&mut self, tab_id: &str) {
        self.notifications.clear_bell_flash(tab_id);
    }

    /// Drops the notification state a closed tab owned.
    pub(crate) fn remove_tab_notifications(&mut self, tab_id: &str) {
        self.notifications.remove_tab(tab_id);
    }

    /// Answers what the panes in sight wanted attention for.
    pub(crate) fn clear_selected_tab_notifications(&mut self, cx: &mut Context<Self>) {
        let visible = self.notification_visible_tab_ids();
        let mut hooks = self.notification_hooks(String::new(), cx);
        for tab_id in &visible {
            self.notifications.clear_tab(tab_id, &mut hooks);
        }
    }

    /// Brings the tab a notification or toast names to the front and gives it
    /// the keyboard, then answers what it wanted attention for.
    pub(crate) fn show_notified_tab(
        &mut self,
        tab_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.tab_index_for(tab_id) else {
            return;
        };
        self.select_tab(id, window, cx);
        cx.notify();
    }
}
