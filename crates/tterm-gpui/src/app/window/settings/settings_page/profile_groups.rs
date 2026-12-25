//! Lifecycle hooks for the optional profile groups page.

use gpui_kit::{AnyElement, App, Context, Entity, Window};
use tterm_ui::tokens::theme::Theme;

use crate::settings::profile_groups::{ProfileGroupsEvent, ProfileGroupsSetting};

use super::{SettingsPage, SettingsPageEvent};

impl SettingsPage {
    /// The groups page entity, so the window can subscribe to its events.
    pub(crate) fn profile_groups_entity(&self) -> Option<Entity<ProfileGroupsSetting>> {
        self.profile_groups.clone()
    }

    pub(super) fn open_profile_groups(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(setting) = &self.profile_groups {
            setting.update(cx, |setting, cx| setting.open_page(window, cx));
        }
    }

    pub(super) fn profile_groups_can_close(&self, cx: &App) -> bool {
        self.profile_groups
            .as_ref()
            .is_none_or(|setting| setting.read(cx).can_close())
    }

    pub(super) fn close_profile_groups(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.profile_groups
            .as_ref()
            .is_none_or(|setting| setting.update(cx, |setting, cx| setting.close_page(window, cx)))
    }

    pub(super) fn set_profile_groups_theme(&self, theme: Theme, cx: &mut Context<Self>) {
        if let Some(setting) = self.profile_groups_entity() {
            setting.update(cx, |setting, cx| setting.set_theme(theme, cx));
        }
    }

    /// Subscribes the page to the requests its groups editor raises, so the
    /// window has one place to answer them.
    pub(super) fn ensure_profile_groups_events(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self._profile_groups_events.is_some() {
            return;
        }
        let Some(profile_groups) = self.profile_groups.clone() else {
            return;
        };
        self._profile_groups_events = Some(cx.subscribe_in(
            &profile_groups,
            window,
            |_page, _, event: &ProfileGroupsEvent, _window, cx| {
                cx.emit(match event {
                    ProfileGroupsEvent::ConnectProfile(id) => {
                        SettingsPageEvent::ConnectProfile(id.clone())
                    }
                    ProfileGroupsEvent::EditProfile(id) => {
                        SettingsPageEvent::EditProfile(id.clone())
                    }
                    ProfileGroupsEvent::ProfilesDeleted(ids) => {
                        SettingsPageEvent::ProfilesDeleted(ids.clone())
                    }
                    ProfileGroupsEvent::Toast {
                        message,
                        destructive,
                    } => SettingsPageEvent::Toast {
                        message: message.clone(),
                        description: None,
                        destructive: *destructive,
                    },
                });
            },
        ));
    }

    /// Offers Escape to a profile groups dialog or inline draft. Returns
    /// whether it was consumed.
    pub(crate) fn dismiss_profile_groups_dialog(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.active_tab != super::SettingsTab::ProfileGroups {
            return false;
        }
        let Some(setting) = &self.profile_groups else {
            return false;
        };
        if !setting.read(cx).dialog_open() {
            return false;
        }
        setting.update(cx, |setting, cx| {
            setting.dismiss_dialog(window, cx);
        });
        true
    }
}

/// The profile groups modal, mounted above the page only while its tab is
/// showing, so Escape and tab switches never leave it over another page.
pub(super) fn profile_groups_dialog(
    page: &mut SettingsPage,
    _window: &Window,
    cx: &mut Context<SettingsPage>,
) -> Option<AnyElement> {
    if page.active_tab != super::SettingsTab::ProfileGroups {
        return None;
    }
    let setting = page.profile_groups.as_ref()?;
    setting.update(cx, |setting, cx| setting.dialog(cx))
}
