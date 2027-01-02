//! The Port Forwarding editor's draft rule and its field validation.
//!
//! The draft keeps the ports as typed, so a half-typed value never becomes a
//! silent zero, and only a complete draft becomes a rule the core accepts.
//! Editing keeps the rule's id, while a new draft mints one when it is created
//! so a save retried after an error updates the same rule instead of adding a
//! second one.

use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::tunnel::types::{TunnelKind, TunnelRule};

/// The loopback address a new draft listens on and forwards to.
pub const DEFAULT_HOST: &str = "127.0.0.1";

/// The field that stopped a draft from becoming a rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TunnelDraftError {
    /// No name was typed.
    Name,
    /// No saved SSH host was chosen.
    Profile,
    /// No listen address was typed.
    BindAddress,
    /// The listen port is empty, not a number, or outside 1-65535.
    BindPort,
    /// No destination host was typed for a local or remote forward.
    TargetHost,
    /// The destination port is empty, not a number, or outside 1-65535.
    TargetPort,
    /// The core rejected the rule for a reason the form has no control for.
    Core(String),
}

impl TunnelDraftError {
    /// The catalogue key of the message shown under the offending field.
    pub fn message_key(&self) -> Option<TranslationKey> {
        Some(match self {
            Self::Name => keys::tunnels::ERROR_NAME_REQUIRED,
            Self::Profile => keys::tunnels::ERROR_HOST_REQUIRED,
            Self::BindAddress => keys::tunnels::ERROR_BIND_HOST_REQUIRED,
            Self::BindPort => keys::tunnels::ERROR_BIND_PORT_INVALID,
            Self::TargetHost => keys::tunnels::ERROR_DEST_HOST_REQUIRED,
            Self::TargetPort => keys::tunnels::ERROR_DEST_PORT_INVALID,
            Self::Core(_) => return None,
        })
    }

    /// The core's own message, for a rule the form cannot point at a field.
    pub fn message(&self) -> Option<&str> {
        match self {
            Self::Core(message) => Some(message),
            _ => None,
        }
    }
}

/// One unsaved rule, one field per control of the create and edit dialogs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TunnelRuleDraft {
    /// The rule being edited, `None` while creating one.
    pub editing_id: Option<String>,
    pub name: String,
    pub profile_id: String,
    pub kind: TunnelKind,
    /// The interface to listen on: this device for local and dynamic rules,
    /// the server for remote ones.
    pub bind_address: String,
    pub bind_port_text: String,
    /// The forward destination, unused for `Dynamic`.
    pub target_host: String,
    pub target_port_text: String,
    pub auto_start: bool,
    /// The id a new rule is saved under, minted once per draft.
    new_id: String,
}

impl TunnelRuleDraft {
    /// A blank local forward, listening on the loopback address and
    /// forwarding to it as the dialog's placeholders suggest.
    pub fn for_new(default_profile_id: Option<String>) -> Self {
        Self {
            editing_id: None,
            name: String::new(),
            profile_id: default_profile_id.unwrap_or_default(),
            kind: TunnelKind::Local,
            bind_address: DEFAULT_HOST.to_string(),
            bind_port_text: String::new(),
            target_host: DEFAULT_HOST.to_string(),
            target_port_text: String::new(),
            auto_start: false,
            new_id: new_rule_id(),
        }
    }

    /// Wildcard listeners are reachable through the server's own loopback.
    pub(super) fn for_listener(profile: Option<String>, endpoint: std::net::SocketAddr) -> Self {
        let mut draft = Self::for_new(profile);
        draft.name = format!("TCP {endpoint}");
        draft.target_host = match endpoint.ip() {
            std::net::IpAddr::V4(ip) if ip.is_unspecified() => "127.0.0.1".into(),
            std::net::IpAddr::V6(ip) if ip.is_unspecified() => "::1".into(),
            ip => ip.to_string(),
        };
        draft.target_port_text = endpoint.port().to_string();
        draft.bind_port_text = draft.target_port_text.clone();
        draft
    }

    /// The draft that edits `rule` in place.
    pub fn for_edit(rule: &TunnelRule) -> Self {
        let dynamic = rule.kind == TunnelKind::Dynamic;
        Self {
            editing_id: Some(rule.id.clone()),
            name: rule.name.clone(),
            profile_id: rule.profile_id.clone(),
            kind: rule.kind,
            bind_address: rule.bind_host.clone(),
            bind_port_text: port_text(rule.bind_port),
            target_host: if dynamic {
                String::new()
            } else {
                rule.dest_host.clone()
            },
            target_port_text: if dynamic {
                String::new()
            } else {
                port_text(rule.dest_port)
            },
            auto_start: rule.auto_start,
            new_id: new_rule_id(),
        }
    }

    /// Whether the draft edits an existing rule.
    pub fn is_editing(&self) -> bool {
        self.editing_id.is_some()
    }

    /// Builds the rule to save, or the field that still needs an answer.
    ///
    /// A dynamic forward has no destination at all, matching what the core's
    /// own validation expects.
    pub fn to_rule(&self) -> Result<TunnelRule, TunnelDraftError> {
        if self.name.trim().is_empty() {
            return Err(TunnelDraftError::Name);
        }
        if self.profile_id.trim().is_empty() {
            return Err(TunnelDraftError::Profile);
        }
        if self.bind_address.trim().is_empty() {
            return Err(TunnelDraftError::BindAddress);
        }
        let bind_port = parse_port(&self.bind_port_text).ok_or(TunnelDraftError::BindPort)?;
        let (dest_host, dest_port) = if self.kind == TunnelKind::Dynamic {
            (String::new(), 0)
        } else {
            let target_host = self.target_host.trim();
            if target_host.is_empty() {
                return Err(TunnelDraftError::TargetHost);
            }
            let target_port =
                parse_port(&self.target_port_text).ok_or(TunnelDraftError::TargetPort)?;
            (target_host.to_string(), target_port)
        };
        let mut rule = TunnelRule {
            id: self
                .editing_id
                .clone()
                .unwrap_or_else(|| self.new_id.clone()),
            name: self.name.trim().to_string(),
            profile_id: self.profile_id.trim().to_string(),
            kind: self.kind,
            bind_host: self.bind_address.trim().to_string(),
            bind_port,
            dest_host,
            dest_port,
            auto_start: self.auto_start,
        };
        rule.validate().map_err(TunnelDraftError::Core)?;
        Ok(rule)
    }
}

/// Parses a port field the way the dialog means it: whole digits in range.
pub fn parse_port(text: &str) -> Option<u16> {
    let trimmed = text.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    trimmed
        .parse::<u32>()
        .ok()
        .filter(|port| (1..=65535).contains(port))
        .map(|port| port as u16)
}

/// A port as the editor's text field shows it; the core's zero means "unset".
fn port_text(port: u16) -> String {
    if port == 0 {
        String::new()
    } else {
        port.to_string()
    }
}

fn new_rule_id() -> String {
    format!("tunnel-{}", uuid::Uuid::new_v4())
}

#[cfg(test)]
mod tests;
