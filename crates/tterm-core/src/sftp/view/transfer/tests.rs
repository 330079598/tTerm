//! Specification tests transcribed from
//! `src/components/TransferManager/transferSummary.test.ts` and the display
//! helpers beside it.

use super::{
    TransferDirection, TransferKind, TransferStatus, TransferSummaryItem, format_duration_ms,
    format_eta_secs, format_transfer_bytes, format_transfer_speed, is_remote_operation,
    summarize_transfers,
};

fn transfer(
    direction: TransferDirection,
    status: TransferStatus,
    file_size: u64,
    transferred: u64,
) -> TransferSummaryItem {
    TransferSummaryItem {
        direction,
        status,
        file_size,
        transferred,
        size_unknown: false,
    }
}

#[test]
fn only_pending_and_transferring_transfers_are_active() {
    assert!(TransferStatus::Pending.is_active());
    assert!(TransferStatus::Transferring.is_active());
    assert!(!TransferStatus::Paused.is_active());
    assert!(TransferStatus::Paused.is_paused());
    assert!(TransferStatus::Paused.is_unfinished());
    assert!(!TransferStatus::Completed.is_active());
    assert!(!TransferStatus::Failed.is_active());
    assert!(!TransferStatus::Cancelled.is_active());
}

#[test]
fn compress_and_extract_run_on_the_server() {
    assert!(is_remote_operation(TransferDirection::Compress));
    assert!(is_remote_operation(TransferDirection::Extract));
    assert!(!is_remote_operation(TransferDirection::Upload));
    assert!(!is_remote_operation(TransferDirection::Download));
    assert!(!is_remote_operation(TransferDirection::Delete));
}

#[test]
fn the_summary_names_the_one_direction_the_active_transfers_share() {
    let summary = summarize_transfers(&[
        transfer(
            TransferDirection::Upload,
            TransferStatus::Transferring,
            1000,
            0,
        ),
        transfer(TransferDirection::Upload, TransferStatus::Pending, 1000, 0),
        transfer(
            TransferDirection::Download,
            TransferStatus::Completed,
            1000,
            0,
        ),
    ]);

    assert_eq!(summary.kind, TransferKind::Upload);
    assert_eq!(summary.active_count, 2);
}

#[test]
fn the_summary_is_mixed_when_active_transfers_go_both_ways() {
    let summary = summarize_transfers(&[
        transfer(
            TransferDirection::Upload,
            TransferStatus::Transferring,
            1000,
            0,
        ),
        transfer(
            TransferDirection::Download,
            TransferStatus::Transferring,
            1000,
            0,
        ),
    ]);

    assert_eq!(summary.kind, TransferKind::Mixed);
}

#[test]
fn the_summary_falls_back_to_the_history_when_nothing_is_active() {
    let summary = summarize_transfers(&[
        transfer(TransferDirection::Delete, TransferStatus::Completed, 10, 10),
        transfer(TransferDirection::Delete, TransferStatus::Failed, 10, 0),
    ]);

    assert_eq!(summary.kind, TransferKind::Delete);
    assert_eq!(summary.active_count, 0);
    assert_eq!(summary.failed_count, 1);
    assert_eq!(summary.progress, None);
}

#[test]
fn an_empty_summary_is_mixed_with_no_share() {
    let summary = summarize_transfers(&[]);

    assert_eq!(summary.kind, TransferKind::Mixed);
    assert_eq!(summary.active_count, 0);
    assert_eq!(summary.failed_count, 0);
    assert_eq!(summary.progress, None);
}

#[test]
fn the_share_counts_active_byte_transfers_with_a_known_size() {
    let summary = summarize_transfers(&[
        transfer(
            TransferDirection::Download,
            TransferStatus::Transferring,
            1000,
            500,
        ),
        transfer(
            TransferDirection::Download,
            TransferStatus::Pending,
            3000,
            500,
        ),
        transfer(
            TransferDirection::Delete,
            TransferStatus::Transferring,
            10,
            10,
        ),
        TransferSummaryItem {
            size_unknown: true,
            ..transfer(
                TransferDirection::Download,
                TransferStatus::Transferring,
                0,
                9000,
            )
        },
        transfer(
            TransferDirection::Download,
            TransferStatus::Completed,
            5000,
            5000,
        ),
    ]);

    assert_eq!(summary.progress, Some(0.25));
}

#[test]
fn the_share_is_empty_when_no_active_transfer_has_a_known_size() {
    let summary = summarize_transfers(&[TransferSummaryItem {
        size_unknown: true,
        ..transfer(
            TransferDirection::Download,
            TransferStatus::Transferring,
            0,
            0,
        )
    }]);

    assert_eq!(summary.progress, None);
}

