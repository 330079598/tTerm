//! The drawer's archives: packing entries into a new one and unpacking an
//! existing one, from `useSftpArchive.ts` and `SftpArchiveDialog.tsx`.
//!
//! The server has no archive file system, so the work runs as `tar`, `zip`
//! and friends over a command channel of the tab's pooled connection. The
//! prompts that ask how are opened here, and the answers close them, report
//! what happened and list the folder again when it is the one on screen.

use std::sync::{Arc, Mutex, PoisonError};

use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::sftp::entry::SftpDirectoryEntry;
use tterm_core::sftp::internal::api::archive::{
    ArchiveFormat, CompressRequest, ExtractRequest, RemoteOperationResult,
};
use tterm_core::sftp::view::archive::{
    archive_format_of, common_parent, default_archive_name, default_extract_destination,
};
use tterm_core::sftp::view::paths::{join_remote_path, parent_remote_path};
use tterm_core::sftp::view::transfer::TransferDirection;

use super::super::dialog_state::SftpDialogState;
use super::super::operations::extra::{SftpCompressEntriesRequest, SftpExtractArchiveRequest};
use super::super::state::SftpStatusNotice;
use super::actions::refresh_listing;
use super::transfer_retry::{TransferLifecycleEvent, emit};
use super::{SftpDrawerController, Shared, begin_refresh};

/// Why entries that sit in several folders cannot go into one archive.
pub const ARCHIVE_DIFFERENT_FOLDERS: &str = "Items from different folders can't go in one archive.";

impl SftpDrawerController {
    /// Opens the compress prompt for `entries`, all of which must sit in one
    /// folder.
    ///
    /// Entries from several folders cannot share an archive, so they raise
    /// the notice in [`ARCHIVE_DIFFERENT_FOLDERS`] instead of opening it.
    /// Returns whether the prompt is open.
    pub fn open_compress_dialog(&self, tab_id: &str, entries: Vec<SftpDirectoryEntry>) -> bool {
        if entries.is_empty() {
            return false;
        }
        let Some(directory) = common_parent(&entries) else {
            return self.report_archive_error(tab_id, ARCHIVE_DIFFERENT_FOLDERS.to_owned());
        };
        let format = ArchiveFormat::TarGz;
        let Some(name) = default_archive_name(&entries, &directory, format) else {
            return false;
        };
        let opened = self
            .with_state_mut(tab_id, |state| {
                state.dialog = SftpDialogState::compress(entries, directory, name, format);
                state.context_menu = None;
                state.error = None;
                true
            })
            .unwrap_or(false);
        if opened {
            (self.wake)();
        }
        opened
    }

    /// Opens the extract prompt for `entry`, unpacking beside it by default.
    ///
    /// Returns whether the prompt is open; a file whose name carries no known
    /// archive suffix opens nothing.
    pub fn open_extract_dialog(&self, tab_id: &str, entry: SftpDirectoryEntry) -> bool {
        let Some(format) = archive_format_of(&entry) else {
            return false;
        };
        let destination = default_extract_destination(&entry.path, format);
        let opened = self
            .with_state_mut(tab_id, |state| {
                state.dialog = SftpDialogState::extract(entry, destination);
                state.context_menu = None;
                state.error = None;
                true
            })
            .unwrap_or(false);
        if opened {
            (self.wake)();
        }
        opened
    }

