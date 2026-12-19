use std::sync::Arc;

use tokio::fs;

use crate::core::session::types::{PtyConnectionOptions, SessionPlan};
use crate::prompts::PromptBroker;
use crate::sftp::internal::connection::{
    SftpContext, ensure_ssh_plan, evict_connection, get_or_create_sftp_connection, session_answers,
};
use crate::sftp::internal::transfer::owner::CleanupTicket;
use crate::sftp::internal::transfer::{TransferDirection, part_path, sidecar_path};
use crate::sftp::internal::types::{SftpConnectionKey, SftpConnectionPool};
use crate::ssh::secret_store::types::SecretStoreState;

/// Input for discarding the checkpoint files owned by a transfer.
pub struct SftpDiscardCheckpointInput {
    pub connection: Option<PtyConnectionOptions>,
    pub ticket: CleanupTicket,
}

/// Services used to remove a transfer's checkpoint files.
pub struct SftpDiscardCheckpointDependencies {
    pub context: SftpContext,
    pub prompts: Arc<PromptBroker>,
    pub secrets: SecretStoreState,
    pub pool: SftpConnectionPool,
}

/// Removes checkpoint files after a user explicitly cancels a transfer.
///
/// Removal is performed through the transfer's cleanup ticket so only one
/// cleanup owns the destination paths.
pub async fn sftp_discard_transfer_checkpoint_service(
    dependencies: SftpDiscardCheckpointDependencies,
    input: SftpDiscardCheckpointInput,
) -> Result<(), String> {
    let SftpDiscardCheckpointDependencies {
        context,
        prompts,
        secrets,
        pool,
    } = dependencies;
    let SftpDiscardCheckpointInput { connection, ticket } = input;
    let tab_id = ticket.tab_id().to_owned();
    let transfer_id = ticket.transfer_id().to_owned();
    let direction = ticket.direction();
    let destination = ticket.destination().to_owned();

    match direction {
        TransferDirection::Download => {
            ticket
                .cleanup(async move { remove_local_checkpoint_files(&destination).await })
                .await
        }
        TransferDirection::Upload => {
            let Some(connection) = connection else {
                ticket.restore_stopped();
                return Err(format!(
                    "Cannot discard checkpoint for upload '{transfer_id}': connection for tab '{tab_id}' is unavailable"
                ));
            };
            let plan = match ensure_ssh_plan(&secrets, Some(connection)) {
                Ok(plan) => plan,
                Err(error) => {
                    ticket.restore_stopped();
                    return Err(format!(
                        "Cannot discard checkpoint for upload '{transfer_id}': {error}"
                    ));
                }
            };
            if let Err(error) = ticket.verify_server(&plan) {
                ticket.restore_stopped();
                return Err(error);
            }
            let (key, sftp) =
                match open_cleanup_sftp(&context, &tab_id, &plan, prompts, &pool).await {
                    Ok(opened) => opened,
                    Err(error) => {
                        ticket.restore_stopped();
                        return Err(format!(
                            "Cannot discard checkpoint for upload '{transfer_id}': {error}"
                        ));
                    }
                };
            let liveness = sftp.clone();
            let result = ticket
                .cleanup(async move { remove_remote_checkpoint_files(&sftp, &destination).await })
                .await;
            if result.is_err() && !session_answers(liveness.as_ref()).await {
                evict_connection(&pool, &key).await;
            }
            result
        }
    }
}

async fn open_cleanup_sftp(
    context: &SftpContext,
    tab_id: &str,
    plan: &SessionPlan,
    prompts: Arc<PromptBroker>,
    pool: &SftpConnectionPool,
) -> Result<(SftpConnectionKey, Arc<russh_sftp::client::SftpSession>), String> {
    let key = SftpConnectionKey::from_plan(tab_id, plan)?;
    get_or_create_sftp_connection(context, tab_id, plan, prompts, pool).await?;
    let pool_guard = pool.read().await;
    let cached = pool_guard.get(&key).ok_or("Connection not found")?;
    Ok((key, cached.connection.sftp.clone()))
}

fn checkpoint_paths(path: &str) -> [String; 3] {
    let sidecar = sidecar_path(path);
    [part_path(path), sidecar.clone(), format!("{sidecar}.tmp")]
}

async fn remove_local_checkpoint_files(path: &str) -> Result<(), String> {
    let mut errors = Vec::new();

    for target in checkpoint_paths(path) {
        match fs::remove_file(&target).await {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => errors.push(format!("{target}: {error}")),
        }
    }

    checkpoint_cleanup_result(errors)
}