#[test]
fn bytes_format_in_the_largest_unit_with_one_decimal() {
    assert_eq!(format_transfer_bytes(0), "0 B");
    assert_eq!(format_transfer_bytes(1), "1.0 B");
    assert_eq!(format_transfer_bytes(512), "512.0 B");
    assert_eq!(format_transfer_bytes(1023), "1023.0 B");
    assert_eq!(format_transfer_bytes(1024), "1.0 KB");
    assert_eq!(format_transfer_bytes(1536), "1.5 KB");
    assert_eq!(format_transfer_bytes(1024 * 1024), "1.0 MB");
    assert_eq!(format_transfer_bytes(5 * 1024 * 1024), "5.0 MB");
    assert_eq!(format_transfer_bytes(1024_u64.pow(3)), "1.0 GB");
    assert_eq!(format_transfer_bytes(1024_u64.pow(4)), "1.0 TB");
}

#[test]
fn a_huge_byte_count_stays_in_the_largest_unit() {
    let formatted = format_transfer_bytes(u64::MAX);

    assert!(formatted.ends_with(" TB"), "{formatted}");
}

#[test]
fn rounding_a_size_reaches_the_next_unit_as_tofixed_does() {
    // One byte short of a MiB is 1023.999 KB, which the one decimal place
    // rounds to 1024.0 KB just as the WebView's toFixed call does.
    assert_eq!(format_transfer_bytes(1024 * 1024 - 1), "1024.0 KB");
}

#[test]
fn speeds_append_per_second() {
    assert_eq!(format_transfer_speed(1024.0), "1.0 KB/s");
    assert_eq!(format_transfer_speed(1536.0), "1.5 KB/s");
    assert_eq!(format_transfer_speed(1_048_576.0), "1.0 MB/s");
    assert_eq!(format_transfer_speed(0.0), "0 B/s");
    assert_eq!(format_transfer_speed(-1.0), "0 B/s");
    assert_eq!(format_transfer_speed(f64::NAN), "0 B/s");
    assert_eq!(format_transfer_speed(f64::INFINITY), "0 B/s");
}

#[test]
fn elapsed_time_reads_in_seconds_then_minutes() {
    assert_eq!(format_duration_ms(0), "0s");
    assert_eq!(format_duration_ms(999), "0s");
    assert_eq!(format_duration_ms(1000), "1s");
    assert_eq!(format_duration_ms(59_999), "59s");
    assert_eq!(format_duration_ms(60_000), "1m 0s");
    assert_eq!(format_duration_ms(130_000), "2m 10s");
    assert_eq!(format_duration_ms(3_600_000), "60m 0s");
}

#[test]
fn an_eta_needs_bytes_left_and_a_speed() {
    assert_eq!(format_eta_secs(0, 1024.0), None);
    assert_eq!(format_eta_secs(1024, 0.0), None);
    assert_eq!(format_eta_secs(1024, -1.0), None);
    assert_eq!(format_eta_secs(1024, f64::NAN), None);
    assert_eq!(format_eta_secs(1024, f64::INFINITY), None);
}

#[test]
fn an_eta_reads_in_seconds_minutes_or_hours() {
    assert_eq!(format_eta_secs(59, 1.0).as_deref(), Some("59s"));
    assert_eq!(format_eta_secs(60, 1.0).as_deref(), Some("1m 0s"));
    assert_eq!(format_eta_secs(3599, 1.0).as_deref(), Some("59m 59s"));
    assert_eq!(format_eta_secs(3600, 1.0).as_deref(), Some("1h 0m"));
    assert_eq!(format_eta_secs(45_000, 1000.0).as_deref(), Some("45s"));
    assert_eq!(format_eta_secs(130_000, 1000.0).as_deref(), Some("2m 10s"));
    assert_eq!(format_eta_secs(3_900_000, 1000.0).as_deref(), Some("1h 5m"));
}

#[test]
fn an_eta_rounds_up_so_a_running_transfer_never_reads_as_done() {
    assert_eq!(format_eta_secs(1, 1e9).as_deref(), Some("1s"));
    assert_eq!(format_eta_secs(1500, 1.0).as_deref(), Some("25m 0s"));
    assert_eq!(format_eta_secs(3660, 1.0).as_deref(), Some("1h 1m"));
}

#[test]
fn a_huge_eta_does_not_overflow() {
    assert!(format_eta_secs(u64::MAX, 1.0).is_some());
}
