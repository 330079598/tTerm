//! The window-level transfer lifecycle: what a drawer reports to the transfer
//! manager, and the cancel and retry requests the manager sends back.
//!
//! The drawer's tab state only knows the transfers of the tab it shows.
//! The window's transfer manager outlives a tab, so the controller reports
//! every registration and every outcome through a [`TransferObserver`], and
//! accepts a cancel or a retry that names no open drawer.

use std::sync::{Arc, Mutex, PoisonError};

use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::sftp::view::transfer::TransferDirection;

use super::super::operations::SftpCancelTransferRequest;
use super::super::operations::extra::SftpCancelRemoteOperationRequest;
use super::super::operations::{
    SftpDownloadFileRequest, SftpDownloadPathsRequest, SftpUploadFileRequest,
    SftpUploadPathsRequest,
};
use super::{SftpDrawerController, Shared};
use crate::transfer_manager::store::{DownloadBatchRegistration, TransferRetry};

/// One change in a transfer the drawer started.
///
/// Downloads and server commands report their registration here because the
/// service emits no start event for them; every outcome is reported so the
/// manager's row stops moving even when its tab is gone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransferLifecycleEvent {
    /// A single-file download is about to start.
    DownloadFileStarted {
        /// The transfer id the service reports under.
        id: String,
        /// The tab that owns the connection.
        tab_id: String,
        /// The label the panel shows.
        file_name: String,
        /// The remote file being fetched.
        remote_path: String,
        /// The local path the bytes are written to.
        local_path: String,
    },
    /// A download batch is about to start.
    DownloadBatchStarted(DownloadBatchRegistration),
    /// A download finished, failed or was cancelled.
    DownloadFinished {
        /// The transfer or batch id the service registered.
        id: String,
        /// What the service reported.
        outcome: Result<(), String>,
    },
    /// A server command is about to start.
    RemoteOpStarted {
        /// The operation id the service reports under.
        id: String,
        /// The tab that owns the connection.
        tab_id: String,
        /// Which command runs.
        direction: TransferDirection,
        /// The label the panel shows.
        file_name: String,
        /// The remote path the command works on.
        remote_path: String,
    },
    /// A server command finished, failed or was cancelled.
    RemoteOpFinished {
        /// The operation id the service registered.
        id: String,
        /// Whether the service cancelled the command, or why it failed.
        outcome: Result<bool, String>,
    },
}

/// Receives every transfer lifecycle change of one window.
pub type TransferObserver = Arc<dyn Fn(TransferLifecycleEvent) + Send + Sync>;

/// Sends one lifecycle event to the window's observer, when it has one.
pub(super) fn emit(shared: &Mutex<Shared>, event: TransferLifecycleEvent) {
    let observer = shared
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .observer
        .clone();
    if let Some(observer) = observer {
        (observer)(event);
    }
}

impl SftpDrawerController {
    /// Records the observer the window's transfer manager listens on.
    pub fn set_transfer_observer(&self, observer: TransferObserver) {
        self.shared().observer = Some(observer);
    }

    /// Asks the service to stop one running transfer.
    ///
    /// The row turns cancelled when the service reports its own outcome, so a
    /// refusal still ends in the transfer's real state. Nothing here needs an
    /// open drawer: the manager outlives the tab that started the transfer.
    pub fn cancel_transfer_by_id(&self, transfer_id: &str) {
        let cancel = self.operations_snapshot().cancel_transfer;
        let request = SftpCancelTransferRequest {
            transfer_id: transfer_id.to_owned(),
        };
        self.runtime.spawn(async move {
            let _ = (cancel)(request).await;
        });
    }

    /// Asks the service to stop one running server command, such as a
    /// compress or an extract.
    pub fn cancel_remote_operation(&self, operation_id: &str) {
        let cancel = self.operations_snapshot().extra.cancel_remote_operation;
        let request = SftpCancelRemoteOperationRequest {
            operation_id: operation_id.to_owned(),
        };
        self.runtime.spawn(async move {
            let _ = (cancel)(request).await;
        });
    }

    /// Runs one failed or cancelled transfer again.
    ///
    /// The window looks the tab's connection options up before calling, since
    /// a transfer can outlive the drawer that started it. Downloads report
    /// their outcome through [`TransferLifecycleEvent`]; uploads report it
    /// through the service's own events.
    pub fn retry_transfer(
        &self,
        transfer_id: String,
        target: TransferRetry,
        connection: PtyConnectionOptions,
    ) {
        let operations = self.operations_snapshot();
        let shared = Arc::clone(&self.shared);
        let runtime = self.runtime.clone();
        match target {
            TransferRetry::UploadFile {
                tab_id,
                local_path,
                remote_path,
            } => {
                let request = SftpUploadFileRequest {
                    tab_id,
                    connection,
                    transfer_id,
                    local_path,
                    remote_path,
                };
                runtime.spawn(async move {
                    let _ = (operations.upload_file)(request).await;
                });
            }
            TransferRetry::UploadBatch {
                tab_id,
                local_paths,
                remote_base_path,
                conflict_policy,
                skip_existing,
            } => {
                let request = SftpUploadPathsRequest {
                    tab_id,
                    connection,
                    local_paths,
                    remote_base_path,
                    transfer_id: Some(transfer_id),
                    conflict_policy: Some(conflict_policy),
                    skip_existing,
                };
                runtime.spawn(async move {
                    let _ = (operations.upload_paths)(request).await;
                });
            }
            TransferRetry::DownloadFile {
                tab_id,
                remote_path,
                local_path,
            } => {
                let request = SftpDownloadFileRequest {
                    tab_id,
                    connection,
                    transfer_id: transfer_id.clone(),
                    remote_path,
                    local_path,
                };
                runtime.spawn(async move {
                    let outcome = (operations.download_file)(request).await;
                    emit(
                        &shared,
                        TransferLifecycleEvent::DownloadFinished {
                            id: transfer_id,
                            outcome,
                        },
                    );
                });
            }
            TransferRetry::DownloadBatch {
                tab_id,
                remote_paths,
                local_parent_path,
                conflict_policy,
            } => {
                let request = SftpDownloadPathsRequest {
                    tab_id,
                    connection,
                    transfer_id: transfer_id.clone(),
                    remote_paths,
                    local_parent_path,
                    conflict_policy,
                    skip_existing: Some(true),
                };
                runtime.spawn(async move {
                    let outcome = (operations.download_paths)(request).await;
                    emit(
                        &shared,
                        TransferLifecycleEvent::DownloadFinished {
                            id: transfer_id,
                            outcome,
                        },
                    );
                });
            }
        }
    }
}
