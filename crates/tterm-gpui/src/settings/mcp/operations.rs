//! The AI access (MCP) page's file, grant, endpoint and clipboard work.
//!
//! Every settings, grants, host and group read or write runs on a blocking
//! worker, and endpoint start and stop run through the controller that owns
//! the listener. Results are applied only to the visit that started them, so
//! reopening the page never shows a result from an older visit.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{AppContext as _, ClipboardItem, Context, Entity, PathPromptOptions, Window};
use tterm_core::config::mcp_file::{
    DEFAULT_REMOTE_PORT, McpGrants, McpSettings, load_mcp_grants_in, load_mcp_settings_in,
    save_mcp_grants_in, save_mcp_settings_in,
};
use tterm_core::i18n::keys;
use tterm_core::mcp::McpAccessLevel;
use tterm_core::mcp::remote_token::{load_remote_token_in, mask_token_preview};
use tterm_core::profiles::launch::load_mcp_host_records;
use tterm_core::profiles::types::ProfileGroup;
use tterm_platform::native::run_blocking;

use crate::mcp::endpoint_host::{McpEndpointHost, RemoteEndpointStatus};

use super::McpSetting;
use super::state::{PolicyToggle, RemotePortInput, TimeoutInput};

/// The accepted approval timeout range, in seconds.
pub(crate) const APPROVAL_TIMEOUT_MIN: u32 = 1;
/// The largest approval timeout, in seconds.
pub(crate) const APPROVAL_TIMEOUT_MAX: u32 = 3600;

/// One host or group grant change the page saves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum GrantChange {
    SetGroup {
        id: String,
        level: Option<McpAccessLevel>,
    },
    SetHost {
        id: String,
        level: Option<McpAccessLevel>,
    },
    ProtectGroup {
        id: String,
        protected: bool,
    },
    ProtectHost {
        id: String,
        protected: bool,
    },
    SudoHost {
        id: String,
        enabled: bool,
    },
}

impl GrantChange {
    pub(super) fn apply(&self, grants: &mut McpGrants) {
        match self {
            Self::SetGroup { id, level } => set_level(&mut grants.groups, id, *level),
            Self::SetHost { id, level } => set_level(&mut grants.hosts, id, *level),
            Self::ProtectGroup { id, protected } => {
                set_member(&mut grants.protected_groups, id, *protected)
            }
            Self::ProtectHost { id, protected } => {
                set_member(&mut grants.protected_hosts, id, *protected);
                if *protected {
                    set_member(&mut grants.sudo_hosts, id, false);
                }
            }
            Self::SudoHost { id, enabled } => {
                if *enabled && grants.protected_hosts.iter().any(|member| member == id) {
                    return;
                }
                set_member(&mut grants.sudo_hosts, id, *enabled);
            }
        }
    }
}

fn set_level(
    levels: &mut std::collections::BTreeMap<String, McpAccessLevel>,
    id: &str,
    level: Option<McpAccessLevel>,
) {
    match level {
        Some(level) => {
            levels.insert(id.to_string(), level);
        }
        None => {
            levels.remove(id);
        }
    }
}

fn set_member(members: &mut Vec<String>, id: &str, present: bool) {
    if present {
        if !members.iter().any(|member| member == id) {
            members.push(id.to_string());
        }
    } else {
        members.retain(|member| member != id);
    }
}

/// Saves the master switch and optionally records the risk acknowledgement.
pub(crate) fn save_enabled(
    config_dir: &Path,
    enabled: bool,
    acknowledge_risk: bool,
) -> Result<McpSettings, String> {
    // Reload first so a snippet mark written by the command library is kept.
    let mut next = load_mcp_settings_in(config_dir)?;
    next.enabled = enabled;
    if acknowledge_risk {
        next.risk_acknowledged = true;
    }
    save_mcp_settings_in(config_dir, &next)?;
    Ok(next)
}