async fn remove_remote_checkpoint_files(
    sftp: &russh_sftp::client::SftpSession,
    path: &str,
) -> Result<(), String> {
    let mut errors = Vec::new();

    for target in checkpoint_paths(path) {
        match sftp.remove_file(&target).await {
            Ok(()) => {}
            Err(russh_sftp::client::error::Error::Status(status))
                if status.status_code == russh_sftp::protocol::StatusCode::NoSuchFile => {}
            Err(error) => errors.push(format!("{target}: {error}")),
        }
    }

    checkpoint_cleanup_result(errors)
}

fn checkpoint_cleanup_result(errors: Vec<String>) -> Result<(), String> {
    if errors.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "Failed to discard checkpoint files: {}",
            errors.join("; ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use crate::sftp::internal::transfer::test_server::{ServerOptions, TestServer};

    use super::*;

    fn server_local_path(server: &TestServer, remote_path: &str) -> PathBuf {
        server.root().join(remote_path.trim_start_matches('/'))
    }

    #[tokio::test]
    async fn local_discard_removes_checkpoint_files_and_keeps_destination() {
        let dir = tempfile::tempdir().expect("tempdir");
        let destination_path = dir.path().join("payload.bin");
        let destination = destination_path.to_string_lossy().into_owned();
        tokio::fs::write(&destination_path, b"final")
            .await
            .expect("write destination");
        let checkpoint_files = checkpoint_paths(&destination);
        for checkpoint in &checkpoint_files {
            tokio::fs::write(checkpoint, b"checkpoint")
                .await
                .expect("write checkpoint");
        }

        remove_local_checkpoint_files(&destination)
            .await
            .expect("discard checkpoint files");

        assert!(destination_path.exists());
        assert_eq!(
            tokio::fs::read(&destination_path)
                .await
                .expect("read destination"),
            b"final"
        );
        for checkpoint in &checkpoint_files {
            assert!(!Path::new(checkpoint).exists(), "{checkpoint}");
        }

        remove_local_checkpoint_files(&destination)
            .await
            .expect("missing checkpoint files are ignored");
    }

    #[tokio::test]
    async fn local_discard_reports_other_failures_with_paths() {
        let dir = tempfile::tempdir().expect("tempdir");
        let destination = dir
            .path()
            .join("payload.bin")
            .to_string_lossy()
            .into_owned();
        let [blocked, first_extra, second_extra] = checkpoint_paths(&destination);
        tokio::fs::create_dir(&blocked)
            .await
            .expect("blocked directory");
        let remaining = [first_extra, second_extra];
        for checkpoint in &remaining {
            tokio::fs::write(checkpoint, b"checkpoint")
                .await
                .expect("write checkpoint");
        }

        let error = remove_local_checkpoint_files(&destination)
            .await
            .expect_err("directory failure");

        assert!(error.contains(&blocked), "{error}");
        for checkpoint in &remaining {
            assert!(!Path::new(checkpoint).exists(), "{checkpoint}");
        }
    }

    #[tokio::test]
    async fn remote_discard_removes_checkpoint_files_and_keeps_destination() {
        let server = TestServer::start(ServerOptions::default()).await;
        let sftp = server.sftp_session().await;
        let remote_destination = "/payload.bin";
        let local_destination = server.root().join("payload.bin");
        tokio::fs::write(&local_destination, b"final")
            .await
            .expect("write destination");
        let checkpoint_files = checkpoint_paths(remote_destination);
        for checkpoint in &checkpoint_files {
            let local = server_local_path(&server, checkpoint);
            tokio::fs::write(&local, b"checkpoint")
                .await
                .expect("write checkpoint");
        }

        remove_remote_checkpoint_files(&sftp, remote_destination)
            .await
            .expect("discard remote checkpoint files");

        assert_eq!(
            tokio::fs::read(&local_destination)
                .await
                .expect("read destination"),
            b"final"
        );
        for checkpoint in &checkpoint_files {
            assert!(
                !server_local_path(&server, checkpoint).exists(),
                "{checkpoint}"
            );
        }

        remove_remote_checkpoint_files(&sftp, remote_destination)
            .await
            .expect("missing remote checkpoint files are ignored");
    }

    #[tokio::test]
    async fn remote_discard_reports_other_failures_with_paths() {
        let server = TestServer::start(ServerOptions::default()).await;
        let sftp = server.sftp_session().await;
        let remote_destination = "/payload.bin";
        let blocked_remote = part_path(remote_destination);
        let blocked_local = server_local_path(&server, &blocked_remote);
        tokio::fs::create_dir(&blocked_local)
            .await
            .expect("blocked directory");

        let error = remove_remote_checkpoint_files(&sftp, remote_destination)
            .await
            .expect_err("directory failure");

        assert!(error.contains(&blocked_remote), "{error}");
    }

    fn test_discard_dependencies() -> SftpDiscardCheckpointDependencies {
        let app = crate::services::test_support::app();
        let dependencies = SftpDiscardCheckpointDependencies {
            context: crate::connection_context::sftp(&app.services),
            prompts: app.services.shared.prompts.clone(),
            secrets: app.services.shared.secrets.clone(),
            pool: crate::sftp::internal::types::SftpConnectionPool::default(),
        };
        // The fixture owns a runtime that cannot be dropped from an async test.
        std::mem::forget(app);
        dependencies
    }

    #[tokio::test]
    async fn restored_download_transfer_discard_removes_all_checkpoint_files() {
        use crate::sftp::internal::transfer::owner::{cleanup_ticket, register_recovered};

        let dir = tempfile::tempdir().expect("tempdir");
        let destination_path = dir.path().join("restored-download.bin");
        let destination = destination_path.to_string_lossy().into_owned();
        tokio::fs::write(&destination_path, b"final")
            .await
            .expect("write destination");
        let checkpoint_files = checkpoint_paths(&destination);
        for checkpoint in &checkpoint_files {
            tokio::fs::write(checkpoint, b"checkpoint")
                .await
                .expect("write checkpoint");
        }

        register_recovered(
            "tab-restored-download",
            "restored-download",
            TransferDirection::Download,
            &destination,
            None,
        )
        .await
        .expect("register the restored download");
        let ticket = cleanup_ticket("tab-restored-download", "restored-download")
            .expect("the restored download owns a ticket");
        let dependencies = test_discard_dependencies();
        sftp_discard_transfer_checkpoint_service(
            dependencies,
            SftpDiscardCheckpointInput {
                connection: None,
                ticket,
            },
        )
        .await
        .expect("discard the restored download checkpoints");

        assert_eq!(
            tokio::fs::read(&destination_path)
                .await
                .expect("read destination"),
            b"final"
        );
        for checkpoint in &checkpoint_files {
            assert!(!Path::new(checkpoint).exists(), "{checkpoint}");
        }
        assert!(cleanup_ticket("tab-restored-download", "restored-download").is_none());
    }

    #[tokio::test]
    async fn restored_upload_transfer_discard_without_connection_keeps_retryable_owner() {
        use crate::sftp::internal::transfer::owner::{cleanup_ticket, register_recovered};

        let server = TestServer::start(ServerOptions::default()).await;
        let remote_destination = "/restored-upload.bin";
        let local_destination = server_local_path(&server, remote_destination);
        tokio::fs::write(&local_destination, b"final")
            .await
            .expect("write destination");
        let checkpoint_files = checkpoint_paths(remote_destination);
        for checkpoint in &checkpoint_files {
            tokio::fs::write(server_local_path(&server, checkpoint), b"checkpoint")
                .await
                .expect("write checkpoint");
        }

        register_recovered(
            "tab-restored-upload",
            "restored-upload",
            TransferDirection::Upload,
            remote_destination,
            None,
        )
        .await
        .expect("register the restored upload");
        let ticket = cleanup_ticket("tab-restored-upload", "restored-upload")
            .expect("the restored upload owns a ticket");
        let dependencies = test_discard_dependencies();
        let error = sftp_discard_transfer_checkpoint_service(
            dependencies,
            SftpDiscardCheckpointInput {
                connection: None,
                ticket,
            },
        )
        .await
        .expect_err("an upload without a connection cannot clean remotely");
        assert!(error.contains("tab-restored-upload"), "{error}");
        assert!(error.contains("unavailable"), "{error}");

        assert!(local_destination.exists());
        for checkpoint in &checkpoint_files {
            assert!(
                server_local_path(&server, checkpoint).exists(),
                "{checkpoint}"
            );
        }

        let retry = cleanup_ticket("tab-restored-upload", "restored-upload")
            .expect("the unchanged stopped owner can retry cleanup");
        retry
            .cleanup(async { Ok(()) })
            .await
            .expect("claim the retried cleanup");
    }
}