    /// Packs the open compress prompt's entries into its archive.
    ///
    /// A success closes the prompt, reports the archive and lists the folder
    /// again, since it holds one more file. A failure stays in the prompt with
    /// the server's message. Returns whether a request was started.
    pub fn submit_compress(&self, tab_id: &str, connection: PtyConnectionOptions) -> bool {
        let Some((entries, directory, name, format)) = self
            .with_state_mut(tab_id, |state| {
                let SftpDialogState::ArchiveCompress {
                    entries,
                    directory,
                    name,
                    format,
                    ..
                } = &state.dialog
                else {
                    return None;
                };
                let name = name.trim().to_owned();
                if name.is_empty() {
                    return None;
                }
                let request = (entries.clone(), directory.clone(), name, *format);
                state.dialog.set_busy(true);
                state.dialog.set_error(None);
                Some(request)
            })
            .flatten()
        else {
            return false;
        };
        let Ok(request) = compress_request(&directory, &entries, &name, format) else {
            return self.report_archive_error(tab_id, archive_request_error());
        };
        let success = format!("Created {name}.");
        let connection = self.connection_for(tab_id, &connection);
        let compress = self.operations_snapshot().extra.compress_entries;
        let loader = self.loader_snapshot();
        let shared = Arc::clone(&self.shared);
        let wake = Arc::clone(&self.wake);
        let tab = tab_id.to_owned();
        let operation_id = uuid::Uuid::new_v4().to_string();
        emit(
            &self.shared,
            TransferLifecycleEvent::RemoteOpStarted {
                id: operation_id.clone(),
                tab_id: tab.clone(),
                direction: TransferDirection::Compress,
                file_name: name,
                remote_path: directory,
            },
        );
        self.runtime.spawn(async move {
            let request = SftpCompressEntriesRequest {
                tab_id: tab.clone(),
                connection: connection.clone(),
                operation_id: operation_id.clone(),
                request,
            };
            let outcome = (compress)(request)
                .await
                .map(|result| operation_cancelled(&result));
            emit(
                &shared,
                TransferLifecycleEvent::RemoteOpFinished {
                    id: operation_id,
                    outcome: outcome.clone(),
                },
            );
            let refresh = apply_archive_outcome(&shared, &tab, outcome, success);
            if let Some((generation, path)) = refresh {
                refresh_listing(&loader, &shared, &tab, connection, generation, path).await;
            }
            (wake)();
        });
        true
    }

    /// Unpacks the open extract prompt's archive into its destination.
    ///
    /// A success closes the prompt, reports the archive and lists the folder
    /// again, since it may hold the unpacked entries now. A failure stays in
    /// the prompt with the server's message. Returns whether a request was
    /// started.
    pub fn submit_extract(&self, tab_id: &str, connection: PtyConnectionOptions) -> bool {
        let Some((entry, destination, overwrite)) = self
            .with_state_mut(tab_id, |state| {
                let SftpDialogState::ArchiveExtract {
                    entry,
                    destination,
                    overwrite,
                    ..
                } = &state.dialog
                else {
                    return None;
                };
                let destination = destination.trim().to_owned();
                if destination.is_empty() {
                    return None;
                }
                let request = (entry.clone(), destination, *overwrite);
                state.dialog.set_busy(true);
                state.dialog.set_error(None);
                Some(request)
            })
            .flatten()
        else {
            return false;
        };
        let Some(format) = archive_format_of(&entry) else {
            self.with_state_mut(tab_id, |state| state.dialog.set_busy(false));
            return false;
        };
        let destination = resolve_folder(&parent_remote_path(&entry.path), &destination);
        let Ok(request) = extract_request(&entry.path, &destination, format, overwrite) else {
            return self.report_archive_error(tab_id, archive_request_error());
        };
        let success = format!("Extracted {}.", entry.name);
        let connection = self.connection_for(tab_id, &connection);
        let extract = self.operations_snapshot().extra.extract_archive;
        let loader = self.loader_snapshot();
        let shared = Arc::clone(&self.shared);
        let wake = Arc::clone(&self.wake);
        let tab = tab_id.to_owned();
        let operation_id = uuid::Uuid::new_v4().to_string();
        emit(
            &self.shared,
            TransferLifecycleEvent::RemoteOpStarted {
                id: operation_id.clone(),
                tab_id: tab.clone(),
                direction: TransferDirection::Extract,
                file_name: entry.name,
                remote_path: destination,
            },
        );
        self.runtime.spawn(async move {
            let request = SftpExtractArchiveRequest {
                tab_id: tab.clone(),
                connection: connection.clone(),
                operation_id: operation_id.clone(),
                request,
            };
            let outcome = (extract)(request)
                .await
                .map(|result| operation_cancelled(&result));
            emit(
                &shared,
                TransferLifecycleEvent::RemoteOpFinished {
                    id: operation_id,
                    outcome: outcome.clone(),
                },
            );
            let refresh = apply_archive_outcome(&shared, &tab, outcome, success);
            if let Some((generation, path)) = refresh {
                refresh_listing(&loader, &shared, &tab, connection, generation, path).await;
            }
            (wake)();
        });
        true
    }

