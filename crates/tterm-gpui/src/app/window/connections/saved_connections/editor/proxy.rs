//! The saved SSH connection editor's proxy picker.
//!
//! Opening the editor reads the saved proxies and this device's default proxy
//! once, off the UI thread, and remembers the choice while the rows load. A
//! choice that names a proxy which was deleted after the profile was saved is
//! kept and called out rather than silently replaced with the default.

use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, Role, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;
use tterm_core::proxy::{ProxyChoice, ProxyKind, ProxyServer};
use tterm_core::services::AppServices;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::super::SavedConnectionsUi;
use super::state::Editor;
use super::view::section_label;

/// The box that holds the proxy options.
pub(super) const PROXY_SECTION_ID: &str = "saved-connections-editor-proxy";
/// The option that follows this device's default proxy.
pub(super) const PROXY_DEFAULT_ID: &str = "saved-connections-editor-proxy-default";
/// The option that bypasses every proxy.
pub(super) const PROXY_DIRECT_ID: &str = "saved-connections-editor-proxy-direct";
/// The hint under the proxy options.
pub(super) const PROXY_HINT_ID: &str = "saved-connections-editor-proxy-hint";
/// The warning shown when the chosen proxy was deleted.
pub(super) const PROXY_DELETED_HINT_ID: &str = "saved-connections-editor-proxy-deleted-hint";
/// The note that no proxy exists yet.
pub(super) const PROXY_EMPTY_HINT_ID: &str = "saved-connections-editor-proxy-empty-hint";

const SERVER_PREFIX: &str = "saved-connections-editor-proxy-server-";

/// The debug selector of one saved proxy's option.
pub(super) fn proxy_server_id(id: &str) -> String {
    format!("{SERVER_PREFIX}{id}")
}

/// The saved proxies and default proxy one editor read.
#[derive(Clone)]
pub(super) struct EditorProxies {
    pub(super) servers: Vec<ProxyServer>,
    pub(super) default_proxy_id: String,
}

/// The proxy choice the open editor holds, with the list it was chosen from.
pub(crate) struct ProxyEditorState {
    servers: Vec<ProxyServer>,
    default_proxy_id: String,
    choice: ProxyChoice,
    /// Whether the list was read successfully; a failed read cannot tell a
    /// deleted proxy from one that was never loaded.
    loaded: bool,
    #[cfg(test)]
    injected_editor_proxies: Option<Result<EditorProxies, String>>,
}

impl Default for ProxyEditorState {
    fn default() -> Self {
        Self {
            servers: Vec::new(),
            default_proxy_id: String::new(),
            choice: ProxyChoice::Default,
            loaded: false,
            #[cfg(test)]
            injected_editor_proxies: None,
        }
    }
}

impl ProxyEditorState {
    /// The proxy the form will save.
    pub(super) fn choice(&self) -> &ProxyChoice {
        &self.choice
    }

    /// Takes the choice a loaded draft holds; the list loads independently.
    pub(super) fn set_choice(&mut self, choice: ProxyChoice) {
        self.choice = choice;
    }

    /// Every saved proxy the picker offers.
    pub(super) fn servers(&self) -> &[ProxyServer] {
        &self.servers
    }

    /// Whether the saved proxies were read.
    pub(super) fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// This device's default proxy id, empty when none is set.
    pub(super) fn default_proxy_id(&self) -> &str {
        &self.default_proxy_id
    }

    /// The saved proxy the default names, when it still exists.
    pub(super) fn default_server(&self) -> Option<&ProxyServer> {
        self.servers
            .iter()
            .find(|server| server.id == self.default_proxy_id)
    }

    /// The id of the chosen proxy once it is known to be gone.
    pub(super) fn missing_server_id(&self) -> Option<&str> {
        if !self.loaded {
            return None;
        }
        match &self.choice {
            ProxyChoice::Server { id }
                if !self.servers.iter().any(|server| server.id == id.as_str()) =>
            {
                Some(id.as_str())
            }
            _ => None,
        }
    }

    /// Applies one read without touching the choice already in the form.
    pub(super) fn finish_load(&mut self, result: Result<EditorProxies, String>) {
        #[cfg(test)]
        let result = self.injected_editor_proxies.clone().unwrap_or(result);
        match result {
            Ok(proxies) => {
                self.servers = proxies.servers;
                self.default_proxy_id = proxies.default_proxy_id;
                self.loaded = true;
            }
            Err(message) => {
                eprintln!("tterm-gpui: failed to read the saved proxies: {message}");
                self.servers.clear();
                self.default_proxy_id.clear();
                self.loaded = false;
            }
        }
    }
}

