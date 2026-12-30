//! The saved SSH connection editor's per-host MCP access field.
//!
//! The grant is local policy and lives only in `mcp-grants.json`, never in the
//! saved profile, so it does not travel with sync or backups. Opening an SSH
//! editor reads the local MCP settings, grants and groups off the UI thread;
//! saving the host writes the field only after the profile itself was stored
//! and the local read succeeded. A serial editor neither shows nor touches MCP
//! access.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, FontWeight, Role, Stateful, Window, div, px};
use tterm_core::config::mcp_file::{
    McpGrants, McpSettings, load_mcp_grants_in, load_mcp_settings_in, save_mcp_grants_in,
};
use tterm_core::core::blocking::run_blocking;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey};
use tterm_core::mcp::grants::resolve_group_grant;
use tterm_core::mcp::policy::effective_level;
use tterm_core::mcp::{ClientNarrowing, HostGrant, McpAccessLevel};
use tterm_core::profiles::groups::{group_paths, list_groups};
use tterm_core::profiles::types::ProfileGroup;
use tterm_core::services::AppServices;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::tokens::gpui::hsla;

use super::super::SavedConnectionsUi;
use super::super::profile::ProfileKind;
use super::state::Editor;
use super::view::{field_hint, section_label, toggle_row};

#[path = "mcp_access_sudo.rs"]
mod mcp_access_sudo;

/// The MCP access block in the SSH host editor.
pub(super) const EDITOR_MCP_SECTION_ID: &str = "saved-connections-editor-mcp";
/// The access-level chip row inside the MCP block.
pub(super) const EDITOR_MCP_ACCESS_ID: &str = "saved-connections-editor-mcp-access";
/// The prefix of one access-level chip selector.
const EDITOR_MCP_OPTION_PREFIX: &str = "saved-connections-editor-mcp-access-";
/// The protected switch inside the MCP block.
pub(super) const EDITOR_MCP_PROTECTED_ID: &str = "saved-connections-editor-mcp-protected";
/// The inline error shown when local MCP files cannot be read.
pub(super) const EDITOR_MCP_LOAD_ERROR_ID: &str = "saved-connections-editor-mcp-load-error";
/// The line naming the effective level after every cap is applied.
pub(super) const EDITOR_MCP_EFFECTIVE_ID: &str = "saved-connections-editor-mcp-effective";
/// The note explaining a global-ceiling cap.
pub(super) const EDITOR_MCP_CEILING_NOTE_ID: &str = "saved-connections-editor-mcp-ceiling-note";
/// The note explaining an ancestor group's production guard.
pub(super) const EDITOR_MCP_PROTECTED_NOTE_ID: &str = "saved-connections-editor-mcp-protected-note";
/// The sudo-autofill note beside that switch in the auth column.
pub(super) const EDITOR_SUDO_AUTOFILL_NOTE_ID: &str = "saved-connections-editor-sudo-autofill-note";
/// The per-host MCP sudo switch inside the MCP block.
pub(crate) const EDITOR_MCP_SUDO_SWITCH_ID: &str = "saved-connections-editor-mcp-sudo";
/// The inline confirmation button for enabling MCP sudo on this host.
pub(crate) const EDITOR_MCP_SUDO_CONFIRM_ID: &str = "saved-connections-editor-mcp-sudo-confirm";
/// The inline cancel button that leaves MCP sudo off.
pub(crate) const EDITOR_MCP_SUDO_CANCEL_ID: &str = "saved-connections-editor-mcp-sudo-cancel";

/// Every access level in permission order.
const ACCESS_LEVELS: [McpAccessLevel; 5] = [
    McpAccessLevel::Hidden,
    McpAccessLevel::ReadOnly,
    McpAccessLevel::Confirm,
    McpAccessLevel::Trusted,
    McpAccessLevel::FullyTrusted,
];

/// The selector of one access-level chip; `None` is the inherit option.
pub(super) fn mcp_access_option_id(level: Option<McpAccessLevel>) -> String {
    match level {
        Some(level) => format!("{EDITOR_MCP_OPTION_PREFIX}{}", level.as_str()),
        None => format!("{EDITOR_MCP_OPTION_PREFIX}inherit"),
    }
}

