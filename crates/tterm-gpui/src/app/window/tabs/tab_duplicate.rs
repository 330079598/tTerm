//! Duplicating a session tab into a fresh card of the bar.
//!
//! The copy is a session of its own: a new local shell in the source's
//! directory, or a new SSH connection. A tab the user named keeps its name
//! and numbers the copy (`web-2`); a tab that follows its shell keeps
//! following it.

use gpui_kit::{App, Context, Window};
use tterm_core::config::AppConfig;
use tterm_core::workspace::tab::{Tab, TabType, is_page_tab};
use tterm_core::workspace::tabs_state::get_duplicate_tab_title;

use crate::app::window::tabs::tab_reopen::session_launch;
use crate::app::window::{Prototype, TabLaunch};

/// The title fields a duplicate starts with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app::window) struct DuplicateTitle {
    /// The title the copy shows.
    pub(in crate::app::window) title: String,
    /// Whether the copy follows its own shell.
    pub(in crate::app::window) auto_title: Option<bool>,
    /// The base name the copy numbers itself from.
    pub(in crate::app::window) duplicate_base_title: Option<String>,
    /// Whether the copy keeps a name the user gave.
    pub(in crate::app::window) custom: bool,
}

/// The title fields a copy of `source` carries.
///
/// A tab that follows its shell keeps the same title and resumes following;
/// a named tab takes the first free `base-N`.
pub(in crate::app::window) fn duplicate_title(
    source: &Tab,
    custom: bool,
    existing: &[String],
) -> DuplicateTitle {
    if !custom {
        return DuplicateTitle {
            title: source.title.clone(),
            auto_title: source.auto_title,
            duplicate_base_title: None,
            custom: false,
        };
    }
    let base = source
        .duplicate_base_title
        .clone()
        .unwrap_or_else(|| source.title.clone());
    DuplicateTitle {
        title: get_duplicate_tab_title(&base, existing),
        auto_title: None,
        duplicate_base_title: Some(base),
        custom: true,
    }
}

/// Whether a copy can start a session from `tab`.
pub(in crate::app::window) fn can_duplicate(tab: &Tab) -> bool {
    !is_page_tab(tab) && tab.tab_type != TabType::RemoteFileEditor
}

/// The launch and title fields a copy of a tab starts with.
pub(in crate::app::window) struct DuplicateSession {
    pub(in crate::app::window) launch: TabLaunch,
    pub(in crate::app::window) title: DuplicateTitle,
}

impl Prototype {
    /// Builds the launch and title fields for a copy of `tab`.
    ///
    /// Returns `None` for a page or editor tab, which has no session to copy,
    /// and when the bar has no room for another card.
    pub(in crate::app::window) fn duplicate_session(
        &mut self,
        tab: usize,
        cx: &App,
    ) -> Option<DuplicateSession> {
        let source = self.tabs.get(tab)?;
        if !can_duplicate(source.saved()) {
            return None;
        }
        let custom = source.has_custom_title();
        let existing = self
            .tabs
            .ordered()
            .map(|(_, entry)| entry.saved().title.clone())
            .collect::<Vec<_>>();
        let title = duplicate_title(source.saved(), custom, &existing);
        let mut saved = source.saved().clone();
        // The copy starts a session of its own: it is not the active tab yet
        // and it never resumes the agent session the original ran.
        saved.set_is_active(false);
        if let Some(connection) = saved.connection.clone() {
            let mut connection = connection;
            connection.set_agent_resume(None);
            saved.set_connection(Some(connection));
        }
        // A bar with no room for another card must keep `next_saved_tab` where
        // it is, so the check comes before any id is taken.
        self.tabs.next_id()?;
        // The copy is a tab of its own in the saved workspace as well, so it
        // takes an id no other tab owns; a save that wrote the source's id
        // twice would leave the next restore unable to tell the two apart.
        let saved_id = self.next_saved_id();
        saved.set_id(saved_id);
        let launch = duplicate_launch(self, saved, cx);
        Some(DuplicateSession { launch, title })
    }

    /// Copies the title fields a duplicate chose onto its new tab.
    pub(in crate::app::window) fn apply_duplicate_title(
        &mut self,
        id: usize,
        title: DuplicateTitle,
    ) {
        if let Some(entry) = self.tabs.get_mut(id) {
            entry.saved.set_title(title.title);
            entry.saved.set_auto_title(title.auto_title);
            entry
                .saved
                .set_duplicate_base_title(title.duplicate_base_title);
            entry.custom_title = title.custom;
        }
    }

    /// Opens a copy of `tab` as a new card at the end of the bar.
    ///
    /// Returns the new pane's key, or `None` for a page or editor tab, which
    /// has no session to copy.
    pub(in crate::app::window) fn duplicate_tab(
        &mut self,
        tab: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        let DuplicateSession { launch, title } = self.duplicate_session(tab, cx)?;
        let previous = self.visible_ids();
        self.tabs
            .push(|id| self.factory.open_launch(id, launch, &self.ui.locale, cx));
        let new_id = self.tabs.active_id();
        self.apply_duplicate_title(new_id, title);
        self.refresh_local_titles(cx);
        self.splits.open(new_id);
        self.refresh_panes(previous, window, cx);
        self.mark_workspace_dirty(cx);
        Some(new_id)
    }
}

/// The launch that opens a copy of `saved`.
fn duplicate_launch(prototype: &Prototype, saved: Tab, cx: &App) -> TabLaunch {
    let config: &AppConfig = prototype.factory.config.read(cx).config();
    // A copy is a fresh session, not a restored one: a local copy starts the
    // shell again instead of printing the placeholder a restore shows.
    session_launch(saved, false, config)
}
