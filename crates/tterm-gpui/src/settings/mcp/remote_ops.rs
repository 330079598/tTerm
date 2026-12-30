//! Remote-access settings helpers and the page's remote listener actions.

use std::path::Path;
use std::sync::Arc;

use gpui_kit::{ClipboardItem, Context};
use tterm_core::config::mcp_file::{
    DEFAULT_REMOTE_PORT, McpSettings, load_mcp_settings_in, save_mcp_settings_in,
};
use tterm_core::i18n::keys;
use tterm_core::mcp::remote_token::{
    load_or_create_remote_token_in, load_remote_token_in, mask_token_preview,
    rotate_remote_token_in,
};
use tterm_platform::native::run_blocking;

use crate::mcp::endpoint_host::{McpEndpointHost, RemoteEndpointStatus};

use super::McpSetting;

/// The accepted remote listener port range.
pub(crate) const REMOTE_PORT_MIN: u16 = 1024;
pub(crate) const REMOTE_PORT_MAX: u16 = 65535;
const PORT_ERROR: &str = "Enter a port between 1024 and 65535.";

/// Parses and validates a remote listener port typed by the user.
pub(crate) fn validate_remote_port(text: &str) -> Result<u16, String> {
    let port = text
        .trim()
        .parse::<u16>()
        .map_err(|_| PORT_ERROR.to_string())?;
    if !(REMOTE_PORT_MIN..=REMOTE_PORT_MAX).contains(&port) {
        return Err(PORT_ERROR.to_string());
    }
    Ok(port)
}

/// Saves the remote switch, creating the bearer token on first enable.
pub(crate) fn save_remote_enabled_in(
    config_dir: &Path,
    enabled: bool,
    acknowledge_risk: bool,
) -> Result<McpSettings, String> {
    let mut next = load_mcp_settings_in(config_dir)?;
    if enabled {
        load_or_create_remote_token_in(config_dir)?;
    }
    next.remote_access.enabled = enabled;
    next.remote_access.risk_acknowledged |= acknowledge_risk;
    save_mcp_settings_in(config_dir, &next)?;
    Ok(next)
}

/// Saves the remote listener port after validating its range.
pub(crate) fn save_remote_port_in(config_dir: &Path, port: u16) -> Result<McpSettings, String> {
    if !(REMOTE_PORT_MIN..=REMOTE_PORT_MAX).contains(&port) {
        return Err(PORT_ERROR.to_string());
    }
    let mut next = load_mcp_settings_in(config_dir)?;
    next.remote_access.port = port;
    save_mcp_settings_in(config_dir, &next)?;
    Ok(next)
}

/// The loopback SSH forward command for the given port.
pub(crate) fn ssh_tunnel_example(port: u16) -> String {
    format!("ssh -L {port}:127.0.0.1:{port} user@this-host")
}

enum RemoteWork {
    Enabled(bool, bool),
    Port(u16),
    CopyToken,
    RotateToken,
}

enum RemoteOutcome {
    Enabled(McpSettings, Option<String>),
    Port(McpSettings, u16),
    Token(String, Option<String>, bool),
}

fn run_remote_work(config_dir: &Path, work: RemoteWork) -> Result<RemoteOutcome, String> {
    match work {
        RemoteWork::Enabled(enabled, acknowledge_risk) => {
            let settings = save_remote_enabled_in(config_dir, enabled, acknowledge_risk)?;
            let preview = load_remote_token_in(config_dir)?.map(|token| mask_token_preview(&token));
            Ok(RemoteOutcome::Enabled(settings, preview))
        }
        RemoteWork::Port(port) => {
            let settings = save_remote_port_in(config_dir, port)?;
            Ok(RemoteOutcome::Port(settings, port))
        }
        RemoteWork::CopyToken => {
            let token = load_or_create_remote_token_in(config_dir)?;
            let preview = mask_token_preview(&token);
            Ok(RemoteOutcome::Token(preview, Some(token), true))
        }
        RemoteWork::RotateToken => {
            let token = rotate_remote_token_in(config_dir)?;
            let preview = mask_token_preview(&token);
            Ok(RemoteOutcome::Token(preview, None, false))
        }
    }
}

async fn remote_outcome(
    host: Option<Arc<McpEndpointHost>>,
    reconcile: bool,
) -> (Option<String>, Option<RemoteEndpointStatus>) {
    let error = match host.as_ref().filter(|_| reconcile) {
        Some(host) => {
            let host = Arc::clone(host);
            host.reconcile_remote().await.err()
        }
        None => None,
    };
    (error, host.as_ref().map(|host| host.remote_status()))
}

