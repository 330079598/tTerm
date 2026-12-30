//! LAN HTTPS remote-access settings work and the page actions that run them.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::component::input::InputState;
use gpui_kit::{AppContext as _, Context, PathPromptOptions, Window};
use tterm_core::config::mcp_file::{McpSettings, load_mcp_settings_in, save_mcp_settings_in};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::mcp::cidr::{parse_cidr_list, validate_lan_bind_address};
use tterm_core::mcp::remote_tls::{
    McpTlsMaterial, export_ca_cert_in, generate_local_ca_and_server_cert_in, import_server_cert_in,
};
use tterm_platform::native::run_blocking;

use crate::mcp::endpoint_host::{McpEndpointHost, RemoteEndpointStatus};

use super::{McpSetting, state::RemoteLanInputs};

/// The remote mode for loopback HTTP reached through an SSH forward.
pub(crate) const MODE_SSH_TUNNEL: &str = "sshTunnel";
/// The remote mode for HTTPS listening on a LAN address.
pub(crate) const MODE_LAN_HTTPS: &str = "lanHttps";

/// Splits and validates a CIDR allowlist, dropping empty entries; wildcards are refused.
pub(crate) fn parse_cidrs_input(text: &str) -> Result<Vec<String>, String> {
    let entries: Vec<String> = text
        .split(|character: char| character == ',' || character == ';' || character.is_whitespace())
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(str::to_string)
        .collect();
    parse_cidr_list(&entries)?;
    Ok(entries)
}

/// Saves the remote transport mode into `mcp.json`, forcing HTTPS for LAN mode.
pub(crate) fn save_remote_mode_in(config_dir: &Path, mode: &str) -> Result<McpSettings, String> {
    let mode = mode.trim();
    if mode != MODE_SSH_TUNNEL && mode != MODE_LAN_HTTPS {
        return Err(format!("Unsupported remote mode '{mode}'."));
    }
    let mut next = load_mcp_settings_in(config_dir)?;
    next.remote_access.mode = mode.to_string();
    if mode == MODE_LAN_HTTPS {
        next.remote_access.https = true;
    }
    save_mcp_settings_in(config_dir, &next)?;
    Ok(next)
}

/// Validates and saves the LAN bind address and source CIDR allowlist.
pub(crate) fn save_remote_lan_config_in(
    config_dir: &Path,
    bind_address: &str,
    cidrs_text: &str,
) -> Result<McpSettings, String> {
    let bind_ip = validate_lan_bind_address(bind_address)?;
    let cidrs = parse_cidrs_input(cidrs_text)?;
    let mut next = load_mcp_settings_in(config_dir)?;
    next.remote_access.bind_address = bind_ip.to_string();
    next.remote_access.allowed_cidrs = cidrs;
    next.remote_access.https = true;
    save_mcp_settings_in(config_dir, &next)?;
    Ok(next)
}

/// Generates a local CA and server certificate for the configured bind IP.
pub(crate) fn generate_remote_cert_in(
    config_dir: &Path,
) -> Result<(McpSettings, McpTlsMaterial), String> {
    let mut next = load_mcp_settings_in(config_dir)?;
    let bind_ip = validate_lan_bind_address(&next.remote_access.bind_address).map_err(|error| {
        format!("Configure a valid LAN bind IP address before generating a certificate: {error}")
    })?;
    let material = generate_local_ca_and_server_cert_in(config_dir, bind_ip)?;
    next.remote_access.pinned_cert_fingerprint = Some(material.fingerprint_sha256.clone());
    next.remote_access.https = true;
    save_mcp_settings_in(config_dir, &next)?;
    Ok((next, material))
}

/// Imports a certificate chain and matching private key, then pins the leaf.
pub(crate) fn import_remote_cert_files_in(
    config_dir: &Path,
    cert_path: &Path,
    key_path: &Path,
) -> Result<(McpSettings, McpTlsMaterial), String> {
    let mut next = load_mcp_settings_in(config_dir)?;
    let cert_pem = read_text_file(cert_path, "certificate chain")?;
    let key_pem = read_text_file(key_path, "private key")?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = now.map_err(|error| format!("System clock is before the Unix epoch: {error}"))?;
    let now_unix =
        i64::try_from(now.as_secs()).map_err(|_| "Clock is out of range.".to_string())?;
    let material = import_server_cert_in(config_dir, &cert_pem, &key_pem, now_unix)?;
    next.remote_access.pinned_cert_fingerprint = Some(material.fingerprint_sha256.clone());
    next.remote_access.https = true;
    save_mcp_settings_in(config_dir, &next)?;
    Ok((next, material))
}

