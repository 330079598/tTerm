//! Loading a saved connection as a copy that saving can only create anew.
//!
//! The copy keeps the source's address, group and options but none of its
//! stored secrets, and it has no id, so saving can never overwrite the source.
//! The dialog title, the copy's name and those cleared fields live here.

use gpui_kit::{Context, Window};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;

use super::super::SavedConnectionsUi;
use super::super::profile::ProfileDraft;

impl SavedConnectionsUi {
    /// Loads one saved id into a copy that saving can only create anew.
    pub(in crate::app::window::connections::saved_connections) fn open_duplicate_editor_for(
        &mut self,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.profiles.iter().any(|profile| profile.id == id) {
            return;
        }
        self.start_editor(Some(id), true, window, cx);
    }

    /// Applies a loaded source profile as the copy the form now edits.
    pub(super) fn apply_duplicate_draft(
        &mut self,
        draft: ProfileDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let original = draft.name.clone();
        let name = self.text_with(
            cx,
            keys::connection::PROFILES_COPY_NAME,
            &[("name", ArgumentValue::Text(&original))],
        );
        let mut draft = duplicate_draft(draft);
        draft.name = name;
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        editor.id = None;
        editor.apply_draft(draft, window, cx);
        // The copy keeps the source's group; the field did not hold it before,
        // so saving must write it as changed.
        editor.loaded_group_path.clear();
    }
}

/// A loaded profile prepared to be saved as a fresh copy.
fn duplicate_draft(mut draft: ProfileDraft) -> ProfileDraft {
    draft.id = None;
    draft.saved_password_available = false;
    draft.saved_sudo_password_available = false;
    draft.ignore_saved_password = false;
    draft.clear_sudo_password = false;
    for hop in &mut draft.jump_hosts {
        hop.saved_password_available = false;
    }
    draft.group_changed = !draft.group_path.trim().is_empty();
    draft
}
