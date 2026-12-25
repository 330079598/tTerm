//! The create and edit dialog's draft and its text inputs.
//!
//! Every field is a real [`InputState`] entity, created when the dialog opens
//! and dropped when it closes. The draft mirrors the inputs on every change so
//! validation and the kind chips read one copy of the form.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Subscription, Window};
use tterm_core::tunnel::types::TunnelKind;

use super::draft::{TunnelDraftError, TunnelRuleDraft};
use super::view::TunnelPageView;

/// The port a SOCKS5 forward listens on when its field is still blank.
pub(super) const DYNAMIC_DEFAULT_PORT: u16 = 1080;

/// The text inputs of one create or edit dialog.
pub(super) struct TunnelEditorInputs {
    pub(super) name: Entity<InputState>,
    pub(super) bind_address: Entity<InputState>,
    pub(super) bind_port: Entity<InputState>,
    pub(super) target_host: Entity<InputState>,
    pub(super) target_port: Entity<InputState>,
}

/// The open create or edit dialog: its draft, inputs and change subscriptions.
pub(super) struct TunnelEditorState {
    pub(super) draft: TunnelRuleDraft,
    pub(super) inputs: TunnelEditorInputs,
    /// The field validation stopped the last save on.
    pub(super) error: Option<TunnelDraftError>,
    /// The core's message for a save the service refused.
    pub(super) save_error: Option<String>,
    pub(super) saving: bool,
    _changes: Vec<Subscription>,
}

impl TunnelEditorState {
    /// Builds the dialog for `draft`, with every field showing its value.
    pub(super) fn new(
        draft: TunnelRuleDraft,
        name_placeholder: String,
        window: &mut Window,
        cx: &mut Context<TunnelPageView>,
    ) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx));
        let bind_address = cx.new(|cx| InputState::new(window, cx));
        let bind_port = cx.new(|cx| InputState::new(window, cx));
        let target_host = cx.new(|cx| InputState::new(window, cx));
        let target_port = cx.new(|cx| InputState::new(window, cx));
        name.update(cx, |input, cx| {
            input.set_value(draft.name.clone(), window, cx);
            input.set_placeholder(name_placeholder, window, cx);
        });
        bind_address.update(cx, |input, cx| {
            input.set_value(draft.bind_address.clone(), window, cx);
            input.set_placeholder("127.0.0.1", window, cx);
        });
        bind_port.update(cx, |input, cx| {
            input.set_value(draft.bind_port_text.clone(), window, cx);
            input.set_placeholder("5432", window, cx);
        });
        target_host.update(cx, |input, cx| {
            input.set_value(draft.target_host.clone(), window, cx);
            input.set_placeholder("db.internal", window, cx);
        });
        target_port.update(cx, |input, cx| {
            input.set_value(draft.target_port_text.clone(), window, cx);
            input.set_placeholder("5432", window, cx);
        });
        let mut changes = Vec::with_capacity(5);
        for input in [&name, &bind_address, &bind_port, &target_host, &target_port] {
            changes.push(
                cx.subscribe_in(input, window, |this, _, event, _window, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.sync_editor_draft(cx);
                        cx.notify();
                    }
                }),
            );
        }
        let inputs = TunnelEditorInputs {
            name,
            bind_address,
            bind_port,
            target_host,
            target_port,
        };
        inputs.name.update(cx, |input, cx| input.focus(window, cx));
        Self {
            draft,
            inputs,
            error: None,
            save_error: None,
            saving: false,
            _changes: changes,
        }
    }

    /// Copies the input text into the draft after any field change. A field
    /// edit also clears the previous inline message, as the Tauri form does.
    pub(super) fn sync(&mut self, cx: &App) {
        self.error = None;
        let read = |input: &Entity<InputState>| input.read(cx).value().to_string();
        self.draft.name = read(&self.inputs.name);
        self.draft.bind_address = read(&self.inputs.bind_address);
        self.draft.bind_port_text = read(&self.inputs.bind_port);
        self.draft.target_host = read(&self.inputs.target_host);
        self.draft.target_port_text = read(&self.inputs.target_port);
    }

    /// Switches the forward kind, moving a blank port to the SOCKS5 default.
    pub(super) fn set_kind(
        &mut self,
        kind: TunnelKind,
        window: &mut Window,
        cx: &mut Context<TunnelPageView>,
    ) {
        if self.draft.kind == kind {
            return;
        }
        self.draft.kind = kind;
        self.error = None;
        if kind == TunnelKind::Dynamic && self.draft.bind_port_text.trim().is_empty() {
            let port = DYNAMIC_DEFAULT_PORT.to_string();
            self.draft.bind_port_text = port.clone();
            self.inputs
                .bind_port
                .update(cx, |input, cx| input.set_value(port, window, cx));
        }
    }

    pub(super) fn set_profile(&mut self, profile_id: String) {
        self.draft.profile_id = profile_id;
        self.error = None;
    }

    pub(super) fn set_auto_start(&mut self, auto_start: bool) {
        self.draft.auto_start = auto_start;
    }

    #[cfg(test)]
    pub(super) fn value(&self, field: EditorField, cx: &App) -> String {
        let input = match field {
            EditorField::Name => &self.inputs.name,
            EditorField::BindAddress => &self.inputs.bind_address,
            EditorField::BindPort => &self.inputs.bind_port,
            EditorField::TargetHost => &self.inputs.target_host,
            EditorField::TargetPort => &self.inputs.target_port,
        };
        input.read(cx).value().to_string()
    }
}

/// One editable field, so tests can read it without naming inputs.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EditorField {
    Name,
    BindAddress,
    BindPort,
    TargetHost,
    TargetPort,
}