fn read_text_file(path: &Path, label: &str) -> Result<String, String> {
    std::fs::read_to_string(path)
        .map_err(|error| format!("Cannot read {label} '{}': {error}", path.display()))
}

enum LanWork {
    Mode(&'static str),
    Config(String, String),
    GenerateCert,
    ImportCert(PathBuf, PathBuf),
}

struct LanOutcome {
    settings: McpSettings,
    material: Option<McpTlsMaterial>,
}

fn run_lan_work(config_dir: &Path, work: LanWork) -> Result<LanOutcome, String> {
    let (settings, material) = match work {
        LanWork::Mode(mode) => (save_remote_mode_in(config_dir, mode)?, None),
        LanWork::Config(bind, cidrs) => {
            (save_remote_lan_config_in(config_dir, &bind, &cidrs)?, None)
        }
        LanWork::GenerateCert => {
            let (settings, material) = generate_remote_cert_in(config_dir)?;
            (settings, Some(material))
        }
        LanWork::ImportCert(cert_path, key_path) => {
            let (settings, material) =
                import_remote_cert_files_in(config_dir, &cert_path, &key_path)?;
            (settings, Some(material))
        }
    };
    Ok(LanOutcome { settings, material })
}

async fn reconcile_if_enabled(
    host: Option<Arc<McpEndpointHost>>,
    enabled: bool,
) -> (Option<String>, Option<RemoteEndpointStatus>) {
    let error = match host.as_ref().filter(|_| enabled) {
        Some(host) => Arc::clone(host).reconcile_remote().await.err(),
        None => None,
    };
    (error, host.as_ref().map(|host| host.remote_status()))
}

fn path_prompt_options(prompt: String) -> PathPromptOptions {
    PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some(prompt.into()),
    }
}