/// The local MCP files and group tree one editor read.
struct EditorMcpAccessData {
    settings: McpSettings,
    grants: McpGrants,
    groups: Vec<ProfileGroup>,
}

/// The access state one open SSH editor holds.
#[derive(Default)]
pub(crate) struct McpAccessEditorState {
    /// `None` inherits; `Some` is this host's own grant.
    pub(super) override_level: Option<McpAccessLevel>,
    /// Whether this host itself carries the production guard.
    pub(super) protected_override: bool,
    /// Whether MCP may request sudo on this host, independent of
    /// `SavedProfile.sudo_autofill`.
    pub(crate) sudo_override: bool,
    /// Whether the inline sudo risk confirmation is waiting for the user.
    pub(crate) confirming_sudo: bool,
    /// Whether the user changed any control since loading.
    pub(super) dirty: bool,
    /// Whether the local read finished, successfully or not.
    pub(super) loaded: bool,
    /// Why the local read failed; controls stay disabled and saving skips it.
    pub(super) load_error: Option<String>,
    settings: McpSettings,
    grants: McpGrants,
    groups: Vec<ProfileGroup>,
}

/// The grant change a successful host save should write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct EditorMcpGrantUpdate {
    pub(super) host_id: String,
    pub(super) override_level: Option<McpAccessLevel>,
    pub(super) protected: bool,
    pub(super) sudo: bool,
}

/// The inherited and effective access levels the editor shows right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct McpEditorResolution {
    pub(super) inherited_level: McpAccessLevel,
    pub(super) inherited_protected: bool,
    pub(super) selected_level: McpAccessLevel,
    pub(super) effective_level: McpAccessLevel,
    pub(super) ceiling_capped: bool,
    pub(super) protected_capped: bool,
}

impl McpAccessEditorState {
    /// Clears the last load before a fresh read fills the fields.
    fn begin_load(&mut self) {
        self.loaded = false;
        self.load_error = None;
        self.dirty = false;
        self.confirming_sudo = false;
    }

    /// Applies one read and takes this host's saved grant, if any.
    fn finish_load(
        &mut self,
        host_id: Option<&str>,
        group_path: &str,
        result: Result<EditorMcpAccessData, String>,
    ) {
        self.loaded = true;
        match result {
            Ok(data) => {
                self.settings = data.settings;
                self.grants = data.grants;
                self.groups = data.groups;
                self.load_error = None;
                self.override_level = host_id.and_then(|id| self.grants.hosts.get(id).copied());
                self.protected_override = host_id.is_some_and(|id| {
                    self.grants
                        .protected_hosts
                        .iter()
                        .any(|protected| protected == id)
                });
                let inherited_protected = self.resolution(group_path).inherited_protected;
                self.sudo_override = !self.protected_override
                    && !inherited_protected
                    && host_id.is_some_and(|id| {
                        self.grants
                            .sudo_hosts
                            .iter()
                            .any(|candidate| candidate == id)
                    });
                self.confirming_sudo = false;
                self.dirty = false;
            }
            Err(error) => {
                eprintln!(
                    "tterm-gpui: failed to read local MCP grants for the host editor: {error}"
                );
                self.settings = McpSettings::default();
                self.grants = McpGrants::default();
                self.groups.clear();
                self.override_level = None;
                self.protected_override = false;
                self.sudo_override = false;
                self.confirming_sudo = false;
                self.dirty = false;
                self.load_error = Some(error);
            }
        }
    }

    /// The levels for the group path the editor currently holds.
    fn resolution(&self, group_path: &str) -> McpEditorResolution {
        resolve_editor_mcp_level(
            &self.settings,
            &self.grants,
            &self.groups,
            group_path,
            self.override_level,
            self.protected_override,
        )
    }

