use crate::events::recording::RecordingEventSink;
use crate::events::sftp::SftpEvent;
use crate::events::{AppEvent, EventSink};
use crate::ssh::secret_store::types::SecretStoreState;
use std::sync::Arc;

use super::emit_batch_precheck_failure;
use super::prepare_file;

#[tokio::test]
async fn upload_validation_reports_single_file_precheck_failure_once() {
    let sink = RecordingEventSink::default();
    let events: Arc<dyn EventSink> = Arc::new(sink.clone());
    let secrets = SecretStoreState::new();
    let input = super::super::SftpUploadFileInput {
        tab_id: "tab-1".to_string(),
        connection: None,
        local_path: "/tmp/report.txt".to_string(),
        remote_path: "/srv/report.txt".to_string(),
        transfer_id: "transfer-1".to_string(),
    };

    let result = prepare_file(&events, &secrets, input).await;

    assert!(result.is_err());
    let recorded = sink.events();
    assert_eq!(recorded.len(), 1);
    match &recorded[0] {
        AppEvent::Sftp(SftpEvent::UploadItemComplete { tab_id, payload }) => {
            assert_eq!(tab_id.as_str(), "tab-1");
            assert_eq!(payload.transfer_id.as_str(), "transfer-1");
            assert!(!payload.success);
            assert!(payload.error.is_some());
        }
        _ => panic!("expected an item completion"),
    }
}

#[test]
fn upload_validation_reports_retry_batch_failure_once() {
    let sink = RecordingEventSink::default();
    let events: Arc<dyn EventSink> = Arc::new(sink.clone());

    emit_batch_precheck_failure(&events, "tab-2", "batch-2", "connection is gone");

    let recorded = sink.events();
    assert_eq!(recorded.len(), 1);
    match &recorded[0] {
        AppEvent::Sftp(SftpEvent::UploadBatchComplete { tab_id, payload }) => {
            assert_eq!(tab_id.as_str(), "tab-2");
            assert_eq!(payload.batch_id.as_str(), "batch-2");
            assert_eq!(payload.error.as_deref(), Some("connection is gone"));
            assert!(!payload.cancelled);
            assert_eq!(payload.succeeded, 0);
            assert_eq!(payload.failed, 0);
        }
        _ => panic!("expected a batch completion"),
    }
}

#[tokio::test]
async fn upload_validation_missing_source() {
    let sink = RecordingEventSink::default();
    let events: Arc<dyn EventSink> = Arc::new(sink.clone());
    let secrets = SecretStoreState::new();
    let directory = tempfile::tempdir().expect("temporary upload directory");
    let local_path = directory
        .path()
        .join("sample-missing-upload-source.txt")
        .to_string_lossy()
        .into_owned();
    let input = super::super::SftpUploadFileInput {
        tab_id: "tab-3".to_string(),
        connection: Some(crate::core::session::types::PtyConnectionOptions {
            connection_type: Some("ssh".into()),
            host: Some("example.org".into()),
            username: Some("sample".into()),
            auth_method: Some("agent".into()),
            proxy: crate::proxy::ProxyChoice::Direct,
            ..Default::default()
        }),
        local_path,
        remote_path: "/srv/report.txt".to_string(),
        transfer_id: "transfer-3".to_string(),
    };

    let error = match prepare_file(&events, &secrets, input).await {
        Ok(_) => panic!("a missing source must be rejected"),
        Err(error) => error,
    };
    assert!(error.contains("metadata"), "unexpected error: {error}");

    let recorded = sink.events();
    assert_eq!(recorded.len(), 1);
    match &recorded[0] {
        AppEvent::Sftp(SftpEvent::UploadItemComplete { tab_id, payload }) => {
            assert_eq!(tab_id.as_str(), "tab-3");
            assert_eq!(payload.transfer_id.as_str(), "transfer-3");
            assert!(!payload.success);
            assert_eq!(payload.error.as_deref(), Some(error.as_str()));
        }
        _ => panic!("expected an item completion"),
    }
}
