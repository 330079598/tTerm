//! The editor's Test Connection action, its result banner and its footer button.
//!
//! A test dials the values the form currently holds and never writes or saves
//! a profile. Its answer can arrive after the form was cancelled, saved or
//! replaced, so each request carries the editor and test generations it was
//! started with and a late answer is dropped instead of painting in a newer
//! form.

use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, Role, Stateful, Window, div};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;
use tterm_core::profiles::types::TestConnectionResult;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};

use super::super::SavedConnectionsUi;
use super::super::profile::{DEFAULT_PORT, ProfileDraft};
use super::super::view::status_line;
use super::state::{Editor, build_draft, invalid_field};

pub(super) const EDITOR_TEST_ID: &str = "saved-connections-editor-test";
pub(super) const EDITOR_TESTING_ID: &str = "saved-connections-editor-testing";
pub(super) const EDITOR_TEST_SUCCESS_ID: &str = "saved-connections-editor-test-success";
pub(super) const EDITOR_TEST_FAILURE_ID: &str = "saved-connections-editor-test-failure";

/// What the last finished test found, shown until the form closes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ConnectionTestOutcome {
    /// The endpoint answered, with the latency the service measured.
    Connected {
        target: String,
        latency_ms: Option<u64>,
    },
    /// The dial failed, with the message the service reported.
    Failed(String),
}

/// One editor's connection test: whether it runs and what it last found.
#[derive(Default)]
pub(super) struct ConnectionTestState {
    /// Invalidates an answer that arrives after a newer test or a close.
    generation: u64,
    testing: bool,
    outcome: Option<ConnectionTestOutcome>,
    /// The answer the next test reports instead of dialling a real host.
    #[cfg(test)]
    injected: Option<Result<TestConnectionResult, String>>,
}

impl ConnectionTestState {
    pub(super) fn is_testing(&self) -> bool {
        self.testing
    }

    pub(super) fn outcome(&self) -> Option<&ConnectionTestOutcome> {
        self.outcome.as_ref()
    }

    /// Starts a test and returns the generation its answer must carry.
    pub(super) fn begin(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.testing = true;
        self.outcome = None;
        self.generation
    }

    /// Records an answer that still owns `generation`; anything else is late.
    pub(super) fn finish(&mut self, generation: u64, outcome: ConnectionTestOutcome) -> bool {
        if !self.testing || generation != self.generation {
            return false;
        }
        self.testing = false;
        self.outcome = Some(outcome);
        true
    }

    /// Drops a running test and its result, so a late answer is ignored.
    pub(super) fn reset(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.testing = false;
        self.outcome = None;
    }

    #[cfg(test)]
    pub(super) fn generation(&self) -> u64 {
        self.generation
    }

    #[cfg(test)]
    pub(super) fn inject(&mut self, result: Result<TestConnectionResult, String>) {
        self.injected = Some(result);
    }

    #[cfg(test)]
    fn take_injected(&mut self) -> Option<Result<TestConnectionResult, String>> {
        self.injected.take()
    }
}