impl McpSetting {
    /// Creates the LAN bind-address and CIDR allowlist fields once per visit.
    pub(super) fn ensure_remote_lan_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.remote_lan.is_some() {
            return;
        }
        let settings = self.state.settings.clone().unwrap_or_default();
        let saved_bind = settings.remote_access.bind_address;
        let saved_cidrs = settings.remote_access.allowed_cidrs.join(", ");
        let bind_address = cx.new(|cx| InputState::new(window, cx));
        let cidrs = cx.new(|cx| InputState::new(window, cx));
        bind_address.update(cx, |state, cx| state.set_value(&saved_bind, window, cx));
        cidrs.update(cx, |state, cx| state.set_value(&saved_cidrs, window, cx));
        self.remote_lan = Some(RemoteLanInputs {
            bind_address,
            cidrs,
            synced_bind: saved_bind,
            synced_cidrs: saved_cidrs,
        });
    }

    /// Keeps both LAN fields showing the saved values after a reload or save.
    pub(super) fn sync_remote_lan_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.saving {
            return;
        }
        let Some(settings) = self.state.settings.as_ref() else {
            return;
        };
        let saved_bind = settings.remote_access.bind_address.clone();
        let saved_cidrs = settings.remote_access.allowed_cidrs.join(", ");
        let Some(lan) = self.remote_lan.as_mut() else {
            return;
        };
        if lan.synced_bind == saved_bind && lan.synced_cidrs == saved_cidrs {
            return;
        }
        lan.synced_bind = saved_bind.clone();
        lan.synced_cidrs = saved_cidrs.clone();
        let bind = lan.bind_address.clone();
        let cidrs = lan.cidrs.clone();
        bind.update(cx, |state, cx| state.set_value(&saved_bind, window, cx));
        cidrs.update(cx, |state, cx| state.set_value(&saved_cidrs, window, cx));
    }

    /// Switches between SSH tunnel and LAN HTTPS and restarts an active listener.
    pub(crate) fn set_remote_mode(&mut self, mode: &'static str, cx: &mut Context<Self>) {
        let current = self
            .state
            .settings
            .as_ref()
            .map(|settings| settings.remote_access.mode.as_str());
        if current == Some(mode) {
            return;
        }
        self.start_remote_lan_update(LanWork::Mode(mode), None, cx);
    }

    /// Validates and saves the LAN bind address and source CIDR allowlist.
    pub(crate) fn apply_remote_lan_config(&mut self, cx: &mut Context<Self>) {
        let Some(lan) = self.remote_lan.as_ref() else {
            return;
        };
        let bind = lan.bind_address.read(cx).value().to_string();
        let cidrs = lan.cidrs.read(cx).value().to_string();
        self.start_remote_lan_update(LanWork::Config(bind, cidrs), None, cx);
    }

    /// Generates a local CA and server certificate for the configured bind IP.
    pub(crate) fn generate_remote_cert(&mut self, cx: &mut Context<Self>) {
        self.start_remote_lan_update(LanWork::GenerateCert, None, cx);
    }

    /// Picks a destination and exports the local CA certificate there.
    pub(crate) fn export_remote_ca_cert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.saving {
            return;
        }
        let receiver = cx.prompt_for_new_path(&self.download_dir, Some("tterm-mcp-ca.pem"));
        let generation = self.generation;
        let open = self.open;
        let config_dir = self.config_dir.clone();
        cx.spawn_in(window, async move |this, cx| {
            let Some(destination) = receiver.await.ok().and_then(Result::ok).flatten() else {
                return;
            };
            let written = run_blocking(move || export_ca_cert_in(&config_dir, &destination)).await;
            let _ = cx.update(|_, app| {
                let _ = this.update(app, |this, cx| {
                    if !open || !this.open || this.generation != generation {
                        return;
                    }
                    match written {
                        Ok(()) => {
                            let notice = this.text(cx, keys::mcp::REMOTE_CERT_EXPORTED);
                            this.state.remote_lan_error = None;
                            this.state.remote_lan_notice = Some(notice);
                        }
                        Err(error) => this.state.remote_lan_error = Some(error),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    /// Picks a certificate chain and private key, then imports and pins them.
    pub(crate) fn import_remote_cert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.saving {
            return;
        }
        let prompt = self.text(cx, keys::mcp::REMOTE_CERT_IMPORT);
        let receiver = cx.prompt_for_paths(path_prompt_options(prompt.clone()));
        let generation = self.generation;
        let open = self.open;
        cx.spawn_in(window, async move |this, cx| {
            let chosen = receiver.await.ok().and_then(Result::ok).flatten();
            let Some(cert_path) = chosen.and_then(|paths| paths.into_iter().next()) else {
                return;
            };
            let key_receiver =
                cx.update(|_, app| app.prompt_for_paths(path_prompt_options(prompt)));
            let Ok(key_receiver) = key_receiver else {
                return;
            };
            let chosen = key_receiver.await.ok().and_then(Result::ok).flatten();
            let Some(key_path) = chosen.and_then(|paths| paths.into_iter().next()) else {
                return;
            };
            let _ = cx.update(|_, app| {
                let _ = this.update(app, |this, cx| {
                    if !open || !this.open || this.generation != generation {
                        return;
                    }
                    let work = LanWork::ImportCert(cert_path, key_path);
                    let notice = Some(keys::mcp::REMOTE_CERT_IMPORTED);
                    this.start_remote_lan_update(work, notice, cx);
                });
            });
        })
        .detach();
    }

    fn start_remote_lan_update(
        &mut self,
        work: LanWork,
        notice: Option<TranslationKey>,
        cx: &mut Context<Self>,
    ) {
        if self.state.saving || self.state.settings.is_none() {
            return;
        }
        self.state.saving = true;
        self.revision = self.revision.wrapping_add(1);
        self.state.remote_lan_error = None;
        self.state.remote_lan_notice = None;
        cx.notify();
        let generation = self.generation;
        let config_dir = self.config_dir.clone();
        let host = McpEndpointHost::from_app(cx);
        cx.spawn(async move |this, cx| {
            let result = run_blocking(move || run_lan_work(&config_dir, work)).await;
            let (outcome, reconcile_error, status) = match result {
                Ok(outcome) => {
                    let enabled = outcome.settings.remote_access.enabled;
                    let (error, status) = reconcile_if_enabled(host, enabled).await;
                    (Ok(outcome), error, status)
                }
                Err(error) => (Err(error), None, None),
            };
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.state.saving = false;
                match outcome {
                    Ok(outcome) => {
                        this.state.settings = Some(outcome.settings);
                        if let Some(material) = outcome.material {
                            this.state.remote_tls_fingerprint = Some(material.fingerprint_sha256);
                            this.state.remote_tls_has_ca = material.has_local_ca;
                        }
                        this.state.remote_lan_error = reconcile_error;
                        if let Some(key) = notice {
                            let text = this.text(cx, key);
                            this.state.remote_lan_notice = Some(text);
                        }
                    }
                    Err(error) => this.state.remote_lan_error = Some(error),
                }
                if let Some(status) = status {
                    this.state.remote_status = status;
                }
                cx.notify();
            });
        })
        .detach();
    }
}