    /// The target group id and tree for the post-save move notice.
    pub(super) fn group_notice_target(
        &self,
        group_path: &str,
    ) -> Option<(String, Vec<ProfileGroup>)> {
        let group_id = group_id_for_path(&self.groups, group_path)?;
        Some((group_id, self.groups.clone()))
    }

    /// The grant write this save needs, when it needs one.
    pub(super) fn pending_update(
        &self,
        kind: ProfileKind,
        host_id: &str,
        group_path: &str,
    ) -> Option<EditorMcpGrantUpdate> {
        let mut update = pending_mcp_grant_update(
            kind,
            self.loaded,
            self.load_error.as_deref(),
            self.dirty,
            host_id,
            self.override_level,
            self.protected_override,
        )?;
        let resolution = self.resolution(group_path);
        let effective_protected = self.protected_override || resolution.inherited_protected;
        update.sudo = self.sudo_override && !effective_protected;
        Some(update)
    }
}

/// The lookup key of one access level's localized name.
fn mcp_level_key(level: McpAccessLevel) -> TranslationKey {
    match level {
        McpAccessLevel::Hidden => keys::mcp::LEVEL_HIDDEN,
        McpAccessLevel::ReadOnly => keys::mcp::LEVEL_READ_ONLY,
        McpAccessLevel::Confirm => keys::mcp::LEVEL_CONFIRM,
        McpAccessLevel::Trusted => keys::mcp::LEVEL_TRUSTED,
        McpAccessLevel::FullyTrusted => keys::mcp::LEVEL_FULLY_TRUSTED,
    }
}

/// Resolves the inherited grant and every cap for one editor form.
fn resolve_editor_mcp_level(
    settings: &McpSettings,
    grants: &McpGrants,
    groups: &[ProfileGroup],
    group_path: &str,
    override_level: Option<McpAccessLevel>,
    protected_override: bool,
) -> McpEditorResolution {
    let inherited = match group_id_for_path(groups, group_path) {
        Some(group_id) => resolve_group_grant(&group_id, groups, grants, settings.default_access),
        None => HostGrant {
            access: settings.default_access,
            protected: false,
            sudo_allowed: false,
        },
    };
    let selected_level = override_level.unwrap_or(inherited.access);
    let protected = protected_override || inherited.protected;
    let after_ceiling = selected_level.min(settings.access_ceiling);
    let effective_level = effective_level(
        selected_level,
        settings.access_ceiling,
        &ClientNarrowing::default(),
        protected,
    );
    McpEditorResolution {
        inherited_level: inherited.access,
        inherited_protected: inherited.protected,
        selected_level,
        effective_level,
        ceiling_capped: after_ceiling != selected_level,
        protected_capped: effective_level != after_ceiling,
    }
}

/// The existing group id whose path matches what the editor typed.
fn group_id_for_path(groups: &[ProfileGroup], group_path: &str) -> Option<String> {
    let normalized = tterm_core::connections::profile_groups::normalize_group_path(group_path);
    if normalized.is_empty() {
        return None;
    }
    let paths = group_paths(groups);
    groups
        .iter()
        .find(|group| {
            paths.get(&group.id).is_some_and(|path| {
                tterm_core::connections::profile_groups::normalize_group_path(path) == normalized
            })
        })
        .map(|group| group.id.clone())
}

/// Builds the grant write a save should perform, if any.
fn pending_mcp_grant_update(
    kind: ProfileKind,
    loaded: bool,
    load_error: Option<&str>,
    dirty: bool,
    host_id: &str,
    override_level: Option<McpAccessLevel>,
    protected: bool,
) -> Option<EditorMcpGrantUpdate> {
    if kind != ProfileKind::Ssh || !loaded || load_error.is_some() || !dirty {
        return None;
    }
    Some(EditorMcpGrantUpdate {
        host_id: host_id.to_string(),
        override_level,
        protected,
        sudo: false,
    })
}

