use crate::events::recording::RecordingEventSink;
use crate::events::sftp::SftpEvent;
use crate::sftp::internal::api::upload::*;
use crate::sftp::internal::test_support;

#[tokio::test]
#[ignore = "requires the disposable SFTP Docker host on port 22404"]
async fn container_upload_download_and_cancel_record_events() {
    let (ssh, sftp) = test_support::connect().await;
    let root = format!("/home/alice/sftp-transfer-{}", uuid::Uuid::new_v4());
    sftp.create_dir(&root).await.unwrap();
    let local = crate::sftp::internal::transfer::test_server::TempDir::new("sftp-upload");
    let input = local.path().join("中文 file.txt");
    let bytes = vec![42u8; 1024 * 1024];
    tokio::fs::write(&input, &bytes).await.unwrap();
    let record = RecordingEventSink::default();
    let events: Arc<dyn EventSink> = Arc::new(record.clone());
    let cancels = TransferCancelMap::default();
    let plan = UploadFilePlanItem {
        file_name: "中文 file.txt".into(),
        file_size: bytes.len() as u64,
        local_path: input.display().to_string(),
        remote_dir: root.clone(),
        remote_path: format!("{root}/中文 file.txt"),
    };
    upload_single_file_with_progress(
        &events,
        "sftp-test",
        test_support::channels(&ssh).await,
        &cancels,
        None,
        &plan,
        "upload",
    )
    .await
    .unwrap();
    assert!(cancels.read().await.is_empty());
    assert!(record.events().iter().any(|event|matches!(event,AppEvent::Sftp(SftpEvent::UploadProgress {payload,..}) if payload.progress==100)));
    let output = local.path().join("download.txt");
    crate::sftp::internal::api::download::download_file_with_progress(
        &events,
        "sftp-test",
        test_support::channels(&ssh).await,
        &cancels,
        "download",
        &plan.remote_path,
        &output.display().to_string(),
    )
    .await
    .unwrap();
    assert_eq!(tokio::fs::read(&output).await.unwrap(), bytes);
    assert!(cancels.read().await.is_empty());
    let (_, batch_cancel) = watch::channel(true);
    let error = upload_single_file_with_progress(
        &events,
        "sftp-test",
        test_support::channels(&ssh).await,
        &cancels,
        Some(batch_cancel),
        &UploadFilePlanItem {
            remote_path: format!("{root}/cancelled.txt"),
            ..plan.clone()
        },
        "cancel",
    )
    .await
    .unwrap_err();
    assert!(error.contains("cancelled"));
    assert!(cancels.read().await.is_empty());
    crate::sftp::internal::launcher::ChannelLauncher::default()
        .start_script(&ssh, &format!("rm -rf -- '{root}'"))
        .await
        .unwrap()
        .finish()
        .await;
}

#[tokio::test]
async fn upload_signal_survives_queue_handoff() {
    let cancel_map = TransferCancelMap::default();
    let (original_tx, mut original_rx) = watch::channel(false);
    cancel_map
        .write()
        .await
        .insert("queued".to_string(), original_tx.clone());

    original_tx.send(true).unwrap();
    let (sender, mut receiver) = register_upload_signal(&cancel_map, "queued").await;
    assert!(sender.same_channel(&original_tx));
    assert!(*receiver.borrow_and_update());
    assert!(*original_rx.borrow_and_update());

    sender.send(false).unwrap();
    assert!(!*receiver.borrow_and_update());
    assert!(!*original_rx.borrow_and_update());
    original_tx.send(true).unwrap();
    assert!(*receiver.borrow_and_update());
    assert!(*original_rx.borrow_and_update());

    let (other_tx, mut other_rx) = register_upload_signal(&cancel_map, "pending-child").await;
    assert!(!other_tx.same_channel(&original_tx));
    other_tx.send(true).unwrap();
    assert!(*other_rx.borrow_and_update());
}
