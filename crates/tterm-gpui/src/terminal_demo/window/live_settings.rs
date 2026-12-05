//! Live propagation of saved keymap and keyword-highlight edits.
//!
//! Both settings are saved one edit at a time, so the window follows the
//! accepted event instead of reopening a page: the keymap router rebuilds its
//! chord index and every open terminal view recompiles its highlight rules in
//! place, keeping its session, scrollback and draft. The recorder's state is
//! mirrored into the router so a chord being recorded reaches no action.

use gpui_kit::{App, Context, Subscription};
use tterm_core::config::keyword_highlight::KeywordHighlightConfig as ConfigHighlightConfig;
use tterm_core::config::keyword_highlight_file::to_runtime_highlight_config;
use tterm_core::keyword_highlight::resolve_highlight_set;
use tterm_core::workspace::tab::Tab;
use tterm_terminal_view::view::highlight::KeywordHighlightPolicy;

use super::Prototype;
use crate::config_state::keymap::KeymapChanged;
use crate::config_state::keyword_highlight::KeywordHighlightChanged;

/// The highlight rules one tab draws with.
///
/// A tab that names its own set keeps it; a tab that follows the default, or
/// names a set the configuration no longer holds, resolves to the default.
/// `off` and a disabled configuration both resolve to no set at all.
pub(super) fn resolve_tab_highlight_policy(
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
pub(super) fn tab_highlight_choice(tab: &Tab) -> Option<&str> {
    tab.connection
        .as_ref()
        .and_then(|connection| connection.highlight_set.as_deref())
}

impl Prototype {
    /// Subscribes the window to accepted keymap and highlight edits.
    ///
    /// The window owns the subscriptions, so they stop with it instead of
    /// keeping a closed window's entities alive.
    pub(super) fn subscribe_live_settings(&self, cx: &mut Context<Self>) -> [Subscription; 2] {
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
        [keymap, highlight]
    }

    /// Pauses the keymap router while Settings is recording a shortcut, so the
    /// chord under the recorder reaches no action.
    pub(super) fn sync_keymap_suppression(&self, cx: &App) {
        let recording =
            self.settings_open && self.ui.settings_page.read(cx).is_recording_keymap(cx);
        self.factory.keymap.set_suppressed(recording);
    }
}