/// Reads the saved proxies and the default proxy id the picker needs.
pub(super) async fn load_editor_proxies(services: &AppServices) -> Result<EditorProxies, String> {
    let servers = super::super::profile::load_proxies(services).await?;
    let default_proxy_id = services
        .shared
        .runtime
        .spawn_blocking(|| {
            tterm_core::config::load_config_file()
                .map(|config| config.default_proxy_id)
                .unwrap_or_default()
        })
        .await
        .map_err(|error| format!("Failed to read the default proxy: {error}"))?;
    Ok(EditorProxies {
        servers,
        default_proxy_id,
    })
}

impl SavedConnectionsUi {
    /// Starts the one read that fills the proxy options, ignoring a read that
    /// finishes after the editor was replaced.
    pub(super) fn start_editor_proxies(
        &mut self,
        generation: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(test)]
        if let Some(result) = self
            .editor
            .as_ref()
            .and_then(|editor| editor.proxy.injected_editor_proxies.clone())
        {
            self.finish_editor_proxies_load(generation, result, cx);
            return;
        }
        let services = Arc::clone(&self.services);
        cx.spawn_in(window, async move |this, cx| {
            let result = load_editor_proxies(services.as_ref()).await;
            let _ = cx.update(|_, app| {
                let _ = this.update(app, |this, cx| {
                    this.finish_editor_proxies_load(generation, result, cx);
                });
            });
        })
        .detach();
    }

    fn finish_editor_proxies_load(
        &mut self,
        generation: u64,
        result: Result<EditorProxies, String>,
        cx: &mut Context<Self>,
    ) {
        if !self.open || generation != self.editor_generation {
            return;
        }
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        editor.proxy.finish_load(result);
        cx.notify();
    }

    /// The proxy box: the default, direct, every saved proxy and its hint.
    pub(crate) fn editor_proxy_section(
        &self,
        cx: &mut Context<Self>,
        editor: &Editor,
    ) -> Stateful<Div> {
        let theme = self.theme;
        let proxy = &editor.proxy;
        let disabled = editor.saving;
        let default_label = match proxy.default_server() {
            Some(server) => self.text_with(
                cx,
                keys::proxies::FIELD_USE_DEFAULT_NAMED,
                &[("name", ArgumentValue::Text(&server.name))],
            ),
            None => self.text(cx, keys::proxies::FIELD_USE_DEFAULT),
        };
        let mut options = div()
            .flex()
            .flex_wrap()
            .gap(px(6.0))
            .child(self.proxy_option(
                cx,
                PROXY_DEFAULT_ID.to_string(),
                default_label,
                ProxyChoice::Default,
                disabled,
            ))
            .child(self.proxy_option(
                cx,
                PROXY_DIRECT_ID.to_string(),
                self.text(cx, keys::proxies::FIELD_DIRECT),
                ProxyChoice::Direct,
                disabled,
            ));
        for server in proxy.servers() {
            let choice = ProxyChoice::Server {
                id: server.id.clone(),
            };
            options = options.child(self.proxy_option(
                cx,
                proxy_server_id(&server.id),
                proxy_server_label(server),
                choice,
                disabled,
            ));
        }
        if let Some(id) = proxy.missing_server_id() {
            options = options.child(
                button(
                    proxy_server_id(id),
                    self.text(cx, keys::proxies::FIELD_DELETED_OPTION),
                    Variant::Destructive,
                    ButtonSize::Xs,
                    ButtonState {
                        disabled: true,
                        ..ButtonState::default()
                    },
                    theme,
                )
                .debug_selector({
                    let selector = proxy_server_id(id);
                    move || selector.clone()
                })
                .role(Role::Button)
                .aria_label(self.text(cx, keys::proxies::FIELD_DELETED_OPTION))
                .aria_selected(true),
            );
        }
        let mut column = div()
            .id(PROXY_SECTION_ID)
            .debug_selector(|| PROXY_SECTION_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(6.0))
            .p(px(8.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(theme.colors.border, 1.0))
            .child(section_label(
                theme,
                self.text(cx, keys::proxies::FIELD_LABEL),
            ))
            .child(options);
        if proxy.missing_server_id().is_some() {
            column = column.child(destructive_hint_line(
                PROXY_DELETED_HINT_ID,
                self.text(cx, keys::proxies::FIELD_DELETED_HINT),
                theme,
            ));
        } else {
            column = column.child(hint_line(PROXY_HINT_ID, self.proxy_hint(cx, proxy), theme));
        }
        if proxy.is_loaded() && proxy.servers().is_empty() {
            column = column.child(hint_line(
                PROXY_EMPTY_HINT_ID,
                self.text(cx, keys::proxies::FIELD_EMPTY_HINT),
                theme,
            ));
        }
        column
    }

    /// One proxy option button, selected when the form chooses it.
    fn proxy_option(
        &self,
        cx: &mut Context<Self>,
        id: String,
        label: String,
        choice: ProxyChoice,
        disabled: bool,
    ) -> Stateful<Div> {
        let theme = self.theme;
        let selected = self
            .editor
            .as_ref()
            .is_some_and(|editor| editor.proxy.choice() == &choice);
        let selector = id.clone();
        let aria_label = label.clone();
        button(
            id,
            label,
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
        .aria_label(aria_label)
        .aria_selected(selected)
        .when(!disabled, |control| {
            control.on_click(cx.listener(move |this, _, _, cx| {
                this.set_editor_proxy(choice.clone(), cx);
            }))
        })
    }

    /// The explanation under the options for the current choice.
    fn proxy_hint(&self, cx: &App, proxy: &ProxyEditorState) -> String {
        match proxy.choice() {
            ProxyChoice::Default => match proxy.default_server() {
                Some(server) => self.text_with(
                    cx,
                    keys::proxies::FIELD_DEFAULT_HINT,
                    &[("name", ArgumentValue::Text(&server.name))],
                ),
                None if !proxy.default_proxy_id().is_empty() && proxy.is_loaded() => {
                    self.text(cx, keys::proxies::FIELD_DEFAULT_MISSING_HINT)
                }
                None => self.text(cx, keys::proxies::FIELD_NO_DEFAULT_HINT),
            },
            _ => self.text(cx, keys::proxies::FIELD_FIRST_HOP_HINT),
        }
    }

    /// Chooses the default proxy, direct or one saved proxy for this host.
    pub(super) fn set_editor_proxy(&mut self, choice: ProxyChoice, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.loading || editor.load_failed || editor.saving {
            return;
        }
        editor.proxy.set_choice(choice);
        editor.error = None;
        cx.notify();
    }

    /// Fills the proxy list without a database, once the editor is open.
    #[cfg(test)]
    pub(super) fn set_editor_proxies_for_test(
        &mut self,
        default_proxy_id: &str,
        servers: Vec<ProxyServer>,
        cx: &mut Context<Self>,
    ) {
        let generation = self.editor_generation;
        if let Some(editor) = self.editor.as_mut() {
            editor.proxy.injected_editor_proxies = Some(Ok(EditorProxies {
                servers,
                default_proxy_id: default_proxy_id.to_string(),
            }));
        }
        self.finish_editor_proxies_load(generation, Err(String::new()), cx);
    }

    /// The label the Default option shows, so a test can read the default
    /// proxy's name without inspecting the rendered button.
    #[cfg(test)]
    pub(super) fn proxy_default_label_for_test(&self, cx: &App) -> Option<String> {
        let editor = self.editor.as_ref()?;
        let proxy = &editor.proxy;
        Some(match proxy.default_server() {
            Some(server) => self.text_with(
                cx,
                keys::proxies::FIELD_USE_DEFAULT_NAMED,
                &[("name", ArgumentValue::Text(&server.name))],
            ),
            None => self.text(cx, keys::proxies::FIELD_USE_DEFAULT),
        })
    }
}

/// How an option names one saved proxy: `name (host:port)` or `name (command)`.
fn proxy_server_label(server: &ProxyServer) -> String {
    if server.kind == ProxyKind::Command {
        let command = server.command.as_deref().unwrap_or_default();
        return format!("{} ({command})", server.name);
    }
    format!("{} ({}:{})", server.name, server.host, server.port)
}

/// A plain explanation under the proxy options.
fn hint_line(id: &'static str, text: String, theme: Theme) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .aria_label(text.clone())
        .text_size(px(12.0))
        .text_color(hsla(theme.colors.muted_foreground, 1.0))
        .child(text)
}

/// A warning under the proxy options, such as a proxy that is gone.
fn destructive_hint_line(id: &'static str, text: String, theme: Theme) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .aria_label(text.clone())
        .role(Role::Alert)
        .text_size(px(12.0))
        .text_color(hsla(theme.colors.destructive, 1.0))
        .child(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_option_names_either_the_endpoint_or_the_command() {
        let server = ProxyServer {
            id: "office".to_string(),
            name: "Office".to_string(),
            kind: ProxyKind::Http,
            host: "10.0.0.1".to_string(),
            port: 8080,
            username: None,
            command: None,
        };
        assert_eq!(proxy_server_label(&server), "Office (10.0.0.1:8080)");
        let command = ProxyServer {
            kind: ProxyKind::Command,
            command: Some("ssh -W %h:%p jump".to_string()),
            ..server
        };
        assert_eq!(proxy_server_label(&command), "Office (ssh -W %h:%p jump)");
    }
}
