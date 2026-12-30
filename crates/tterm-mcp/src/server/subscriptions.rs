//! Live polling for `resources/subscribe` on session screen resources.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::time::Duration;

use tokio::sync::watch;

use crate::protocol::jsonrpc;
use crate::protocol::messages;
use crate::tools::sessions::{DEFAULT_READ_SESSION_LINES, ReadSessionMode, ReadSessionRequest};

use super::connection::{LogLevel, SharedConnection};

/// How often a session screen subscription polls the backend.
pub(crate) const SESSION_POLL_INTERVAL: Duration = Duration::from_millis(500);

/// Starts polling one session screen and notifies when its text changes.
pub(crate) fn start_session_subscription(
    shared: std::sync::Arc<SharedConnection>,
    uri: String,
    session_id: String,
    initial_text: String,
    poll_interval: Duration,
) {
    let (stop, mut stop_receiver) = watch::channel(false);
    let owned_stop = stop.clone();
    shared.register_subscription(uri.clone(), stop);
    let mut last_hash = hash_screen(&initial_text);
    tokio::spawn(async move {
        let connection = shared.connection_info();
        let mut interval = tokio::time::interval(poll_interval);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                biased;
                _ = stop_receiver.changed() => break,
                _ = interval.tick() => {
                    let request = ReadSessionRequest {
                        session: session_id.clone(),
                        mode: ReadSessionMode::Screen,
                        lines: DEFAULT_READ_SESSION_LINES,
                    };
                    let read = shared.backend.read_session(request, &connection);
                    tokio::pin!(read);
                    let mut read_stop = stop_receiver.clone();
                    let outcome = tokio::select! {
                        biased;
                        _ = read_stop.changed() => break,
                        result = &mut read => result,
                    };
                    match outcome {
                        Ok(result) => {
                            let hash = hash_screen(&result.text);
                            if hash != last_hash {
                                last_hash = hash;
                                shared.send(jsonrpc::notification_message(
                                    "notifications/resources/updated",
                                    messages::resource_updated_params(&uri),
                                ));
                            }
                        }
                        Err(_) => {
                            shared.unsubscribe_current(&uri, &owned_stop);
                            shared.send_log(
                                LogLevel::Info,
                                "tterm.resources",
                                &format!("Session subscription ended for {uri}."),
                            );
                            break;
                        }
                    }
                }
            }
        }
    });
}

fn hash_screen(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.len().hash(&mut hasher);
    text.hash(&mut hasher);
    hasher.finish()
}
