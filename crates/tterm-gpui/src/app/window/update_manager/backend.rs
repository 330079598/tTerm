//! The core updater state machine's backend, built on the platform updater.
//!
//! The state machine in `tterm_core::updater::state` decides when to check,
//! download and install; the operations themselves are the same
//! implementation the Tauri client's commands call, so both clients follow one
//! release manifest, one signature check and one installer cache.

use std::sync::Arc;

use async_trait::async_trait;
use tterm_core::services::AppServices;
use tterm_core::updater::state::{
    AppUpdateMetadata, UpdateBackend, UpdateChannel, UpdateDownloadEvent,
};
use tterm_core::updater::{
    AppUpdateDownloadEvent, Progress, check_app_update_service, download_app_update_service,
    install_downloaded_app_update_service,
};

/// The updater operations driven by the window's services.
pub(crate) struct GpuiUpdateBackend {
    services: Arc<AppServices>,
}

impl GpuiUpdateBackend {
    /// Builds the backend over the shared application services.
    pub(crate) fn new(services: Arc<AppServices>) -> Self {
        Self { services }
    }
}

#[async_trait]
impl UpdateBackend for GpuiUpdateBackend {
    /// The running version, which the state machine reports as the current
    /// release until the platform replaces it.
    async fn get_version(&self) -> Option<String> {
        Some(self.services.shared.identity.version.clone())
    }

    async fn check_update(
        &self,
        channel: UpdateChannel,
    ) -> Result<Option<AppUpdateMetadata>, String> {
        let found = check_app_update_service(
            self.services.shared.platform.updates.as_ref(),
            channel.as_str().to_string(),
        )
        .await?;
        Ok(found.map(|metadata| AppUpdateMetadata {
            version: metadata.version,
            current_version: metadata.current_version,
            body: metadata.body,
            date: metadata.date,
        }))
    }

    async fn download_update(
        &self,
        channel: UpdateChannel,
        progress: Arc<dyn Fn(UpdateDownloadEvent) + Send + Sync>,
    ) -> Result<bool, String> {
        // The core service reports its own event type; the bridge maps it so
        // the state machine only ever sees its own neutral events.
        let bridge = Arc::new(move |event: AppUpdateDownloadEvent| {
            let event = match event {
                AppUpdateDownloadEvent::Started { content_length } => {
                    UpdateDownloadEvent::Started { content_length }
                }
                AppUpdateDownloadEvent::Progress { chunk_length } => {
                    UpdateDownloadEvent::Progress {
                        chunk_length: chunk_length as u64,
                    }
                }
                AppUpdateDownloadEvent::Finished => UpdateDownloadEvent::Finished,
            };
            progress(event);
        });
        download_app_update_service(
            self.services.shared.platform.updates.as_ref(),
            &self.services.app.pending_updates,
            (*self.services.shared.paths).clone(),
            channel.as_str().to_string(),
            Arc::new(Progress(bridge)),
        )
        .await
    }

    async fn install_downloaded_update(&self, channel: UpdateChannel) -> Result<bool, String> {
        install_downloaded_app_update_service(
            self.services.shared.platform.main_window.as_ref(),
            &self.services.app.pending_updates,
            channel.as_str().to_string(),
        )
        .await
    }
}
