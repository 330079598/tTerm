//! How a drawer reaches the server: the injectable directory loader and the
//! release that runs when a tab closes.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::services::AppServices;
use tterm_core::sftp::internal::api::base::operations::{
    SftpListDirectoryDependencies, SftpListDirectoryInput, SftpReleaseTabConnectionsDependencies,
    SftpReleaseTabConnectionsInput, sftp_list_directory_service,
    sftp_release_tab_connections_service,
};
use tterm_core::sftp::internal::types::SftpDirectoryListing;

/// One directory request from a tab's drawer.
#[derive(Debug, Clone)]
pub struct SftpListRequest {
    /// The tab whose pooled SFTP connection the request uses.
    pub tab_id: String,
    /// The connection options the tab was opened with. They stay in memory
    /// with the live tab; only the backend reads them.
    pub connection: PtyConnectionOptions,
    /// The directory to open; `None` asks for the configured start directory.
    pub path: Option<String>,
}

/// Performs one directory request, off the UI thread.
///
/// Tests inject a loader that answers from memory. The live one goes through
/// the same service the Tauri command uses.
pub type SftpDirectoryLoader = Arc<
    dyn Fn(
            SftpListRequest,
        ) -> Pin<Box<dyn Future<Output = Result<SftpDirectoryListing, String>> + Send>>
        + Send
        + Sync,
>;

/// Builds the loader that lists directories over a real SSH connection.
pub fn live_sftp_loader(services: Arc<AppServices>) -> SftpDirectoryLoader {
    Arc::new(move |request: SftpListRequest| {
        let services = Arc::clone(&services);
        Box::pin(async move {
            sftp_list_directory_service(
                SftpListDirectoryDependencies {
                    context: tterm_core::connection_context::sftp(&services),
                    prompts: Arc::clone(&services.shared.prompts),
                    secrets: services.shared.secrets.clone(),
                    pool: Arc::clone(&services.sftp.pool),
                },
                SftpListDirectoryInput {
                    tab_id: request.tab_id,
                    connection: Some(request.connection),
                    path: request.path,
                },
            )
            .await
        })
    })
}

/// Releases the pooled SFTP connections of a closed tab.
pub async fn release_tab_sftp(services: Arc<AppServices>, tab_id: String) {
    let _ = sftp_release_tab_connections_service(
        SftpReleaseTabConnectionsDependencies {
            pool: Arc::clone(&services.sftp.pool),
        },
        SftpReleaseTabConnectionsInput { tab_id },
    )
    .await;
}
