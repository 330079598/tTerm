//! The transfer manager's labels and title-bar summary, from
//! `src/components/TransferManager/transferDisplay.ts` and
//! `transferSummary.ts`.

use crate::js::to_fixed;

/// The units a transfer's size is shown in, smallest first. TB caps the scale
/// so a large `u64` still prints instead of running off the list.
const TRANSFER_BYTE_UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];

/// What a transfer moves, or which command it runs on the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TransferDirection {
    /// Sends a local file to the server.
    Upload,
    /// Fetches a remote file.
    Download,
    /// Removes a remote entry.
    Delete,
    /// Archives remote paths into one file.
    Compress,
    /// Unpacks a remote archive.
    Extract,
}

/// Where a transfer is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TransferStatus {
    /// Queued, not started yet.
    Pending,
    /// Moving bytes or running on the server.
    Transferring,
    /// Paused by the user with its checkpoint kept for resuming.
    Paused,
    /// Finished without an error.
    Completed,
    /// Stopped on an error.
    Failed,
    /// Stopped by the user.
    Cancelled,
}

impl TransferStatus {
    /// Whether the transfer is still moving bytes or running on the server.
    pub fn is_active(self) -> bool {
        matches!(self, TransferStatus::Pending | TransferStatus::Transferring)
    }

    /// Whether the transfer is paused and waiting for the user to resume it.
    pub fn is_paused(self) -> bool {
        matches!(self, TransferStatus::Paused)
    }

    /// Whether the transfer has not reached a terminal state yet.
    pub fn is_unfinished(self) -> bool {
        matches!(
            self,
            TransferStatus::Pending | TransferStatus::Transferring | TransferStatus::Paused
        )
    }
}

/// Queue priority for a file transfer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TransferPriority {
    /// Standard FIFO scheduling order.
    #[default]
    Normal,
    /// Promoted ahead of normal queued transfers.
    High,
}

/// Which transfer direction the queue prefers when picking the next waiting file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TransferDirectionPreference {
    /// Schedule uploads and downloads strictly by priority and arrival order.
    #[default]
    Balanced,
    /// Prefer queued uploads over queued downloads of the same priority.
    UploadFirst,
    /// Prefer queued downloads over queued uploads of the same priority.
    DownloadFirst,
}

impl TransferDirectionPreference {
    /// Cycles through the three scheduling preferences.
    pub fn next(self) -> Self {
        match self {
            Self::Balanced => Self::UploadFirst,
            Self::UploadFirst => Self::DownloadFirst,
            Self::DownloadFirst => Self::Balanced,
        }
    }

    /// Stable config value stored in `config.json`.
    pub fn as_config_str(self) -> &'static str {
        match self {
            Self::Balanced => "balanced",
            Self::UploadFirst => "upload_first",
            Self::DownloadFirst => "download_first",
        }
    }

    /// Parses a stored config value, defaulting unknown strings to [`Self::Balanced`].
    pub fn from_config_str(value: &str) -> Self {
        match value.trim() {
            "upload_first" => Self::UploadFirst,
            "download_first" => Self::DownloadFirst,
            _ => Self::Balanced,
        }
    }
}

/// What the transfers being summed up move: one direction, or more than one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferKind {
    /// Only uploads.
    Upload,
    /// Only downloads.
    Download,
    /// Only deletes.
    Delete,
    /// Only compress commands.
    Compress,
    /// Only extract commands.
    Extract,
    /// More than one direction, or nothing to describe.
    Mixed,
}

/// The title-bar summary of a set of transfers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TransferSummary {
    /// The direction the counted transfers share, or [`TransferKind::Mixed`].
    pub kind: TransferKind,
    /// How many transfers are still active.
    pub active_count: usize,
    /// How many transfers are paused.
    pub paused_count: usize,
    /// How many transfers failed, over the whole list.
    pub failed_count: usize,
    /// Share of the active bytes moved, 0 to 1; `None` when no active
    /// transfer has a known size.
    pub progress: Option<f64>,
}

/// One transfer as the summary reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransferSummaryItem {
    /// What the transfer moves.
    pub direction: TransferDirection,
    /// Where the transfer is in its life.
    pub status: TransferStatus,
    /// The total size in bytes, 0 when it is not known.
    pub file_size: u64,
    /// The bytes moved so far.
    pub transferred: u64,
    /// Whether the total size is unknown, as for a folder before it is walked.
    pub size_unknown: bool,
}

/// A command running on the server, which reports no progress until it ends.
pub fn is_remote_operation(direction: TransferDirection) -> bool {
    matches!(
        direction,
        TransferDirection::Compress | TransferDirection::Extract
    )
}

