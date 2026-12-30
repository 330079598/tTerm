//! MCP audit loading, filtering, pagination, retention, clear and export.

use std::collections::HashSet;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Window};
use tterm_core::i18n::keys;
use tterm_core::mcp::audit::store::list;
use tterm_core::mcp::audit::{AuditFilter, AuditResult};
use tterm_platform::native::run_blocking;

use super::McpSetting;
use super::audit_table::non_empty;
use super::operations::save_audit_settings;
use super::state::AuditInputs;

fn write_retention_text(
    input: &Entity<InputState>,
    value: u32,
    window: &mut Window,
    cx: &mut Context<McpSetting>,
) {
    input.update(cx, |state, cx| {
        state.set_value(value.to_string(), window, cx)
    });
}

impl McpSetting {
    pub(super) fn ensure_audit_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.audit_inputs.is_some() {
            return;
        }
        let saved = self
            .state
            .settings
            .as_ref()
            .map_or(30, |settings| settings.audit.retention_days);
        let host = cx.new(|cx| InputState::new(window, cx));
        let client = cx.new(|cx| InputState::new(window, cx));
        let retention = cx.new(|cx| InputState::new(window, cx));
        write_retention_text(&retention, saved, window, cx);
        let host_sub = cx.subscribe_in(&host, window, move |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.apply_audit_filters(cx);
            }
        });
        let client_sub = cx.subscribe_in(
            &client,
            window,
            move |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.apply_audit_filters(cx);
                }
            },
        );
        let retention_sub = cx.subscribe_in(
            &retention,
            window,
            move |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.commit_retention(window, cx);
                }
            },
        );
        self.input_events
            .extend([host_sub, client_sub, retention_sub]);
        self.audit_inputs = Some(AuditInputs {
            host,
            client,
            retention,
            retention_synced: saved,
        });
    }

    pub(super) fn sync_audit_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.saving {
            return;
        }
        let Some(saved) = self
            .state
            .settings
            .as_ref()
            .map(|settings| settings.audit.retention_days)
        else {
            return;
        };
        let Some(inputs) = self.audit_inputs.as_mut() else {
            return;
        };
        if inputs.retention_synced == saved {
            return;
        }
        inputs.retention_synced = saved;
        let input = inputs.retention.clone();
        write_retention_text(&input, saved, window, cx);
    }

    pub(crate) fn load_audit(&mut self, cx: &mut Context<Self>) {
        self.apply_audit_filters(cx);
    }

    pub(crate) fn apply_audit_filters(&mut self, cx: &mut Context<Self>) {
        let filter = self.current_audit_filter(cx, 0);
        self.query_audit(filter, cx);
    }

    fn current_audit_filter(&self, cx: &App, offset: u32) -> AuditFilter {
        let (host, client) = match self.audit_inputs.as_ref() {
            Some(inputs) => (
                inputs.host.read(cx).value().to_string(),
                inputs.client.read(cx).value().to_string(),
            ),
            None => (String::new(), String::new()),
        };
        AuditFilter {
            host: non_empty(host),
            client: non_empty(client),
            result: self.state.audit_result_filter,
            remote_only: self.state.audit_remote_only,
            offset,
        }
    }

    pub(super) fn set_audit_result_filter(
        &mut self,
        result: Option<AuditResult>,
        cx: &mut Context<Self>,
    ) {
        self.state.audit_result_filter = result;
        self.apply_audit_filters(cx);
    }

    /// Flips the remote-only filter and reloads the audit log from page zero.
    pub(crate) fn toggle_audit_remote_only(&mut self, cx: &mut Context<Self>) {
        self.state.audit_remote_only = !self.state.audit_remote_only;
        self.apply_audit_filters(cx);
    }

    fn query_audit(&mut self, filter: AuditFilter, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        let filter = AuditFilter {
            remote_only: self.state.audit_remote_only,
            offset: 0,
            ..filter
        };
        let generation = self.generation;
        self.audit_query = self.audit_query.wrapping_add(1);
        let query_id = self.audit_query;
        self.state.audit_loading = true;
        self.state.audit_load_error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result =
                run_blocking(move || tterm_core::db::read(|connection| list(connection, &filter)))
                    .await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation || this.audit_query != query_id {
                    return;
                }
                this.state.audit_loading = false;
                this.state.audit_loaded = true;
                match result {
                    Ok(page) => {
                        this.state.audit_rows = page.rows;
                        this.state.audit_total = page.total;
                        this.state.audit_load_error = None;
                    }
                    Err(error) => this.state.audit_load_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Appends the next audit page using the current filter, skipping duplicates.
    pub(crate) fn load_more_audit(&mut self, cx: &mut Context<Self>) {
        if !self.open || self.state.audit_loading {
            return;
        }
        if (self.state.audit_rows.len() as u64) >= self.state.audit_total {
            return;
        }
        let offset = u32::try_from(self.state.audit_rows.len()).unwrap_or(u32::MAX);
        let filter = self.current_audit_filter(cx, offset);
        let generation = self.generation;
        self.audit_query = self.audit_query.wrapping_add(1);
        let query_id = self.audit_query;
        self.state.audit_loading = true;
        self.state.audit_load_error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result =
                run_blocking(move || tterm_core::db::read(|connection| list(connection, &filter)))
                    .await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation || this.audit_query != query_id {
                    return;
                }
                this.state.audit_loading = false;
                this.state.audit_loaded = true;
                match result {
                    Ok(page) => {
                        let mut known: HashSet<i64> =
                            this.state.audit_rows.iter().map(|row| row.id).collect();
                        let fresh = page.rows.into_iter().filter(|row| known.insert(row.id));
                        this.state.audit_rows.extend(fresh);
                        this.state.audit_total = page.total;
                        this.state.audit_load_error = None;
                    }
                    Err(error) => this.state.audit_load_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn commit_retention(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.saving {
            return;
        }
        let Some(current) = self.state.settings.clone() else {
            return;
        };
        let Some(input) = self
            .audit_inputs
            .as_ref()
            .map(|inputs| inputs.retention.clone())
        else {
            return;
        };
        let saved = current.audit.retention_days;
        let draft = input.read(cx).value().trim().to_string();
        let Ok(parsed) = draft.parse::<u32>() else {
            write_retention_text(&input, saved, window, cx);
            if let Some(inputs) = self.audit_inputs.as_mut() {
                inputs.retention_synced = saved;
            }
            return;
        };
        write_retention_text(&input, parsed, window, cx);
        if let Some(inputs) = self.audit_inputs.as_mut() {
            inputs.retention_synced = parsed;
        }
        if parsed == saved {
            return;
        }
        self.save_retention(parsed, cx);
    }

    fn save_retention(&mut self, retention_days: u32, cx: &mut Context<Self>) {
        if self.state.saving {
            return;
        }
        self.state.saving = true;
        self.revision = self.revision.wrapping_add(1);
        self.state.save_error = None;
        cx.notify();
        let generation = self.generation;
        let config_dir = self.config_dir.clone();
        cx.spawn(async move |this, cx| {
            let result =
                run_blocking(move || save_audit_settings(&config_dir, retention_days)).await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.state.saving = false;
                match result {
                    Ok(next) => {
                        this.state.settings = Some(next);
                        this.state.save_error = None;
                    }
                    Err(error) => this.state.save_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn export_audit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.state.audit_export_error = None;
        let rows = self.state.audit_rows.clone();
        let json = match serde_json::to_string_pretty(&rows) {
            Ok(json) => json,
            Err(error) => {
                self.state.audit_export_error = Some(error.to_string());
                cx.notify();
                return;
            }
        };
        let suggested = self.text(cx, keys::mcp::AUDIT_EXPORT_FILENAME);
        let receiver = cx.prompt_for_new_path(&self.download_dir, Some(&suggested));
        let generation = self.generation;
        let open = self.open;
        cx.spawn_in(window, async move |this, cx| {
            let selected = match receiver.await {
                Ok(Ok(Some(path))) => Some(path),
                _ => None,
            };
            let Some(path) = selected else {
                return;
            };
            let written = run_blocking(move || {
                std::fs::write(&path, json).map_err(|error| error.to_string())
            })
            .await;
            let _ = cx.update(|_, app| {
                let _ = this.update(app, |this, cx| {
                    if !open || !this.open || this.generation != generation {
                        return;
                    }
                    match written {
                        Ok(()) => this.state.audit_export_error = None,
                        Err(error) => this.state.audit_export_error = Some(error),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }
}
