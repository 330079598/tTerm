//! The saved SSH connection editor's jump-host chain.
//!
//! The chain edits one row per hop: its place in the chain, whether it is
//! typed in or borrowed from a saved connection, and — while it is typed in —
//! its address and sign-in method. Turning the chain off keeps the rows, so
//! turning it back on, or saving with it off, keeps what the user entered.
//!
//! The row state and its operations live in [`state`]; the cards and fields
//! live in [`view`]. Each row owns its input states so validation can focus
//! the exact hop field that failed, including a private key or certificate
//! path chosen through the native picker.

use std::path::PathBuf;

use gpui_kit::{App, ClickEvent, Context, PathPromptOptions, Window};
use tterm_core::i18n::keys;
use tterm_core::profiles::launch::SavedProfileSummary;

use super::super::SavedConnectionsUi;
use super::super::profile::AuthKind;
#[cfg(test)]
use super::super::profile::JumpHostErrorField;

pub(super) mod state;
mod view;

use self::state::{JumpHostPathField, JumpHostRowState};
use super::state::Editor;

/// The switch that turns the chain on and off.
pub(super) const JUMP_HOSTS_TOGGLE_ID: &str = "saved-connections-editor-jump-hosts";
/// The button that appends one hop.
pub(super) const JUMP_HOST_ADD_ID: &str = "saved-connections-editor-jump-host-add";
/// The button that asks to clear the whole chain.
pub(super) const JUMP_HOST_CLEAR_ID: &str = "saved-connections-editor-jump-clear";
/// The inline confirmation that clears the whole chain.
pub(super) const JUMP_HOST_CLEAR_PANEL_ID: &str =
    "saved-connections-editor-jump-clear-confirm-panel";
pub(super) const JUMP_HOST_CLEAR_CANCEL_ID: &str = "saved-connections-editor-jump-clear-cancel";
pub(super) const JUMP_HOST_CLEAR_CONFIRM_ID: &str = "saved-connections-editor-jump-clear-confirm";
/// The route summary above the hop cards.
pub(super) const JUMP_HOST_ROUTE_ID: &str = "saved-connections-editor-jump-route";

const ROW_PREFIX: &str = "saved-connections-editor-jump-host-";

/// The debug selector of one hop field, such as `...jump-host-0-host`.
pub(super) fn jump_host_field_id(index: usize, field: &str) -> String {
    format!("{ROW_PREFIX}{index}-{field}")
}

/// The debug selector of one source chip; an empty id is the manual chip.
pub(super) fn jump_host_source_id(index: usize, profile_id: &str) -> String {
    jump_host_field_id(index, &format!("source-{profile_id}"))
}

impl SavedConnectionsUi {
    /// Switching the chain on adds a blank first hop; switching it off keeps
    /// every row for the next time it is turned on or saved.
    pub(super) fn set_editor_jump_hosts_enabled(
        &mut self,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.loading || editor.load_failed || editor.saving {
            return;
        }
        editor
            .jump_hosts
            .set_enabled(enabled, &editor.placeholders, window, cx);
        editor.error = None;
        cx.notify();
    }

