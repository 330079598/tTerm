//! The editor's draft and its text inputs.
//!
//! Every field is a real [`InputState`] entity, created when the dialog opens
//! and dropped when it closes. The draft mirrors the inputs on every change so
//! validation, the port auto-follow and the saved-password controls all read
//! one copy of the text.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Subscription, Window};
use tterm_core::i18n::keys;
use tterm_core::proxy::ProxyKind;
use tterm_core::proxy::ProxyServerEntry;
use tterm_core::proxy::forms::ProxyDraftError;

use super::ProxySetting;
use super::draft::ProxyEditorDraft;

/// The example command the dialog shows, as written in the reference form.
const COMMAND_PLACEHOLDER: &str = "ssh -W %h:%p bastion";

/// The translated placeholders an editor starts with.
pub(super) struct EditorPlaceholders {
    pub(crate) name: String,
    pub(crate) username: String,
    pub(crate) password: String,
}

/// The text inputs of one add/edit dialog.
pub(crate) struct ProxyEditorInputs {
    pub(crate) name: Entity<InputState>,
    pub(crate) host: Entity<InputState>,
    pub(crate) port: Entity<InputState>,
    pub(crate) username: Entity<InputState>,
    pub(crate) password: Entity<InputState>,
    pub(crate) command: Entity<InputState>,
}

/// The open add/edit dialog: its draft, inputs and change subscriptions.
pub(crate) struct ProxyEditor {
    pub(crate) draft: ProxyEditorDraft,
    pub(crate) inputs: ProxyEditorInputs,
    _changes: Vec<Subscription>,
}

impl ProxyEditor {
    fn new(
        draft: ProxyEditorDraft,
        placeholders: EditorPlaceholders,
        window: &mut Window,
        cx: &mut Context<ProxySetting>,
    ) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx));
        let host = cx.new(|cx| InputState::new(window, cx));
        let port = cx.new(|cx| InputState::new(window, cx));
        let username = cx.new(|cx| InputState::new(window, cx));
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let command = cx.new(|cx| InputState::new(window, cx));
        name.update(cx, |input, cx| {
            input.set_value(draft.name.clone(), window, cx);
            input.set_placeholder(placeholders.name, window, cx);
        });
        host.update(cx, |input, cx| {
            input.set_value(draft.host.clone(), window, cx)
        });
        port.update(cx, |input, cx| {
            input.set_value(draft.port_text.clone(), window, cx)
        });
        username.update(cx, |input, cx| {
            input.set_value(draft.username.clone(), window, cx);
            input.set_placeholder(placeholders.username, window, cx);
        });
        password.update(cx, |input, cx| {
            input.set_placeholder(placeholders.password, window, cx)
        });
        command.update(cx, |input, cx| {
            input.set_value(draft.command.clone(), window, cx);
            input.set_placeholder(COMMAND_PLACEHOLDER, window, cx);
        });
        let mut changes = Vec::new();
        for input in [&name, &host, &port, &username, &password, &command] {
            changes.push(
                cx.subscribe_in(input, window, |this, _, event, _window, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.sync_editor_draft(cx);
                        cx.notify();
                    }
                }),
            );
        }
        Self {
            draft,
            inputs: ProxyEditorInputs {
                name,
                host,
                port,
                username,
                password,
                command,
            },
            _changes: changes,
        }
    }
}

impl ProxySetting {
    /// Opens the editor on `entry`, or on a fresh proxy when it is `None`.
    pub(super) fn start_editor(
        &mut self,
        entry: Option<&ProxyServerEntry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.editor_error = None;
        self.state.editor_validation_error = None;
        let draft = match entry {
            Some(entry) => ProxyEditorDraft::for_edit(entry),
            None => ProxyEditorDraft::default(),
        };
        let placeholders = EditorPlaceholders {
            name: self.text(cx, keys::proxies::FORM_NAME_PLACEHOLDER),
            username: self.text(cx, keys::proxies::FORM_USERNAME_PLACEHOLDER),
            password: if draft.saved_password {
                self.text(cx, keys::proxies::FORM_PASSWORD_SAVED_PLACEHOLDER)
            } else {
                String::new()
            },
        };
        let editor = ProxyEditor::new(draft, placeholders, window, cx);
        editor
            .inputs
            .name
            .update(cx, |input, cx| input.focus(window, cx));
        self.editor = Some(editor);
        cx.notify();
    }

    /// Closes the editor and drops its inputs, including any typed password.
    /// Focus returns to the page so Escape and the row actions keep working.
    pub(super) fn cancel_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor = None;
        self.state.editor_error = None;
        self.state.editor_validation_error = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Copies the input text into the draft after any field change.
    pub(super) fn sync_editor_draft(&mut self, cx: &App) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let read = |input: &Entity<InputState>| input.read(cx).value().to_string();
        editor.draft.name = read(&editor.inputs.name);
        editor.draft.host = read(&editor.inputs.host);
        editor.draft.port_text = read(&editor.inputs.port);
        editor.draft.username = read(&editor.inputs.username);
        editor.draft.password = read(&editor.inputs.password);
        editor.draft.command = read(&editor.inputs.command);
        if !editor.draft.password.is_empty() {
            editor.draft.clear_password = false;
        }
    }

    /// Switches the protocol and moves an untouched default port with it.
    pub(super) fn set_editor_kind(
        &mut self,
        kind: ProxyKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_editor_draft(cx);
        let Some(editor) = &mut self.editor else {
            return;
        };
        editor.draft.set_kind(kind);
        let port = editor.draft.port_text.clone();
        editor
            .inputs
            .port
            .update(cx, |input, cx| input.set_value(port, window, cx));
        cx.notify();
    }

    /// Drops the typed and saved password and marks the removal for the save.
    pub(super) fn clear_saved_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        editor.draft.clear_password = true;
        editor.draft.password.clear();
        editor.inputs.password.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.set_placeholder("", window, cx);
        });
        cx.notify();
    }

    /// The input that owns one validation error, so the editor can focus it.
    pub(super) fn editor_field(&self, error: ProxyDraftError) -> Option<&Entity<InputState>> {
        let editor = self.editor.as_ref()?;
        Some(match error {
            ProxyDraftError::Name => &editor.inputs.name,
            ProxyDraftError::Host => &editor.inputs.host,
            ProxyDraftError::Port => &editor.inputs.port,
            ProxyDraftError::Command | ProxyDraftError::CommandToken => &editor.inputs.command,
        })
    }
}
