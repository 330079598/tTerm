//! Keep a profile edit separate from the transport of each running session.
use crate::app::command::LaunchSource;
use crate::app::window::Prototype;
use gpui_kit::{Context, PromptButton, PromptLevel, Window};
use tterm_core::connections::profile_connections::apply_profile_to_tab;
use tterm_core::i18n::{keys, translate::TranslationRequest};
use tterm_core::profiles::{launch::launch_from_saved_connection_profile, types::SavedProfile};
use tterm_core::workspace::tab::Tab;

impl Prototype {
    pub(in crate::app::window) fn open_tab_editor(
        &mut self,
        id: usize,
        record: &Tab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_saved_connections(window, cx);
        self.ui.saved_connections.update(cx, |picker, cx| {
            picker.open_tab_form(id, record, window, cx)
        });
    }

    pub(super) fn apply_saved_profile(
        &mut self,
        profile: &SavedProfile,
        source: Option<usize>,
        reconnect: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Ok(mut launch) = launch_from_saved_connection_profile(profile) else {
            return;
        };
        self.resolve_profile_shell(&mut launch, cx);
        let ids: Vec<_> = self
            .tabs
            .ordered()
            .filter_map(|(id, tab)| {
                let linked = tab
                    .saved
                    .connection
                    .as_ref()
                    .and_then(|connection| connection.profile_id.as_deref());
                ((linked == Some(&profile.id)
                    || (source == Some(id) && linked.is_none_or(str::is_empty)))
                    && tab.saved.tab_type == launch.saved_tab.tab_type)
                    .then_some(id)
            })
            .collect();
        if ids.is_empty() {
            return;
        }
        let mut others = Vec::new();
        for id in ids {
            let Some(tab) = self.tabs.get_mut(id) else {
                continue;
            };
            let previous = tab.saved.clone();
            if tab.saved.connection.is_none() {
                tab.saved
                    .set_connection(launch.saved_tab.connection.clone());
            }
            tab.saved = apply_profile_to_tab(&tab.saved, profile);
            if source == Some(id) && !tab.custom_title {
                tab.saved.set_title(profile.name.clone());
            }
            tab.saved.set_saved_field("quickConnect", None);
            tab.saved.set_saved_field("quickConnectAuth", None);
            if let Some((_, deferred)) = self
                .ui
                .startup_unlock
                .deferred_ssh
                .iter_mut()
                .find(|(slot, _)| *slot == id)
            {
                deferred.update_profile(
                    tab.saved.clone(),
                    LaunchSource::SavedProfile(Box::new(launch.clone())),
                );
                continue;
            }
            if let Some(binding) = &tab.binding {
                binding.set_saved_profile_id(Some(profile.id.clone()));
            }
            tab.pending_connection = Some(Box::new(launch.connection.clone()));
            if source == Some(id) {
                if reconnect {
                    self.reconnect_tab(id, Some(window), cx);
                }
            } else if previous.saved_field("connection") != tab.saved.saved_field("connection")
                && tab.binding.is_some()
            {
                others.push(id);
            }
        }
        self.mark_workspace_dirty(cx);
        cx.notify();
        if !others.is_empty() {
            self.offer_reconnect(others, profile.id.clone(), window, cx);
        }
    }

    fn offer_reconnect(
        &mut self,
        ids: Vec<usize>,
        profile_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let locale = self.ui.locale.read(cx);
        let text = |key| locale.text(key).unwrap_or_else(|_| key.as_str().to_owned());
        let title = locale
            .translate(
                TranslationRequest::new(keys::window::RECONNECT_TITLE).count(ids.len() as f64),
            )
            .unwrap_or_default();
        let detail = text(keys::window::RECONNECT_DETAIL);
        let answers = [
            PromptButton::cancel(text(keys::COMMON_CANCEL)),
            PromptButton::new(text(keys::window::RECONNECT_ACTION)),
        ];
        let answer = window.prompt(PromptLevel::Warning, &title, Some(&detail), &answers, cx);
        cx.spawn_in(window, async move |this, cx| {
            if matches!(answer.await, Ok(1)) {
                let _ = cx.update(|window, app| {
                    let _ = this.update(app, |workspace, cx| {
                        for id in ids {
                            if workspace.tabs.get(id).is_some_and(|tab| {
                                tab.pending_connection.is_some()
                                    && tab
                                        .saved
                                        .connection
                                        .as_ref()
                                        .and_then(|c| c.profile_id.as_ref())
                                        == Some(&profile_id)
                            }) {
                                workspace.reconnect_tab(id, Some(window), cx);
                            }
                        }
                    });
                });
            }
        })
        .detach();
    }
}