    /// Appends one blank hop to the chain.
    pub(super) fn add_editor_jump_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.loading || editor.load_failed || editor.saving {
            return;
        }
        editor.jump_hosts.add(&editor.placeholders, window, cx);
        editor.vault_keys.clear_jump_targets();
        editor.error = None;
        cx.notify();
    }

    /// Removes one hop from the chain.
    pub(super) fn remove_editor_jump_host(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.loading || editor.load_failed || editor.saving {
            return;
        }
        editor.jump_hosts.remove(index);
        editor.vault_keys.clear_jump_targets();
        editor.error = None;
        cx.notify();
    }

    /// Opens the inline confirmation that clears the whole chain.
    pub(super) fn ask_clear_jump_hosts(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.loading
            || editor.load_failed
            || editor.saving
            || editor.jump_hosts.rows.is_empty()
        {
            return;
        }
        editor.jump_hosts.clear_confirm = true;
        editor.error = None;
        cx.notify();
    }

    /// Leaves the chain as it was and closes the confirmation.
    pub(super) fn cancel_clear_jump_hosts(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if !editor.jump_hosts.clear_confirm || editor.saving {
            return;
        }
        editor.jump_hosts.clear_confirm = false;
        cx.notify();
    }

    /// Clears every hop after the confirmation, including the vault feedback
    /// that belongs to the rows being removed.
    pub(super) fn confirm_clear_jump_hosts(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.loading || editor.load_failed || editor.saving {
            return;
        }
        editor.jump_hosts.clear_hops();
        editor.vault_keys.clear_jump_targets();
        editor.error = None;
        cx.notify();
    }

    /// Moves one hop up or down the chain.
    pub(super) fn move_editor_jump_host(
        &mut self,
        index: usize,
        delta: isize,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.loading || editor.load_failed || editor.saving {
            return;
        }
        editor.jump_hosts.move_by(index, delta);
        editor.vault_keys.clear_jump_targets();
        editor.error = None;
        cx.notify();
    }

    /// Makes a hop log in as a saved connection, never the one being edited.
    pub(super) fn select_editor_jump_host_profile(
        &mut self,
        index: usize,
        profile_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editor_saving() {
            return;
        }
        let edited = self.editor.as_ref().and_then(|editor| editor.id.clone());
        let Some(profile) =
            jump_host_candidate(&self.profiles, edited.as_deref(), &profile_id).cloned()
        else {
            return;
        };
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        editor
            .jump_hosts
            .select_profile(index, &profile, window, cx);
        editor.error = None;
        cx.notify();
    }

    /// Makes a hop typed in by hand, keeping the address it showed.
    pub(super) fn select_editor_jump_host_manual(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.loading || editor.load_failed || editor.saving {
            return;
        }
        editor.jump_hosts.select_manual(index);
        editor.error = None;
        cx.notify();
    }

    /// Changes a hop's sign-in method.
    pub(super) fn set_editor_jump_host_auth(
        &mut self,
        index: usize,
        auth: AuthKind,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.loading || editor.load_failed || editor.saving {
            return;
        }
        editor.jump_hosts.set_auth(index, auth);
        editor.error = None;
        cx.notify();
    }

    /// Opens the native picker for a hop's key or certificate.
    pub(super) fn browse_editor_jump_host_path(
        &mut self,
        index: usize,
        field: JumpHostPathField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.open || self.editor_saving() {
            return;
        }
        let key = match field {
            JumpHostPathField::KeyPath => keys::CONNECTION_PRIVATE_KEY_PATH,
            JumpHostPathField::CertificatePath => keys::SSH_CERTIFICATE_PATH,
        };
        let title = self.text(cx, key);
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.loading || editor.load_failed || editor.jump_hosts.picking.is_some() {
            return;
        }
        editor.jump_hosts.picking = Some((index, field));
        let generation = self.editor_generation;
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(title.into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = paths
                .await
                .map_err(|_| "The native picker closed unexpectedly".to_string())
                .and_then(|result| result.map_err(|error| error.to_string()))
                .map(|paths| {
                    paths.and_then(|mut paths| (!paths.is_empty()).then(|| paths.remove(0)))
                });
            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| {
                    this.finish_editor_jump_host_browse(
                        generation, index, field, result, window, cx,
                    );
                });
            });
        })
        .detach();
    }

    fn finish_editor_jump_host_browse(
        &mut self,
        generation: u64,
        index: usize,
        field: JumpHostPathField,
        result: Result<Option<PathBuf>, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.open || generation != self.editor_generation {
            return;
        }
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        editor.jump_hosts.picking = None;
        match result {
            Ok(Some(path)) => {
                editor.jump_hosts.set_path(
                    index,
                    field,
                    path.to_string_lossy().to_string(),
                    window,
                    cx,
                );
                editor.error = None;
            }
            Ok(None) => {}
            Err(message) => editor.error = Some(message),
        }
        cx.notify();
    }
}

/// `user@host:port`, leaving the default port off, for the route preview.
fn route_endpoint(username: &str, host: &str, port: &str) -> String {
    let username = username.trim();
    let username = if username.is_empty() {
        "user"
    } else {
        username
    };
    let host = host.trim();
    let host = if host.is_empty() { "..." } else { host };
    let port = port.trim();
    if port.is_empty() || port == "22" {
        format!("{username}@{host}")
    } else {
        format!("{username}@{host}:{port}")
    }
}

/// A saved profile's endpoint without the port every SSH server already uses.
fn without_default_port(endpoint: String) -> String {
    match endpoint.strip_suffix(":22") {
        Some(endpoint) => endpoint.to_string(),
        None => endpoint,
    }
}

