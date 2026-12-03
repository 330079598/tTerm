//! The proxies page's asynchronous work: loading, saving, deleting and the
//! device default.
//!
//! Every core call runs on the shared runtime. A result is applied only while
//! the page is still open and belongs to its latest generation, so reopening
//! the page never shows a list an older visit loaded.

use gpui_kit::{Context, Window};
use tterm_core::proxy::ProxyServerEntry;
use tterm_core::proxy::SaveProxyInput;
use tterm_core::proxy::forms::ProxyDraftError;

use super::ProxySetting;
use super::actions;

/// A task that never reported a result, so the page still shows an error.
fn task_stopped(error: impl std::fmt::Display) -> String {
    format!("The proxy task stopped before it reported a result: {error}")
}

impl ProxySetting {
    /// Reads every saved server and whether it has a saved password.
    pub(super) fn load(&mut self, cx: &mut Context<Self>) {
        let generation = self.generation;
        let secrets = self.services.shared.secrets.clone();
        let task = self
            .services
            .shared
            .runtime
            .spawn(actions::load_proxies(secrets));
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or_else(|error| Err(task_stopped(error)));
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation || !this.open {
                    return;
                }
                this.state.loaded = true;
                match result {
                    Ok(servers) => {
                        this.state.servers = servers;
                        this.state.load_error = None;
                    }
                    Err(error) => this.state.load_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Validates the open editor and saves it, keeping the dialog and draft
    /// when the service reports an error.
    pub(super) fn submit_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.saving || self.editor.is_none() {
            return;
        }
        self.sync_editor_draft(cx);
        self.state.editor_error = None;
        self.state.editor_validation_error = None;
        let submission = match self.editor.as_ref() {
            Some(editor) => editor.draft.build_submission(),
            None => return,
        };
        let (server, password, clear_password) = match submission {
            Ok(values) => values,
            Err(error) => {
                self.state.editor_validation_error = Some(error);
                self.focus_invalid_field(error, window, cx);
                cx.notify();
                return;
            }
        };
        self.state.saving = true;
        cx.notify();
        let input = SaveProxyInput {
            server,
            password,
            clear_password,
        };
        let generation = self.generation;
        let secrets = self.services.shared.secrets.clone();
        let task = self
            .services
            .shared
            .runtime
            .spawn(actions::save_proxy(secrets, input));
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or_else(|error| Err(task_stopped(error)));
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.state.saving = false;
                match result {
                    Ok(servers) => {
                        this.state.servers = servers;
                        this.state.loaded = true;
                        this.state.load_error = None;
                        this.editor = None;
                    }
                    Err(error) => this.state.editor_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn focus_invalid_field(
        &self,
        error: ProxyDraftError,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(field) = self.editor_field(error) {
            field.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    /// Counts the saved hosts a delete would leave without a proxy, then
    /// opens the confirmation dialog.
    pub(super) fn request_delete(&mut self, server: ProxyServerEntry, cx: &mut Context<Self>) {
        if self.state.deleting_id.is_some() || self.state.pending_delete.is_some() {
            return;
        }
        let generation = self.generation;
        let task = self
            .services
            .shared
            .runtime
            .spawn(actions::prepare_delete(server));
        cx.spawn(async move |this, cx| {
            let Ok(pending) = task.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation || !this.open {
                    return;
                }
                this.state.delete_error = None;
                this.state.pending_delete = Some(pending);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn cancel_delete(&mut self, cx: &mut Context<Self>) {
        self.state.pending_delete = None;
        self.state.delete_error = None;
        cx.notify();
    }

    /// Deletes the proxy the confirmation names and clears the device default
    /// when it named that proxy.
    pub(super) fn confirm_delete(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.state.pending_delete.take() else {
            return;
        };
        if self.state.deleting_id.is_some() {
            self.state.pending_delete = Some(pending);
            return;
        }
        let id = pending.server.server.id.clone();
        let was_default = self.state.default_proxy_id == id;
        self.state.deleting_id = Some(id.clone());
        self.state.delete_error = None;
        cx.notify();
        let generation = self.generation;
        let secrets = self.services.shared.secrets.clone();
        let task =
            self.services
                .shared
                .runtime
                .spawn(actions::delete_proxy(secrets, id, was_default));
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or_else(|error| Err(task_stopped(error)));
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.state.deleting_id = None;
                match result {
                    Ok((servers, clear_default)) => {
                        this.state.servers = servers;
                        this.state.loaded = true;
                        this.state.load_error = None;
                        if clear_default {
                            this.clear_default_after_delete(cx);
                        }
                    }
                    Err(error) => this.state.delete_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn clear_default_after_delete(&mut self, cx: &mut Context<Self>) {
        let generation = self.generation;
        let task = actions::set_default_proxy(&self.config, String::new(), cx);
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                match result {
                    Ok(()) => {
                        this.state.default_proxy_id =
                            this.config.read(cx).config().default_proxy_id.clone();
                    }
                    Err(error) => this.state.default_save_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Saves `id` as this device's default and keeps the previous value when
    /// the write fails.
    pub(super) fn choose_default_proxy(&mut self, id: String, cx: &mut Context<Self>) {
        if self.state.default_saving || id == self.state.default_proxy_id {
            return;
        }
        self.state.default_saving = true;
        self.state.default_save_error = None;
        cx.notify();
        let generation = self.generation;
        let task = actions::set_default_proxy(&self.config, id, cx);
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.state.default_saving = false;
                match result {
                    Ok(()) => {
                        this.state.default_proxy_id =
                            this.config.read(cx).config().default_proxy_id.clone();
                        this.state.default_save_error = None;
                    }
                    Err(error) => this.state.default_save_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
