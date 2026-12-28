use crate::events::recording::RecordingEventSink;
use crate::events::sftp::SftpEvent;
use crate::sftp::internal::api::delete::*;
use crate::sftp::internal::test_support;

#[tokio::test]
#[ignore = "requires the disposable SFTP Docker host on port 22404"]
async fn container_recursive_delete_preserves_sampled_events() {
    let (ssh, sftp) = test_support::connect().await;
    let launcher = crate::sftp::internal::launcher::ChannelLauncher::default();
    let root = format!("/home/alice/sftp-delete-{}", uuid::Uuid::new_v4());
    launcher.start_script(&ssh,&format!("mkdir '{root}'; i=0; while [ $i -lt 80 ]; do touch '{root}/file'$i; i=$((i+1)); done")).await.unwrap().finish().await;
    let record = RecordingEventSink::default();
    let events: Arc<dyn EventSink> = Arc::new(record.clone());
    let entries = vec![DeleteEntryRequest {
        path: root.clone(),
        name: "root".into(),
        is_dir: true,
    }];
    let stats = DeleteStats {
        directories: 1,
        files: 80,
        entries: 81,
        truncated: false,
    };
    let progress =
        batch::delete_entries_with_sftp(&events, "sftp-test", &sftp, "delete", &entries, &stats)
            .await;
    assert_eq!(
        (
            progress.deleted_files,
            progress.deleted_directories,
            progress.failed
        ),
        (80, 1, 0)
    );
    assert!(sftp.metadata(&root).await.is_err());
    let samples = record
        .events()
        .into_iter()
        .map(|event| match event {
            AppEvent::Sftp(SftpEvent::DeleteProgress { payload, .. }) => (
                payload.deleted_files + payload.deleted_directories,
                payload.current_path,
            ),
            _ => panic!("unexpected event"),
        })
        .collect::<Vec<_>>();
    assert_eq!(
        samples.iter().map(|(count, _)| *count).collect::<Vec<_>>(),
        vec![25, 50, 75, 81]
    );
    assert!(samples.last().unwrap().1.is_empty());
}

#[test]
fn delete_sampling_stays_at_twenty_five_items() {
    for (count, expected) in [(0, true), (24, false), (25, true), (26, false), (50, true)] {
        let progress = DeleteProgress {
            deleted_files: count,
            ..Default::default()
        };
        assert_eq!(should_emit_delete_progress(&progress), expected);
    }
}

#[test]
fn delete_command_threshold_clamps_to_the_accepted_range() {
    for (asked, expected) in [
        (0, 1),
        (1, 1),
        (300, 300),
        (10_000, 10_000),
        (99_999, 10_000),
    ] {
        assert_eq!(clamp_delete_command_threshold(asked), expected);
    }
}

#[test]
fn delete_stats_limit_counts_one_past_the_threshold() {
    for (threshold, expected) in [(1, 2), (300, 301), (10_000, 10_001)] {
        assert_eq!(delete_stats_limit(threshold), expected);
    }
}

#[test]
fn delete_command_prompt_follows_the_configured_threshold() {
    for threshold in [1, 50, 300] {
        let at_threshold = DeleteStats {
            entries: threshold,
            ..Default::default()
        };
        assert!(!should_prompt_for_delete_command(&at_threshold, threshold));

        let over_threshold = DeleteStats {
            entries: threshold + 1,
            ..Default::default()
        };
        assert!(should_prompt_for_delete_command(&over_threshold, threshold));

        let truncated = DeleteStats {
            entries: threshold,
            truncated: true,
            ..Default::default()
        };
        assert!(should_prompt_for_delete_command(&truncated, threshold));
    }
}
