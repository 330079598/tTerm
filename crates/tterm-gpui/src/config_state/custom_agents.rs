//! Saving the user-defined AI agents and publishing them to the UI.
//!
//! The strict config write runs on the shared core blocking worker, so the UI
//! thread only queues the edit. The snapshot and [`CustomAgentsChanged`] are
//! published after the file accepted the edit, because a failed write must
//! not leave tabs, notifications and resume behavior using agents the next
//! launch will not load.

use std::collections::BTreeMap;
use std::sync::Arc;

use gpui_kit::{Context, EventEmitter, Task};
use tterm_core::agents::custom::{CustomAgent, validate_custom_agents_map};
use tterm_core::config::AppConfig;
use tterm_core::core::blocking::run_blocking;

use super::ConfigState;
use super::errors::pending_save_error;
#[cfg(test)]
use super::isolated_writers::echo_local_shells_writer;

const CUSTOM_AGENTS_SAVER_STOPPED: &str =
    "The custom agent saver stopped before it reported a result.";

/// Writes the complete custom agent map through the shared core path.
///
/// The production writer is
/// [`tterm_core::config::custom_agents_file::save_custom_agents`], which
/// validates the map and leaves every other field of the config file as it
/// is.
pub(crate) type CustomAgentsWriter =
    Arc<dyn Fn(BTreeMap<String, CustomAgent>) -> Result<AppConfig, String> + Send + Sync>;

/// Emitted after the strict config file accepted a custom agent change.
///
/// Tabs, notifications and resume follow it to apply the new definitions
/// from [`ConfigState::config`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CustomAgentsChanged;

impl EventEmitter<CustomAgentsChanged> for ConfigState {}

impl ConfigState {
    /// Replaces the user-defined agents as one configuration edit.
    ///
    /// The full map is validated before the writer runs, so an invalid agent
    /// writes nothing. An unchanged map skips the write. The snapshot and
    /// [`CustomAgentsChanged`] are published only after the strict config file
    /// write succeeds, so a failed write leaves the current agents in place
    /// and can be retried. A second edit is refused while any setting save is
    /// pending. Dropping the returned task still lets the write finish and
    /// releases the pending state.
    pub fn save_custom_agents(
        &mut self,
        agents: BTreeMap<String, CustomAgent>,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        if self.pending {
            return Task::ready(Err(pending_save_error()));
        }
        let validated = match validate_custom_agents_map(&agents) {
            Ok(validated) => validated,
            Err(error) => return Task::ready(Err(error)),
        };
        if validated == self.config.custom_agents {
            return Task::ready(Ok(()));
        }
        self.pending = true;

        let written = validated.clone();
        let writer = Arc::clone(&self.custom_agents_writer);
        let runtime = self.runtime.clone();
        let (result_tx, result_rx) = tokio::sync::oneshot::channel();
        let _save = runtime.spawn(async move {
            let result = run_blocking(move || writer(written)).await;
            let _ = result_tx.send(result);
        });

        let (waiter_tx, waiter_rx) = tokio::sync::oneshot::channel();
        cx.spawn(async move |this, cx| {
            let result = result_rx
                .await
                .unwrap_or_else(|_| Err(custom_agents_saver_stopped()));
            let outcome = match result {
                Ok(_) => {
                    let _ = this.update(cx, |state, cx| {
                        state.pending = false;
                        state.config.custom_agents = validated;
                        cx.emit(CustomAgentsChanged);
                        cx.notify();
                    });
                    Ok(())
                }
                Err(error) => {
                    let _ = this.update(cx, |state, _| state.pending = false);
                    Err(error)
                }
            };
            let _ = waiter_tx.send(outcome);
        })
        .detach();

        cx.spawn(async move |_, _| {
            waiter_rx
                .await
                .unwrap_or_else(|_| Err(custom_agents_saver_stopped()))
        })
    }

    /// Creates the state with a custom agent writer controlled by a test.
    #[cfg(test)]
    pub(crate) fn with_custom_agents_writer(
        config: AppConfig,
        runtime: &tokio::runtime::Handle,
        writer: CustomAgentsWriter,
    ) -> Self {
        let mut state = Self::with_writers(
            config,
            runtime,
            Arc::new(|_| Ok(())),
            Arc::new(|_| Ok(())),
            echo_local_shells_writer(),
        );
        state.custom_agents_writer = writer;
        state
    }

    /// Replaces the custom agent writer of a state built through another
    /// harness, so a test can observe the write without touching the config.
    #[cfg(test)]
    pub(crate) fn set_custom_agents_writer(&mut self, writer: CustomAgentsWriter) {
        self.custom_agents_writer = writer;
    }
}