    /// Shows why an archive request cannot start, in the drawer and in its
    /// notice, and answers `false` so the caller can stop.
    fn report_archive_error(&self, tab_id: &str, message: String) -> bool {
        let reported = self
            .with_state_mut(tab_id, |state| {
                state.dialog.set_busy(false);
                state.error = Some(message.clone());
                state.status_notice = Some(SftpStatusNotice::error(message.clone()));
            })
            .is_some();
        if reported {
            (self.wake)();
        }
        false
    }
}

/// Applies a finished compress or extract request to the drawer that asked
/// for it.
///
/// Returns the load to run afterwards, when the folder on screen is the one
/// the operation changed: a failure stays in the prompt, a cancellation only
/// closes it, and a success closes it and reports what happened. The answer
/// says whether the operation was cancelled, which the request reads once
/// from the core's own result.
pub(super) fn apply_archive_outcome(
    shared: &Arc<Mutex<Shared>>,
    tab_id: &str,
    outcome: Result<bool, String>,
    success: String,
) -> Option<(u64, String)> {
    let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
    {
        let state = shared.tabs.get_mut(tab_id)?;
        match outcome {
            Err(error) => {
                state.dialog.set_busy(false);
                state.dialog.set_error(Some(error.clone()));
                state.error = Some(error.clone());
                state.status_notice = Some(SftpStatusNotice::error(error));
                return None;
            }
            Ok(true) => {
                state.dialog = SftpDialogState::None;
                return None;
            }
            Ok(_) => {
                state.dialog = SftpDialogState::None;
                state.error = None;
                state.status_notice = Some(SftpStatusNotice::info(success));
            }
        }
    }
    begin_refresh(&mut shared, tab_id)
}

/// Whether a finished archive request was cancelled.
///
/// The core keeps the flag to itself, so it is read through the JSON the
/// backend sends; an answer that cannot be read counts as finished.
fn operation_cancelled(result: &RemoteOperationResult) -> bool {
    serde_json::to_value(result)
        .ok()
        .and_then(|value| value.get("cancelled").and_then(serde_json::Value::as_bool))
        .unwrap_or(false)
}

/// The message a request that never left reports, since its archive or
/// destination could not be written in the shape the backend reads.
fn archive_request_error() -> String {
    "The archive request could not be sent in a shape the backend reads.".to_owned()
}

/// The compress request for `entries`, in the shape the backend reads.
fn compress_request(
    directory: &str,
    entries: &[SftpDirectoryEntry],
    name: &str,
    format: ArchiveFormat,
) -> Result<CompressRequest, String> {
    let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
    serde_json::from_value(serde_json::json!({
        "directory": directory,
        "names": names,
        "archiveName": name,
        "format": archive_format_name(format),
    }))
    .map_err(|error| format!("The compress request could not be read: {error}"))
}

/// The extract request for `archive_path`, in the shape the backend reads.
fn extract_request(
    archive_path: &str,
    destination: &str,
    format: ArchiveFormat,
    overwrite: bool,
) -> Result<ExtractRequest, String> {
    serde_json::from_value(serde_json::json!({
        "archivePath": archive_path,
        "destination": destination,
        "format": archive_format_name(format),
        "overwrite": overwrite,
    }))
    .map_err(|error| format!("The extract request could not be read: {error}"))
}

/// The name the backend reads `format` by; the core type can only be read
/// from JSON, so the request spells it out.
fn archive_format_name(format: ArchiveFormat) -> &'static str {
    match format {
        ArchiveFormat::Zip => "zip",
        ArchiveFormat::Tar => "tar",
        ArchiveFormat::TarGz => "tarGz",
        ArchiveFormat::TarBz2 => "tarBz2",
        ArchiveFormat::TarXz => "tarXz",
        ArchiveFormat::TarZst => "tarZst",
        ArchiveFormat::SevenZip => "sevenZip",
        ArchiveFormat::Gzip => "gzip",
        ArchiveFormat::Bzip2 => "bzip2",
        ArchiveFormat::Xz => "xz",
    }
}

/// `path` as the extract request sends it: absolute and without a trailing
/// slash, with a relative path resolved against `base`.
fn resolve_folder(base: &str, path: &str) -> String {
    let absolute = if path.starts_with('/') {
        path.to_owned()
    } else {
        join_remote_path(base, path)
    };
    match absolute.trim_end_matches('/') {
        "" => "/".to_owned(),
        trimmed => trimmed.to_owned(),
    }
}