/// Reads `mcp.json`, `mcp-grants.json` and the group tree on a blocking worker.
fn load_editor_mcp_access_blocking(config_dir: &Path) -> Result<EditorMcpAccessData, String> {
    let settings = load_mcp_settings_in(config_dir)?;
    let grants = load_mcp_grants_in(config_dir)?;
    // Group inheritance is previewed from what the database can offer; a
    // database read failure must not block editing the host or its local files.
    let groups = tterm_core::db::read(list_groups).unwrap_or_else(|error| {
        eprintln!("tterm-gpui: failed to read profile groups for MCP access: {error}");
        Vec::new()
    });
    Ok(EditorMcpAccessData {
        settings,
        grants,
        groups,
    })
}

/// Reads the editor's local MCP files through the app runtime.
async fn load_editor_mcp_access_async(
    services: &AppServices,
    config_dir: PathBuf,
) -> Result<EditorMcpAccessData, String> {
    let runtime = services.shared.runtime.clone();
    runtime
        .spawn(
            async move { run_blocking(move || load_editor_mcp_access_blocking(&config_dir)).await },
        )
        .await
        .map_err(|error| format!("Failed to read local MCP access: {error}"))?
}

/// Reloads and atomically updates one host's grant in `mcp-grants.json`.
fn write_host_mcp_access(
    config_dir: &Path,
    host_id: &str,
    override_level: Option<McpAccessLevel>,
    protected: bool,
    sudo: bool,
) -> Result<(), String> {
    let mut grants = load_mcp_grants_in(config_dir)?;
    match override_level {
        Some(level) => {
            grants.hosts.insert(host_id.to_string(), level);
        }
        None => {
            grants.hosts.remove(host_id);
        }
    }
    if protected {
        if !grants
            .protected_hosts
            .iter()
            .any(|candidate| candidate == host_id)
        {
            grants.protected_hosts.push(host_id.to_string());
        }
    } else {
        grants
            .protected_hosts
            .retain(|candidate| candidate != host_id);
    }
    let sudo = sudo && !protected;
    if sudo {
        if !grants
            .sudo_hosts
            .iter()
            .any(|candidate| candidate == host_id)
        {
            grants.sudo_hosts.push(host_id.to_string());
        }
    } else {
        grants.sudo_hosts.retain(|candidate| candidate != host_id);
    }
    save_mcp_grants_in(config_dir, &grants)
}

/// Applies one host grant change on a blocking worker.
async fn write_editor_mcp_access_async(
    services: &AppServices,
    config_dir: PathBuf,
    update: EditorMcpGrantUpdate,
) -> Result<(), String> {
    let runtime = services.shared.runtime.clone();
    runtime
        .spawn(async move {
            run_blocking(move || {
                write_host_mcp_access(
                    &config_dir,
                    &update.host_id,
                    update.override_level,
                    update.protected,
                    update.sudo,
                )
            })
            .await
        })
        .await
        .map_err(|error| format!("Failed to update local MCP access: {error}"))?
}