impl SavedConnectionsUi {
    /// Dials the form's values once, without saving or changing a profile.
    pub(super) fn start_editor_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        let Some(editor) = self.editor.as_ref() else {
            return;
        };
        if editor.loading
            || editor.load_failed
            || editor.saving
            || editor.connection_test.is_testing()
        {
            return;
        }
        let Some(draft) = self.validated_editor_draft(window, cx) else {
            return;
        };
        let target = test_target(&draft);
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        #[cfg(test)]
        let injected = editor.connection_test.take_injected();
        let generation = self.editor_generation;
        let test_generation = editor.connection_test.begin();
        // A message from an earlier save or test no longer applies.
        editor.error = None;
        cx.notify();
        #[cfg(test)]
        if let Some(result) = injected {
            self.finish_editor_test(generation, test_generation, target, result, cx);
            return;
        }
        let services = Arc::clone(&self.services);
        cx.spawn_in(window, async move |this, cx| {
            let result = super::super::profile::test_connection(services.as_ref(), draft).await;
            let _ = cx.update(|_, app| {
                let _ = this.update(app, |this, cx| {
                    this.finish_editor_test(generation, test_generation, target, result, cx);
                });
            });
        })
        .detach();
    }

    /// The draft a test may dial, or the field error it just focused.
    ///
    /// The form is checked exactly as a save checks it, so a test never dials
    /// text the profile service would reject.
    fn validated_editor_draft(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<ProfileDraft> {
        let values = self.editor.as_ref()?.values(cx);
        if let Some(field) = invalid_field(&values) {
            let message = self.editor_field_message(cx, field);
            self.fail_editor_field(field, message, window, cx);
            return None;
        }
        let draft = {
            let editor = self.editor.as_ref()?;
            build_draft(editor.id.clone(), &editor.base, values)
        };
        if let Err(error) = super::super::profile::validate_draft(&draft) {
            let field = super::editor_field_for_draft_field(&error.field);
            let message = match field {
                Some(field) => self.editor_field_message(cx, field),
                None => error.message,
            };
            match field {
                Some(field) => self.fail_editor_field(field, message, window, cx),
                None => {
                    if let Some(editor) = self.editor.as_mut() {
                        editor.error = Some(message);
                    }
                    self.focus_handle.focus(window, cx);
                    cx.notify();
                }
            }
            return None;
        }
        Some(draft)
    }

    /// Records one answer if it still belongs to the open form and this test.
    fn finish_editor_test(
        &mut self,
        generation: u64,
        test_generation: u64,
        target: String,
        result: Result<TestConnectionResult, String>,
        cx: &mut Context<Self>,
    ) {
        if !self.open || generation != self.editor_generation {
            return;
        }
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        let outcome = match result {
            Ok(result) => ConnectionTestOutcome::Connected {
                target,
                latency_ms: result.network_latency_ms,
            },
            Err(message) => ConnectionTestOutcome::Failed(message),
        };
        if !editor.connection_test.finish(test_generation, outcome) {
            return;
        }
        cx.notify();
    }

    /// The footer's Test Connection button, beside Cancel and Save.
    pub(super) fn editor_test_button(&self, cx: &mut Context<Self>, editor: &Editor) -> Div {
        let theme = self.theme;
        let testing = editor.connection_test.is_testing();
        let label = if testing {
            self.text(cx, keys::PROFILES_TESTING)
        } else {
            self.text(cx, keys::PROFILES_TEST)
        };
        let disabled = testing || editor.saving || editor.loading || editor.load_failed;
        let test_button = button(
            EDITOR_TEST_ID,
            label.clone(),
            Variant::Outline,
            ButtonSize::Default,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            theme,
        )
        .debug_selector(|| EDITOR_TEST_ID.to_string())
        .role(Role::Button)
        .aria_label(label)
        .when(!disabled, |test_button| {
            test_button.on_click(cx.listener(|this, _, window, cx| {
                this.start_editor_test(window, cx);
            }))
        });
        div().flex().items_center().child(test_button)
    }

    /// The running or finished test's line above the form body.
    pub(super) fn editor_test_banner(
        &self,
        cx: &mut Context<Self>,
        editor: &Editor,
    ) -> Option<Stateful<Div>> {
        let colors = self.theme.colors;
        if editor.connection_test.is_testing() {
            return Some(status_line(
                EDITOR_TESTING_ID,
                self.text(cx, keys::PROFILES_TESTING),
                colors.muted_foreground,
                Role::Status,
            ));
        }
        let outcome = editor.connection_test.outcome()?;
        let (id, color) = match outcome {
            ConnectionTestOutcome::Connected { .. } => (EDITOR_TEST_SUCCESS_ID, colors.success),
            ConnectionTestOutcome::Failed(_) => (EDITOR_TEST_FAILURE_ID, colors.destructive),
        };
        let message = self.test_message(cx, outcome);
        Some(status_line(id, message, color, Role::Status))
    }

    /// The banner's text: the title, then what the service found.
    fn test_message(&self, cx: &App, outcome: &ConnectionTestOutcome) -> String {
        match outcome {
            ConnectionTestOutcome::Connected { target, latency_ms } => {
                let title = self.text(cx, keys::PROFILES_TEST_SUCCESS);
                let description = match latency_ms {
                    Some(latency) => self.text_with(
                        cx,
                        keys::PROFILES_TEST_SUCCESS_DESCRIPTION,
                        &[
                            ("target", ArgumentValue::Text(target)),
                            ("latency", ArgumentValue::Number(*latency as f64)),
                        ],
                    ),
                    None => self.text_with(
                        cx,
                        keys::PROFILES_TEST_SUCCESS_DESCRIPTION_NO_LATENCY,
                        &[("target", ArgumentValue::Text(target))],
                    ),
                };
                format!("{title}: {description}")
            }
            ConnectionTestOutcome::Failed(message) => {
                let title = self.text(cx, keys::PROFILES_TEST_FAILED);
                format!("{title}: {message}")
            }
        }
    }

    /// Answers the next test of the open editor instead of dialling a host.
    #[cfg(test)]
    pub(super) fn set_editor_test_for_test(
        &mut self,
        result: Result<TestConnectionResult, String>,
    ) {
        if let Some(editor) = self.editor.as_mut() {
            editor.connection_test.inject(result);
        }
    }

    #[cfg(test)]
    pub(super) fn editor_testing_for_test(&self) -> bool {
        self.editor
            .as_ref()
            .is_some_and(|editor| editor.connection_test.is_testing())
    }

    #[cfg(test)]
    pub(super) fn editor_test_outcome_for_test(&self) -> Option<&ConnectionTestOutcome> {
        self.editor
            .as_ref()
            .and_then(|editor| editor.connection_test.outcome())
    }

    #[cfg(test)]
    pub(super) fn editor_test_message_for_test(&self, cx: &App) -> Option<String> {
        let outcome = self.editor_test_outcome_for_test()?;
        Some(self.test_message(cx, outcome))
    }

    #[cfg(test)]
    pub(super) fn editor_test_generation_for_test(&self) -> Option<u64> {
        self.editor
            .as_ref()
            .map(|editor| editor.connection_test.generation())
    }

    #[cfg(test)]
    pub(super) fn editor_generation_for_test(&self) -> u64 {
        self.editor_generation
    }

    /// Delivers an answer a test started before a close or a replace would
    /// have produced, so a test can prove the form ignores it.
    #[cfg(test)]
    pub(super) fn finish_editor_test_for_test(
        &mut self,
        generation: u64,
        test_generation: u64,
        target: String,
        result: Result<TestConnectionResult, String>,
        cx: &mut Context<Self>,
    ) {
        self.finish_editor_test(generation, test_generation, target, result, cx);
    }
}

/// The endpoint a test dials, as the success banner names it.
pub(super) fn test_target(draft: &ProfileDraft) -> String {
    let port = match draft.port.trim() {
        "" => DEFAULT_PORT.to_string(),
        port => port.to_string(),
    };
    format!("{}@{}:{port}", draft.username.trim(), draft.host.trim())
}
