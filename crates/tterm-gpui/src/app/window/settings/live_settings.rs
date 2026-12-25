//! Live propagation of saved keymap, highlight and Connection edits.
//!
//! Each setting is saved one edit at a time, so the window follows the
//! accepted event instead of reopening a page: the keymap router rebuilds its
//! chord index and every open terminal view recompiles its highlight rules in
//! place, keeping its session, scrollback and draft. The recorder's state is
//! mirrored into the router so a chord being recorded reaches no action.
//!
//! The Connection page's password feedback and sudo prompt patterns reach the
//! open password-prompt controllers the same way, so a tab never has to
//! restart its session to pick up the edit. The predicted echo's mode and
//! threshold reach the open predictors with no restart either.

use gpui_kit::{App, Context, Subscription};
use tterm_core::config::keyword_highlight::KeywordHighlightConfig as ConfigHighlightConfig;
use tterm_core::config::keyword_highlight_file::to_runtime_highlight_config;
use tterm_core::keyword_highlight::resolve_highlight_set;
use tterm_core::workspace::tab::Tab;
use tterm_terminal::predictive_echo::PredictiveEchoMode;
use tterm_terminal::sudo_prompt::compile_prompt_patterns;
use tterm_terminal_view::view::highlight::KeywordHighlightPolicy;

use crate::app::window::Prototype;
use crate::config_state::connection::ConnectionSettingsChanged;
use crate::config_state::custom_agents::CustomAgentsChanged;
use crate::config_state::keymap::KeymapChanged;
use crate::config_state::keyword_highlight::KeywordHighlightChanged;
use crate::config_state::notifications::NotificationSettingsChanged;
use crate::config_state::updates::UpdatesChanged;

/// The highlight rules one tab draws with.
///
/// A tab that names its own set keeps it; a tab that follows the default, or
/// names a set the configuration no longer holds, resolves to the default.
/// `off` and a disabled configuration both resolve to no set at all.
pub(in crate::app::window) fn resolve_tab_highlight_policy(
    config: &ConfigHighlightConfig,
    choice: Option<&str>,
) -> KeywordHighlightPolicy {
    let runtime = to_runtime_highlight_config(config);
    KeywordHighlightPolicy {
        set: resolve_highlight_set(&runtime, choice),
        alternate_screen: config.alternate_screen,
    }
}

/// The highlight set a saved tab names, or `None` when it follows the default.
///
/// The set is a connection field, so a tab without a connection — a local
/// shell — always follows the default.
pub(in crate::app::window) fn tab_highlight_choice(tab: &Tab) -> Option<&str> {
    tab.connection
        .as_ref()
        .and_then(|connection| connection.highlight_set.as_deref())
}

impl Prototype {
    /// Subscribes the window to accepted keymap, highlight and Connection edits.
    ///
    /// The window owns the subscriptions, so they stop with it instead of
    /// keeping a closed window's entities alive.
    pub(in crate::app::window) fn subscribe_live_settings(
        &mut self,
        cx: &mut Context<Self>,
    ) -> [Subscription; 6] {
        self.sync_notification_preferences(cx);
        self.sync_update_preferences(cx);
        let notifications = cx.subscribe(
            &self.factory.config,
            |prototype, _, _: &NotificationSettingsChanged, cx| {
                prototype.sync_notification_preferences(cx);
                cx.notify();
            },
        );
        let custom_agents = cx.subscribe(
            &self.factory.config,
            |prototype, _, _: &CustomAgentsChanged, cx| {
                prototype.sync_notification_preferences(cx);
                cx.notify();
            },
        );
        let keymap = cx.subscribe(
            &self.factory.config,
            |prototype, _, event: &KeymapChanged, cx| {
                prototype.factory.keymap.set_config(&event.keymap);
                // The broadcast trigger's tooltip names the chord that opens
                // it, so an accepted edit reaches the bar too.
                prototype.refresh_broadcast_shortcut(cx);
            },
        );
        let highlight = cx.subscribe(
            &self.factory.config,
            |prototype, _, event: &KeywordHighlightChanged, cx| {
                for (_, tab) in prototype.tabs.ordered() {
                    let policy = resolve_tab_highlight_policy(
                        &event.highlight,
                        tab_highlight_choice(&tab.saved),
                    );
                    tab.view
                        .update(cx, |view, cx| view.set_keyword_highlight(policy, cx));
                }
            },
        );
        let connection = cx.subscribe(
            &self.factory.config,
            |prototype, _, _: &ConnectionSettingsChanged, cx| {
                let (password_feedback, patterns, predictive_echo, threshold_ms) = {
                    let config = prototype.factory.config.read(cx).config();
                    (
                        config.password_feedback,
                        compile_prompt_patterns(&config.sudo_prompt_patterns),
                        PredictiveEchoMode::from_config(&config.predictive_echo),
                        f64::from(config.predictive_echo_threshold_ms),
                    )
                };
                let ids: Vec<usize> = prototype.tabs.ordered().map(|(id, _)| id).collect();
                for id in ids {
                    if let Some(tab) = prototype.tabs.get_mut(id) {
                        tab.password_prompt
                            .set_connection_settings(password_feedback, patterns.clone());
                    }
                }
                // The predictor keeps its measurements, so an accepted mode or
                // threshold shows or hides the guesses already waiting instead
                // of waiting for the next keystroke and a new session.
                prototype.sync_predictive_echo_config(predictive_echo, threshold_ms, cx);
                // The monitor bar reads the refresh interval and its metrics
                // straight from the configuration, so an accepted edit must
                // reach every open tab without a restart.
                prototype.sync_server_monitor_config(cx);
                cx.notify();
            },
        );
        let updates = cx.subscribe(
            &self.factory.config,
            |prototype, _, event: &UpdatesChanged, cx| {
                prototype.ui.update_manager.update(cx, |manager, cx| {
                    manager.on_updates_config_changed(event, cx)
                });
            },
        );
        [
            keymap,
            highlight,
            connection,
            notifications,
            updates,
            custom_agents,
        ]
    }

    /// Pushes the saved update preferences into the window's updater.
    ///
    /// It runs before the first background check is armed, so the timer, the
    /// channel and the automatic download switch match the saved settings
    /// from the first frame on.
    fn sync_update_preferences(&self, cx: &mut Context<Self>) {
        let config = self.factory.config.read(cx).config().clone();
        self.ui
            .update_manager
            .update(cx, |manager, cx| manager.adopt_config(&config, cx));
    }

    /// Pauses the keymap router while Settings is recording a shortcut, so the
    /// chord under the recorder reaches no action.
    pub(in crate::app::window) fn sync_keymap_suppression(&self, cx: &App) {
        let recording =
            self.settings_open && self.ui.settings_page.read(cx).is_recording_keymap(cx);
        self.factory.keymap.set_suppressed(recording);
    }
}