/// Saves the master switch and runs the matching endpoint action.
///
/// Turning MCP on starts the listener; turning it off runs the same
/// disconnect-all shutdown the tray and title-bar action use, so the MCP
/// pools are closed and `mcp.json` ends with the switch off.
pub(crate) async fn apply_enabled(
    config_dir: PathBuf,
    host: Option<Arc<McpEndpointHost>>,
    enabled: bool,
    acknowledge_risk: bool,
) -> (Result<McpSettings, String>, Option<String>) {
    let saved = run_blocking(move || save_enabled(&config_dir, enabled, acknowledge_risk)).await;
    let action_error = match &saved {
        Ok(_) if enabled => {
            if let Some(host) = host.as_ref() {
                let _ = host.start().await;
            }
            None
        }
        Ok(_) => match host.as_ref() {
            Some(host) => host.disconnect_all().await.err(),
            None => None,
        },
        Err(_) => None,
    };
    (saved, action_error)
}

/// Saves the audit retention setting into `mcp.json`.
pub(crate) fn save_audit_settings(
    config_dir: &Path,
    retention_days: u32,
) -> Result<McpSettings, String> {
    // Reload first so a snippet mark written by the command library is kept.
    let mut next = load_mcp_settings_in(config_dir)?;
    next.audit.retention_days = retention_days;
    save_mcp_settings_in(config_dir, &next)?;
    Ok(next)
}

/// Adds one allowed local directory to `mcp.json`.
///
/// Blank input is ignored, a trimmed duplicate is not added, and a changed
/// list is written back to disk.
pub(crate) fn add_allowed_local_path_in(
    config_dir: &Path,
    path: &str,
) -> Result<McpSettings, String> {
    let path = path.trim();
    let mut next = load_mcp_settings_in(config_dir)?;
    if path.is_empty() {
        return Ok(next);
    }
    if next
        .allowed_local_paths
        .iter()
        .any(|existing| existing == path)
    {
        return Ok(next);
    }
    next.allowed_local_paths.push(path.to_string());
    save_mcp_settings_in(config_dir, &next)?;
    Ok(next)
}

/// Removes one allowed local directory from `mcp.json`.
///
/// A missing entry leaves the file untouched.
pub(crate) fn remove_allowed_local_path_in(
    config_dir: &Path,
    path: &str,
) -> Result<McpSettings, String> {
    let path = path.trim();
    let mut next = load_mcp_settings_in(config_dir)?;
    let before = next.allowed_local_paths.len();
    next.allowed_local_paths.retain(|existing| existing != path);
    if next.allowed_local_paths.len() == before {
        return Ok(next);
    }
    save_mcp_settings_in(config_dir, &next)?;
    Ok(next)
}

/// Applies one grant change and writes `mcp-grants.json`.
pub(crate) fn apply_grant_change(
    config_dir: &Path,
    current: &McpGrants,
    change: &GrantChange,
) -> Result<McpGrants, String> {
    let mut next = current.clone();
    change.apply(&mut next);
    save_mcp_grants_in(config_dir, &next)?;
    Ok(next)
}