impl SavedConnectionsUi {
    /// Starts the one local MCP read for an SSH editor.
    pub(super) fn start_editor_mcp_access(
        &mut self,
        generation: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.kind != ProfileKind::Ssh {
            return;
        }
        editor.mcp_access.begin_load();
        let services = Arc::clone(&self.services);
        let config_dir = services.shared.paths.config_dir.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = load_editor_mcp_access_async(services.as_ref(), config_dir).await;
            let _ = cx.update(|_, app| {
                let _ = this.update(app, |this, cx| {
                    this.finish_editor_mcp_load(generation, result, cx);
                });
            });
        })
        .detach();
    }

    /// Applies a finished MCP read to the editor that asked for it.
    fn finish_editor_mcp_load(
        &mut self,
        generation: u64,
        result: Result<EditorMcpAccessData, String>,
        cx: &mut Context<Self>,
    ) {
        if !self.open || generation != self.editor_generation {
            return;
        }
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.kind != ProfileKind::Ssh {
            return;
        }
        let group_path = editor.group_path.read(cx).value().to_string();
        editor
            .mcp_access
            .finish_load(editor.id.as_deref(), &group_path, result);
        cx.notify();
    }

    /// Changes this host's own access override, or returns it to inherited.
    pub(super) fn set_editor_mcp_override(
        &mut self,
        level: Option<McpAccessLevel>,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.kind != ProfileKind::Ssh || editor.loading || editor.load_failed || editor.saving
        {
            return;
        }
        let state = &mut editor.mcp_access;
        if !state.loaded || state.load_error.is_some() || state.override_level == level {
            return;
        }
        state.override_level = level;
        state.dirty = true;
        editor.error = None;
        cx.notify();
    }

    /// Turns this host's own production guard on or off.
    pub(super) fn set_editor_mcp_protected(&mut self, protected: bool, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.kind != ProfileKind::Ssh || editor.loading || editor.load_failed || editor.saving
        {
            return;
        }
        let state = &mut editor.mcp_access;
        if !state.loaded || state.load_error.is_some() || state.protected_override == protected {
            return;
        }
        state.protected_override = protected;
        if protected {
            state.sudo_override = false;
            state.confirming_sudo = false;
        }
        state.dirty = true;
        editor.error = None;
        cx.notify();
    }

    /// Writes the saved host's MCP grant, reporting a failure in the panel.
    pub(super) fn persist_editor_mcp_access(
        &mut self,
        update: EditorMcpGrantUpdate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let services = Arc::clone(&self.services);
        let config_dir = services.shared.paths.config_dir.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = write_editor_mcp_access_async(services.as_ref(), config_dir, update).await;
            let _ = cx.update(|_, app| {
                let _ = this.update(app, |this, cx| match result {
                    Ok(()) => {
                        if let Some(host) =
                            crate::mcp::endpoint_host::McpEndpointHost::from_app(cx)
                        {
                            host.notify_tools_changed();
                        }
                    }
                    Err(error) => {
                        eprintln!(
                            "tterm-gpui: failed to update local MCP access after saving a host: {error}"
                        );
                        let message = this.text_with(
                            cx,
                            keys::mcp::EDITOR_SAVE_FAILED,
                            &[("error", ArgumentValue::Text(error.as_str()))],
                        );
                        this.error = Some(message);
                        cx.notify();
                    }
                });
            });
        })
        .detach();
    }

    /// The MCP access block shown only in the SSH host editor.
    pub(super) fn editor_mcp_access_section(
        &self,
        cx: &mut Context<Self>,
        editor: &Editor,
    ) -> Stateful<Div> {
        let theme = self.theme;
        let colors = theme.colors;
        let state = &editor.mcp_access;
        let group_path = editor.group_path.read(cx).value().to_string();
        let resolution = state.resolution(&group_path);
        let disabled = editor.saving || !state.loaded || state.load_error.is_some();
        let mut column = div()
            .id(EDITOR_MCP_SECTION_ID)
            .debug_selector(|| EDITOR_MCP_SECTION_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(section_label(
                theme,
                self.text(cx, keys::mcp::EDITOR_SECTION_TITLE),
            ))
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(self.text(cx, keys::mcp::EDITOR_SECTION_DESCRIPTION)),
            );
        if let Some(error) = state.load_error.as_deref() {
            let message = self.text_with(
                cx,
                keys::mcp::EDITOR_LOAD_FAILED,
                &[("error", ArgumentValue::Text(error))],
            );
            column = column.child(field_hint(EDITOR_MCP_LOAD_ERROR_ID, message, theme));
        }
        let effective_protected = state.protected_override || resolution.inherited_protected;
        column = column
            .child(self.mcp_access_choices(cx, editor, resolution, disabled))
            .child(self.mcp_protected_row(cx, editor, disabled))
            .child(mcp_access_sudo::render(
                self,
                cx,
                state,
                effective_protected,
                disabled,
            ));
        if resolution.effective_level != resolution.selected_level {
            let effective_label = self.text(cx, mcp_level_key(resolution.effective_level));
            let effective_text = self.text_with(
                cx,
                keys::mcp::EFFECTIVE_LEVEL,
                &[("level", ArgumentValue::Text(&effective_label))],
            );
            column = column.child(effective_line(
                EDITOR_MCP_EFFECTIVE_ID,
                effective_text,
                theme,
            ));
        }
        if resolution.ceiling_capped {
            let ceiling_label = self.text(cx, mcp_level_key(state.settings.access_ceiling));
            let note = self.text_with(
                cx,
                keys::mcp::EDITOR_CEILING_NOTE,
                &[("level", ArgumentValue::Text(&ceiling_label))],
            );
            column = column.child(field_hint(EDITOR_MCP_CEILING_NOTE_ID, note, theme));
        }
        if resolution.inherited_protected {
            let note = self.text(cx, keys::mcp::EDITOR_PROTECTED_INHERITED_NOTE);
            column = column.child(field_hint(EDITOR_MCP_PROTECTED_NOTE_ID, note, theme));
        }
        column
    }

    /// The inherit chip and the five explicit access-level chips.
    fn mcp_access_choices(
        &self,
        cx: &mut Context<Self>,
        editor: &Editor,
        resolution: McpEditorResolution,
        disabled: bool,
    ) -> Stateful<Div> {
        let theme = self.theme;
        let inherited_label = self.text(cx, mcp_level_key(resolution.inherited_level));
        let inherit_text = self.text_with(
            cx,
            keys::mcp::EDITOR_INHERIT_OPTION,
            &[("level", ArgumentValue::Text(&inherited_label))],
        );
        let selected = editor.mcp_access.override_level;
        let mut row = div()
            .flex()
            .flex_wrap()
            .gap(px(6.0))
            .child(self.mcp_access_option(cx, None, inherit_text, selected.is_none(), disabled));
        for level in ACCESS_LEVELS {
            let label = self.text(cx, mcp_level_key(level));
            row = row.child(self.mcp_access_option(
                cx,
                Some(level),
                label,
                selected == Some(level),
                disabled,
            ));
        }
        div()
            .id(EDITOR_MCP_ACCESS_ID)
            .debug_selector(|| EDITOR_MCP_ACCESS_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(section_label(
                theme,
                self.text(cx, keys::mcp::EDITOR_ACCESS_LABEL),
            ))
            .child(row)
    }

    /// One access-level chip with its stable selector.
    fn mcp_access_option(
        &self,
        cx: &mut Context<Self>,
        level: Option<McpAccessLevel>,
        label: String,
        selected: bool,
        disabled: bool,
    ) -> Stateful<Div> {
        let theme = self.theme;
        let id = mcp_access_option_id(level);
        let selector = id.clone();
        button(
            id,
            label.clone(),
            if selected {
                Variant::Default
            } else {
                Variant::Outline
            },
            ButtonSize::Xs,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            theme,
        )
        .debug_selector(move || selector.clone())
        .role(Role::Button)
        .aria_label(label)
        .aria_selected(selected)
        .when(!disabled, |chip| {
            chip.on_click(cx.listener(move |this, _, _, cx| {
                this.set_editor_mcp_override(level, cx);
            }))
        })
    }

    /// The production-guard switch for this host.
    fn mcp_protected_row(&self, cx: &mut Context<Self>, editor: &Editor, disabled: bool) -> Div {
        let entity = cx.entity().downgrade();
        toggle_row(
            EDITOR_MCP_PROTECTED_ID,
            self.text(cx, keys::mcp::EDITOR_PROTECTED_LABEL),
            self.text(cx, keys::mcp::EDITOR_PROTECTED_DESC),
            editor.mcp_access.protected_override,
            disabled,
            self.theme,
            move |next, _, _, app| {
                let _ = entity.update(app, |this, cx| {
                    this.set_editor_mcp_protected(next, cx);
                });
            },
        )
    }
}

/// A foreground line that names the effective access level.
fn effective_line(
    id: &'static str,
    text: String,
    theme: tterm_ui::tokens::theme::Theme,
) -> Stateful<Div> {
    let colors = theme.colors;
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .aria_label(text.clone())
        .text_size(px(12.0))
        .font_weight(FontWeight(500.0))
        .text_color(hsla(colors.foreground, 1.0))
        .child(text)
}

#[cfg(test)]
#[path = "mcp_access_tests.rs"]
mod tests;