impl McpSetting {
    /// Shows the remote risk dialog before the first enable, or toggles now.
    pub(crate) fn request_remote_toggle(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.state.saving {
            return;
        }
        let Some(settings) = self.state.settings.as_ref() else {
            return;
        };
        if enabled && !settings.remote_access.risk_acknowledged {
            self.state.confirming_remote_risk = true;
            cx.notify();
            return;
        }
        self.apply_remote_enabled(enabled, false, cx);
    }

    /// Accepts the remote risk explanation and enables the listener.
    pub(crate) fn confirm_remote_risk(&mut self, cx: &mut Context<Self>) {
        self.state.confirming_remote_risk = false;
        self.apply_remote_enabled(true, true, cx);
    }

    /// Cancels the remote risk explanation, leaving remote access off.
    pub(crate) fn cancel_remote_risk(&mut self, cx: &mut Context<Self>) {
        self.state.confirming_remote_risk = false;
        cx.notify();
    }

    /// Saves the remote switch and reconciles the listener with the host.
    pub(crate) fn apply_remote_enabled(
        &mut self,
        enabled: bool,
        acknowledge_risk: bool,
        cx: &mut Context<Self>,
    ) {
        self.run_remote(RemoteWork::Enabled(enabled, acknowledge_risk), true, cx);
    }

    /// Validates and saves the remote port, restarting the listener if needed.
    pub(crate) fn apply_remote_port(&mut self, cx: &mut Context<Self>) {
        let Some(input) = self.remote_port.as_ref() else {
            return;
        };
        let draft = input.input.read(cx).value().to_string();
        let Ok(port) = validate_remote_port(&draft) else {
            self.state.remote_port_error = Some(self.text(cx, keys::mcp::REMOTE_PORT_INVALID));
            cx.notify();
            return;
        };
        let reconcile = self
            .state
            .settings
            .as_ref()
            .is_some_and(|s| s.remote_access.enabled);
        self.state.remote_port_error = None;
        self.run_remote(RemoteWork::Port(port), reconcile, cx);
    }

    /// Copies the full remote token to the clipboard, creating one if needed.
    pub(crate) fn copy_remote_token(&mut self, cx: &mut Context<Self>) {
        self.run_remote(RemoteWork::CopyToken, false, cx);
    }

    /// Rotates the remote token and restarts a running listener to apply it.
    pub(crate) fn rotate_remote_token(&mut self, cx: &mut Context<Self>) {
        let active = self.state.remote_status.listening
            || self
                .state
                .settings
                .as_ref()
                .is_some_and(|s| s.remote_access.enabled);
        self.run_remote(RemoteWork::RotateToken, active, cx);
    }

    /// Copies the loopback SSH forward example for the saved port.
    pub(crate) fn copy_ssh_tunnel_command(&mut self, cx: &mut Context<Self>) {
        let settings = self.state.settings.as_ref();
        let port = settings.map_or(DEFAULT_REMOTE_PORT, |s| s.remote_access.port);
        cx.write_to_clipboard(ClipboardItem::new_string(ssh_tunnel_example(port)));
        cx.notify();
    }

    fn run_remote(&mut self, work: RemoteWork, reconcile: bool, cx: &mut Context<Self>) {
        if self.state.saving || self.state.settings.is_none() {
            return;
        }
        self.state.saving = true;
        self.revision = self.revision.wrapping_add(1);
        self.state.remote_error = None;
        self.state.remote_token_copied = false;
        cx.notify();
        let generation = self.generation;
        let config_dir = self.config_dir.clone();
        let host = McpEndpointHost::from_app(cx);
        cx.spawn(async move |this, cx| {
            let result = run_blocking(move || run_remote_work(&config_dir, work)).await;
            let (outcome, reconcile_error, status) = match result {
                Ok(outcome) => {
                    let (error, status) = remote_outcome(host, reconcile).await;
                    (Ok(outcome), error, status)
                }
                Err(error) => (Err(error), None, None),
            };
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.state.saving = false;
                this.state.remote_error = reconcile_error;
                match outcome {
                    Ok(RemoteOutcome::Enabled(settings, preview)) => {
                        this.state.settings = Some(settings);
                        this.state.remote_token_preview = preview;
                    }
                    Ok(RemoteOutcome::Port(settings, port)) => {
                        this.state.settings = Some(settings);
                        if let Some(remote) = this.remote_port.as_mut() {
                            remote.synced = port;
                        }
                    }
                    Ok(RemoteOutcome::Token(preview, clipboard, copied)) => {
                        if let Some(token) = clipboard {
                            cx.write_to_clipboard(ClipboardItem::new_string(token));
                        }
                        this.state.remote_token_preview = Some(preview);
                        this.state.remote_token_copied = copied;
                    }
                    Err(error) => this.state.remote_error = Some(error),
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
