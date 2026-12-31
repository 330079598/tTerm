//! The bridge event loop switching between offline stdio and endpoint forwarding.

use serde_json::json;
use std::io::{Read, Write};
use std::time::Duration;
use tokio::sync::mpsc::{self, UnboundedSender};
use tterm_core::config::mcp_file::load_mcp_settings_in;

use crate::endpoint::discovery;
use crate::protocol::jsonrpc;

use super::BridgeConfig;
use super::connect::{self, Online};
use super::io::{self, OutputWriter};
use super::launch;
use super::offline::{self, OfflineAction, OfflineState};

/// How often the offline bridge checks for a newly published endpoint.
const WATCH_INTERVAL: Duration = Duration::from_millis(100);

pub(crate) enum Event {
    StdinLine(Vec<u8>),
    StdinClosed,
    EndpointLine(Vec<u8>),
    EndpointClosed,
}

struct Session {
    config: BridgeConfig,
    output: OutputWriter,
    events_tx: UnboundedSender<Event>,
    offline: OfflineState,
    offline_message: &'static str,
    online: Option<Online>,
    launch_attempted: bool,
}

/// Runs the bridge over blocking stdio streams.
pub(crate) async fn run<R, W>(config: BridgeConfig, reader: R, writer: W) -> Result<i32, String>
where
    R: Read + Send + 'static,
    W: Write + Send + 'static,
{
    let output = OutputWriter::spawn(writer)?;
    let (events_tx, mut events_rx) = mpsc::unbounded_channel();
    io::spawn_input(reader, events_tx.clone())?;
    let mut session = Session {
        config,
        output,
        events_tx,
        offline: OfflineState::new(),
        offline_message: offline::NOT_RUNNING_MESSAGE,
        online: None,
        launch_attempted: false,
    };
    session.start().await;
    let result = session.run_loop(&mut events_rx).await;
    session.shutdown();
    result
}

impl Session {
    async fn start(&mut self) {
        let legacy = self.offline.legacy_initialize();
        if let Ok(online) = connect::connect(&self.config, legacy, self.events_tx.clone()).await {
            self.online = Some(online);
            return;
        }
        self.try_launch_desktop().await;
        if self.online.is_none() {
            let discovery_present =
                discovery::path(&self.config.ipc_dir, &self.config.identifier).exists();
            self.offline_message = offline::choose_message(
                &self.config.ipc_dir,
                &self.config.identifier,
                discovery_present,
            );
            eprintln!("{}", self.offline_message);
        }
    }

    async fn try_launch_desktop(&mut self) {
        let settings = match load_mcp_settings_in(&self.config.config_dir) {
            Ok(settings) => settings,
            Err(error) => {
                eprintln!("Could not read tTerm MCP launch settings: {error}");
                return;
            }
        };
        if !launch::should_launch_from_settings(&settings, self.launch_attempted) {
            return;
        }
        self.launch_attempted = true;
        if let Err(error) = launch::spawn_desktop_app() {
            eprintln!("Failed to launch tTerm from the MCP bridge: {error}");
            return;
        }
        let deadline = tokio::time::Instant::now() + launch::LAUNCH_WAIT_TIMEOUT;
        loop {
            if self.try_connect().await {
                return;
            }
            if tokio::time::Instant::now() >= deadline {
                return;
            }
            tokio::time::sleep(launch::LAUNCH_POLL_INTERVAL).await;
        }
    }

    async fn run_loop(
        &mut self,
        events_rx: &mut mpsc::UnboundedReceiver<Event>,
    ) -> Result<i32, String> {
        let mut watch =
            tokio::time::interval_at(tokio::time::Instant::now() + WATCH_INTERVAL, WATCH_INTERVAL);
        watch.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                event = events_rx.recv() => {
                    let Some(event) = event else { break; };
                    if !self.handle_event(event).await? {
                        break;
                    }
                }
                _ = watch.tick(), if self.online.is_none() => {
                    if self.watch_endpoint_ready() && self.try_connect().await && self.offline.is_legacy() {
                        let notification = jsonrpc::notification_message(
                            "notifications/tools/list_changed",
                            json!({}),
                        );
                        self.emit_value(&notification)?;
                    }
                }
            }
        }
        Ok(0)
    }

    fn watch_endpoint_ready(&self) -> bool {
        discovery::path(&self.config.ipc_dir, &self.config.identifier).exists()
    }

    async fn try_connect(&mut self) -> bool {
        let legacy = self.offline.legacy_initialize();
        match connect::connect(&self.config, legacy, self.events_tx.clone()).await {
            Ok(online) => {
                self.offline.clear_legacy_initialize();
                self.online = Some(online);
                true
            }
            Err(_) => false,
        }
    }

    async fn handle_event(&mut self, event: Event) -> Result<bool, String> {
        match event {
            Event::StdinLine(line) => self.handle_stdin_line(line).await,
            Event::StdinClosed => Ok(false),
            Event::EndpointLine(line) => {
                self.output.send_line(line);
                Ok(true)
            }
            Event::EndpointClosed => Ok(false),
        }
    }

    async fn handle_stdin_line(&mut self, line: Vec<u8>) -> Result<bool, String> {
        if let Some(online) = self.online.as_mut() {
            if connect::write_line(&mut online.writer, &line)
                .await
                .is_err()
            {
                return Ok(false);
            }
            return Ok(true);
        }
        match offline::handle_line(&mut self.offline, &line, self.offline_message) {
            OfflineAction::Ignore => Ok(true),
            OfflineAction::Reply(value) => {
                self.emit_value(&value)?;
                Ok(true)
            }
            OfflineAction::ToolCall { failure } => {
                if self.try_connect().await {
                    if let Some(online) = self.online.as_mut()
                        && connect::write_line(&mut online.writer, &line)
                            .await
                            .is_err()
                    {
                        return Ok(false);
                    }
                    Ok(true)
                } else {
                    self.emit_value(&failure)?;
                    Ok(true)
                }
            }
        }
    }

    fn emit_value(&self, value: &serde_json::Value) -> Result<(), String> {
        let line = serde_json::to_vec(value)
            .map_err(|error| format!("Failed to encode an MCP response: {error}"))?;
        self.output.send_line(line);
        Ok(())
    }

    fn shutdown(&mut self) {
        if let Some(online) = self.online.take() {
            online.reader_task.abort();
        }
        self.output.finish();
    }
}