fn custom_agents_saver_stopped() -> String {
    CUSTOM_AGENTS_SAVER_STOPPED.to_string()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use gpui_kit::prelude::*;
    use gpui_kit::{Entity, TestAppContext};
    use tterm_core::agents::custom::CustomAgent;
    use tterm_core::config::AppConfig;

    use super::{CustomAgentsChanged, CustomAgentsWriter};
    use crate::config_state::ConfigState;

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("test runtime")
    }

    fn agent(id: &str, display_name: &str) -> CustomAgent {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "displayName": display_name,
            "color": "#AABBCC"
        }))
        .expect("a custom agent")
    }

    fn agents() -> BTreeMap<String, CustomAgent> {
        let agent = agent("my-agent", "My Agent");
        BTreeMap::from([(agent.id.clone(), agent)])
    }

    fn recording_writer(
        writes: Arc<Mutex<Vec<BTreeMap<String, CustomAgent>>>>,
    ) -> CustomAgentsWriter {
        Arc::new(move |agents| {
            writes
                .lock()
                .expect("custom agent writes")
                .push(agents.clone());
            Ok(AppConfig {
                custom_agents: agents,
                ..AppConfig::default()
            })
        })
    }

    #[gpui_kit::test]
    async fn saving_custom_agents_publishes_the_map_and_the_event(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.executor().allow_parking();
        let runtime = runtime();
        let writes = Arc::new(Mutex::new(Vec::new()));
        let state = cx.new(|_| {
            ConfigState::with_custom_agents_writer(
                AppConfig::default(),
                runtime.handle(),
                recording_writer(Arc::clone(&writes)),
            )
        });
        let events = Arc::new(AtomicUsize::new(0));
        let recorded = Arc::clone(&events);
        cx.update(|cx| {
            cx.subscribe(&state, move |_, _: &CustomAgentsChanged, _| {
                recorded.fetch_add(1, Ordering::SeqCst);
            })
            .detach();
        });

        let result = cx
            .update(|cx| state.update(cx, |state, cx| state.save_custom_agents(agents(), cx)))
            .await;

        assert!(result.is_ok(), "the save succeeds: {result:?}");
        assert_eq!(writes.lock().expect("custom agent writes").len(), 1);
        let saved = cx.read(|app| state.read(app).config().clone());
        assert_eq!(saved.custom_agents["my-agent"].display_name, "My Agent");
        assert_eq!(saved.custom_agents["my-agent"].color, "#aabbcc");
        assert_eq!(events.load(Ordering::SeqCst), 1);
        assert!(!cx.read(|app| state.read(app).is_save_pending()));
    }

    #[gpui_kit::test]
    async fn an_injected_writer_receives_the_validated_map(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.executor().allow_parking();
        let runtime = runtime();
        let covered = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&covered);
        let writer: CustomAgentsWriter = Arc::new(move |agents| {
            counted.store(agents.len(), Ordering::SeqCst);
            Ok(AppConfig::default())
        });
        let state: Entity<ConfigState> = cx.new(|_| {
            ConfigState::with_writer(AppConfig::default(), runtime.handle(), Arc::new(|_| Ok(())))
        });
        cx.update(|cx| {
            state.update(cx, |state, _| state.set_custom_agents_writer(writer));
        });

        let result = cx
            .update(|cx| state.update(cx, |state, cx| state.save_custom_agents(agents(), cx)))
            .await;

        assert!(result.is_ok());
        assert_eq!(covered.load(Ordering::SeqCst), 1);
        let saved = cx.read(|app| state.read(app).config().clone());
        assert_eq!(saved.custom_agents["my-agent"].display_name, "My Agent");
    }

    #[gpui_kit::test]
    async fn an_invalid_map_is_refused_before_the_writer_runs(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.executor().allow_parking();
        let runtime = runtime();
        let writes = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&writes);
        let writer: CustomAgentsWriter = Arc::new(move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
            Ok(AppConfig::default())
        });
        let state = cx.new(|_| {
            ConfigState::with_custom_agents_writer(AppConfig::default(), runtime.handle(), writer)
        });
        let invalid = BTreeMap::from([("claude".to_string(), agent("claude", "Reserved"))]);

        let result = cx
            .update(|cx| state.update(cx, |state, cx| state.save_custom_agents(invalid, cx)))
            .await;

        assert!(result.is_err());
        assert_eq!(writes.load(Ordering::SeqCst), 0);
        assert!(cx.read(|app| state.read(app).config().custom_agents.is_empty()));
    }
}
