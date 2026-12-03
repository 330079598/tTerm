//! The editable fields of one proxy server, mirroring the web client's dialog.

use tterm_core::proxy::ProxyKind;
use tterm_core::proxy::choices::default_proxy_port;
use tterm_core::proxy::forms::{ProxyDraft, ProxyDraftError, validate_proxy_draft};
use tterm_core::proxy::{ProxyServer, ProxyServerEntry};
use uuid::Uuid;

/// One proxy server's fields, as typed into the editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyEditorDraft {
    /// The server being edited; `None` while adding one.
    pub(crate) editing_id: Option<String>,
    pub(crate) name: String,
    pub(crate) kind: ProxyKind,
    pub(crate) host: String,
    pub(crate) port_text: String,
    pub(crate) username: String,
    pub(crate) password: String,
    /// Whether a password is already saved for the server's user.
    pub(crate) saved_password: bool,
    /// Whether saving removes the saved password.
    pub(crate) clear_password: bool,
    pub(crate) command: String,
}

impl Default for ProxyEditorDraft {
    /// The fields an empty "add proxy" editor starts with.
    fn default() -> Self {
        Self {
            editing_id: None,
            name: String::new(),
            kind: ProxyKind::Socks5,
            host: "127.0.0.1".to_owned(),
            port_text: default_proxy_port(ProxyKind::Socks5)
                .unwrap_or_default()
                .to_string(),
            username: String::new(),
            password: String::new(),
            saved_password: false,
            clear_password: false,
            command: String::new(),
        }
    }
}

impl ProxyEditorDraft {
    /// Starts the editor for an existing server, with an empty password field
    /// and the saved password kept unless the user removes it.
    pub fn for_edit(entry: &ProxyServerEntry) -> Self {
        let server = &entry.server;
        let is_network = server.kind != ProxyKind::Command;
        Self {
            editing_id: Some(server.id.clone()),
            name: server.name.clone(),
            kind: server.kind,
            host: if is_network {
                server.host.clone()
            } else {
                "127.0.0.1".to_owned()
            },
            port_text: if is_network {
                server.port.to_string()
            } else {
                default_proxy_port(ProxyKind::Socks5)
                    .unwrap_or_default()
                    .to_string()
            },
            username: server.username.clone().unwrap_or_default(),
            password: String::new(),
            saved_password: entry.has_password,
            clear_password: false,
            command: server.command.clone().unwrap_or_default(),
        }
    }

    /// The port after switching with the selector.
    ///
    /// An untouched usual port follows the protocol, so SOCKS5's `1080`
    /// becomes HTTP's `8080`; a typed port stays. The proxy command has no
    /// port of its own, so switching to or from it keeps what was typed.
    pub fn follow_port(
        current_kind: ProxyKind,
        current_port_text: &str,
        next_kind: ProxyKind,
    ) -> String {
        let (Some(current_default), Some(next_default)) = (
            default_proxy_port(current_kind),
            default_proxy_port(next_kind),
        ) else {
            return current_port_text.to_owned();
        };
        if current_port_text.trim() == current_default.to_string() {
            next_default.to_string()
        } else {
            current_port_text.to_owned()
        }
    }

    /// Switches the protocol, moving an untouched default port with it.
    pub fn set_kind(&mut self, next: ProxyKind) {
        self.port_text = Self::follow_port(self.kind, &self.port_text, next);
        self.kind = next;
    }

    /// The server, password change and clear flag to save, or the first field
    /// that needs fixing.
    ///
    /// The tuple is `(server, password, clear_password)`: a command proxy runs
    /// the typed command, has no address or sign-in, and replaces any saved
    /// password with none.
    pub fn build_submission(&self) -> Result<(ProxyServer, Option<String>, bool), ProxyDraftError> {
        let port = parsed_port(&self.port_text);
        let is_command = self.kind == ProxyKind::Command;
        let draft = ProxyDraft {
            name: self.name.trim().to_owned(),
            kind: self.kind,
            host: if is_command {
                String::new()
            } else {
                self.host.trim().to_owned()
            },
            port: if is_command { 0 } else { port },
            command: is_command.then(|| self.command.trim().to_owned()),
        };
        if let Some(error) = validate_proxy_draft(&draft) {
            return Err(error);
        }
        let id = self
            .editing_id
            .clone()
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        if is_command {
            return Ok((
                ProxyServer {
                    id,
                    name: draft.name,
                    kind: self.kind,
                    host: String::new(),
                    port: 0,
                    username: None,
                    command: draft.command,
                },
                None,
                true,
            ));
        }
        Ok((
            ProxyServer {
                id,
                name: draft.name,
                kind: self.kind,
                host: draft.host,
                port: u16::try_from(port).unwrap_or_default(),
                username: (!self.username.trim().is_empty())
                    .then(|| self.username.trim().to_owned()),
                command: None,
            },
            (!self.password.is_empty()).then(|| self.password.clone()),
            self.clear_password,
        ))
    }
}

/// The port as typed, or `0` for anything that is not only digits so the
/// shared validator reports it.
fn parsed_port(text: &str) -> i64 {
    let trimmed = text.trim();
    if trimmed.is_empty() || !trimmed.chars().all(|character| character.is_ascii_digit()) {
        return 0;
    }
    trimmed.parse::<i64>().unwrap_or(0)
}
