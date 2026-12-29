//! Native implementations shared by the two clients.
pub mod badge;
pub mod clipboard;
pub mod clipboard_files;
pub mod drag;
pub mod integration;
pub mod local_endpoint;
pub mod notification;
pub mod open;
pub mod reduced_motion;
pub mod single_instance;
pub mod sound;
#[cfg(all(unix, not(target_os = "macos")))]
pub mod status_notifier;
#[cfg(windows)]
pub mod taskbar;
pub mod verification;

/// Runs blocking native operations without holding up a client UI thread.
///
/// A GPUI task is polled by GPUI's executor, not by a Tokio runtime, so this
/// may be called with no runtime context, where `spawn_blocking` panics. The
/// task then runs on a thread of its own and reports back over a channel,
/// which the caller can await from any executor.
pub async fn run_blocking<T: Send + 'static>(
    task: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        return handle
            .spawn_blocking(task)
            .await
            .map_err(|error| error.to_string())?;
    }
    let (sender, receiver) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("platform-blocking".to_string())
        .spawn(move || {
            // A panicking task drops the sender, which reaches the caller as
            // a failed receive instead of a panic on the calling thread.
            let _ = sender.send(task());
        })
        .map_err(|error| format!("Failed to start the blocking task: {error}"))?;
    receiver
        .await
        .map_err(|error| format!("The blocking task did not return a result: {error}"))?
}