/// The whole route the preview shows: every hop, then the target.
fn jump_host_route(picker: &SavedConnectionsUi, editor: &Editor, cx: &App) -> String {
    let hop = |row: &JumpHostRowState| {
        route_endpoint(
            &row.username.read(cx).value(),
            &row.host.read(cx).value(),
            &row.port.read(cx).value(),
        )
    };
    let mut parts: Vec<String> = editor
        .jump_hosts
        .rows
        .iter()
        .map(|row| {
            if row.draft.profile_id.is_empty() {
                return hop(row);
            }
            jump_host_candidate(
                &picker.profiles,
                editor.id.as_deref(),
                &row.draft.profile_id,
            )
            .map(|profile| without_default_port(profile.endpoint()))
            .unwrap_or_else(|| hop(row))
        })
        .collect();
    parts.push(route_endpoint(
        &editor.username.read(cx).value(),
        &editor.host.read(cx).value(),
        &editor.port.read(cx).value(),
    ));
    parts.join(" → ")
}

/// The saved connections a hop may log in as, excluding the connection being
/// edited: it cannot be a jump host on its own way. Only SSH connections can
/// be jump hosts; a serial profile has no host to log in to.
fn jump_host_candidates<'a>(
    profiles: &'a [SavedProfileSummary],
    edited_id: Option<&str>,
) -> Vec<&'a SavedProfileSummary> {
    profiles
        .iter()
        .filter(|profile| profile.connection_type == "ssh")
        .filter(|profile| Some(profile.id.as_str()) != edited_id)
        .collect()
}

/// One candidate by id, from the same filtered list the chips show.
fn jump_host_candidate<'a>(
    profiles: &'a [SavedProfileSummary],
    edited_id: Option<&str>,
    id: &str,
) -> Option<&'a SavedProfileSummary> {
    jump_host_candidates(profiles, edited_id)
        .into_iter()
        .find(|profile| profile.id == id)
}

/// Routes a switch's callback back to the picker that owns the editor.
fn jump_toggle<F>(
    cx: &Context<SavedConnectionsUi>,
    change: F,
) -> impl Fn(bool, &ClickEvent, &mut Window, &mut App) + 'static
where
    F: Fn(&mut SavedConnectionsUi, bool, &mut Window, &mut Context<SavedConnectionsUi>) + 'static,
{
    let entity = cx.entity().downgrade();
    move |next, _, window, app| {
        let _ = entity.update(app, |this, cx| change(this, next, window, cx));
    }
}

#[cfg(test)]
impl SavedConnectionsUi {
    /// The route the open chain and its target describe.
    pub(super) fn jump_host_route_for_test(&self, cx: &App) -> Option<String> {
        let editor = self.editor.as_ref()?;
        Some(jump_host_route(self, editor, cx))
    }

    /// How many hops the open editor's chain holds.
    pub(super) fn jump_host_count_for_test(&self) -> usize {
        self.editor
            .as_ref()
            .map(|editor| editor.jump_hosts.rows.len())
            .unwrap_or(0)
    }

    /// Moves the keyboard to a hop field, as a test typing into it would.
    pub(super) fn focus_jump_host_field_for_test(
        &mut self,
        index: usize,
        field: JumpHostErrorField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(editor) = self.editor.as_ref() {
            editor.jump_hosts.focus(index, field, window, cx);
        }
    }

    /// Moves the keyboard to a hop's password field, which no validation
    /// error names.
    #[cfg(test)]
    pub(super) fn focus_jump_host_password_for_test(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self
            .editor
            .as_ref()
            .and_then(|editor| editor.jump_hosts.rows.get(index))
        else {
            return;
        };
        row.password.update(cx, |state, cx| state.focus(window, cx));
    }

    /// What one hop's password field says while it is empty.
    #[cfg(test)]
    pub(super) fn jump_host_password_placeholder_for_test(
        &self,
        index: usize,
        cx: &App,
    ) -> Option<String> {
        let row = self.editor.as_ref()?.jump_hosts.rows.get(index)?;
        Some(
            row.password
                .read(cx)
                .presentation()
                .placeholder()
                .to_string(),
        )
    }

    /// Whether the keyboard is in one exact hop field.
    pub(super) fn jump_host_field_focused_for_test(
        &self,
        index: usize,
        field: JumpHostErrorField,
        window: &Window,
        cx: &App,
    ) -> bool {
        let Some(editor) = self.editor.as_ref() else {
            return false;
        };
        let Some(row) = editor.jump_hosts.rows.get(index) else {
            return false;
        };
        row.input(field)
            .read(cx)
            .presentation()
            .focus_handle()
            .is_focused(window)
    }
}