/// Sums up the top-level transfers for the title bar button.
///
/// While any transfer is active only the active ones count for the kind, so
/// the icon shows what is moving now rather than what moved earlier.
pub fn summarize_transfers(items: &[TransferSummaryItem]) -> TransferSummary {
    let active: Vec<&TransferSummaryItem> = items
        .iter()
        .filter(|item| item.status.is_active())
        .collect();
    let kind = if active.is_empty() {
        shared_kind(items.iter().map(|item| item.direction))
    } else {
        shared_kind(active.iter().map(|item| item.direction))
    };

    // A delete counts items, a server command nothing, and a byte transfer
    // bytes, so only byte transfers with a known total go into the share.
    let mut total = 0_u64;
    let mut moved = 0_u64;
    for item in &active {
        if item.direction == TransferDirection::Delete
            || is_remote_operation(item.direction)
            || item.size_unknown
            || item.file_size == 0
        {
            continue;
        }
        total = total.saturating_add(item.file_size);
        moved = moved.saturating_add(item.transferred.min(item.file_size));
    }

    TransferSummary {
        kind,
        active_count: active.len(),
        paused_count: items
            .iter()
            .filter(|item| item.status == TransferStatus::Paused)
            .count(),
        failed_count: items
            .iter()
            .filter(|item| item.status == TransferStatus::Failed)
            .count(),
        progress: if total > 0 {
            Some(moved as f64 / total as f64)
        } else {
            None
        },
    }
}

/// Formats a byte count as the transfer manager shows it, for example
/// `1.5 MB`: one decimal place, in the largest unit below 1024.
pub fn format_transfer_bytes(bytes: u64) -> String {
    format_byte_count(bytes as f64)
}

/// Formats a speed in bytes per second, for example `1.5 MB/s`.
pub fn format_transfer_speed(bytes_per_sec: f64) -> String {
    format!("{}/s", format_byte_count(bytes_per_sec))
}

/// Formats a transfer's elapsed time: `45s` under a minute, then `2m 10s`.
pub fn format_duration_ms(ms: u64) -> String {
    let seconds = ms / 1000;
    if seconds < 60 {
        return format!("{seconds}s");
    }
    format!("{}m {}s", seconds / 60, seconds % 60)
}

/// The time left to move `remaining_bytes` at `bytes_per_sec`.
///
/// Returns `None` when nothing is left or the speed cannot give an estimate.
/// The estimate is rounded up, so a running transfer never reads as no time
/// left, and it reads as `45s`, `2m 10s` or `1h 5m`.
pub fn format_eta_secs(remaining_bytes: u64, bytes_per_sec: f64) -> Option<String> {
    if remaining_bytes == 0 || !bytes_per_sec.is_finite() || bytes_per_sec <= 0.0 {
        return None;
    }
    let seconds = (remaining_bytes as f64 / bytes_per_sec).ceil() as u64;
    Some(format_eta_seconds(seconds))
}

/// Formats a time left in seconds as `45s`, `2m 10s` or `1h 5m`.
fn format_eta_seconds(seconds: u64) -> String {
    if seconds < 60 {
        return format!("{seconds}s");
    }
    let minutes = seconds / 60;
    if minutes < 60 {
        return format!("{}m {}s", minutes, seconds % 60);
    }
    format!("{}h {}m", minutes / 60, minutes % 60)
}

/// The direction all `directions` share, or [`TransferKind::Mixed`].
fn shared_kind(directions: impl Iterator<Item = TransferDirection>) -> TransferKind {
    let mut first = None;
    let mut mixed = false;
    for direction in directions {
        match first {
            None => first = Some(direction),
            Some(seen) if seen != direction => mixed = true,
            Some(_) => {}
        }
    }
    match first {
        Some(direction) if !mixed => kind_of(direction),
        _ => TransferKind::Mixed,
    }
}

/// The summary kind of a single direction.
fn kind_of(direction: TransferDirection) -> TransferKind {
    match direction {
        TransferDirection::Upload => TransferKind::Upload,
        TransferDirection::Download => TransferKind::Download,
        TransferDirection::Delete => TransferKind::Delete,
        TransferDirection::Compress => TransferKind::Compress,
        TransferDirection::Extract => TransferKind::Extract,
    }
}

/// Formats a non-negative byte count, rounding to one decimal place.
///
/// A fractional speed below one byte still prints, and anything that is not
/// a positive finite number prints as `0 B`.
fn format_byte_count(bytes: f64) -> String {
    if !bytes.is_finite() || bytes <= 0.0 {
        return "0 B".to_owned();
    }
    let mut size = bytes;
    let mut index = 0;
    while size >= 1024.0 && index + 1 < TRANSFER_BYTE_UNITS.len() {
        size /= 1024.0;
        index += 1;
    }
    format!("{} {}", to_fixed(size, 1), TRANSFER_BYTE_UNITS[index])
}

#[cfg(test)]
mod tests;