impl McpSetting {
    /// Reads the saved settings, grants, SSH hosts and profile groups.
    pub(super) fn load(&mut self, cx: &mut Context<Self>) {
        let generation = self.generation;
        let config_dir = self.config_dir.clone();
        cx.spawn(async move |this, cx| {
            let result = run_blocking(move || {
                let settings = load_mcp_settings_in(&config_dir)?;
                let grants = load_mcp_grants_in(&config_dir)?;
                let hosts = load_mcp_host_records()?;
                let groups = tterm_core::db::read(tterm_core::profiles::groups::list_groups)?;
                let token_preview =
                    load_remote_token_in(&config_dir)?.map(|token| mask_token_preview(&token));
                let tls = tterm_core::mcp::remote_tls::load_tls_material_in(&config_dir)?;
                Ok::<
                    (
                        McpSettings,
                        McpGrants,
                        _,
                        Vec<ProfileGroup>,
                        Option<String>,
                        _,
                    ),
                    String,
                >((settings, grants, hosts, groups, token_preview, tls))
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation || !this.open {
                    return;
                }
                this.state.loaded = true;
                match result {
                    Ok((settings, grants, hosts, groups, token_preview, tls)) => {
                        this.state.settings = Some(settings);
                        this.state.grants = grants;
                        this.state.hosts = hosts;
                        this.state.groups = groups;
                        this.state
                            .grants_ui
                            .init_collapsed_for_load(&this.state.groups, &this.state.hosts);
                        this.state.grants_ui.prune_selection(&this.state.hosts);
                        this.state.remote_token_preview = token_preview;
                        this.state.remote_tls_fingerprint =
                            tls.as_ref().map(|m| m.fingerprint_sha256.clone());
                        this.state.remote_tls_has_ca = tls.as_ref().is_some_and(|m| m.has_local_ca);
                        this.state.load_error = None;
                    }
                    Err(error) => this.state.load_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads the endpoint controller's current state for this frame.
    pub(super) fn refresh_status_with(&mut self, host: Option<&McpEndpointHost>) {
        match host {
            Some(host) => {
                self.state.endpoint_available = true;
                self.state.listening = host.is_listening();
                self.state.last_start_error = host.last_start_error();
                self.state.clients = host.clients();
                self.state.activity = Some(host.activity_snapshot());
                self.state.remote_status = host.remote_status();
            }
            None => {
                self.state.endpoint_available = false;
                self.state.listening = false;
                self.state.last_start_error = None;
                self.state.clients.clear();
                self.state.activity = None;
                self.state.remote_status = RemoteEndpointStatus::default();
            }
        }
    }

    /// Refreshes the endpoint status from the app's installed controller.
    pub(super) fn refresh_status(&mut self, cx: &mut Context<Self>) {
        let host = McpEndpointHost::from_app(cx);
        self.refresh_status_with(host.as_deref());
        cx.notify();
    }

    /// Handles a click on the master switch, showing the risk dialog first.
    pub(crate) fn set_master_switch(&mut self, next: bool, cx: &mut Context<Self>) {
        if self.state.saving {
            return;
        }
        let Some(settings) = self.state.settings.as_ref() else {
            return;
        };
        if next && !settings.risk_acknowledged {
            self.state.confirm_risk = true;
            cx.notify();
            return;
        }
        self.save_enabled_state(next, false, cx);
    }

    /// Accepts the one-time risk explanation and turns MCP on.
    pub(crate) fn confirm_enable(&mut self, cx: &mut Context<Self>) {
        self.state.confirm_risk = false;
        self.save_enabled_state(true, true, cx);
    }

    /// Cancels the risk explanation, leaving MCP off.
    pub(crate) fn cancel_risk(&mut self, cx: &mut Context<Self>) {
        self.state.confirm_risk = false;
        cx.notify();
    }

    fn save_enabled_state(
        &mut self,
        enabled: bool,
        acknowledge_risk: bool,
        cx: &mut Context<Self>,
    ) {
        if self.state.saving {
            return;
        }
        if self.state.settings.is_none() {
            return;
        }
        self.state.saving = true;
        self.revision = self.revision.wrapping_add(1);
        self.state.save_error = None;
        self.state.endpoint_error = None;
        cx.notify();
        let generation = self.generation;
        let config_dir = self.config_dir.clone();
        let host = McpEndpointHost::from_app(cx);
        cx.spawn(async move |this, cx| {
            let (saved, action_error) =
                apply_enabled(config_dir, host.clone(), enabled, acknowledge_risk).await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.state.saving = false;
                let saved_enabled = saved.as_ref().ok().map(|settings| settings.enabled);
                match saved {
                    Ok(settings) => {
                        this.state.settings = Some(settings);
                        this.state.save_error = None;
                    }
                    Err(error) => this.state.save_error = Some(error),
                }
                if let Some(error) = action_error {
                    this.state.endpoint_error = Some(error);
                }
                if let Some(enabled) = saved_enabled {
                    crate::mcp::indicator::sync_tray_mcp_enabled(&this.services, enabled);
                }
                this.refresh_status_with(host.as_deref());
                cx.notify();
            });
        })
        .detach();
    }

    /// Saves one settings edit through `mcp.json` on a blocking worker.
    pub(crate) fn update_settings(
        &mut self,
        change: impl FnOnce(&mut McpSettings) + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.run_settings_edit(
            move |config_dir| {
                // Reload first so a snippet mark written by the command library is kept.
                let mut next = load_mcp_settings_in(config_dir)?;
                change(&mut next);
                save_mcp_settings_in(config_dir, &next)?;
                Ok(next)
            },
            cx,
        );
    }

    fn run_settings_edit(
        &mut self,
        edit: impl FnOnce(&Path) -> Result<McpSettings, String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.state.saving {
            return;
        }
        if self.state.settings.is_none() {
            return;
        }
        self.state.saving = true;
        self.revision = self.revision.wrapping_add(1);
        self.state.save_error = None;
        cx.notify();
        let generation = self.generation;
        let config_dir = self.config_dir.clone();
        cx.spawn(async move |this, cx| {
            let result = run_blocking(move || edit(&config_dir)).await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.state.saving = false;
                match result {
                    Ok(next) => {
                        this.state.settings = Some(next);
                        this.state.save_error = None;
                        if let Some(host) = McpEndpointHost::from_app(cx) {
                            host.notify_tools_changed();
                        }
                    }
                    Err(error) => this.state.save_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Sets the default access level for hosts and groups.
    pub(crate) fn set_default_access(&mut self, level: McpAccessLevel, cx: &mut Context<Self>) {
        self.update_settings(move |settings| settings.default_access = level, cx);
    }

    /// Sets the global access ceiling.
    pub(crate) fn set_access_ceiling(&mut self, level: McpAccessLevel, cx: &mut Context<Self>) {
        self.update_settings(move |settings| settings.access_ceiling = level, cx);
    }

    /// Applies one capability or visibility switch.
    pub(crate) fn toggle_policy(
        &mut self,
        toggle: PolicyToggle,
        checked: bool,
        cx: &mut Context<Self>,
    ) {
        if toggle == PolicyToggle::Exec
            && !checked
            && let Some(host) = McpEndpointHost::from_app(cx)
        {
            host.cancel_all_jobs();
        }
        self.update_settings(move |settings| toggle.apply(settings, checked), cx);
    }

    /// Opens the platform's folder picker and adds the chosen directory.
    pub(crate) fn pick_allowed_local_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.saving {
            return;
        }
        let title = self.text(cx, keys::mcp::LOCAL_PATHS_ADD);
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(title.into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let selected = match receiver.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                _ => return,
            };
            let Some(path) = selected else {
                return;
            };
            let path = path.to_string_lossy().into_owned();
            let _ = cx.update(|_, app| {
                let _ = this.update(app, |this, cx| {
                    this.add_allowed_local_path(path, cx);
                });
            });
        })
        .detach();
    }

    /// Adds one directory to the allowed local paths in `mcp.json`.
    pub(crate) fn add_allowed_local_path(&mut self, path: String, cx: &mut Context<Self>) {
        if path.trim().is_empty() {
            return;
        }
        self.run_settings_edit(
            move |config_dir| add_allowed_local_path_in(config_dir, &path),
            cx,
        );
    }

    /// Removes one directory from the allowed local paths in `mcp.json`.
    pub(crate) fn remove_allowed_local_path(&mut self, path: String, cx: &mut Context<Self>) {
        self.run_settings_edit(
            move |config_dir| remove_allowed_local_path_in(config_dir, &path),
            cx,
        );
    }

    /// Saves one host or group grant change.
    pub(crate) fn apply_grant(&mut self, change: GrantChange, cx: &mut Context<Self>) {
        if self.state.saving {
            return;
        }
        let current = self.state.grants.clone();
        self.state.saving = true;
        self.revision = self.revision.wrapping_add(1);
        self.state.grants_error = None;
        cx.notify();
        let generation = self.generation;
        let config_dir = self.config_dir.clone();
        cx.spawn(async move |this, cx| {
            let result =
                run_blocking(move || apply_grant_change(&config_dir, &current, &change)).await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.state.saving = false;
                match result {
                    Ok(next) => {
                        this.state.grants = next;
                        this.state.grants_error = None;
                        if let Some(host) = McpEndpointHost::from_app(cx) {
                            host.notify_tools_changed();
                        }
                    }
                    Err(error) => this.state.grants_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Disconnects one connected client and refreshes the status.
    pub(crate) fn disconnect_client(&mut self, connection_id: String, cx: &mut Context<Self>) {
        if let Some(host) = McpEndpointHost::from_app(cx) {
            host.disconnect_client(&connection_id);
        }
        self.refresh_status(cx);
    }

    /// Copies the generic MCP JSON snippet for the stable bridge path, or
    /// reports why it could not be prepared.
    pub(crate) fn copy_configuration(&mut self, cx: &mut Context<Self>) {
        if self.state.setup_busy {
            return;
        }
        self.state.setup_busy = true;
        self.state.copy_error = None;
        self.state.copied = false;
        cx.notify();
        let generation = self.generation;
        cx.spawn(async move |this, cx| {
            let result =
                run_blocking(tterm_core::mcp::setup::refresh_and_configuration_snippet).await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.state.setup_busy = false;
                match result {
                    Ok(snippet) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(snippet));
                        this.state.copy_error = None;
                        this.state.copied = true;
                    }
                    Err(error) => {
                        this.state.copy_error = Some(error);
                        this.state.copied = false;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Creates the approval timeout field and subscribes to its commits.
    pub(super) fn ensure_timeout_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.timeout.is_some() {
            return;
        }
        let saved = self
            .state
            .settings
            .as_ref()
            .map_or(120, |settings| settings.approval_timeout_secs);
        let input = cx.new(|cx| InputState::new(window, cx));
        write_timeout_text(&input, saved, window, cx);
        let subscription = cx.subscribe_in(
            &input,
            window,
            move |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.commit_timeout(window, cx);
                }
            },
        );
        self.input_events.push(subscription);
        self.timeout = Some(TimeoutInput {
            input,
            synced: saved,
        });
    }

    /// Keeps the timeout field showing the saved value.
    pub(super) fn sync_timeout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.saving {
            return;
        }
        let Some(saved) = self
            .state
            .settings
            .as_ref()
            .map(|settings| settings.approval_timeout_secs)
        else {
            return;
        };
        let Some(timeout) = self.timeout.as_mut() else {
            return;
        };
        if timeout.synced == saved {
            return;
        }
        timeout.synced = saved;
        write_timeout_text(&timeout.input, saved, window, cx);
    }

    fn commit_timeout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.saving {
            return;
        }
        let Some(settings) = self.state.settings.clone() else {
            return;
        };
        let Some(input) = self.timeout.as_ref().map(|timeout| timeout.input.clone()) else {
            return;
        };
        let saved = settings.approval_timeout_secs;
        let draft = input.read(cx).value().to_string();
        let Ok(parsed) = draft.trim().parse::<u32>() else {
            write_timeout_text(&input, saved, window, cx);
            if let Some(timeout) = self.timeout.as_mut() {
                timeout.synced = saved;
            }
            return;
        };
        let normalized = parsed.clamp(APPROVAL_TIMEOUT_MIN, APPROVAL_TIMEOUT_MAX);
        write_timeout_text(&input, normalized, window, cx);
        if let Some(timeout) = self.timeout.as_mut() {
            timeout.synced = normalized;
        }
        if normalized == saved {
            return;
        }
        self.update_settings(
            move |settings| settings.approval_timeout_secs = normalized,
            cx,
        );
    }
}

fn write_timeout_text(
    input: &Entity<InputState>,
    value: u32,
    window: &mut Window,
    cx: &mut Context<McpSetting>,
) {
    input.update(cx, |state, cx| {
        state.set_value(value.to_string(), window, cx);
    });
}

impl McpSetting {
    /// Creates the remote port field and subscribes to its commits.
    pub(super) fn ensure_remote_port_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.remote_port.is_some() {
            return;
        }
        let saved = self
            .state
            .settings
            .as_ref()
            .map_or(DEFAULT_REMOTE_PORT, |settings| settings.remote_access.port);
        let input = cx.new(|cx| InputState::new(window, cx));
        write_remote_port_text(&input, saved, window, cx);
        let subscription =
            cx.subscribe_in(&input, window, move |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.apply_remote_port(cx);
                }
            });
        self.input_events.push(subscription);
        self.remote_port = Some(RemotePortInput {
            input,
            synced: saved,
        });
    }

    /// Keeps the remote port field showing the saved value.
    pub(super) fn sync_remote_port_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.saving {
            return;
        }
        let Some(saved) = self
            .state
            .settings
            .as_ref()
            .map(|settings| settings.remote_access.port)
        else {
            return;
        };
        let Some(remote) = self.remote_port.as_mut() else {
            return;
        };
        if remote.synced == saved {
            return;
        }
        remote.synced = saved;
        let input = remote.input.clone();
        write_remote_port_text(&input, saved, window, cx);
    }
}

fn write_remote_port_text(
    input: &Entity<InputState>,
    value: u16,
    window: &mut Window,
    cx: &mut Context<McpSetting>,
) {
    input.update(cx, |state, cx| {
        state.set_value(value.to_string(), window, cx);
    });
}
